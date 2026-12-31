//! Submodule of play::drawer. Split mechanically without logic changes
//! (AI-assisted (Antigravity / Gemini Helium Low)).

use super::*;
use super::draw_world::{
    POST_PROCESS_TELEPORT_SNAP_UU, apply_live_post_process_to_renderer,
    apply_live_post_process_to_renderer_with_target, blend_post_process_settings,
    post_process_settings_approx_eq, sync_ink_distance_profile_to_renderer,
};
use super::wave21_25_drawer_glue::{
    PP_VOLUME_UPLOAD_DELTA_THRESHOLD, live_wave21_25_drawer_state_entries,
    with_wave21_25_drawer_mut, with_wave21_25_drawer_ref,
};

/// Bounded per-drawer ephemeral Wave 9C VFX & screen-edge FX side state keyed by
/// `Rc::as_ptr(&self.report) as usize` (100% safe Rust, stable across builder moves;
/// **UNVERIFIED** host tunings).
#[derive(Debug, Clone)]
struct DrawerWave9cState {
    last_foot_eye: Option<[f32; 3]>,
    snow_stride_accum_uu: f32,
    next_snow_footprint_is_left: bool,
    barrel_heat: f32,
    elemental_fx_override: Option<crate::down::ElementalScreenFxState>,
    last_pp_eye: Option<[f32; 3]>,
    pp_upload_count: u64,
}

impl Default for DrawerWave9cState {
    fn default() -> Self {
        Self {
            last_foot_eye: None,
            snow_stride_accum_uu: 0.0,
            next_snow_footprint_is_left: true,
            barrel_heat: 0.0,
            elemental_fx_override: None,
            last_pp_eye: None,
            pp_upload_count: 0,
        }
    }
}

const MAX_DRAWER_WAVE9C_STATES: usize = 64;
/// Horizontal walking stride spacing (uu) between alternating L/R snow footprints (`UNVERIFIED`).
const SNOW_FOOTPRINT_STRIDE_WALK_UU: f32 = 120.0;
/// Horizontal sprinting stride spacing (uu) between alternating L/R snow footprints (`UNVERIFIED`).
const SNOW_FOOTPRINT_STRIDE_SPRINT_UU: f32 = 150.0;
/// Single-frame horizontal jump threshold (uu) ignored as a teleport/respawn (`UNVERIFIED`).
const SNOW_FOOTPRINT_TELEPORT_GUARD_UU: f32 = 300.0;
/// Sustained-burst barrel heat decay rate per second (`UNVERIFIED`).
const BARREL_HEAT_DECAY_PER_SEC: f32 = 0.28;
/// Minimum barrel heat (`0.0..=1.0`) before sustained-burst heat smoke wisps emit (`UNVERIFIED`).
const BARREL_HEAT_SMOKE_THRESHOLD: f32 = 0.42;

/// Emission cadence (seconds) for continuous damaged-vehicle hood smoke/fire VFX (~12.5 Hz;
/// **UNVERIFIED** host tuning).
const VEHICLE_DAMAGE_VFX_INTERVAL_SEC: f32 = 0.08;

/// Weak-liveness-pruned ABA-safe per-[`PlayDrawer`] Wave 13 runtime state (keyed by
/// `Rc::as_ptr(&self.report) as usize` + `Weak<RefCell<PlayDrawReport>>`; **UNVERIFIED**).
struct DrawerWave13Entry {
    owner: std::rc::Weak<RefCell<PlayDrawReport>>,
    hitmarker_kind: Option<crate::overlay::HitmarkerKind>,
    reticle_feedback: Option<crate::weapon::ReticleFeedbackState>,
    vehicle_damage_vfx: Vec<super::super::world_impl_b::VehicleDamageVfxSample>,
    active_vehicle_telemetry: Option<crate::vehicles::VehicleDamageTelemetry>,
    vehicle_vfx_accum_sec: f32,
    last_bridged_toast_id: u64,
    mirrored_hud_toasts: crate::hud_movie::HudToastQueue,
    dispatched_vfx_counts: (usize, usize, usize, usize),
    vehicle_vfx_counts: (usize, usize, usize),
}

impl DrawerWave13Entry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>) -> Self {
        Self {
            owner: Rc::downgrade(report),
            hitmarker_kind: None,
            reticle_feedback: None,
            vehicle_damage_vfx: Vec::new(),
            active_vehicle_telemetry: None,
            vehicle_vfx_accum_sec: VEHICLE_DAMAGE_VFX_INTERVAL_SEC,
            last_bridged_toast_id: 0,
            mirrored_hud_toasts: crate::hud_movie::HudToastQueue::new(),
            dispatched_vfx_counts: (0, 0, 0, 0),
            vehicle_vfx_counts: (0, 0, 0),
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }
}

thread_local! {
    static WAVE13_DRAWER_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave13Entry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE14_DRAWER_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave14Entry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE17_DRAWER_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave17Entry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE32_DRAWER_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave32Entry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE37_DRAWER_ACOUSTIC_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave37AcousticEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Enclosure threshold on `1.0 - weather_exposure` (or `SoundVolumeManager::interior_blend`)
/// above which the listener is classified indoors for First-Hour acoustic transitions
/// (**UNVERIFIED** host threshold).
const ACOUSTIC_INDOOR_ENCLOSURE_THRESHOLD: f32 = 0.5;

/// ABA-safe `Weak`-liveness-pruned per-[`PlayDrawer`] Wave 37 live indoor/outdoor acoustic zone
/// and smoothed [`crate::audio::IndoorAcousticParams`] state (**UNVERIFIED** host DSP tuning).
struct DrawerWave37AcousticEntry {
    owner: std::rc::Weak<RefCell<PlayDrawReport>>,
    last_zone: crate::audio::FirstHourAcousticZone,
    last_params: crate::audio::IndoorAcousticParams,
}

impl DrawerWave37AcousticEntry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>) -> Self {
        Self {
            owner: Rc::downgrade(report),
            last_zone: crate::audio::FirstHourAcousticZone::OutdoorBlizzard,
            last_params: crate::audio::FirstHourAcousticZone::OutdoorBlizzard.acoustic_params(),
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }

    fn reset(&mut self) {
        self.last_zone = crate::audio::FirstHourAcousticZone::OutdoorBlizzard;
        self.last_params = crate::audio::FirstHourAcousticZone::OutdoorBlizzard.acoustic_params();
    }
}

/// ABA-safe `Weak`-liveness-pruned per-[`PlayDrawer`] Wave 32 live camera feel & boss title-card
/// camera blend state (`CameraFeelState`, `CombatCameraFeel`, `BossCardCameraBlend`; **UNVERIFIED**
/// host camera tunings).
pub(super) struct DrawerWave32Entry {
    owner: std::rc::Weak<RefCell<PlayDrawReport>>,
    pub(super) camera_feel: crate::camera::CameraFeelState,
    pub(super) combat_feel: crate::camera::CombatCameraFeel,
    pub(super) boss_card_blend: Option<crate::camera::BossCardCameraBlend>,
    pub(super) active_boss_card_key: Option<String>,
    pub(super) last_eye_z_uu: Option<f32>,
    pub(super) prev_vz_uu_s: f32,
    pub(super) last_damage_arc_count: usize,
    pub(super) last_feel_sample: crate::camera::CameraFeelSample,
    pub(super) last_impulse_sample: crate::camera::CameraImpulseSample,
    pub(super) last_feel_fov_offset_deg: f32,
}

impl DrawerWave32Entry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>, base_fov_deg: f32) -> Self {
        Self {
            owner: Rc::downgrade(report),
            camera_feel: crate::camera::CameraFeelState::new(base_fov_deg),
            combat_feel: crate::camera::CombatCameraFeel::new(),
            boss_card_blend: None,
            active_boss_card_key: None,
            last_eye_z_uu: None,
            prev_vz_uu_s: 0.0,
            last_damage_arc_count: 0,
            last_feel_sample: crate::camera::CameraFeelSample::default(),
            last_impulse_sample: crate::camera::CameraImpulseSample::default(),
            last_feel_fov_offset_deg: 0.0,
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }

    fn reset(&mut self) {
        self.camera_feel.reset();
        self.combat_feel.reset();
        if let Some(ref mut blend) = self.boss_card_blend {
            blend.cancel();
        }
        self.boss_card_blend = None;
        self.active_boss_card_key = None;
        self.last_eye_z_uu = None;
        self.prev_vz_uu_s = 0.0;
        self.last_damage_arc_count = 0;
        self.last_feel_sample = self.camera_feel.sample();
        self.last_impulse_sample = crate::camera::CameraImpulseSample::default();
        self.last_feel_fov_offset_deg = 0.0;
    }
}

/// ABA-safe `Weak`-liveness-pruned per-[`PlayDrawer`] Wave 17C–20C live state (`UNVERIFIED`).
pub(super) struct DrawerWave17Entry {
    owner: std::rc::Weak<RefCell<PlayDrawReport>>,
    pub(super) boss_bars: Vec<crate::overlay::BossHealthBarView>,
    pub(super) skill_buffs: Vec<crate::overlay::HudBuffIconEntry>,
    pub(super) xp_gain_pulse: crate::overlay::XpBarGainPulse,
    pub(super) player_level: u32,
    pub(super) music_signals: crate::audio::cues::MusicIntensitySignals,
    pub(super) dialogue_duck_hint: bool,
    pub(super) dialogue_duck: crate::audio::DialogueDuckEnvelope,
    pub(super) last_dialogue_duck_gain: f32,
    pub(super) headless_music_machine: crate::audio::cues::DynamicMusicStateMachine,
    pub(super) last_music_state: crate::audio::cues::MusicIntensityState,
    pub(super) kiosk_visual: Option<crate::fast_travel_station::FastTravelKioskVisualOutput>,
    pub(super) inspect_rim_light: Option<crate::inventory_scene::InspectRimLight>,
    pub(super) total_vfx_dispatched: usize,
    pub(super) total_skinned_fx_applied: usize,
    pub(super) graphics_toggles: (bool, bool, bool, crate::pause_movie::ShadowQualityPreset),
    pub(super) graphics_options_overridden: bool,
    pub(super) last_raw_graphics_options: Option<(
        bool,
        bool,
        bool,
        crate::pause_movie::ShadowQualityPreset,
        u32,
        bool,
        bool,
        crate::pause_movie::DynamicLightsPreset,
        crate::pause_movie::GpuFastModePreset,
    )>,
    pub(super) last_menu_hover_px: Option<(f32, f32)>,
    pub(super) last_menu_hover_target: Option<(u8, usize)>,
    pub(super) smoothed_frame_ms: f64,
}

impl DrawerWave17Entry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>) -> Self {
        Self {
            owner: Rc::downgrade(report),
            boss_bars: Vec::new(),
            skill_buffs: Vec::new(),
            xp_gain_pulse: crate::overlay::XpBarGainPulse::new(),
            player_level: 1,
            music_signals: crate::audio::cues::MusicIntensitySignals::default(),
            dialogue_duck_hint: false,
            dialogue_duck: crate::audio::DialogueDuckEnvelope::new(),
            last_dialogue_duck_gain: 1.0,
            headless_music_machine: crate::audio::cues::DynamicMusicStateMachine::new(),
            last_music_state: crate::audio::cues::MusicIntensityState::Explore,
            kiosk_visual: None,
            inspect_rim_light: None,
            total_vfx_dispatched: 0,
            total_skinned_fx_applied: 0,
            graphics_toggles: (
                true,
                true,
                true,
                crate::pause_movie::ShadowQualityPreset::High,
            ),
            graphics_options_overridden: false,
            last_raw_graphics_options: None,
            last_menu_hover_px: None,
            last_menu_hover_target: None,
            smoothed_frame_ms: 16.667,
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }
}

/// ABA-safe `Weak`-liveness-pruned per-[`PlayDrawer`] Wave 14C + 15C live state (`UNVERIFIED`).
pub(super) struct DrawerWave14Entry {
    owner: std::rc::Weak<RefCell<PlayDrawReport>>,
    pub(super) world_mission_markers: Vec<crate::overlay::WorldMissionMarker>,
    pub(super) dissolve_states:
        BTreeMap<String, crate::story_actors::ElementalDeathDissolveState>,
    pub(super) hit_flinches: BTreeMap<String, crate::anim::pawns::EnemyHitFlinchState>,
    pub(super) hit_flashes: BTreeMap<String, crate::story_actors::EnemyHitReactionFlash>,
    pub(super) agony_states: BTreeMap<String, crate::anim::pawns::ElementalAgonyState>,
    pub(super) boss_titlecard_timeline: crate::titlecard_textures::BossTitleCardTimeline,
    pub(super) last_titlecard_boss_id: Option<String>,
    pub(super) weapon_draw_blend: f32,
    pub(super) sprint_tilt_blend: f32,
    pub(super) total_elemental_deaths_dispatched: usize,
    pub(super) total_spatial_cues_dispatched: usize,
    pub(super) last_synced_shelter_01: f32,
}

impl DrawerWave14Entry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>) -> Self {
        Self {
            owner: Rc::downgrade(report),
            world_mission_markers: Vec::new(),
            dissolve_states: BTreeMap::new(),
            hit_flinches: BTreeMap::new(),
            hit_flashes: BTreeMap::new(),
            agony_states: BTreeMap::new(),
            boss_titlecard_timeline: crate::titlecard_textures::BossTitleCardTimeline::default(),
            last_titlecard_boss_id: None,
            weapon_draw_blend: 1.0,
            sprint_tilt_blend: 0.0,
            total_elemental_deaths_dispatched: 0,
            total_spatial_cues_dispatched: 0,
            last_synced_shelter_01: 0.0,
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }
}

pub(super) fn read_wave14_drawer_markers(
    report: &Rc<RefCell<PlayDrawReport>>,
    key: usize,
) -> Vec<crate::overlay::WorldMissionMarker> {
    WAVE14_DRAWER_STATE_MAP.with(|map| {
        let guard = map.borrow();
        guard
            .get(&key)
            .filter(|entry| entry.is_live_for(report))
            .map(|entry| entry.world_mission_markers.clone())
            .unwrap_or_default()
    })
}

pub(super) fn read_wave17_drawer_boss_bars(
    report: &Rc<RefCell<PlayDrawReport>>,
    key: usize,
) -> (Vec<crate::overlay::BossHealthBarView>, u32) {
    WAVE17_DRAWER_STATE_MAP.with(|map| {
        let guard = map.borrow();
        guard
            .get(&key)
            .filter(|entry| entry.is_live_for(report))
            .map(|entry| (entry.boss_bars.clone(), entry.player_level.max(1)))
            .unwrap_or_else(|| (Vec::new(), 1))
    })
}

static DRAWER_WAVE9C_STATES: OnceLock<std::sync::Mutex<BTreeMap<usize, DrawerWave9cState>>> =
    OnceLock::new();

fn drawer_wave9c_key(report: &Rc<RefCell<PlayDrawReport>>) -> usize {
    Rc::as_ptr(report) as usize
}

fn with_drawer_wave9c_state<R>(
    report: &Rc<RefCell<PlayDrawReport>>,
    f: impl FnOnce(&mut DrawerWave9cState) -> R,
) -> R {
    let key = drawer_wave9c_key(report);
    let map = DRAWER_WAVE9C_STATES.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        if !guard.contains_key(&key) && guard.len() >= MAX_DRAWER_WAVE9C_STATES
            && let Some(&oldest) = guard.keys().next()
        {
            guard.remove(&oldest);
        }
        let state = guard.entry(key).or_default();
        return f(state);
    }
    let mut fallback = DrawerWave9cState::default();
    f(&mut fallback)
}

fn read_drawer_wave9c_state<R>(
    report: &Rc<RefCell<PlayDrawReport>>,
    f: impl FnOnce(Option<&DrawerWave9cState>) -> R,
) -> R {
    let key = drawer_wave9c_key(report);
    if let Some(map) = DRAWER_WAVE9C_STATES.get()
        && let Ok(guard) = map.lock()
    {
        return f(guard.get(&key));
    }
    f(None)
}

fn reset_drawer_wave9c_state(report: &Rc<RefCell<PlayDrawReport>>) {
    let key = drawer_wave9c_key(report);
    if let Some(map) = DRAWER_WAVE9C_STATES.get()
        && let Ok(mut guard) = map.lock()
    {
        guard.remove(&key);
    }
}

impl PlayDrawer {
    pub fn new(
        plan: DrawPlan,
        lighting: Lighting,
        textures: TextureSource,
        window: Option<(u32, u32)>,
        start_shot: Option<(u64, PathBuf)>,
        end_shot: Option<PathBuf>,
        report: Rc<RefCell<PlayDrawReport>>,
    ) -> PlayDrawer {
        reset_drawer_wave9c_state(&report);
        let base_rim_color = lighting.rim_color();
        PlayDrawer {
            plan: Some(plan),
            lighting,
            base_rim_color,
            day_night: None,
            post_process: None,
            post_process_lut: None,
            bounded_pp_lights: None,
            last_camera_post_process: None,
            dynamic_lights: Vec::new(),
            transient_lights: TransientLightPool::new(),
            last_light_upload_eye: None,
            last_light_upload_had_transient: false,
            last_light_upload_count: 0,
            perf_log: PlayPerfLogState::default(),
            terrain_meshes: Vec::new(),
            terrain_layer_normal_overrides: DetMap::new(),
            uploaded_terrain_normal_maps: 0,
            bsp_batches: Vec::new(),
            bsp_materials: DetMap::new(),
            bsp_renderer: None,
            textures: Some(textures),
            gpu_textures: None,
            adapter_device_type: None,
            gpu_profile_logged: false,
            renderer: None,
            overlay: None,
            shot: None,
            hud: None,
            view: None,
            finished: false,
            size: None,
            window,
            start_shot,
            end_shot,
            presented: 0,
            last_present: None,
            report,
            arms: None,
            weapons: None,
            vfx_state: VfxState::new(),
            ambient_vfx: None,
            vfx_renderer: None,
            vfx_sim_time: Duration::ZERO,
            arms_time: Duration::ZERO,
            feel_offset: ([0.0; 3], [0.0; 3]),
            loadout_hud: None,
            pawns: None,
            pawn_spawner: None,
            ui: None,
            audio: None,
            audio_sim_time: None,
            pending_door_updates: Vec::new(),
            pending_loot_updates: Vec::new(),
            weapon_builder: None,
            thumb_weapon_builder: None,
            gear_builder: None,
            last_loadout_revision: 0,
            pending_loadout_sync: None,
            pending_active_slot: None,
            prewarmed_weapon_slots: Vec::new(),
            vendor_ui: None,
            inventory_ui: None,
            cooked: None,
            inventory_thumbs: None,
            inventory_maya: None,
            maya_stage_config: MayaStageConfig::default(),
            action_bridge: None,
            inventory_pointer: InventoryPointerState::default(),
            map_name: String::new(),
            active_status_tab: StatusMenuTab::Inventory,
            seeded_skill_level: None,
            last_published_skill_revision: 0,
            last_cursor_physical_pos: None,
            inv_presentation: InventoryPresentationController::default(),
            inventory_prewarm_enabled: false,
            inventory_prewarm_done: false,
            prewarm_maya_rx: None,
            prewarm_startup_rx: None,
            prewarm_loadout_slots: Vec::new(),
            prewarm_primed_weapons: 0,
            prewarm_inventory_view: None,
            prewarm_ui_synced: false,
            last_inventory_open: false,
            measuring_first_open: false,
            recorded_first_open: false,
            first_open_encode_start: None,
            interact_prompt: None,
            sanctuary_mission_log_view: None,
            mission_tracker: None,
            down_phase: DownPhase::Alive,
            ffyl_remaining_ratio: None,
            second_wind_active: false,
            status_toast: None,
            injured_tip: None,
            down_post_process: DownPostProcessParams::default(),
            down_camera: DownCameraOverlay {
                eye_height_uu: crate::down::STANDING_EYE_HEIGHT,
                roll_radians: 0.0,
                pull_back_uu: 0.0,
                pull_up_uu: 0.0,
                orbit_yaw_radians: 0.0,
            },
            pause_menu: None,
            pause_options_open: false,
            pause_options_menu: None,
            level_up_count: 0,
            world_skeletal_props: WorldSkeletalPropLayer::new(),
            world_map_extras_handle: None,
            pending_ambient_sounds: None,
            dynamic_3d_props: None,
            pending_thrown_rocks: Vec::new(),
            claptrap_eye_pickup_pose: None,
            applied_story_actor_override_ids: std::collections::BTreeSet::new(),
            applied_story_actor_look_at_ids: std::collections::BTreeSet::new(),
            dynamic_actors_scene: None,
            pending_visibility_overrides: Vec::new(),
            replay_visibility_overrides: DetMap::new(),
            pending_visibility_reset: false,
            pending_soundscape: None,
            soundscape_active: false,
            pending_weather_textures: None,
            last_ambient_cam_pos: None,
            pending_archetype_look_at_controls: Vec::new(),
            last_story_cast_archetype_count: 0,
            anim_notify_foley_dispatched: 0,
            anim_notify_vo_suppressed: 0,
            anim_notify_servo_last_sec: std::collections::BTreeMap::new(),
            has_cooked_eye_rip_audio_authority: false,
            eye_rip_color_scale: None,
            hide_rotating_fan: false,
            eye_sparks_active: false,
            eye_sparks_accum: 0.0,
            played_eye_rip_cinematic_events: std::collections::BTreeSet::new(),
            active_wake_elapsed: None,
            footstep_surface: crate::audio::FootstepSurface::Concrete,
            async_weapon_worker: None,
            pending_async_loadout_slots: None,
            render_interp: RenderFrameInterpolator::new(),
            interp_story_actors_scratch: Vec::new(),
            fast_travel_menu: None,
            vendor_details: None,
            vendor_thumb_payload: None,
            rerez_visual: None,
            rerez_maya: RerezMayaRenderer::new(),
            podium_maya: RerezMayaRenderer::new(),
            story_actors: crate::story_actors::StoryActorLayer::new(),
            story_cast_handle: None,
            pending_story_actors: Vec::new(),
            loot_container_meshes: crate::loot_meshes::LootContainerMeshLayer::new(),
            loot_container_meshes_handle: None,
            pending_loot_container_updates: Vec::new(),
            world_pickups: crate::loot_meshes::WorldPickupMeshLayer::new(),
            static_pickup_catalog_handle: None,
            pending_loot_pickups_3d: Vec::new(),
            opening_fade_from_white_alpha: 0.0,
            kismet_camera_fade: None,
            live_matinee_fade_alpha: None,
            last_kismet_bridge_key: None,
            last_bridged_matinee_ak_events: Vec::new(),
            boss_intro_card: None,
            world_discovery: None,
            world_discovery_timer: None,
            echo_caller: None,
            mission_fanfare: None,
            hud_bootup: None,
            hud_booted: true,
            world_waypoint: None,
            active_respawn_notice: None,
            extracted_badass_rank_view: None,
            floating_damage: Vec::new(),
            enemy_health_bars: Vec::new(),
            dialog_subtitle: None,
            front_end_menu: None,
            front_end_options_menu: None,
            menumap_orbit_dragging: false,
            menumap_drag_last_pos: None,
            wgpu_context: None,
            menumap_elapsed_sec: 0.0,
            minimap: None,
            hitmarker: None,
            directional_damage: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            combat_viewmodel_pose: CombatViewmodelPose::default(),
            hud_skill_class: None,
            effective_fov_deg: None,
            title_card_fov_deg: None,
            matinee_director_camera: None,
            grenade_counts: None,
            scope_overlay: None,
            hide_viewmodel_for_scope: false,
            hide_hip_crosshair: false,
            menu_podium_avatar: None,
            active_podium_class: VaultHunterClass::Siren,
            biome_atmosphere: None,
            driving_vehicle_hud: None,
            last_music_map: None,
            pending_cannon_shells: Vec::new(),
            active_cannon_shells: BTreeMap::new(),
            seen_cannon_shell_ids: std::collections::BTreeSet::new(),
            hammerlock_eye_fix_dispatched: false,
            flynt_fire_wave_cooldown_sec: 0.0,
            last_dispatched_boss_sfx_events: Vec::new(),
            live_hud_warning_state: LiveHudWarningState::default(),
            pending_grenade_warnings: Vec::new(),
            bridged_vehicle_hud: None,
            last_action_skill_hud_cue: None,
            last_mission_turn_in_banner: None,
            last_vendor_ammo_refill_cue: None,
            last_unspent_points_badge: None,
            firing_glow_impulse: crate::viewmodel::FiringGlowImpulse::default(),
            last_glow_manufacturer: None,
            audio_saw_story_dialog: false,
            status_vfx_accum: 0.0,
            fov_deg: PLAY_DEFAULT_FOV_DEG,
            format: None,
            angel_vog_state: crate::angel_vog::AngelVogState::new(),
            angel_vog_assets: None,
            angel_vog_pass: None,
            user_options: crate::pause_movie::HostUserOptions::default(),
            last_applied_options_rev: 0,
            active_ads_blend: 0.0,
            player_sprinting: false,
            last_phaselock_orb_remaining: 0.0,
            opened_container_vfx_ids: std::collections::BTreeSet::new(),
            mission_turn_in: None,
            mission_turn_in_swf_rx: None,
            mission_turn_in_bundle: None,
            mission_turn_in_driver: None,
            mission_turn_in_compositor: None,
            startup_wall_t0: None,
            startup_profile_logged_frame1: false,
            live_tune: None,
            live_viewmodel_hfov_deg: None,
            live_viewmodel_offset_xyz: None,
            live_time_of_day: None,
            live_tune_capture_path: None,
            pending_live_tune_snapshot: None,
            live_angel_overrides: crate::angel_vog::AngelVogLiveOverrides::default(),
        }
    }

    /// Enables real-time `--live-tune` hot-reload watching `path` (default `local/live_tune.json`)
    /// and prints a startup banner showing the watched path and `F9` snapshot hotkey (Wave 7 W7-6;
    /// **UNVERIFIED** host dev tooling).
    pub fn with_live_tune(mut self, path: Option<PathBuf>) -> PlayDrawer {
        if let Some(p) = path {
            let session = crate::live_tune::LiveTuneSession::open(p);
            eprintln!(
                "[live-tune] watching {} (hot-reload active; press F9 or set capture_now=true for PNG + camera telemetry)",
                session.path().display()
            );
            if let Some(err) = session.last_error() {
                eprintln!("[live-tune] startup note: {err}");
            }
            self.live_tune = Some(session);
        }
        self
    }

    /// Queues a one-shot `F9` / `capture_now` PNG + camera telemetry snapshot to run right after
    /// the next presented frame (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub(in crate::play) fn request_live_tune_snapshot(&mut self, explicit_path: Option<PathBuf>) {
        let target = explicit_path
            .or_else(|| self.live_tune_capture_path.clone())
            .unwrap_or_else(|| PathBuf::from(crate::live_tune::DEFAULT_LIVE_TUNE_SNAPSHOT_PATH));
        self.pending_live_tune_snapshot = Some(target);
    }

    /// Forwards live per-actor elemental status coatings (Slag / Burn / Shock / Corrosive) and
    /// Fresnel shield-hit shell pulses onto [`StoryActorLayer`], advancing decay by `dt_sec` and
    /// clearing despawned/expired actors cleanly (Wave 8C; **UNVERIFIED**).
    pub fn apply_actor_status_visuals(
        &mut self,
        visuals: &[super::ActorStatusVisualEntry],
        dt_sec: f32,
    ) {
        self.story_actors.tick_actor_status_visuals(dt_sec);
        let mut active_ids = std::collections::BTreeSet::new();
        for entry in visuals {
            let existing = self.story_actors.actor_status_visual(&entry.actor_id);
            let mut merged = entry.visual.sanitized();
            if existing.shield_hit_pulse > merged.shield_hit_pulse {
                merged.shield_hit_pulse = existing.shield_hit_pulse;
                merged.shield_hit_rgb = existing.shield_hit_rgb;
                merged.shield_decay_per_sec = existing.shield_decay_per_sec;
            }
            self.story_actors
                .set_actor_status_visual(entry.actor_id.clone(), merged);
            active_ids.insert(entry.actor_id.as_str());
        }
        for actor in &self.pending_story_actors {
            if !actor.visible
                || actor.anim_role == ow_assets::story_cast::StoryAnimRole::Death
            {
                self.story_actors.clear_actor_status_visual(&actor.id);
                continue;
            }
            if !active_ids.contains(actor.id.as_str()) {
                let existing = self.story_actors.actor_status_visual(&actor.id);
                if existing.coat_strength > 0.0 {
                    if existing.shield_hit_pulse > 0.0 {
                        let pulse_only = crate::story_actors::StatusEffectVisual {
                            kind: crate::story_actors::StatusEffectKind::Neutral,
                            coat_strength: 0.0,
                            ..existing
                        };
                        self.story_actors
                            .set_actor_status_visual(actor.id.clone(), pulse_only);
                    } else {
                        self.story_actors.clear_actor_status_visual(&actor.id);
                    }
                }
            }
        }
    }

    /// Drains live per-actor elemental status visuals from the attached [`ActionBridge`] side
    /// channel and forwards them onto [`StoryActorLayer`], clearing cleanly when no actors remain
    /// (Wave 8C; **UNVERIFIED**).
    pub fn sync_actor_status_visuals_from_bridge(&mut self, dt_sec: f32) -> usize {
        if let Some(entries) = self
            .action_bridge
            .as_ref()
            .and_then(super::take_actor_status_visuals)
        {
            let count = entries.len();
            self.apply_actor_status_visuals(&entries, dt_sec);
            return count;
        }
        self.story_actors.tick_actor_status_visuals(dt_sec);
        0
    }

    /// Drives spatialized NPC / enemy footsteps using per-actor floor/terrain surfaces classified
    /// by `PlayWorld::classify_surface_at` (bridged over [`ActionBridge`]), falling back to
    /// `self.footstep_surface` when an actor has no explicit classification (Wave 8C; **UNVERIFIED**).
    pub fn sync_npc_footsteps_with_actor_surfaces(
        &mut self,
        actors: &[crate::story_actors::StoryActorDrawInstance],
        dt_sec: f32,
    ) -> usize {
        let Some(view) = self.view else {
            return 0;
        };
        let Some(audio) = self.audio.as_mut() else {
            return 0;
        };
        let [fwd, right, _] = rotator_axes(view.rotation);
        let listener = crate::audio::SpatialAudioListener {
            eye: [
                f64::from(view.eye[0]),
                f64::from(view.eye[1]),
                f64::from(view.eye[2]),
            ],
            forward: fwd,
            right,
        };
        let per_actor_surfaces = self
            .action_bridge
            .as_ref()
            .and_then(super::read_actor_footstep_surfaces);
        let fallback_surface = self.footstep_surface;
        audio.update_npc_footsteps_with_surface(actors, &listener, dt_sec, |actor| {
            per_actor_surfaces
                .as_ref()
                .and_then(|map| map.get(&actor.id).copied())
                .unwrap_or(fallback_surface)
        })
    }

    /// Polls the attached [`crate::live_tune::LiveTuneSession`] (internally `>= 100 ms` `stat()`
    /// throttled — zero overhead when idle) and applies any changed visual overrides, viewmodel
    /// tweaks, time-of-day pins, one-shot camera teleports, WGSL shader hot-reloads, or capture
    /// triggers live (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub(in crate::play) fn poll_live_tune(&mut self, device: &wgpu::Device) {
        // Wave 8C: forward live enemy elemental status coatings & shield-hit Fresnel pulses onto
        // `StoryActorLayer` every frame right before `draw_world` (runs unconditionally even when
        // `--live-tune` is inactive).
        let _ = self.sync_actor_status_visuals_from_bridge(ow_core::sim::DEFAULT_STEP_SECONDS);

        let Some(update) = self
            .live_tune
            .as_mut()
            .and_then(crate::live_tune::LiveTuneSession::poll)
        else {
            return;
        };

        // 1. Lighting, Directional Shadows, Sky & Fog (W7-1)
        let render_overrides = live_render_overrides_from_params(&update.params);
        // 2. Ink & PostProcess (W7-2)
        let pp_overrides = post_process_live_overrides_from_params(&update.params);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_live_render_overrides(render_overrides);
            renderer.post_process_mut().set_live_overrides(pp_overrides);
        }

        // 3. Angel VoG (W7-4)
        let angel_overrides = angel_vog_live_overrides_from_params(&update.params);
        self.live_angel_overrides = angel_overrides;
        if let Some(vog_pass) = self.angel_vog_pass.as_mut() {
            vog_pass.set_live_overrides(angel_overrides);
        }

        // 4. Viewmodel FOV & offset (W6-11; restores defaults cleanly when set back to null)
        self.live_viewmodel_hfov_deg = update
            .params
            .viewmodel_hfov_deg
            .map(|v| v.clamp(10.0, 120.0));
        self.live_viewmodel_offset_xyz = update.params.viewmodel_offset_xyz;
        if let Some(arms) = self.arms.as_mut() {
            arms.set_player_view_offset(self.live_viewmodel_offset_xyz);
            arms.set_viewmodel_fov_deg(self.live_viewmodel_hfov_deg);
        }
        if let Some(weapons) = self.weapons.as_mut() {
            weapons.set_viewmodel_fov_deg(self.live_viewmodel_hfov_deg);
        }

        // 5. Time of Day override / clear
        let prev_tod = self.live_time_of_day;
        self.live_time_of_day = update.params.time_of_day;
        if prev_tod.is_some()
            && self.live_time_of_day.is_none()
            && self.day_night.is_none()
            && let Some(renderer) = self.renderer.as_mut()
        {
            renderer.set_sky_time_of_day(None);
        }

        // 6. Edge-triggered one-shot camera teleport
        if let Some(pose_deg) = update.teleport_triggered {
            if let Some(bridge) = self.action_bridge.as_ref() {
                super::push_live_tune_camera_teleport(bridge, pose_deg);
            }
            eprintln!(
                "[live-tune] teleport camera -> xyz=({}, {}, {}) rot_deg=({}, {}, {})",
                fmt_f(f64::from(pose_deg[0]), 2),
                fmt_f(f64::from(pose_deg[1]), 2),
                fmt_f(f64::from(pose_deg[2]), 2),
                fmt_f(f64::from(pose_deg[3]), 2),
                fmt_f(f64::from(pose_deg[4]), 2),
                fmt_f(f64::from(pose_deg[5]), 2),
            );
        }

        // 7. Live WGSL shader hot-reload (validation-scoped; never panics or disrupts pipeline)
        if let Some(wgsl) = update.scene_wgsl_changed.as_deref()
            && let Some(renderer) = self.renderer.as_mut()
        {
            match renderer.reload_scene_shader_wgsl(device, wgsl) {
                Ok(()) => eprintln!("[live-tune] reloaded scene WGSL ({} bytes)", wgsl.len()),
                Err(err) => eprintln!(
                    "[live-tune] scene WGSL reload failed (kept previous pipeline): {err}"
                ),
            }
        }
        if let Some(wgsl) = update.postprocess_wgsl_changed.as_deref()
            && let Some(renderer) = self.renderer.as_mut()
        {
            match renderer
                .post_process_mut()
                .reload_composite_shader_wgsl(device, wgsl)
            {
                Ok(()) => eprintln!(
                    "[live-tune] reloaded postprocess composite WGSL ({} bytes)",
                    wgsl.len()
                ),
                Err(err) => eprintln!(
                    "[live-tune] postprocess WGSL reload failed (kept previous pipeline): {err}"
                ),
            }
        }

        // 8. Remember capture_path & queue one-shot snapshot if capture_now triggered
        self.live_tune_capture_path = update.params.capture_path.as_deref().map(PathBuf::from);
        if let Some(cap_path) = update.capture_triggered {
            self.request_live_tune_snapshot(Some(cap_path));
        }
    }

    /// Attaches the shared [`super::MissionTurnInHandle`] so [`PlayDrawer`] renders Borderlands 2's
    /// real `UI_Mission.MissionInterface` (or [`crate::missions_movie::MissionTurnInFallbackOverlay`])
    /// over the 3D scene whenever a mission turn-in is active (Wave 6 W6-11 / W6-9).
    pub fn with_mission_turn_in_handle(mut self, handle: super::MissionTurnInHandle) -> PlayDrawer {
        self.mission_turn_in = Some(handle);
        self
    }

    /// Attaches the process startup `Instant` so `OPENWILLOW_PROFILE_STARTUP=1` prints exact
    /// Frame-1 end-to-end `TOTAL_WALL_MS` on first present (Wave 6 W6-9).
    pub fn with_startup_wall_t0(mut self, t0: Instant) -> PlayDrawer {
        self.startup_wall_t0 = Some(t0);
        self
    }

    /// Returns `true` when the BL2 Mission Turn-In modal is currently open.
    pub(super) fn mission_turn_in_is_open(&self) -> bool {
        self.mission_turn_in
            .as_ref()
            .is_some_and(|h| h.borrow().is_open())
    }

    /// Returns the currently open secondary menu slot (if any) for `W6-3` background menu warming
    /// and immediate on-demand preparation.
    pub(super) fn active_background_menu_kind(&self, scope_active: bool) -> Option<super::ui_layer::BackgroundMenuKind> {
        use super::ui_layer::BackgroundMenuKind;
        if self.front_end_menu.is_some() || self.pause_menu.is_some() {
            return Some(BackgroundMenuKind::Pause);
        }
        if self.fast_travel_menu.is_some() {
            return Some(BackgroundMenuKind::FastTravel);
        }
        if self.vendor_ui.is_some() {
            return Some(BackgroundMenuKind::Vendor);
        }
        if self.inventory_ui.is_some() {
            return Some(match self.active_status_tab {
                StatusMenuTab::Skills => BackgroundMenuKind::Skills,
                StatusMenuTab::Map => BackgroundMenuKind::Map,
                StatusMenuTab::MissionLog => BackgroundMenuKind::Missions,
                StatusMenuTab::Inventory | StatusMenuTab::BadassRank => BackgroundMenuKind::StatusMenu,
            });
        }
        if scope_active {
            return Some(BackgroundMenuKind::Scope);
        }
        None
    }

    /// Polls any background `UI_Mission.MissionInterface` SWF bundle, lazily mounts
    /// [`crate::missions_movie::Bl2MissionTurnInDriver`] onto `WindowedUiLayer`'s wgpu
    /// `RuffleMoviePlayer`, ticks/syncs `state`, and composites onto `target`. Returns `Ok(true)`
    /// when native Scaleform rendered the modal, `Ok(false)` when callers should draw the fallback
    /// overlay (`MissionTurnInFallbackOverlay`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_mission_turn_in_modal(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt_sec: f32,
    ) -> Result<bool, String> {
        if let Some(rx) = self.mission_turn_in_swf_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(bundle)) => {
                    self.mission_turn_in_bundle = Some(bundle);
                    self.mission_turn_in_swf_rx = None;
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.mission_turn_in_swf_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(handle) = self.mission_turn_in.as_ref() else {
            return Ok(false);
        };
        let state = handle.borrow().clone();
        if !state.is_open() {
            return Ok(false);
        }
        let Some(format) = self.format else {
            return Ok(false);
        };
        if self.mission_turn_in_driver.is_none()
            && self.mission_turn_in_bundle.is_some()
            && self.ui.as_ref().is_some_and(|ui| ui.player().is_some())
            && let Some(bundle) = self.mission_turn_in_bundle.take()
            && let Some(ui) = self.ui.as_mut()
            && let Some(player) = ui.player_mut()
        {
            let desc = ow_ui::movie::MovieDescriptor::new(
                crate::missions_movie::MISSION_INTERFACE_VIRTUAL_PATH,
                bundle.mission_swf,
            );
            if let Ok(movie) = player.load_with_virtual_assets(&desc, bundle.virtual_assets) {
                // Register immediately so `WindowedUiLayer::encode_with_bl2_ui` NEVER composites
                // this modal as a gameplay HUD layer after the turn-in closes.
                ui.set_mission_turn_in_movie(Some(movie));
                if let Some(player) = ui.player_mut() {
                    let mut driver = crate::missions_movie::Bl2MissionTurnInDriver::new(movie);
                    if driver.boot(player).is_ok() {
                        self.mission_turn_in_driver = Some(driver);
                    }
                }
            }
        }
        let (Some(driver), Some(ui)) = (self.mission_turn_in_driver.as_mut(), self.ui.as_mut()) else {
            return Ok(false);
        };
        let Some(player) = ui.player_mut() else {
            return Ok(false);
        };
        let _ = player.resize(driver.movie(), size.0.max(1), size.1.max(1));
        if driver.tick(player, &state, dt_sec).is_err() {
            return Ok(false);
        }
        let Ok(movie_view) = player.render_to_texture_view(driver.movie()) else {
            return Ok(false);
        };
        let compositor = self
            .mission_turn_in_compositor
            .get_or_insert_with(|| crate::ui::UiCompositor::new(device, format));
        let tilt = match state.phase() {
            crate::missions_movie::MissionTurnInPhase::RewardsConfirm => crate::ui::Menu3dTilt {
                y_rotation_deg: 6.0,
                origin_x: crate::missions_movie::MISSION_TURNIN_REWARD_X as f32,
                origin_y: crate::missions_movie::MISSION_TURNIN_REWARD_Y as f32,
                ..crate::ui::Menu3dTilt::identity()
            },
            _ => crate::ui::Menu3dTilt {
                y_rotation_deg: 6.0,
                origin_x: crate::missions_movie::MISSION_TURNIN_MISSIONS_X as f32,
                origin_y: crate::missions_movie::MISSION_TURNIN_SINGLE_MISSION_Y as f32,
                ..crate::ui::Menu3dTilt::identity()
            },
        };
        compositor.encode_with_tilt(device, encoder, target, &movie_view, tilt);
        Ok(true)
    }

    /// Sets or clears an active live `World` Matinee director camera override (from
    /// [`crate::world::matinee::MatineeRuntime::active_director_camera_state`]; lane L8-2; **UNVERIFIED**).
    pub fn set_matinee_director_camera(
        &mut self,
        state: Option<crate::world::matinee::DirectorCameraState>,
    ) {
        self.matinee_director_camera = state;
    }

    /// Sets or clears an active live Kismet `SeqAct_CameraFade` fullscreen overlay state
    /// (clamping alpha & RGB to finite `[0.0, 1.0]`; `Phase 4A`, **UNVERIFIED**).
    pub fn set_kismet_camera_fade(
        &mut self,
        state: Option<ow_mission::kismet::KismetCameraFadeState>,
    ) {
        self.kismet_camera_fade = state.as_ref().map(sanitize_kismet_camera_fade);
    }

    /// Minimal empty-scene `PlayDrawer` constructor for headless simulation/drawer integration
    /// tests (no GPU surface required; `Phase 4A`).
    pub fn new_headless(report: Rc<RefCell<PlayDrawReport>>) -> PlayDrawer {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("headless drawer has no texture source".to_string()));
        PlayDrawer::new(plan, Lighting::viewer(), dummy_tex, None, None, None, report)
    }

    /// Borrows the active live Kismet `SeqAct_CameraFade` overlay state, if any (`Phase 4A`).
    pub fn kismet_camera_fade(&self) -> Option<&ow_mission::kismet::KismetCameraFadeState> {
        self.kismet_camera_fade.as_ref()
    }

    /// Borrows the one-shot live Matinee `AkEvent` names drained during the latest `snapshot` call (`Phase 4A`).
    pub fn last_bridged_matinee_ak_events(&self) -> &[String] {
        &self.last_bridged_matinee_ak_events
    }

    /// Returns the active fullscreen camera fade overlay `[r, g, b, a]` prioritizing live Kismet
    /// `SeqAct_CameraFade` over legacy white fade fallback (`None` when inactive; `Phase 4A`, **UNVERIFIED**).
    pub fn effective_camera_fade_rgba(&self) -> Option<[u8; 4]> {
        if let Some(fade) = self.kismet_camera_fade.as_ref() {
            let alpha = sanitize_unit_f32(fade.alpha);
            if alpha <= 0.001 {
                return None;
            }
            let a = (alpha * 255.0).round() as u8;
            if a == 0 {
                return None;
            }
            let r = (sanitize_unit_f32(fade.color[0]) * 255.0).round() as u8;
            let g = (sanitize_unit_f32(fade.color[1]) * 255.0).round() as u8;
            let b = (sanitize_unit_f32(fade.color[2]) * 255.0).round() as u8;
            return Some([r, g, b, a]);
        }
        let alpha = self.opening_fade_from_white_alpha;
        if alpha.is_finite() && alpha > 0.001 {
            let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if a > 0 {
                return Some([255, 255, 255, a]);
            }
        }
        // Apply `Snapshot::eye_rip_color_scale` (e.g. `[3.0, 3.0, 3.0]` 3x white flash during
        // Eye-Rip impact, or dim scale `< 1.0`) cleanly onto the fullscreen overlay pass.
        if let Some(cs) = self.eye_rip_color_scale
            && cs.iter().all(|c| c.is_finite())
        {
            let max_c = cs[0].max(cs[1]).max(cs[2]);
            let min_c = cs[0].min(cs[1]).min(cs[2]);
            if max_c > 1.02 {
                let flash_alpha = ((max_c - 1.0) / 2.0).clamp(0.0, 0.92);
                let a = (flash_alpha * 255.0).round() as u8;
                if a > 0 {
                    let r = ((cs[0] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g = ((cs[1] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b = ((cs[2] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    return Some([r, g, b, a]);
                }
            } else if min_c < 0.98 {
                let dark_alpha = (1.0 - min_c.clamp(0.0, 1.0)).clamp(0.0, 0.95);
                let a = (dark_alpha * 255.0).round() as u8;
                if a > 0 {
                    return Some([0, 0, 0, a]);
                }
            }
        }
        None
    }

    /// Returns the shared first-person reverse-Z depth texture view produced by Maya's most recent
    /// arms/weapon viewmodel pass (`None` when arms are absent or not yet encoded; lane L8-2 handoff).
    pub fn viewmodel_depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.arms
            .as_ref()
            .and_then(crate::anim::arms::ArmsLayer::depth_texture_view)
    }

    /// Configures the horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; first-person arms and 3D held weapon keep [`DEFAULT_FOV_DEG`]; lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> PlayDrawer {
        if fov_deg.is_finite() {
            self.fov_deg = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        }
        self
    }

    /// Attaches a native BL2 `UI_Scopes.Scopes` [`ow_assets::swf_movie::ScopeSwfBundle`] to `PlayDrawer`'s
    /// [`WindowedUiLayer`] for lazy Scaleform scope compositing during magnified ADS (lane WFG-INT / WF1;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    pub fn with_scope_swf_bundle(
        mut self,
        bundle: ow_assets::swf_movie::ScopeSwfBundle,
    ) -> PlayDrawer {
        let mut layer = self.ui.take().unwrap_or_else(WindowedUiLayer::new);
        if let Some(effective) = self.adapter_device_type {
            layer.set_integrated_gpu(is_integrated_or_cpu_device(effective));
        }
        layer.queue_bl2_scope_bundle(bundle);
        self.ui = Some(layer);
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
    }

    /// Returns `true` when the native BL2 `UI_HUD.HUD` Scaleform movie is attached and booted,
    /// in which case native `p1.ring` and `p1.bossModule` render enemy/boss health bars instead of
    /// custom fallback 5x7-bitmap rectangles (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn has_native_hud_movie(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(WindowedUiLayer::is_bl2_hud_ready)
    }

    /// Provides a GPU-native texture source (BC1/BC3 compressed blocks or RGBA8) for [`SceneRenderer`] upload.
    pub fn with_gpu_textures(mut self, gpu_textures: GpuTextureSource) -> PlayDrawer {
        self.gpu_textures = Some(gpu_textures);
        self
    }

    /// Configures [`SceneRenderer`] for the active wgpu adapter's [`wgpu::DeviceType`] (honoring optional
    /// `OW_GPU_PROFILE` override). Safe to call either before or after [`Drawer::attach`] (**UNVERIFIED** host profile).
    pub fn configure_adapter(&mut self, device_type: wgpu::DeviceType) {
        let effective = resolve_effective_device_type_from_env(device_type);
        let is_igpu = is_integrated_or_cpu_device(effective);
        self.adapter_device_type = Some(effective);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.configure_for_device_type(effective);
            renderer
                .post_process_mut()
                .set_fast_menu_mode(is_igpu && is_front_end_menu_map(&self.map_name));
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.set_integrated_gpu(is_igpu);
        }
        let overridden = self.with_wave17_drawer_ref(|e| {
            e.is_some_and(|st| st.graphics_options_overridden)
        });
        if !overridden {
            let adapted = crate::pause_movie::HostUserOptions::for_device_type(effective);
            self.user_options.ssao_enabled = adapted.ssao_enabled;
            self.user_options.bloom_enabled = adapted.bloom_enabled;
            self.user_options.shadow_quality = adapted.shadow_quality;
            self.with_wave17_drawer_mut(|entry| {
                entry.graphics_toggles = (
                    self.user_options.ssao_enabled,
                    self.user_options.bloom_enabled,
                    self.user_options.ink_outlines_enabled,
                    self.user_options.shadow_quality,
                );
            });
        } else if self.renderer.is_some() {
            self.sync_wave17_graphics_toggles_to_renderer();
        }
        self.emit_gpu_profile_notice_once(effective);
    }

    fn is_integrated_gpu_profile_active(&self) -> bool {
        self.adapter_device_type
            .is_some_and(is_integrated_or_cpu_device)
            || self
                .renderer
                .as_ref()
                .is_some_and(|r| r.post_process().is_integrated_gpu_profile())
    }

    /// Effective adapter [`wgpu::DeviceType`] configured on this drawer, if known.
    pub fn adapter_device_type(&self) -> Option<wgpu::DeviceType> {
        self.adapter_device_type
    }

    pub(super) fn emit_gpu_profile_notice_once(&mut self, effective: wgpu::DeviceType) {
        if self.gpu_profile_logged {
            return;
        }
        self.gpu_profile_logged = true;
        println!("{}", gpu_profile_startup_notice(effective));
    }

    /// Configures decoded level post-process settings and optional 256x16 colour-grading LUT (lane VP1).
    pub fn with_post_process(
        mut self,
        settings: Option<PostProcessSettings>,
        lut: Option<ow_assets::texture::TextureAsset>,
    ) -> PlayDrawer {
        if self.lighting.rim_color().is_none()
            && let Some(rim) = settings.as_ref().and_then(|pp| pp.rim_shader_color)
        {
            self.lighting = self.lighting.with_rim_color(Some(rim));
            self.base_rim_color = self.lighting.rim_color();
        }
        self.post_process = settings;
        self.post_process_lut = lut;
        self
    }

    /// Attaches decoded [`crate::lighting::SceneLights`] when bounded `PostProcessVolume` actors
    /// or cooked volumetric `LightShafts` exist so per-camera spatial stacking
    /// (`SceneLights::post_process_for_camera`) and crepuscular sun shafts
    /// (`PostProcessPass::set_light_shafts`) update smoothly (lane W3-INTEGRATION-HOST / Wave 9C
    /// `#1338` / Wave 12, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_scene_lights_post_process(
        mut self,
        lights: crate::lighting::SceneLights,
    ) -> PlayDrawer {
        self.reset_camera_post_process_transition();
        if !lights.bounded_post_process_volumes.is_empty() || lights.light_shafts.is_some() {
            if let Some(renderer) = self.renderer.as_mut() {
                renderer
                    .post_process_mut()
                    .set_light_shafts(lights.light_shafts.clone().unwrap_or_default());
            }
            self.bounded_pp_lights = Some(Box::new(lights));
        } else {
            self.bounded_pp_lights = None;
        }
        self
    }

    /// Replaces or clears attached bounded `PostProcessVolume` scene lights at runtime (e.g. on
    /// map reload or Fast Travel), resetting transition state and restoring baseline post-process
    /// and rim colour when the new map has no bounded volumes so old map volumes never bleed
    /// across transitions (Wave 12, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn set_scene_lights_post_process(
        &mut self,
        lights: Option<crate::lighting::SceneLights>,
    ) {
        self.reset_camera_post_process_transition();
        match lights {
            Some(l) if !l.bounded_post_process_volumes.is_empty() || l.light_shafts.is_some() => {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer
                        .post_process_mut()
                        .set_light_shafts(l.light_shafts.clone().unwrap_or_default());
                }
                let has_bounded = !l.bounded_post_process_volumes.is_empty();
                self.bounded_pp_lights = Some(Box::new(l));
                if !has_bounded {
                    self.restore_baseline_post_process();
                }
            }
            _ => {
                self.bounded_pp_lights = None;
                let shafts = self.active_scene_light_shafts().unwrap_or_default();
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.post_process_mut().set_light_shafts(shafts);
                }
                self.restore_baseline_post_process();
            }
        }
    }

    fn restore_baseline_post_process(&mut self) {
        let baseline = self
            .post_process
            .as_ref()
            .map(PostProcessSettings::sanitized)
            .unwrap_or_default();
        let target_rim = baseline.rim_shader_color.or(self.base_rim_color);
        let next_lighting = self.lighting.with_rim_color(target_rim);
        let rim_changed = next_lighting.rim_color() != self.lighting.rim_color();
        if rim_changed {
            self.lighting = next_lighting;
        }
        if let Some(renderer) = self.renderer.as_mut() {
            apply_live_post_process_to_renderer(renderer, &baseline);
            if rim_changed {
                renderer.set_lighting(self.lighting);
            }
        }
    }

    /// Resets per-camera bounded `PostProcessVolume` doorway transition state so the next finite
    /// camera evaluation snaps cleanly on map load, reload, or Fast Travel (Wave 12 / Wave 23B
    /// `#1446`; **UNVERIFIED**).
    pub fn reset_camera_post_process_transition(&mut self) {
        self.last_camera_post_process = None;
        with_drawer_wave9c_state(&self.report, |state| {
            state.last_pp_eye = None;
        });
        with_wave21_25_drawer_mut(&self.report, |w21| {
            w21.reset_post_process_transition();
        });
    }

    /// Returns the total number of live per-camera `PostProcessVolume` updates uploaded by this
    /// drawer (idle/converged frames increment this by `0`; Wave 12).
    pub fn camera_post_process_upload_count(&self) -> u64 {
        read_drawer_wave9c_state(&self.report, |state| {
            state.map_or(0, |s| s.pp_upload_count)
        })
    }

    /// Borrows the most recently applied per-camera [`PostProcessSettings`], if any (Wave 12).
    pub fn active_camera_post_process(&self) -> Option<&PostProcessSettings> {
        self.last_camera_post_process.as_ref()
    }

    /// Forwards explicit `--live-tune` [`crate::postprocess::PostProcessLiveOverrides`] into the
    /// attached [`SceneRenderer`] (preserved across dynamic bounded `PostProcessVolume` blending;
    /// Wave 12, **UNVERIFIED**).
    pub fn set_post_process_live_overrides(
        &mut self,
        overrides: crate::postprocess::PostProcessLiveOverrides,
    ) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.post_process_mut().set_live_overrides(overrides);
        }
    }

    /// Returns the active cooked [`crate::lighting::LightShaftSettings`] from attached
    /// `SceneLights` (`bounded_pp_lights` or `day_night.base_lights`), if any (Wave 9C `#1338`).
    pub fn active_scene_light_shafts(&self) -> Option<crate::lighting::LightShaftSettings> {
        self.bounded_pp_lights
            .as_deref()
            .and_then(|l| l.light_shafts.clone())
            .or_else(|| {
                self.day_night
                    .as_ref()
                    .and_then(|dn| dn.base_lights.light_shafts.clone())
            })
    }

    /// Updates volumetric sun light-shaft settings live (including across map transitions) and
    /// immediately forwards them into [`crate::postprocess::PostProcessPass::set_light_shafts`]
    /// when `SceneRenderer` is attached (Wave 9C `#1338`; **UNVERIFIED**).
    pub fn set_scene_light_shafts(
        &mut self,
        shafts: Option<crate::lighting::LightShaftSettings>,
    ) {
        let sanitized = shafts.as_ref().map(crate::lighting::LightShaftSettings::sanitized);
        if let Some(lights) = self.bounded_pp_lights.as_deref_mut() {
            lights.light_shafts = sanitized.clone();
        } else if sanitized.is_some() {
            let mut lights = crate::lighting::SceneLights::default();
            lights.light_shafts = sanitized.clone();
            self.bounded_pp_lights = Some(Box::new(lights));
        }
        if let Some(dn) = self.day_night.as_mut() {
            dn.base_lights.light_shafts = sanitized.clone();
        }
        if let Some(renderer) = self.renderer.as_mut() {
            renderer
                .post_process_mut()
                .set_light_shafts(sanitized.unwrap_or_default());
        }
    }

    /// Evaluates bounded per-camera `PostProcessVolume` stacking for `eye`, snapping immediately
    /// to the evaluated target (used on first frame, screenshot capture, and direct unit tests;
    /// lane W3-INTEGRATION-HOST / Wave 12, **UNVERIFIED**). Returns `true` when post-process state
    /// updated.
    pub(in crate::play) fn sync_camera_post_process(&mut self, eye: [f32; 3]) -> bool {
        self.sync_camera_post_process_inner(eye, None)
    }

    /// Evaluates bounded per-camera `PostProcessVolume` stacking for `eye` and smoothly blends
    /// active [`PostProcessSettings`] toward the camera target using frame-rate-independent
    /// exponential smoothing (`1 - exp(-dt / 0.25)`, **UNVERIFIED** doorway blend rate).
    ///
    /// - Snaps immediately on the first frame, after map reload/travel reset, or on camera
    ///   teleports (`> 512 uu`).
    /// - Fast no-op when `bounded_post_process_volumes` is empty or `eye` contains NaN/Inf.
    /// - Dirty-checked with `1e-5` epsilon so idle/converged frames perform zero redundant uploads.
    /// - Preserves active `--live-tune` `PostProcessLiveOverrides` and outdoor Day/Night Matinee
    ///   lighting modulation cleanly.
    pub fn sync_camera_post_process_with_dt(&mut self, eye: [f32; 3], dt_sec: f32) -> bool {
        self.sync_camera_post_process_inner(eye, Some(dt_sec))
    }

    fn sync_camera_post_process_inner(&mut self, eye: [f32; 3], dt_sec: Option<f32>) -> bool {
        if !eye.iter().all(|c| c.is_finite()) {
            return false;
        }
        let target_pp = {
            let source_lights = self
                .bounded_pp_lights
                .as_deref()
                .or_else(|| self.day_night.as_ref().map(|dn| dn.base_lights.as_ref()));
            let Some(lights) = source_lights else {
                return false;
            };
            if lights.bounded_post_process_volumes.is_empty() {
                return false;
            }
            let mut pp = lights.post_process_for_camera(eye);
            if is_front_end_menu_map(&self.map_name) {
                pp.tonemapper_scale = pp.tonemapper_scale.max(1.55);
                pp.desaturation = pp.desaturation.min(0.06);
            }
            pp.sanitized()
        };
        let target_vol = crate::postprocess::PostProcessVolumeTarget::from_post_process_settings(&target_pp);

        let prev_eye = with_drawer_wave9c_state(&self.report, |state| {
            let prev = state.last_pp_eye;
            state.last_pp_eye = Some(eye);
            prev
        });

        let teleported = prev_eye.is_some_and(|p| {
            if !p.iter().all(|c| c.is_finite()) {
                return true;
            }
            let dx = f64::from(eye[0]) - f64::from(p[0]);
            let dy = f64::from(eye[1]) - f64::from(p[1]);
            let dz = f64::from(eye[2]) - f64::from(p[2]);
            let dist_sq = dx * dx + dy * dy + dz * dz;
            let guard = f64::from(POST_PROCESS_TELEPORT_SNAP_UU);
            !dist_sq.is_finite() || dist_sq > guard * guard
        });

        // Wave 23B (#1446) Live Ordering Trap #4: drive `PostProcessVolumeBlender` smoothly
        // toward `lights.post_process_for_camera(eye)` and ONLY upload to `SceneRenderer` when
        // `max_delta > PP_VOLUME_UPLOAD_DELTA_THRESHOLD` (`1e-4`), preserving ZERO hot-path GPU
        // uploads once settled (**UNVERIFIED**).
        let prev_uploaded_pp = self.last_camera_post_process.clone();
        let upload_decision: Option<(PostProcessSettings, crate::postprocess::PostProcessVolumeTarget)> =
            with_wave21_25_drawer_mut(&self.report, |w21| {
                let snap_now = !w21.pp_blender_initialized || dt_sec.is_none() || teleported;
                if snap_now {
                    w21.pp_volume_blender.snap_to(target_vol);
                    w21.pp_blender_initialized = true;
                    w21.pp_aux_current = Some(target_pp.clone());
                    let cur_vol = w21.pp_volume_blender.current();
                    let vol_delta = w21
                        .last_uploaded_pp_target
                        .map_or(f32::INFINITY, |prev| prev.max_delta(&cur_vol));
                    let aux_changed = prev_uploaded_pp.as_ref().is_none_or(|prev| {
                        !post_process_settings_approx_eq(
                            prev,
                            &target_pp,
                            PP_VOLUME_UPLOAD_DELTA_THRESHOLD,
                        )
                    });
                    if vol_delta > PP_VOLUME_UPLOAD_DELTA_THRESHOLD || aux_changed {
                        w21.last_uploaded_pp_target = Some(cur_vol);
                        w21.pp_blender_uploads = w21.pp_blender_uploads.saturating_add(1);
                        return Some((target_pp.clone(), cur_vol));
                    }
                    return None;
                }

                let dt = dt_sec.unwrap_or(0.0);
                if !dt.is_finite() || dt <= 0.0 {
                    return None;
                }
                let clamped_dt = dt.min(0.25);
                w21.pp_volume_blender.set_target(target_vol);

                // Fast settled check: if both blender & auxiliary settings already converged within
                // `1e-4` of the target AND match the last uploaded snapshot, zero GPU upload!
                let cur_aux_ref = w21.pp_aux_current.as_ref().or(prev_uploaded_pp.as_ref());
                let aux_settled_before = cur_aux_ref.is_some_and(|cur| {
                    post_process_settings_approx_eq(
                        cur,
                        &target_pp,
                        PP_VOLUME_UPLOAD_DELTA_THRESHOLD,
                    )
                });
                if w21.pp_volume_blender.is_settled(PP_VOLUME_UPLOAD_DELTA_THRESHOLD)
                    && aux_settled_before
                {
                    let already_uploaded_close = w21.last_uploaded_pp_target.is_some_and(|prev| {
                        prev.max_delta(&target_vol) <= PP_VOLUME_UPLOAD_DELTA_THRESHOLD
                    }) && prev_uploaded_pp.as_ref().is_some_and(|prev| {
                        post_process_settings_approx_eq(
                            prev,
                            &target_pp,
                            PP_VOLUME_UPLOAD_DELTA_THRESHOLD,
                        )
                    });
                    if already_uploaded_close {
                        w21.pp_volume_blender.snap_to(target_vol);
                        w21.pp_aux_current = Some(target_pp.clone());
                        return None;
                    }
                }

                // Advance `PostProcessVolumeBlender` smoothly and apply identical exponential alpha
                // to auxiliary `PostProcessSettings` fields (tonemapper_scale, rim_shader_color, etc.).
                let prev_blender_vol = w21.pp_volume_blender.current();
                let mut next_vol = w21.pp_volume_blender.update(clamped_dt);
                // Guard against `f32` ULP quantization fixed-points on large `dof_focus_distance`
                // (e.g. 900 uu where 1 ULP = 6.1e-5 > alpha * 1e-4) stalling convergence.
                let blender_stalled_at_ulp = next_vol == prev_blender_vol && next_vol != target_vol;
                if blender_stalled_at_ulp
                    || w21.pp_volume_blender.is_settled(PP_VOLUME_UPLOAD_DELTA_THRESHOLD)
                {
                    w21.pp_volume_blender.snap_to(target_vol);
                    next_vol = target_vol;
                }
                let dur = w21.pp_volume_blender.blend_duration_secs();
                let aux_alpha = if dur <= 1e-6 {
                    1.0
                } else {
                    let exp_arg = -(f64::from(clamped_dt) / f64::from(dur)).min(80.0);
                    (1.0 - ow_core::num::exp_f64(exp_arg)).clamp(0.0, 1.0) as f32
                };
                let mut next_pp = match cur_aux_ref {
                    Some(cur) => blend_post_process_settings(cur, &target_pp, aux_alpha),
                    None => target_pp.clone(),
                };
                next_vol.apply_to_settings(&mut next_pp);

                // Cleanly snap auxiliary settings once within `1e-4` tolerance so exponential tails
                // terminate deterministically with zero residual drift.
                if w21.pp_volume_blender.is_settled(PP_VOLUME_UPLOAD_DELTA_THRESHOLD)
                    && post_process_settings_approx_eq(
                        &next_pp,
                        &target_pp,
                        PP_VOLUME_UPLOAD_DELTA_THRESHOLD,
                    )
                {
                    next_pp = target_pp.clone();
                }
                w21.pp_aux_current = Some(next_pp.clone());

                let vol_delta = w21
                    .last_uploaded_pp_target
                    .map_or(f32::INFINITY, |prev| prev.max_delta(&next_vol));
                let aux_changed = prev_uploaded_pp.as_ref().is_none_or(|prev| {
                    !post_process_settings_approx_eq(
                        prev,
                        &next_pp,
                        PP_VOLUME_UPLOAD_DELTA_THRESHOLD,
                    )
                });
                if vol_delta > PP_VOLUME_UPLOAD_DELTA_THRESHOLD || aux_changed {
                    w21.last_uploaded_pp_target = Some(next_vol);
                    w21.pp_blender_uploads = w21.pp_blender_uploads.saturating_add(1);
                    Some((next_pp, next_vol))
                } else {
                    None
                }
            });

        let Some((next_pp, next_vol)) = upload_decision else {
            return false;
        };

        let prev_rim = self.lighting.rim_color();
        let target_rim = next_pp.rim_shader_color.or(self.base_rim_color);
        let next_lighting = self.lighting.with_rim_color(target_rim);
        let rim_changed = next_lighting.rim_color() != prev_rim;
        if rim_changed {
            self.lighting = next_lighting;
        }
        if let Some(renderer) = self.renderer.as_mut() {
            apply_live_post_process_to_renderer_with_target(renderer, &next_pp, next_vol);
            if rim_changed {
                renderer.set_lighting(self.lighting);
            }
        }
        with_drawer_wave9c_state(&self.report, |state| {
            state.pp_upload_count = state.pp_upload_count.saturating_add(1);
        });
        self.last_camera_post_process = Some(next_pp);
        true
    }

    /// Returns the currently displayable `WorldDiscoveryHudState` without advancing elapsed time,
    /// suppressing a banner whose `sequence_id` has already exceeded
    /// [`crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC`] (~3.5 s; **UNVERIFIED** live).
    pub(in crate::play) fn active_world_discovery(&self) -> Option<crate::hud_movie::WorldDiscoveryHudState> {
        let wd = self.world_discovery.as_ref()?;
        if wd.sequence_id == 0 || wd.area_name.trim().is_empty() {
            return None;
        }
        if let Some((seq, elapsed)) = self.world_discovery_timer
            && seq == wd.sequence_id
            && elapsed >= crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC
        {
            return None;
        }
        Some(wd.clone())
    }

    /// Advances the per-`sequence_id` display timer for `self.world_discovery` by `dt_sec`
    /// (clamped to `0.25 s` per frame to guard against initial compile hitches) and returns
    /// `None` once [`crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC`] (~3.5 s) has elapsed
    /// so discovery banners never stick indefinitely while walking around (**UNVERIFIED** live).
    pub(in crate::play) fn advance_world_discovery_timer(
        &mut self,
        dt_sec: f32,
    ) -> Option<crate::hud_movie::WorldDiscoveryHudState> {
        let Some(wd) = self.world_discovery.as_ref() else {
            self.world_discovery_timer = None;
            return None;
        };
        if wd.sequence_id == 0 || wd.area_name.trim().is_empty() {
            self.world_discovery_timer = None;
            return None;
        }
        let step = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        match self.world_discovery_timer.as_mut() {
            Some((seq, elapsed)) if *seq == wd.sequence_id => {
                *elapsed += step;
                if *elapsed >= crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC {
                    return None;
                }
            }
            _ => {
                self.world_discovery_timer = Some((wd.sequence_id, 0.0));
            }
        }
        Some(wd.clone())
    }

    /// Attaches a decoded cooked Pandora [`crate::daynight::DayNightCycle`] for smooth real-time
    /// presentation-only lighting and fog progression inside [`Drawer::encode`] (never mutates
    /// `PlayWorld` simulation; lane PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** live pacing).
    pub fn with_day_night(
        mut self,
        mut base_lights: crate::lighting::SceneLights,
        cycle: crate::daynight::DayNightCycle,
        initial_time_sec: f32,
    ) -> PlayDrawer {
        let dur = cycle.sanitized_duration();
        if dur > 0.0 && cycle.track_count() > 0 {
            let start = if initial_time_sec.is_finite() {
                let pos = initial_time_sec.rem_euclid(dur);
                if pos == 0.0 { 0.0 } else { pos }
            } else {
                0.0
            };
            let time_scale = dur / crate::daynight::DEFAULT_PANDORA_DAY_REAL_SECONDS;
            if base_lights.day_night.is_none() {
                base_lights.day_night = Some(cycle.clone());
            }
            if let Some(shafts) = base_lights.light_shafts.as_ref()
                && let Some(renderer) = self.renderer.as_mut()
            {
                renderer.post_process_mut().set_light_shafts(shafts.clone());
            }
            self.day_night = Some(DayNightRuntime {
                base_lights: Box::new(base_lights),
                cycle,
                elapsed_sec: start,
                time_scale,
            });
        }
        self
    }

    /// Advances the presentation-only Pandora Day/Night Matinee clock by `dt_sec` (clamped to
    /// `0.25 s` per frame to avoid tab-switch jumps) and updates `self.lighting` + `SceneRenderer`.
    /// When `Sanctuary_Light` extended curves are decoded on non-Glacial maps, evaluates
    /// `sample_day_night_extended` + `apply_daynight_extended_sample` while keeping `Glacial_P`'s
    /// `0.36` twilight anchor path 100% invariant. Also feeds NaN-sanitized night-sky aurora
    /// borealis parameters into `SceneRenderer::set_aurora_sky` (strict `0.0` during daytime;
    /// Wave 32, **UNVERIFIED** live pacing).
    pub(in crate::play) fn advance_day_night(&mut self, dt_sec: f32) -> bool {
        let live_tod = self.live_time_of_day.filter(|v| v.is_finite());
        let Some(dn) = self.day_night.as_mut() else {
            if let Some(tod) = live_tod {
                let (phase_01, sky_strip) = if tod <= 1.0 {
                    let p = tod.clamp(0.0, 1.0);
                    (p, p * crate::daynight::SKY_STRIP_TIME_AXIS)
                } else {
                    let wrapped = tod.rem_euclid(crate::daynight::SKY_STRIP_TIME_AXIS);
                    (wrapped / crate::daynight::SKY_STRIP_TIME_AXIS, wrapped)
                };
                let preset = crate::daynight::PandoraSkyPreset::for_map(&self.map_name);
                let hour = crate::daynight::cycle_fraction_to_hour(phase_01);
                let atmo = crate::daynight::evaluate_pandora_lighting(preset, hour);
                let celestial = crate::daynight::CelestialSkyState::from_atmosphere(
                    &atmo,
                    self.vfx_sim_time.as_secs_f64(),
                );
                let aurora = crate::render::AuroraSkyParams::from_celestial_sky(&celestial);
                let gated_intensity = if aurora.intensity > 1e-4 {
                    aurora.intensity
                } else {
                    0.0
                };
                self.lighting.fog.aurora_primary_rgb = aurora.primary_rgb;
                self.lighting.fog.aurora_secondary_rgb = aurora.secondary_rgb;
                self.lighting.fog.aurora_ribbon_phase = aurora.ribbon_phase;
                self.lighting.fog.aurora_intensity = gated_intensity;
                let resolved_aurora = super::draw_world::resolve_aurora_sky_params(&self.lighting);
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_sky_time_of_day(Some(sky_strip));
                    renderer.set_aurora_sky(resolved_aurora);
                }
                return true;
            }
            return false;
        };
        let dur = dn.cycle.sanitized_duration();
        if dur <= 0.0 {
            return false;
        }
        let forced_sky_strip = if let Some(tod) = live_tod {
            let (phase_01, sky_strip) = if tod <= 1.0 {
                let p = tod.clamp(0.0, 1.0);
                (p, p * crate::daynight::SKY_STRIP_TIME_AXIS)
            } else {
                let wrapped = tod.rem_euclid(crate::daynight::SKY_STRIP_TIME_AXIS);
                (wrapped / crate::daynight::SKY_STRIP_TIME_AXIS, wrapped)
            };
            dn.elapsed_sec = (phase_01 * dur).rem_euclid(dur);
            Some(sky_strip)
        } else {
            if !dt_sec.is_finite() || dt_sec <= 0.0 {
                return false;
            }
            let effective_scale = if is_front_end_menu_map(&self.map_name) {
                // Run `Menumap`'s cooked 200-second Day/Night Matinee live in real time so Helios,
                // Elpis, clouds, and sunlight drift smoothly across the canyon vista (`MENUMAP-EXACT-1`).
                1.0
            } else {
                dn.time_scale
            };
            let next_t = (dn.elapsed_sec + dt_sec.min(0.25) * effective_scale).rem_euclid(dur);
            dn.elapsed_sec = if next_t == 0.0 { 0.0 } else { next_t };
            None
        };
        let preset = crate::daynight::PandoraSkyPreset::for_map(&self.map_name);
        let sim_elapsed = self.vfx_sim_time.as_secs_f64();
        let has_extended = dn
            .base_lights
            .day_night_extended
            .as_ref()
            .is_some_and(|ext| ext.track_count() > 0);
        let use_extended =
            has_extended && !crate::daynight::should_apply_initial_on_load(&self.map_name);
        if use_extended
            && let Some(ext) = dn.base_lights.day_night_extended.as_ref()
        {
            let (ext_sample, _atmo, celestial) = dn.cycle.sample_celestial_extended_at(
                ext,
                preset,
                dn.elapsed_sec,
                sim_elapsed,
            );
            let mut sampled_lights = (*dn.base_lights).clone();
            crate::daynight::apply_daynight_extended_sample(&mut sampled_lights, &ext_sample);
            sampled_lights.celestial_sky = Some(celestial);
            let rim = self.lighting.rim_color();
            let next_lighting = Lighting::from_scene(&sampled_lights).with_rim_color(rim);
            self.lighting = next_lighting;
            let aurora_params = super::draw_world::resolve_aurora_sky_params(&next_lighting);
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.set_lighting(next_lighting);
                renderer.set_sky_time_of_day(forced_sky_strip.or(ext_sample.base.sky_time_of_day));
                renderer.set_aurora_sky(aurora_params);
            }
            return true;
        }
        let sample = dn.cycle.sample_seam_blended_at(dn.elapsed_sec, 0.04);
        let mut next_lighting = self.lighting.with_daynight_sample(&dn.base_lights, &sample);
        if is_front_end_menu_map(&self.map_name) {
            // Preserve daytime ground bounce lift scaled by current sun intensity so Menumap's
            // live 200 s Day/Night cycle stays crisp in daylight and deepens cleanly at dusk/night
            // (**UNVERIFIED** host calibration).
            let day_scale = (next_lighting.sun[0]
                .max(next_lighting.sun[1])
                .max(next_lighting.sun[2])
                / 2.0)
                .clamp(0.15, 1.0);
            if let Some((raw_u, raw_l)) = next_lighting.fog.raw_sky {
                next_lighting.fog.raw_sky = Some((
                    [
                        raw_u[0].max(0.55 * day_scale),
                        raw_u[1].max(0.62 * day_scale),
                        raw_u[2].max(0.76 * day_scale),
                    ],
                    [
                        raw_l[0].max(0.62 * day_scale),
                        raw_l[1].max(0.54 * day_scale),
                        raw_l[2].max(0.46 * day_scale),
                    ],
                ));
            }
            if next_lighting.rim_color().is_none() {
                next_lighting = next_lighting.with_rim_color(Some([0.47, 0.59, 0.83]));
            }
        }
        if has_extended
            && let Some(ext) = dn.base_lights.day_night_extended.as_ref()
        {
            let (ext_sample, _atmo, celestial) = dn.cycle.sample_celestial_extended_at(
                ext,
                preset,
                dn.elapsed_sec,
                sim_elapsed,
            );
            next_lighting = next_lighting.with_celestial_sky(&celestial);
            if let Some(sky_tod) = forced_sky_strip.or(ext_sample.base.sky_time_of_day) {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_sky_time_of_day(Some(sky_tod));
                }
            }
        } else {
            // Core Day/Night cycle without extended curves: propagate ONLY the 4 sanitized
            // night-sky aurora fields (strict 0.0 during daytime -> zero daytime regression;
            // Wave 32, **UNVERIFIED**).
            let (_, _, celestial) =
                dn.cycle.sample_celestial_at(preset, dn.elapsed_sec, sim_elapsed);
            let aurora = crate::render::AuroraSkyParams::from_celestial_sky(&celestial);
            next_lighting.fog.aurora_primary_rgb = aurora.primary_rgb;
            next_lighting.fog.aurora_secondary_rgb = aurora.secondary_rgb;
            next_lighting.fog.aurora_ribbon_phase = aurora.ribbon_phase;
            next_lighting.fog.aurora_intensity = if aurora.intensity > 1e-4 {
                aurora.intensity
            } else {
                0.0
            };
        }
        self.lighting = next_lighting;
        let aurora_params = super::draw_world::resolve_aurora_sky_params(&next_lighting);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_lighting(next_lighting);
            renderer.set_sky_time_of_day(forced_sky_strip.or(sample.sky_time_of_day));
            renderer.set_aurora_sky(aurora_params);
        }
        true
    }

    /// Public entry point for advancing the live Pandora Day/Night & aurora sky state by `dt_sec`
    /// (Wave 32, **UNVERIFIED**).
    pub fn advance_day_night_live(&mut self, dt_sec: f32) -> bool {
        self.advance_day_night(dt_sec)
    }

    /// Extracts NaN-sanitized [`crate::render::AuroraSkyParams`] from `lighting`, guaranteeing
    /// strict `0.0` emission during daytime or when `aurora_intensity <= 1e-4` (Wave 32; **UNVERIFIED**).
    pub fn resolve_aurora_sky_params(lighting: &Lighting) -> crate::render::AuroraSkyParams {
        super::draw_world::resolve_aurora_sky_params(lighting)
    }

    /// Returns the active sanitized [`crate::render::AuroraSkyParams`] resolved from the attached
    /// [`SceneRenderer`] (when present) or current [`Lighting`] (strict `0.0` during daytime;
    /// Wave 32, **UNVERIFIED**).
    pub fn active_aurora_sky_params(&self) -> crate::render::AuroraSkyParams {
        if let Some(renderer) = self.renderer.as_ref() {
            renderer.aurora_sky()
        } else {
            super::draw_world::resolve_aurora_sky_params(&self.lighting)
        }
    }

    /// Sets or clears the Front-End Options menu state directly (also used by headless GPU proof
    /// tests rendering `UI_Options.Options`; `MENUMAP-EXACT-1`).
    pub fn set_front_end_options_menu(
        &mut self,
        options: Option<crate::pause_movie::OptionsMenuState>,
    ) {
        self.front_end_options_menu = options.clone();
        if let Some(ui) = self.ui.as_mut() {
            ui.set_front_end_options_menu(options);
        }
    }

    /// Synchronously loads `Char_ClapTrap` into `self.story_actors` for deterministic headless
    /// `Menumap` captures (`MENUMAP-EXACT-1`).
    pub fn preload_menumap_claptrap_sync(&mut self) -> bool {
        if self
            .story_actors
            .has_archetype(ow_assets::story_cast::StoryActorArchetype::Claptrap)
        {
            return true;
        }
        let Some(cooked_dir) = self.cooked.as_deref() else {
            return false;
        };
        let cast = ow_assets::story_cast::load_story_cast_for_map(
            cooked_dir,
            &self.map_name,
            &[ow_assets::story_cast::StoryActorArchetype::Claptrap],
        );
        self.story_actors.ingest_loaded_cast(cast);
        self.story_actors
            .has_archetype(ow_assets::story_cast::StoryActorArchetype::Claptrap)
    }

    /// Builds the animated background Claptrap draw instance placed on `Menumap`'s ridge/shack
    /// area behind `PlayerStandIn_2` (cooked `Menumap.upk` `SkeletalMeshActor_0` `Char_ClapTrap`
    /// plus periodic waving/patrol skits; **UNVERIFIED** host patrol motion).
    pub fn menumap_background_claptrap_instance(
        elapsed_sec: f32,
    ) -> crate::story_actors::StoryActorDrawInstance {
        let t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
            elapsed_sec
        } else {
            0.0
        };
        // Smooth 24-second skit loop around the ridge/shack overlook behind Maya:
        // Claptrap rolls smoothly between the cooked `SkeletalMeshActor_0` shack anchor and the
        // canyon vista ridge, pausing to wave/talk in view during orbit and main-menu vistas.
        let phase = (t % 24.0) / 24.0;
        let walk_t = if phase < 0.35 {
            phase / 0.35
        } else if phase < 0.55 {
            1.0
        } else if phase < 0.90 {
            1.0 - (phase - 0.55) / 0.35
        } else {
            0.0
        };
        // Cooked `Menumap.upk` `SkeletalMeshActor_0` anchor `(25596.96, 5815.96, 24198.17)` on
        // the background shack/ridge overlook, patrolling across the ridge toward the sunlit bluff.
        let start = [26_680.0_f32, 4_120.0_f32, 24_245.0_f32];
        let end = [26_840.0_f32, 4_290.0_f32, 24_252.0_f32];
        let pos = [
            start[0] + (end[0] - start[0]) * walk_t,
            start[1] + (end[1] - start[1]) * walk_t,
            start[2] + (end[2] - start[2]) * walk_t,
        ];
        let moving = phase < 0.35 || (0.55..0.90).contains(&phase);
        let yaw_rad = if phase < 0.35 {
            0.82_f32
        } else if phase < 0.55 {
            -1.15_f32 + (ow_core::num::sin_f64(f64::from(t) * 2.0) as f32) * 0.18
        } else if phase < 0.90 {
            -2.32_f32
        } else {
            -1.05_f32 + (ow_core::num::sin_f64(f64::from(t) * 1.8) as f32) * 0.15
        };
        crate::story_actors::StoryActorDrawInstance {
            id: "menumap_claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: pos,
            yaw_rad,
            scale_mul: 1.0,
            anim_role: if moving {
                ow_assets::story_cast::StoryAnimRole::Move
            } else {
                ow_assets::story_cast::StoryAnimRole::Talk
            },
            anim_time_sec: t,
            visible: true,
            emissive_tint: [0.0, 0.0, 0.0],
            matinee_driven: false,
        }
    }

    /// Builds `Menumap`'s waterfall mist & spray [`AmbientVfxState`] placed at the cooked
    /// `Prop_Water.Meshes.FallsTall` waterfall coordinates (`[27865.95, 3742.25, 23909.64]`,
    /// `[28150.05, 3757.24, 23953.78]`, `[23767.11, 6186.49, 24220.91]`; **UNVERIFIED** particle
    /// tuning).
    pub fn menumap_waterfall_ambient_vfx() -> AmbientVfxState {
        use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, CookedCascadeProfile};
        let template = "Menumap.FX_Water.Part_WaterfallMist";
            let placements: [([f32; 3], f32, u32); 6] = [
                // Right-foreground cliff waterfall base + rising spray crest (bottom-right of Main Menu)
                ([27_865.95, 3_742.25, 24_020.0], 2.2, 0x57A7_0001),
                ([27_895.0, 3_752.0, 24_145.0], 1.8, 0x57A7_0002),
                ([28_040.0, 3_755.0, 24_080.0], 2.1, 0x57A7_0003),
                ([28_150.05, 3_757.24, 24_040.0], 2.0, 0x57A7_0004),
                ([27_940.0, 3_760.0, 24_200.0], 1.6, 0x57A7_0006),
                // Distant canyon waterfall mist (visible during 360° orbit vista)
                ([23_767.11, 6_186.49, 24_245.0], 2.4, 0x57A7_0005),
            ];
        let emitters: Vec<AmbientEmitter> = placements
            .iter()
            .enumerate()
            .map(|(idx, &(loc, scale, seed))| AmbientEmitter {
                level: "Menumap".to_string(),
                path: format!("Menumap.PersistentLevel.WaterfallSpray_{idx}"),
                template: template.to_string(),
                kind: AmbientEmitterKind::SteamVent,
                location: loc,
                rotation: Rotator::default(),
                scale,
                seed,
            })
            .collect();
        AmbientVfxState::from_emitters(emitters, true).with_cascade_profile(
            template,
            CookedCascadeProfile {
                color_rgb: Some([0.92, 0.96, 1.0]),
                alpha: Some(0.42),
                size_uu: Some(82.0),
                lifetime_sec: Some(3.0),
                spawn_rate: Some(4.0),
            },
        )
    }

    /// Uploads dynamic point and spot lights into the scene renderer (lane V4).
    pub fn with_dynamic_lights(mut self, lights: Vec<DynamicLight>) -> PlayDrawer {
        self.dynamic_lights = lights;
        self.last_light_upload_eye = None;
        self
    }

    /// Binds the scene renderer's directional sun shadow depth map and comparison sampler to Maya's
    /// first-person arms and held weapon viewmodels (zero GPU allocations after first bind when the
    /// texture view pointer is unchanged; **UNVERIFIED**).
    fn bind_viewmodel_directional_shadow_maps(&mut self, device: &wgpu::Device) {
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let shadow_view = renderer.directional_shadow_view();
        let shadow_sampler = renderer.directional_shadow_sampler();
        if let Some(arms) = self.arms.as_mut() {
            arms.set_directional_shadow_map(device, shadow_view, shadow_sampler);
        }
        if let Some(weapons) = self.weapons.as_mut() {
            weapons.set_directional_shadow_map(device, shadow_view, shadow_sampler);
        }
    }

    /// Synchronizes eye-anchored directional sun shadow parameters onto Maya's first-person arms
    /// and held weapons from `renderer.frame_directional_shadow` so indoor ceilings/walls shadow
    /// the viewmodel in world space (**UNVERIFIED**).
    fn sync_viewmodel_directional_shadow_params(&mut self, eye: [f32; 3]) {
        if self.arms.is_none() && self.weapons.is_none() {
            return;
        }
        if !eye.iter().all(|c| c.is_finite()) {
            if let Some(arms) = self.arms.as_mut() {
                arms.clear_directional_shadow();
            }
            if let Some(weapons) = self.weapons.as_mut() {
                weapons.clear_directional_shadow();
            }
            return;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let (Some(view), Some(size)) = (self.view, self.size) else {
            return;
        };
        let active_fov_deg = self
            .title_card_fov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            .unwrap_or_else(|| {
                self.effective_fov_deg
                    .filter(|f| f.is_finite())
                    .map_or(self.fov_deg, |f| {
                        f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
                    })
            });
        let Some(vp) = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
        else {
            if let Some(arms) = self.arms.as_mut() {
                arms.clear_directional_shadow();
            }
            if let Some(weapons) = self.weapons.as_mut() {
                weapons.clear_directional_shadow();
            }
            return;
        };
        let (shadow_vp, shadow_params) = renderer.frame_directional_shadow(&vp, eye, size);
        if let Some(arms) = self.arms.as_mut() {
            arms.set_directional_shadow(shadow_vp, shadow_params, eye);
        }
        if let Some(weapons) = self.weapons.as_mut() {
            weapons.set_directional_shadow(shadow_vp, shadow_params, eye);
        }
    }

    /// Mutable access to the per-frame transient combat light pool (muzzle flashes, elemental
    /// bursts, Phaselock orb).
    pub fn transient_lights_mut(&mut self) -> &mut TransientLightPool {
        &mut self.transient_lights
    }

    /// Number of dynamic lights uploaded on the most recent GPU dynamic-light synchronization.
    pub fn last_light_upload_count(&self) -> usize {
        self.last_light_upload_count
    }

    /// Merges static map lights, active combat transient lights, and nearby real-time flickering
    /// ambient fire/spark/hologram point lights into a single bounded frame light list, reusing
    /// [`AmbientVfxState`]'s pre-allocated scratch buffer with zero per-frame heap allocations for
    /// the ambient flicker pass (**UNVERIFIED**).
    pub fn collect_frame_dynamic_lights(
        &mut self,
        eye: [f32; 3],
        max_lights: usize,
    ) -> Vec<DynamicLight> {
        let has_static = !self.dynamic_lights.is_empty();
        let has_transient = !self.transient_lights.is_empty();
        if let Some(ambient) = self.ambient_vfx.as_mut()
            && ambient.has_flickering_light_emitters()
        {
            if has_transient {
                let transient = self.transient_lights.active_lights();
                let combined = ambient.flicker_lights_scratch_with_prefix(eye, &transient);
                merge_frame_dynamic_lights(&self.dynamic_lights, combined, eye, max_lights)
            } else {
                let flicker = ambient.flicker_lights_scratch_with_prefix(eye, &[]);
                if !flicker.is_empty() || has_static {
                    merge_frame_dynamic_lights(&self.dynamic_lights, flicker, eye, max_lights)
                } else {
                    Vec::new()
                }
            }
        } else if has_transient {
            let transient = self.transient_lights.active_lights();
            merge_frame_dynamic_lights(&self.dynamic_lights, &transient, eye, max_lights)
        } else if has_static {
            merge_frame_dynamic_lights(&self.dynamic_lights, &[], eye, max_lights)
        } else {
            Vec::new()
        }
    }

    /// Conditionally re-sorts and uploads frame dynamic lights (static map lights, combat
    /// transient lights, and nearby flickering ambient fire/spark/hologram point lights) to the
    /// scene, terrain, BSP, story actor, and first-person viewmodel (`arms` and `weapons`) GPU
    /// uniform buffers only when required by [`should_reupload_dynamic_lights`]; always keeps
    /// viewmodel eye-anchored directional sun shadow parameters synchronized for the current frame.
    /// Returns `true` when dynamic lights were uploaded.
    pub fn sync_frame_dynamic_lights(&mut self, queue: &wgpu::Queue, eye: [f32; 3]) -> bool {
        self.sync_viewmodel_directional_shadow_params(eye);
        let has_static = !self.dynamic_lights.is_empty();
        let has_transient = !self.transient_lights.is_empty();
        let has_ambient_flicker = self
            .ambient_vfx
            .as_ref()
            .is_some_and(|ambient| ambient.has_flickering_light_emitters_near(eye));
        let has_dynamic_runtime = has_transient || has_ambient_flicker;
        let skinned_needs_seed = self.last_light_upload_count > 0
            && (has_static || has_dynamic_runtime)
            && (self
                .story_actors
                .shared_pipelines()
                .is_some_and(|shared| shared.dynamic_light_count() == 0)
                || self
                    .arms
                    .as_ref()
                    .is_some_and(|arms| arms.is_attached() && arms.dynamic_light_count() == 0)
                || self
                    .weapons
                    .as_ref()
                    .is_some_and(LoadoutVisuals::needs_dynamic_light_seed));
        if !skinned_needs_seed
            && !should_reupload_dynamic_lights(
                has_static,
                has_dynamic_runtime,
                self.last_light_upload_eye,
                self.last_light_upload_had_transient,
                eye,
            )
        {
            return false;
        }
        let Some(cap) = self.renderer.as_ref().map(SceneRenderer::max_dynamic_lights) else {
            return false;
        };
        let merged = self.collect_frame_dynamic_lights(eye, crate::lighting::MAX_DYNAMIC_LIGHTS);
        let Some(renderer) = self.renderer.as_ref() else {
            return false;
        };
        let uploaded = renderer.update_dynamic_lights(queue, &merged);
        if let Some(bsp) = self.bsp_renderer.as_mut() {
            let _ = bsp.set_dynamic_lights_capped(queue, &merged, cap);
        }
        if let Some(shared_skinned) = self.story_actors.shared_pipelines() {
            let _ = shared_skinned.set_dynamic_lights(queue, &merged, cap);
        }
        if let Some(arms) = self.arms.as_ref() {
            let _ = arms.set_dynamic_lights(queue, &merged, cap);
        }
        if let Some(weapons) = self.weapons.as_ref() {
            let _ = weapons.set_dynamic_lights(queue, &merged, cap);
        }
        self.last_light_upload_eye = Some(eye);
        self.last_light_upload_had_transient = has_dynamic_runtime;
        self.last_light_upload_count = uploaded;
        true
    }

    /// Uploads decoded terrain meshes into a [`TerrainRenderer`] drawn in the main scene pass (lane V4).
    pub fn with_terrain(mut self, meshes: Vec<TerrainMesh>) -> PlayDrawer {
        self.terrain_meshes = meshes;
        self
    }

    /// Supplies optional explicit per-`(mesh_index, layer_slot)` cooked terrain normal-map path
    /// overrides resolved ahead of [`crate::terrain_draw::lookup_terrain_layer_normal`] during
    /// [`PlayDrawer::attach`] (`w5-visual-ink`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn with_terrain_normal_overrides(
        mut self,
        overrides: DetMap<(usize, usize), String>,
    ) -> PlayDrawer {
        self.terrain_layer_normal_overrides = overrides;
        self
    }

    /// Resolves the cooked companion normal-map path for terrain `(mesh_index, slot)`: checks
    /// explicit `overrides` first, then [`crate::terrain_draw::lookup_terrain_layer_normal`]
    /// populated by [`crate::material::MaterialLibrary::prepare_terrain_textures`] (**UNVERIFIED**).
    pub fn resolve_terrain_layer_normal_path(
        meshes: &[TerrainMesh],
        overrides: &DetMap<(usize, usize), String>,
        mesh_index: usize,
        slot: usize,
    ) -> Option<String> {
        if let Some(explicit) = overrides.get(&(mesh_index, slot)) {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        let mesh = meshes.get(mesh_index)?;
        crate::terrain_draw::lookup_terrain_layer_normal(&mesh.name, mesh.vertices.len(), slot)
    }

    /// Uploads `meshes` via [`TerrainRenderer::from_meshes_with_gpu_textures_and_normals`] using
    /// GPU-native BC1/BC3 textures (falling back to RGBA8 `rgba_textures`) and cooked companion
    /// normal maps from `overrides` + `lookup_terrain_layer_normal` (**UNVERIFIED**).
    pub fn upload_terrain_with_gpu_textures_and_normals(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_fmt: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        mut gpu_textures: Option<&mut GpuTextureSource>,
        rgba_textures: &mut TextureSource,
        overrides: &DetMap<(usize, usize), String>,
    ) -> Result<TerrainRenderer, crate::terrain_draw::TerrainDrawError> {
        let mut tex_lookup = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if let Some(gpu_src) = gpu_textures.as_deref_mut()
                && let Ok(tex) = gpu_src(path)
            {
                return Ok(tex);
            }
            rgba_textures(path).map(ow_assets::texture::GpuTexture::Rgba)
        };
        let mut normal_lookup = |mesh_index: usize, slot: usize| -> Option<String> {
            Self::resolve_terrain_layer_normal_path(meshes, overrides, mesh_index, slot)
        };
        TerrainRenderer::from_meshes_with_gpu_textures_and_normals(
            device,
            queue,
            scene_fmt,
            meshes,
            &mut tex_lookup,
            &mut normal_lookup,
        )
    }

    /// Number of cooked companion terrain normal maps uploaded during [`PlayDrawer::attach`] (**UNVERIFIED**).
    pub fn uploaded_terrain_normal_maps(&self) -> usize {
        self.uploaded_terrain_normal_maps
    }

    /// Computes live HUD warning pulses (`low_health_warning_pulse`, `shield_depleted_warning_pulse`)
    /// and uniform `1280x720` -> viewport [`crate::hud_movie::HudViewportLayout`] (**UNVERIFIED**).
    pub fn compute_hud_warning_pulses_and_layout(
        hud: Option<&HudSnapshot>,
        down_phase: DownPhase,
        time_sec: f32,
        viewport_size: (u32, u32),
    ) -> (f32, f32, crate::hud_movie::HudViewportLayout) {
        let layout = crate::hud_movie::compute_hud_viewport_layout(
            f64::from(viewport_size.0),
            f64::from(viewport_size.1),
        );
        if down_phase != DownPhase::Alive {
            return (0.0, 0.0, layout);
        }
        let Some(h) = hud else {
            return (0.0, 0.0, layout);
        };
        let hp_pulse = match (h.health, h.max_health) {
            (Some(hp), Some(max_hp)) => {
                crate::hud_movie::low_health_warning_pulse(hp, max_hp, time_sec)
            }
            _ => 0.0,
        };
        let sh_pulse = match (h.shield, h.max_shield) {
            (Some(sh), Some(max_sh)) => {
                crate::hud_movie::shield_depleted_warning_pulse(sh, max_sh, time_sec)
            }
            _ => 0.0,
        };
        (hp_pulse, sh_pulse, layout)
    }

    /// Appends viewport-safe peripheral warning overlays projected through
    /// [`crate::hud_movie::HudViewportLayout`] (**UNVERIFIED**). Emits zero rects when both pulses are `0.0`.
    pub fn append_hud_warning_pulse_overlay_rects(
        rects: &mut Vec<crate::overlay::Rect>,
        low_health_pulse: f32,
        shield_depleted_pulse: f32,
        layout: crate::hud_movie::HudViewportLayout,
        bl2_hud_ready: bool,
    ) {
        let vw = layout.viewport_width as f32;
        let vh = layout.viewport_height as f32;
        if !vw.is_finite() || !vh.is_finite() || vw <= 0.0 || vh <= 0.0 {
            return;
        }
        if !bl2_hud_ready && low_health_pulse.is_finite() && low_health_pulse > 0.0 {
            let p = low_health_pulse.clamp(0.0, 1.0);
            let alpha = (p * 56.0).round().clamp(1.0, 64.0) as u8;
            let strip_px = (6.0 * layout.scale).clamp(2.0, 18.0) as f32;
            let edge_color = [212, 26, 30, alpha];
            let [sx0, sy0] = layout.project_stage_to_viewport(0.0, 0.0);
            let [sx1, sy1] = layout.project_stage_to_viewport(
                crate::hud_movie::HUD_STAGE_WIDTH,
                crate::hud_movie::HUD_STAGE_HEIGHT,
            );
            let x0 = (sx0 as f32).clamp(0.0, vw);
            let y0 = (sy0 as f32).clamp(0.0, vh);
            let x1 = (sx1 as f32).clamp(x0, vw);
            let y1 = (sy1 as f32).clamp(y0, vh);
            if x1 > x0 + 2.0 && y1 > y0 + 2.0 {
                rects.push(crate::overlay::Rect::new(x0, y0, x1, (y0 + strip_px).min(y1), edge_color));
                rects.push(crate::overlay::Rect::new(x0, (y1 - strip_px).max(y0), x1, y1, edge_color));
                rects.push(crate::overlay::Rect::new(x0, y0, (x0 + strip_px).min(x1), y1, edge_color));
                rects.push(crate::overlay::Rect::new((x1 - strip_px).max(x0), y0, x1, y1, edge_color));
            }
        }
        if !bl2_hud_ready && shield_depleted_pulse.is_finite() && shield_depleted_pulse > 0.0 {
            let p = shield_depleted_pulse.clamp(0.0, 1.0);
            let alpha = (p * 96.0).round().clamp(1.0, 110.0) as u8;
            let [bx0, by0] = layout.project_stage_to_viewport(36.0, 632.0);
            let [bx1, by1] = layout.project_stage_to_viewport(244.0, 638.0);
            let x0 = (bx0 as f32).clamp(0.0, vw);
            let y0 = (by0 as f32).clamp(0.0, vh);
            let x1 = (bx1 as f32).clamp(x0, vw);
            let y1 = (by1 as f32).clamp(y0, vh);
            if x1 > x0 && y1 > y0 {
                rects.push(crate::overlay::Rect::new(x0, y0, x1, y1, [68, 196, 248, alpha]));
            }
        }
    }

    /// Latest live `(low_health_pulse, shield_depleted_pulse)` evaluated by `PlayDrawer` (**UNVERIFIED**).
    pub fn live_hud_warning_pulses(&self) -> (f32, f32) {
        (
            self.live_hud_warning_state.low_health_pulse,
            self.live_hud_warning_state.shield_depleted_pulse,
        )
    }

    /// Latest live [`crate::hud_movie::HudViewportLayout`] evaluated by `PlayDrawer` (**UNVERIFIED**).
    pub fn live_hud_viewport_layout(&self) -> crate::hud_movie::HudViewportLayout {
        self.live_hud_warning_state.viewport_layout
    }

    /// Boss Wwise SFX event names dispatched during the most recent snapshot or direct boss event call (**UNVERIFIED**).
    pub fn last_dispatched_boss_sfx_events(&self) -> &[&'static str] {
        &self.last_dispatched_boss_sfx_events
    }

    fn play_boss_sfx_event(
        &mut self,
        event_name: &'static str,
        position_uu: [f32; 3],
        gain: f32,
        max_distance_uu: f32,
    ) -> bool {
        if !self.last_dispatched_boss_sfx_events.contains(&event_name) {
            self.last_dispatched_boss_sfx_events.push(event_name);
        }
        let Some(audio) = self.audio.as_mut() else {
            return false;
        };
        let played = if let Some(view) = self.view
            && position_uu.iter().all(|c| c.is_finite())
        {
            let [fwd, right, _] = rotator_axes(view.rotation);
            let listener = crate::audio::SpatialAudioListener {
                eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                forward: fwd,
                right,
            };
            audio.engine_mut().play_event_spatial(
                event_name,
                &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                &listener,
                [f64::from(position_uu[0]), f64::from(position_uu[1]), f64::from(position_uu[2])],
                gain,
                max_distance_uu,
            ) || audio.engine_mut().play_event(event_name, gain)
        } else {
            audio.engine_mut().play_event(event_name, gain)
        };
        if played {
            self.report.borrow_mut().audio = Some(audio.stats());
        }
        played
    }

    /// Dispatches Sir Hammerlock's eye-repair cue (`HAMMERLOCK_EYE_FIX_SFX` + shock repair spark; **UNVERIFIED**).
    pub fn dispatch_hammerlock_eye_fix(&mut self, position_uu: [f32; 3]) -> bool {
        if !position_uu.iter().all(|c| c.is_finite()) {
            return false;
        }
        let _ = self.play_boss_sfx_event(
            crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX,
            position_uu,
            0.95,
            2_400.0,
        );
        let _ = self
            .vfx_state
            .spawn_crit_spark(position_uu, [0.0, 0.0, 1.0], VfxElement::Shock);
        let _ = self
            .transient_lights
            .spawn_muzzle_flash(position_uu, [0.35, 0.85, 1.0], 260.0, 0.18);
        self.hammerlock_eye_fix_dispatched = true;
        true
    }

    /// Dispatches Boom & Bewm's Big Bertha cannon fire cue (`BOOM_BEWM_CANNON_FIRE_SFX` + muzzle FX; **UNVERIFIED**).
    pub fn dispatch_boom_bewm_cannon_fire(&mut self, origin_uu: [f32; 3]) -> bool {
        if !origin_uu.iter().all(|c| c.is_finite()) {
            return false;
        }
        let _ = self.play_boss_sfx_event(
            crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX,
            origin_uu,
            1.0,
            5_500.0,
        );
        let _ = self.vfx_state.spawn_muzzle_flash(origin_uu, 28.0);
        let _ = self.vfx_state.spawn_rocket_smoke_puff(
            origin_uu,
            [0.0, 0.0, 1.0],
            [0.24, 0.20, 0.16],
        );
        let _ = self
            .transient_lights
            .spawn_muzzle_flash(origin_uu, [1.0, 0.62, 0.18], 420.0, 0.16);
        true
    }

    /// Dispatches Boom & Bewm's Big Bertha cannonball detonation burst (`spawn_boom_bewm_cannonball_burst`; **UNVERIFIED**).
    pub fn dispatch_boom_bewm_cannonball_burst(
        &mut self,
        origin_uu: [f32; 3],
        normal: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        let spawned = self
            .vfx_state
            .spawn_boom_bewm_cannonball_burst(origin_uu, normal, radius_uu);
        if spawned {
            let _ = self.transient_lights.spawn_elemental_burst(
                origin_uu,
                [1.0, 0.56, 0.16],
                radius_uu.clamp(240.0, 900.0),
                6.0,
                0.42,
            );
        }
        spawned
    }

    /// Dispatches Captain Flynt's sweeping incendiary fire-wave burst (`spawn_flynt_fire_wave_burst`)
    /// coordinated with Wave 24's 360-degree fire-nova ring (`spawn_flynt_fire_nova_ring`; `#1449`;
    /// **UNVERIFIED**).
    pub fn dispatch_flynt_fire_wave_burst(
        &mut self,
        origin_uu: [f32; 3],
        forward: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        let spawned = self
            .vfx_state
            .spawn_flynt_fire_wave_burst(origin_uu, forward, radius_uu);
        let nova_spawned = with_wave21_25_drawer_mut(&self.report, |w21| {
            w21.dispatch_flynt_fire_nova(&mut self.vfx_state, origin_uu, radius_uu, 1.0)
        });
        let any = spawned || nova_spawned;
        if any {
            let _ = self.transient_lights.spawn_elemental_burst(
                origin_uu,
                [1.0, 0.38, 0.08],
                radius_uu.clamp(220.0, 900.0),
                5.5,
                0.38,
            );
        }
        any
    }

    /// Uploads decoded BSP surface batches and their pre-resolved material paths into a [`BspRenderer`] drawn in
    /// the main scene pass (lane V4).
    pub fn with_bsp(
        mut self,
        batches: Vec<BspSurfaceBatch>,
        materials: DetMap<String, BspMaterialPaths>,
    ) -> PlayDrawer {
        self.bsp_batches = batches;
        self.bsp_materials = materials;
        self
    }

    /// Draws third-person pawns too (lane H-PAWNS).
    pub fn with_pawns(mut self, pawns: Option<PawnLayer>) -> PlayDrawer {
        self.pawns = pawns;
        self
    }

    /// Draws the first-person arms too (lane H6-SKIN).
    pub fn with_arms(mut self, arms: Option<crate::anim::arms::ArmsLayer>) -> PlayDrawer {
        self.arms = arms;
        self
    }

    /// Draws the active 3D Gestalt weapon slot attached to Maya's hands in the shared first-person depth layer
    /// (lane G4).
    pub fn with_weapons(mut self, weapons: Option<LoadoutVisuals>) -> PlayDrawer {
        self.weapons = weapons;
        self
    }

    /// Installs a dynamic 3D Gestalt weapon slot builder so looted or purchased weapons rebuild live in Maya's hands
    /// without restarting the host (lane I2).
    pub fn with_weapon_builder(mut self, builder: WeaponSlotBuilder) -> PlayDrawer {
        self.weapon_builder = Some(builder);
        self
    }

    /// Installs a 256px mip-capped weapon builder used specifically for `256x112` backpack 3D thumbnails so
    /// inventory streaming skips 2048² CPU BCn texture decompression (lane T1-WIRE).
    pub fn with_thumb_weapon_builder(mut self, builder: WeaponSlotBuilder) -> PlayDrawer {
        self.thumb_weapon_builder = Some(builder);
        self
    }

    /// Installs a dynamic 3D non-weapon gear builder reusing Sanctuary's loaded packages/materials so 3D
    /// Shield/Grenade/ClassMod/Relic thumbnails and `[F]` Inspect avoid opening a second `DefStore` (lane T1-WIRE).
    pub fn with_gear_builder(mut self, builder: GearSlotBuilder) -> PlayDrawer {
        self.gear_builder = Some(builder);
        self
    }

    /// Registers a pre-assembled 3D [`crate::viewmodel::WeaponVisualSlot`] (e.g. Chapter 1 starter
    /// pistol pre-built during unarmed `Glacial_P` startup) so `loadout_slots_sync` swaps it in
    /// without synchronous UPK/texture decode (lane W5-INT; **UNVERIFIED**).
    pub fn with_prewarmed_weapon_slot(
        mut self,
        slot: crate::viewmodel::WeaponVisualSlot,
    ) -> PlayDrawer {
        self.prewarmed_weapon_slots.push(slot);
        self
    }

    /// Enables or disables opt-in zero-stall background Inventory pre-warming (Maya CPU decode + `Startup.upk`
    /// base gear decode on a background thread, followed by 1 lightweight GPU/Ruffle slice per closed idle frame;
    /// enabled for windowed `--play` in `main.rs`, disabled by default so unit tests remain strictly lazy).
    pub fn enable_inventory_prewarm(&mut self, enabled: bool) {
        self.inventory_prewarm_enabled = enabled;
        if !enabled {
            self.inventory_prewarm_done = false;
            self.prewarm_maya_rx = None;
            self.prewarm_startup_rx = None;
        }
    }

    /// Builder variant of [`Self::enable_inventory_prewarm`].
    pub fn with_inventory_prewarm(mut self, enabled: bool) -> PlayDrawer {
        self.enable_inventory_prewarm(enabled);
        self
    }

    /// Seeds initial equipped weapon [`LoadoutSlot`]s so idle pre-warm can prime all 4 equipped weapon thumbnails
    /// (`1` per closed idle frame) directly from `self.weapons` before the first Inventory open.
    pub fn with_prewarm_loadout_slots(mut self, slots: Vec<LoadoutSlot>) -> PlayDrawer {
        self.prewarm_loadout_slots = slots;
        self.prewarm_primed_weapons = 0;
        self
    }

    /// Seeds an initial [`InventoryOverlayView`] so idle pre-warm can warm `StatusMenu.swf`'s `owRows`,
    /// `ItemCard`, and `$WillowBody` GPU glyph caches before the player first opens Inventory (lane T1-WIRE).
    pub fn with_prewarm_inventory_view(mut self, view: InventoryOverlayView) -> PlayDrawer {
        self.prewarm_inventory_view = Some(view);
        self.prewarm_ui_synced = false;
        self
    }

    /// True once opt-in background Inventory pre-warm has completed every slice (0 ns closed-frame cost afterwards).
    pub fn is_inventory_prewarm_done(&self) -> bool {
        self.inventory_prewarm_done
    }

    /// Read-only access to the active smooth Inventory presentation controller (open/close tween & mouse sway).
    pub fn inventory_presentation(&self) -> &InventoryPresentationController {
        &self.inv_presentation
    }

    /// Installs a dynamic pawn spawner for `PawnLayer::sync_snapshots` (lane H-PLAY-SYNC).
    pub fn with_pawn_spawner(mut self, spawner: PawnSpawner) -> PlayDrawer {
        if self.pawns.is_none() {
            self.pawns = Some(PawnLayer::new(Vec::new()));
        }
        self.pawn_spawner = Some(spawner);
        self
    }

    /// Configures the active map display name pushed into `MapTabView` when StatusMenu is open (lane A6).
    pub fn with_map_name(mut self, map_name: impl Into<String>) -> PlayDrawer {
        let next = map_name.into();
        if self.map_name != next {
            self.reset_camera_post_process_transition();
            self.reset_wave32_camera_state();
            self.reset_live_acoustic_state();
        }
        self.map_name = next;
        self
    }

    /// Attaches a windowed Ruffle [`WindowedUiLayer`] (`UiCompositor` over the 3D scene; lane H-PLAY-SYNC).
    /// Shares the live host [`wgpu::Instance`] and [`wgpu::Adapter`] with `WindowedUiLayer` so
    /// secondary Scaleform stages (`LoadCharacterMovieStage`) never fabricate a second instance.
    pub fn configure_wgpu_context(&mut self, instance: wgpu::Instance, adapter: wgpu::Adapter) {
        if let Some(ui) = self.ui.as_mut() {
            ui.set_wgpu_context(instance.clone(), adapter.clone());
        }
        self.wgpu_context = Some((instance, adapter));
    }

    pub fn with_ui(mut self, mut ui: WindowedUiLayer) -> PlayDrawer {
        if let Some((ref inst, ref adapter)) = self.wgpu_context {
            ui.set_wgpu_context(inst.clone(), adapter.clone());
        }
        if let Some(view) = self.extracted_badass_rank_view.clone() {
            let _ = ui.set_badass_rank_view(view);
        }
        if let Some(effective) = self.adapter_device_type {
            ui.set_integrated_gpu(is_integrated_or_cpu_device(effective));
        }
        self.active_status_tab = ui.active_status_tab();
        self.ui = Some(ui);
        self
    }

    /// Read-only access to the attached [`WindowedUiLayer`], if any.
    pub fn ui(&self) -> Option<&WindowedUiLayer> {
        self.ui.as_ref()
    }

    /// Mutable access to the attached [`WindowedUiLayer`], if any.
    pub fn ui_mut(&mut self) -> Option<&mut WindowedUiLayer> {
        self.ui.as_mut()
    }

    /// True when the active `UI_StatusMenu` tab is `Inventory` and 3D weapon thumbnails, `[F]` Inspect,
    /// and the 3rd-person Maya backdrop are allowed to render (`false` on `Skills`, `Map`, `MissionLog`,
    /// `BadassRank`; lane A6).
    pub fn wants_inventory_3d_overlay(&self) -> bool {
        self.ui.as_ref().map_or(
            self.active_status_tab.is_inventory(),
            WindowedUiLayer::wants_inventory_3d_overlay,
        )
    }

    /// Attaches ambient level particle emitters + sunlit dust motes rendered in the HDR VFX pass (lane VP5).
    pub fn with_ambient_vfx(mut self, ambient_vfx: AmbientVfxState) -> PlayDrawer {
        self.ambient_vfx = Some(ambient_vfx);
        self
    }

    /// Spawns cooked UE3 Cascade [`ow_assets::particle::ParticleSystemTemplate`] placements into
    /// this drawer's live [`VfxState`] so real cooked emitters simulate and render in the HDR VFX
    /// pass (`UNVERIFIED`).
    pub fn with_cooked_particles(
        mut self,
        systems: &[(ow_assets::particle::ParticleSystemTemplate, [f32; 3])],
    ) -> PlayDrawer {
        for (tpl, origin) in systems {
            let _ = self.vfx_state.spawn_cooked_particle_system(tpl, *origin);
        }
        self
    }

    /// Spawns one cooked Cascade [`ow_assets::particle::ParticleSystemTemplate`] at `origin_uu`
    /// inside this drawer's live [`VfxState`].
    pub fn spawn_cooked_particle_system(
        &mut self,
        template: &ow_assets::particle::ParticleSystemTemplate,
        origin_uu: [f32; 3],
    ) -> usize {
        self.vfx_state.spawn_cooked_particle_system(template, origin_uu)
    }

    /// Attached ambient VFX state, if any (lane VP5).
    pub fn ambient_vfx(&self) -> Option<&AmbientVfxState> {
        self.ambient_vfx.as_ref()
    }

    /// Attaches a live-play [`PlayAudioBridge`] driven from [`PlayDrawer::snapshot`] (lane A3).
    pub fn with_audio(mut self, mut audio: PlayAudioBridge) -> PlayDrawer {
        if self.last_applied_options_rev > 0 {
            audio.apply_user_options(&self.user_options);
        }
        if let Some(placements) = self.pending_ambient_sounds.take() {
            audio.set_ambient_sound_placements(placements);
        }
        if let Some(soundscape) = self.pending_soundscape.take() {
            let non_empty = !soundscape.replicated_ambient_sounds.is_empty()
                || !soundscape.sound_volumes.is_empty();
            audio.set_soundscape(soundscape);
            if non_empty {
                let _ = audio.stop_ambience();
                self.soundscape_active = true;
            } else {
                self.soundscape_active = false;
            }
        }
        self.report.borrow_mut().audio = Some(audio.stats());
        self.audio = Some(audio);
        self
    }

    /// Pre-loads a cooked map soundscape (`WillowReplicatedAmbientSound` + `WwiseSoundVolume`)
    /// onto `PlayDrawer`, stopping legacy `GlacialAmbience` whenever the soundscape is non-empty
    /// so `Ak_Play_Amb_Map_Glacial_Wind_Blizzard` never doubles up (Wave A2-1; **UNVERIFIED**).
    pub fn with_soundscape(
        mut self,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    ) -> PlayDrawer {
        self.set_soundscape(soundscape);
        self
    }

    /// Installs or replaces the cooked map soundscape (`WillowReplicatedAmbientSound` +
    /// `WwiseSoundVolume`) on `self.audio`, stopping legacy `GlacialAmbience` when non-empty
    /// (Wave A2-1; **UNVERIFIED**).
    pub fn set_soundscape(
        &mut self,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    ) {
        let non_empty = !soundscape.replicated_ambient_sounds.is_empty()
            || !soundscape.sound_volumes.is_empty();
        self.soundscape_active = non_empty;
        if let Some(audio) = self.audio.as_mut() {
            audio.set_soundscape(soundscape);
            if non_empty {
                let _ = audio.stop_ambience();
            }
        } else {
            self.pending_soundscape = Some(soundscape);
        }
    }

    /// Returns `true` when a non-empty cooked map soundscape is active (suppressing legacy `GlacialAmbience`).
    pub fn is_soundscape_active(&self) -> bool {
        self.soundscape_active
    }

    /// Attaches a placement-bearing [`ow_assets::scene::Scene`] for dynamic actor visibility
    /// registration (`register_dynamic_actors_from_scene`) and exact UPK path lookup (Wave A2-1).
    pub fn with_dynamic_actor_scene(mut self, scene: ow_assets::scene::Scene) -> PlayDrawer {
        let _ = self.register_dynamic_actors_from_scene(scene);
        self
    }

    /// Registers dynamic actors from `scene` onto `self.renderer` (if attached) and resets them to
    /// their `initially_hidden` states, replaying any queued visibility overrides (Wave A2-1).
    pub fn register_dynamic_actors_from_scene(
        &mut self,
        scene: ow_assets::scene::Scene,
    ) -> usize {
        self.dynamic_actors_scene = Some(scene);
        let mut registered = 0usize;
        if let (Some(renderer), Some(sc)) =
            (self.renderer.as_mut(), self.dynamic_actors_scene.as_ref())
        {
            registered = renderer.register_dynamic_actors_from_scene(sc);
            renderer.reset_actor_visibility();
            for (path, visible) in &self.replay_visibility_overrides {
                let _ = resolve_and_apply_actor_visibility(renderer, Some(sc), path, *visible);
            }
        }
        registered
    }

    /// Applies `(actor_path, visible)` overrides through `scene.find_placements_for_actor` onto
    /// `self.renderer` (buffering them if the renderer is not attached yet; Wave A2-1).
    pub fn apply_visibility_overrides(&mut self, overrides: &[(String, bool)]) -> usize {
        let mut applied = 0usize;
        for (path, visible) in overrides {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                continue;
            }
            if self.replay_visibility_overrides.len() < MAX_DRAWER_VISIBILITY_QUEUE
                || self.replay_visibility_overrides.contains_key(trimmed)
            {
                self.replay_visibility_overrides
                    .insert(trimmed.to_string(), *visible);
            }
            if let Some(renderer) = self.renderer.as_mut() {
                if resolve_and_apply_actor_visibility(
                    renderer,
                    self.dynamic_actors_scene.as_ref(),
                    trimmed,
                    *visible,
                ) {
                    applied += 1;
                }
            } else {
                if self.pending_visibility_overrides.len() >= MAX_DRAWER_VISIBILITY_QUEUE {
                    self.pending_visibility_overrides.remove(0);
                }
                self.pending_visibility_overrides
                    .push((trimmed.to_string(), *visible));
            }
        }
        applied
    }

    /// Resets all registered dynamic actors back to their `initially_hidden` visibility state
    /// and clears queued/replayed visibility overrides (Wave A2-1).
    pub fn reset_actor_visibility(&mut self) {
        self.pending_visibility_overrides.clear();
        self.replay_visibility_overrides.clear();
        self.pending_visibility_reset = false;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.reset_actor_visibility();
        }
    }

    /// Pre-loads decoded cooked `Glacial_P.upk` Cascade SubUV weather textures for upload into
    /// `VfxRenderer` during [`Self::attach`] (Wave A2-1).
    pub fn with_cooked_weather_textures(
        mut self,
        textures: crate::ambient_vfx::CookedGlacialWeatherTextures,
    ) -> PlayDrawer {
        self.pending_weather_textures = Some(textures);
        self
    }

    /// Mutable access to [`StoryActorLayer`] (for tests or LookAt control registration).
    pub fn story_actors_mut(&mut self) -> &mut crate::story_actors::StoryActorLayer {
        &mut self.story_actors
    }

    /// Registers cooked `WillowSkelControl_LookAtActor` specs on `archetype` (also retained so
    /// asynchronous story-cast loads apply them automatically on completion; Wave A2-1).
    pub fn register_archetype_look_at_controls(
        &mut self,
        archetype: ow_assets::story_cast::StoryActorArchetype,
        controls: Vec<crate::anim::tree::data::SkelControlLookAtSpec>,
    ) -> bool {
        if controls.is_empty() {
            return false;
        }
        let applied = self
            .story_actors
            .set_archetype_look_at_controls(archetype, controls.clone());
        if let Some((_, existing)) = self
            .pending_archetype_look_at_controls
            .iter_mut()
            .find(|(arch, _)| *arch == archetype)
        {
            *existing = controls;
        } else {
            self.pending_archetype_look_at_controls
                .push((archetype, controls));
        }
        applied
    }

    pub(super) fn apply_pending_archetype_look_at_controls(&mut self) {
        for (archetype, controls) in &self.pending_archetype_look_at_controls {
            let _ = self
                .story_actors
                .set_archetype_look_at_controls(*archetype, controls.clone());
        }
        self.last_story_cast_archetype_count = self.story_actors.loaded_archetype_count();
    }

    /// Drains edge-triggered cooked `AnimNotify_AkEvent` foley events from [`StoryActorLayer`]
    /// (bounded per frame) and dispatches them spatially onto `AudioBus::Sfx`, skipping VO-prefixed
    /// events (`ak_play_vo*` / `vo_*` / `play_vo*`), suppressing Claptrap's repeating
    /// `Ak_Play_Claptrap_Run_Short_*` notifies (case-insensitive), and enforcing a minimum per-actor
    /// cooldown on rapid servo/pneumatic notifies across looping idle/wave wraps
    /// (Wave A2-1 / Wave 4B; **UNVERIFIED**).
    pub fn drain_and_dispatch_story_anim_notifies(&mut self) -> usize {
        let events = self.story_actors.take_anim_notify_audio_events();
        if events.is_empty() {
            return 0;
        }
        let listener = self.view.map(|view| {
            let [fwd, right, _] = rotator_axes(view.rotation);
            crate::audio::SpatialAudioListener {
                eye: [
                    f64::from(view.eye[0]),
                    f64::from(view.eye[1]),
                    f64::from(view.eye[2]),
                ],
                forward: fwd,
                right,
            }
        });
        let now_sec = self.vfx_sim_time.as_secs_f32();
        let mut dispatched = 0usize;
        for ev in events.into_iter().take(MAX_ANIM_NOTIFY_DISPATCH_PER_FRAME) {
            let event_name = ev.event_name.trim();
            if event_name.is_empty() {
                continue;
            }
            if crate::audio::is_vo_event_name(event_name) {
                self.anim_notify_vo_suppressed = self.anim_notify_vo_suppressed.saturating_add(1);
                continue;
            }
            let event_lower = event_name.to_ascii_lowercase();
            // Suppress Claptrap repeating `Ak_Play_Claptrap_Run_Short_*` notifies (e.g.
            // `Run_Short_point5`) that cause rhythmic noise bursts on looping clips (`UNVERIFIED`).
            if event_lower.contains("claptrap_run_short") {
                continue;
            }
            let is_servo_notify = event_lower.contains("ct_servo")
                || event_lower.contains("claptrap_pneumatic")
                || event_lower.contains("claptrap_flaps")
                || event_lower.contains("ct_shoulder");
            if is_servo_notify {
                let key = (ev.actor_id.trim().to_ascii_lowercase(), event_lower);
                if let Some(&last_sec) = self.anim_notify_servo_last_sec.get(&key)
                    && now_sec >= last_sec
                    && (now_sec - last_sec) < ANIM_NOTIFY_SERVO_COOLDOWN_SEC
                {
                    continue;
                }
                if self.anim_notify_servo_last_sec.len() >= MAX_ANIM_NOTIFY_COOLDOWN_KEYS
                    && !self.anim_notify_servo_last_sec.contains_key(&key)
                {
                    self.anim_notify_servo_last_sec.clear();
                }
                self.anim_notify_servo_last_sec.insert(key, now_sec);
            }
            if !ev.position_uu.iter().all(|c| c.is_finite()) {
                continue;
            }
            let Some(audio) = self.audio.as_mut() else {
                continue;
            };
            let (gain, pan) = if crate::audio::is_cinematic_2d_event_name(event_name) {
                (ANIM_NOTIFY_FOLEY_GAIN, 0.0)
            } else if let Some(ref l) = listener {
                let ref_dist =
                    crate::audio::DEFAULT_SPATIAL_REF_DISTANCE_UU.min(ANIM_NOTIFY_FOLEY_MAX_DIST_UU * 0.25);
                crate::audio::compute_spatial_gain_pan(
                    l,
                    [
                        f64::from(ev.position_uu[0]),
                        f64::from(ev.position_uu[1]),
                        f64::from(ev.position_uu[2]),
                    ],
                    ANIM_NOTIFY_FOLEY_GAIN,
                    ref_dist,
                    ANIM_NOTIFY_FOLEY_MAX_DIST_UU,
                )
            } else {
                (ANIM_NOTIFY_FOLEY_GAIN, 0.0)
            };
            if gain <= 1e-4 {
                continue;
            }
            let played = audio.engine_mut().play_event_panned_on_bus_with_switches(
                event_name,
                &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                gain,
                pan,
                crate::audio::AudioBus::Sfx,
            );
            if played || audio.engine().store().is_none() {
                dispatched += 1;
                self.anim_notify_foley_dispatched =
                    self.anim_notify_foley_dispatched.saturating_add(1);
            }
        }
        dispatched
    }

    /// Returns `(foley_dispatched, vo_suppressed)` diagnostic counts from `AnimNotify_AkEvent` dispatch.
    pub fn anim_notify_dispatch_counts(&self) -> (u64, u64) {
        (self.anim_notify_foley_dispatched, self.anim_notify_vo_suppressed)
    }

    /// Returns the most recently resolved render [`ViewPose`] after wake-up / Matinee camera
    /// offsets (diagnostic helper for headless tests; **UNVERIFIED**).
    pub fn last_view(&self) -> Option<ViewPose> {
        self.view
    }

    /// Read-only access to the attached [`SceneRenderer`], if any.
    pub fn renderer(&self) -> Option<&SceneRenderer> {
        self.renderer.as_ref()
    }

    /// Read-only access to the attached [`VfxRenderer`], if any.
    pub fn vfx_renderer(&self) -> Option<&VfxRenderer> {
        self.vfx_renderer.as_ref()
    }

    /// Read-only access to the attached [`BspRenderer`], if any (Wave 9C `#1334`).
    pub fn bsp_renderer(&self) -> Option<&BspRenderer> {
        self.bsp_renderer.as_ref()
    }

    /// Read-only access to live 3D [`VfxState`] (snow footprints, shell casings, barrel smoke,
    /// tracers, decals; Wave 9C `#1340`).
    pub fn vfx_state(&self) -> &VfxState {
        &self.vfx_state
    }

    /// Sets or clears an explicit [`crate::down::ElementalScreenFxState`] override for headless
    /// testing or direct external wiring (Wave 9C `#1336`; **UNVERIFIED**).
    pub fn set_elemental_screen_fx_override(
        &mut self,
        state: Option<crate::down::ElementalScreenFxState>,
    ) {
        with_drawer_wave9c_state(&self.report, |s| {
            s.elemental_fx_override = state.map(crate::down::ElementalScreenFxState::sanitized);
        });
    }

    /// Builds the live sanitized [`crate::down::ElementalScreenFxState`] combining bridged player
    /// elemental afflictions (`Fire`, `Shock`, `Corrosive`, `Slag`) with Maya's active Phaselock
    /// Siren radial edge pulse and monotonic `world_time_sec` (Wave 9C `#1336`; **UNVERIFIED**).
    pub fn build_elemental_screen_fx_state(&self) -> crate::down::ElementalScreenFxState {
        if self.down_phase != DownPhase::Alive {
            return crate::down::ElementalScreenFxState::inactive();
        }
        let world_time_sec = self.vfx_sim_time.as_secs_f32();
        let mut state = read_drawer_wave9c_state(&self.report, |s| {
            s.and_then(|st| st.elemental_fx_override)
        })
        .or_else(|| {
            self.action_bridge
                .as_ref()
                .and_then(super::world_impl_a::read_bridged_elemental_screen_fx)
        })
        .unwrap_or_else(crate::down::ElementalScreenFxState::inactive);

        // Merge live Maya Phaselock edge pulse from snapshot/VFX state whenever not already active
        // in the bridged state so standalone drawers & direct snapshots animate Siren shimmer cleanly.
        if !state.phaselock.is_active() {
            let phaselock_frac = self
                .vfx_state
                .phaselock_orb()
                .and_then(|orb| {
                    (orb.remaining.is_finite() && orb.remaining > 0.0).then(|| {
                        if orb.duration.is_finite() && orb.duration > 1e-4 {
                            (orb.remaining / orb.duration).clamp(0.0, 1.0)
                        } else {
                            1.0
                        }
                    })
                })
                .or_else(|| {
                    self.hud_skill_class.as_ref().and_then(|cls| {
                        (cls.class_icon == crate::hud_movie::HudVaultHunterIcon::Siren)
                            .then_some(cls.action_skill_active_frac)
                            .flatten()
                            .filter(|f| f.is_finite() && *f > 0.0)
                    })
                })
                .or_else(|| {
                    self.loadout_hud.as_ref().and_then(|lh| {
                        lh.phaselock
                            .active_target
                            .is_some()
                            .then_some(1.0_f32)
                    })
                })
                .or_else(|| {
                    self.hud.as_ref().and_then(|h| {
                        h.phaselock
                            .as_ref()
                            .filter(|p| p.active_target.is_some())
                            .map(|_| 1.0_f32)
                    })
                });
            if let Some(rem_frac) = phaselock_frac {
                let phase_cycle = if world_time_sec.is_finite() {
                    (f64::from(world_time_sec) * f64::from(crate::down::PHASELOCK_PULSE_HZ))
                        .rem_euclid(1.0) as f32
                } else {
                    0.0
                };
                // Smooth Siren intensity floor (UNVERIFIED host calibration).
                let intensity = (0.45 + 0.55 * rem_frac.clamp(0.0, 1.0)).clamp(0.35, 1.0);
                state = state.with_phaselock(intensity, rem_frac, phase_cycle);
            }
        }
        state.with_time_sec(world_time_sec).sanitized()
    }

    /// Pushes live animated elemental affliction edge FX and Maya's Phaselock Siren radial edge
    /// shimmer into `overlay` when active and alive (`Wave 9C #1336`; **UNVERIFIED**).
    pub fn push_live_elemental_screen_fx(
        &self,
        overlay: &mut OverlayRenderer,
        viewport: (u32, u32),
    ) -> bool {
        let state = self.build_elemental_screen_fx_state();
        if !state.is_active() {
            return false;
        }
        overlay.push_elemental_screen_fx(viewport, &state);
        true
    }

    /// Records a single alternating left/right snow footprint at `(foot_pos, yaw_rad)` onto
    /// `self.vfx_state`, returning `Some(is_left)` if spawned (Wave 9C `#1340`; **UNVERIFIED**).
    pub fn record_player_snow_footstep(
        &mut self,
        foot_pos: [f32; 3],
        yaw_rad: f32,
    ) -> Option<bool> {
        let is_left = with_drawer_wave9c_state(&self.report, |s| {
            let cur = s.next_snow_footprint_is_left;
            s.next_snow_footprint_is_left = !cur;
            cur
        });
        if self.vfx_state.spawn_snow_footprint(foot_pos, yaw_rad, is_left) {
            Some(is_left)
        } else {
            None
        }
    }

    /// Tracks live player walking/sprinting strides on [`crate::audio::FootstepSurface::Snow`] and
    /// spawns alternating L/R snow boot footprints via [`VfxState::spawn_snow_footprint`] (Wave 9C
    /// `#1340`; **UNVERIFIED** host stride spacing).
    pub fn step_live_player_snow_footprints(
        &mut self,
        snapshot: &Snapshot,
        dt_sec: f32,
    ) -> Option<bool> {
        // Wave 37: advance live indoor/outdoor First-Hour acoustic zone & smooth reverb/occlusion
        // transition on every snapshot frame (**UNVERIFIED** host DSP tuning).
        let _ = self.step_live_acoustic_zone(snapshot, dt_sec);
        let Some(view) = snapshot.view.or(self.view) else {
            return None;
        };
        let paused_or_inactive = snapshot.down_phase != DownPhase::Alive
            || view.fly
            || snapshot.pause_menu.is_some()
            || snapshot.front_end_menu.is_some()
            || snapshot.driving_vehicle_hud.is_some()
            || !view.eye.iter().all(|c| c.is_finite());
        if paused_or_inactive {
            with_drawer_wave9c_state(&self.report, |s| {
                s.last_foot_eye = None;
                s.snow_stride_accum_uu = 0.0;
            });
            return None;
        }
        let stride_uu = if snapshot.player_sprinting {
            SNOW_FOOTPRINT_STRIDE_SPRINT_UU
        } else {
            SNOW_FOOTPRINT_STRIDE_WALK_UU
        };
        let on_snow = snapshot.footstep_surface == crate::audio::FootstepSurface::Snow;
        let maybe_foot = with_drawer_wave9c_state(&self.report, |s| {
            let prev = s.last_foot_eye.replace(view.eye);
            if !on_snow {
                s.snow_stride_accum_uu = 0.0;
                return None;
            }
            let prev = prev?;
            let dx = view.eye[0] - prev[0];
            let dy = view.eye[1] - prev[1];
            let dz = view.eye[2] - prev[2];
            let horiz = ow_core::num::sqrt_f64(
                f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy),
            ) as f32;
            let airborne = dz.abs() > 60.0
                || (dt_sec.is_finite() && dt_sec > 1e-4 && (dz.abs() / dt_sec) > 85.0);
            if !horiz.is_finite() || horiz > SNOW_FOOTPRINT_TELEPORT_GUARD_UU || airborne {
                s.snow_stride_accum_uu = 0.0;
                return None;
            }
            s.snow_stride_accum_uu += horiz;
            if s.snow_stride_accum_uu >= stride_uu {
                s.snow_stride_accum_uu = (s.snow_stride_accum_uu - stride_uu).min(stride_uu);
                let is_left = s.next_snow_footprint_is_left;
                s.next_snow_footprint_is_left = !is_left;
                let eye_h = if snapshot.down_camera.eye_height_uu.is_finite()
                    && snapshot.down_camera.eye_height_uu > 0.0
                {
                    snapshot.down_camera.eye_height_uu as f32
                } else {
                    crate::down::STANDING_EYE_HEIGHT as f32
                };
                let foot_z = view.eye[2]
                    - (super::draw_world::PLAYER_CAPSULE_HALF_HEIGHT_UU as f32 + eye_h)
                    + 1.5;
                let yaw_rad =
                    (f64::from(view.rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                Some(([view.eye[0], view.eye[1], foot_z], yaw_rad, is_left))
            } else {
                None
            }
        });
        if let Some((foot_pos, yaw_rad, is_left)) = maybe_foot
            && self.vfx_state.spawn_snow_footprint(foot_pos, yaw_rad, is_left)
        {
            return Some(is_left);
        }
        None
    }

    /// Spawns live brass/hull shell casings from [`LoadoutVisuals::eject_socket_world_position`]
    /// (with safe camera-space fallback) and sustained-burst barrel heat smoke via
    /// [`VfxState::spawn_barrel_heat_smoke`] on player shots (Wave 9C `#1340`; **UNVERIFIED**).
    pub fn step_live_weapon_casing_and_heat_vfx(
        &mut self,
        snapshot: &Snapshot,
        active_muzzle: Option<[f32; 3]>,
        dt_sec: f32,
    ) -> (bool, bool) {
        let clamped_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let shot_fired = snapshot.shot.is_some_and(|s| s.this_frame) || !snapshot.shot_vfx.is_empty();
        if !shot_fired {
            if clamped_dt > 0.0 {
                with_drawer_wave9c_state(&self.report, |s| {
                    s.barrel_heat = (s.barrel_heat - BARREL_HEAT_DECAY_PER_SEC * clamped_dt).max(0.0);
                });
            }
            return (false, false);
        }
        let Some(view) = self.view else {
            return (false, false);
        };
        if !view.eye.iter().all(|c| c.is_finite()) {
            return (false, false);
        }
        let [fwd, right, up] = rotator_axes(view.rotation);
        let forward_dir = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        let family = snapshot
            .shot_vfx
            .first()
            .map(|ev| ev.weapon_family)
            .or_else(|| snapshot.loadout_hud.as_ref().map(|h| h.weapon_family))
            .or_else(|| self.weapons.as_ref().map(LoadoutVisuals::active_family))
            .unwrap_or(WeaponFamily::Pistol);
        let eject_pos = self
            .weapons
            .as_ref()
            .and_then(|w| w.eject_socket_world_position(&view))
            .unwrap_or_else(|| {
                [
                    view.eye[0] + (fwd[0] * 30.0 + right[0] * 13.5 - up[0] * 8.0) as f32,
                    view.eye[1] + (fwd[1] * 30.0 + right[1] * 13.5 - up[1] * 8.0) as f32,
                    view.eye[2] + (fwd[2] * 30.0 + right[2] * 13.5 - up[2] * 8.0) as f32,
                ]
            });
        let muzzle_pos = active_muzzle.unwrap_or_else(|| {
            [
                view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
            ]
        });
        let casing_ok = self
            .vfx_state
            .spawn_shell_casing(eject_pos, forward_dir, family);
        let heat_step = match family {
            WeaponFamily::Smg | WeaponFamily::AssaultRifle => 0.20_f32,
            WeaponFamily::Pistol | WeaponFamily::Shotgun => 0.24_f32,
            WeaponFamily::SniperRifle | WeaponFamily::Launcher => 0.30_f32,
        };
        let heat_after = with_drawer_wave9c_state(&self.report, |s| {
            let cooled = (s.barrel_heat - BARREL_HEAT_DECAY_PER_SEC * clamped_dt).max(0.0);
            s.barrel_heat = (cooled + heat_step).clamp(0.0, 1.0);
            s.barrel_heat
        });
        let smoke_ok = if heat_after >= BARREL_HEAT_SMOKE_THRESHOLD {
            let intensity = ((heat_after - 0.30) / 0.70).clamp(0.15, 1.0);
            self.vfx_state
                .spawn_barrel_heat_smoke(muzzle_pos, forward_dir, intensity)
        } else {
            false
        };
        (casing_ok, smoke_ok)
    }

    /// Pre-loads 3D `AkAmbientSound` placements into `PlayAudioBridge`'s spatial ambient loop manager.
    pub fn with_ambient_sound_placements(
        mut self,
        placements: Vec<ow_assets::scene::AmbientSoundPlacement>,
    ) -> PlayDrawer {
        if let Some(audio) = self.audio.as_mut() {
            audio.set_ambient_sound_placements(placements);
        } else {
            self.pending_ambient_sounds = Some(placements);
        }
        self
    }

    /// Attaches a custom background [`AsyncWeaponVisualWorker`] (used by tests or custom loaders).
    pub fn with_async_weapon_worker(mut self, worker: AsyncWeaponVisualWorker) -> PlayDrawer {
        self.async_weapon_worker = Some(worker);
        self
    }

    /// Read-only access to the attached [`WorldSkeletalPropLayer`].
    pub fn world_skeletal_props(&self) -> &WorldSkeletalPropLayer {
        &self.world_skeletal_props
    }

    /// Number of cooked 3D story actor archetypes currently loaded into [`StoryActorLayer`].
    pub fn story_cast_loaded_count(&self) -> usize {
        self.story_actors.loaded_archetype_count()
    }

    /// Read-only access to the latest 3D `ClaptrapEye` pickup pose synced from `Snapshot`.
    pub fn claptrap_eye_pickup_pose(&self) -> Option<([f32; 3], f32)> {
        self.claptrap_eye_pickup_pose
    }

    /// Read-only access to the latest active `ThrownRockVisualSample` boulders queued for 3D rendering.
    pub fn pending_thrown_rocks(&self) -> &[crate::projectiles::ThrownRockVisualSample] {
        &self.pending_thrown_rocks
    }

    /// Read-only access to the active [`PlayAudioBridge`], if attached.
    pub fn audio(&self) -> Option<&PlayAudioBridge> {
        self.audio.as_ref()
    }

    /// Mutable access to the active [`PlayAudioBridge`], if attached.
    pub fn audio_mut(&mut self) -> Option<&mut PlayAudioBridge> {
        self.audio.as_mut()
    }

    /// Stops all map-scoped music and ambient bed loops cleanly via [`AudioEngine::stop_map_audio`]
    /// so transitioning out of a map never leaves overlapping beds playing (Wave 2; **UNVERIFIED**).
    pub fn stop_map_audio(&mut self) {
        self.last_music_map = None;
        self.soundscape_active = false;
        self.pending_soundscape = None;
        self.reset_live_acoustic_state();
        if let Some(audio) = self.audio.as_mut() {
            audio.engine_mut().stop_map_audio();
        }
    }

    /// Clears transient per-map boss, cannon-shell, menu-hover/options, and VFX tracking state so
    /// switching maps or returning to `Menumap` never leaves stale overlays, boss shells, or stuck
    /// menu sub-tabs behind (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    fn clear_transient_map_presentation_state(&mut self, entering_front_end: bool) {
        self.pause_options_open = false;
        self.pause_options_menu = None;
        self.front_end_options_menu = None;
        self.menumap_orbit_dragging = false;
        self.menumap_drag_last_pos = None;
        self.last_cursor_physical_pos = None;
        self.inventory_pointer.reset();
        self.active_cannon_shells.clear();
        self.seen_cannon_shell_ids.clear();
        self.pending_cannon_shells.clear();
        self.pending_grenade_warnings.clear();
        self.pending_thrown_rocks.clear();
        self.hammerlock_eye_fix_dispatched = false;
        self.flynt_fire_wave_cooldown_sec = 0.0;
        self.last_dispatched_boss_sfx_events.clear();
        self.played_eye_rip_cinematic_events.clear();
        self.opened_container_vfx_ids.clear();
        self.anim_notify_servo_last_sec.clear();
        self.world_discovery_timer = None;
        self.last_ambient_cam_pos = None;
        self.live_hud_warning_state = LiveHudWarningState::default();
        if entering_front_end {
            if let Some(ref mut fe) = self.front_end_menu {
                fe.reset_for_main_menu(fe.has_saved_session);
            }
        } else {
            self.front_end_menu = None;
        }
    }

    /// Cleanly resets `PlayDrawer`, optional [`crate::pause_movie::PauseMovieState`], optional
    /// [`crate::char_select_movie::CharacterSelectStage`], and [`FrontEndMenuState`] across a map
    /// transition (e.g. `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P` or back to
    /// `Menumap`), clearing stale transient VFX/boss/menu/visibility state while preserving
    /// persistent user options (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn reset_for_map_transition(
        &mut self,
        target_map_name: &str,
        pause_movie: Option<&mut crate::pause_movie::PauseMovieState>,
        char_select: Option<&mut crate::char_select_movie::CharacterSelectStage>,
        has_saved_session: bool,
    ) -> (bool, bool) {
        let clean = target_map_name.trim();
        let effective_map = if clean.is_empty() {
            self.map_name.clone()
        } else {
            clean.to_string()
        };
        let entering_front_end = is_front_end_menu_map(&effective_map);
        if let Some(pm) = pause_movie {
            pm.reset_for_map_transition(effective_map.as_str());
        }
        if let Some(cs) = char_select {
            cs.reset_for_new_game();
        }
        self.pause_menu = None;
        self.fast_travel_menu = None;
        self.vendor_ui = None;
        self.inventory_ui = None;
        self.boss_intro_card = None;
        self.world_discovery = None;
        self.echo_caller = None;
        self.mission_fanfare = None;
        self.dialog_subtitle = None;
        self.audio_saw_story_dialog = false;
        self.vfx_state = VfxState::new();
        self.transient_lights = TransientLightPool::new();
        self.render_interp = RenderFrameInterpolator::new();
        self.reset_wave32_camera_state();
        self.reset_live_acoustic_state();
        self.clear_transient_map_presentation_state(entering_front_end);
        if entering_front_end {
            match self.front_end_menu.as_mut() {
                Some(fe) => fe.reset_for_main_menu(has_saved_session),
                None => {
                    let mut fe = FrontEndMenuState::new(has_saved_session);
                    fe.reset_for_main_menu(has_saved_session);
                    self.front_end_menu = Some(fe);
                }
            }
        }
        self.reset_actor_visibility();
        if clean.is_empty() {
            self.stop_map_audio();
            (false, false)
        } else {
            self.switch_map_audio(clean)
        }
    }

    /// Cleanly resets `PlayDrawer` and Front-End / Pause / Character Select menu states when
    /// returning to the Main Menu (`Menumap`) from gameplay or cancelling Character Select
    /// (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn reset_for_front_end_return(
        &mut self,
        pause_movie: Option<&mut crate::pause_movie::PauseMovieState>,
        char_select: Option<&mut crate::char_select_movie::CharacterSelectStage>,
        has_saved_session: bool,
    ) {
        let _ = self.reset_for_map_transition(
            crate::pause_movie::DEFAULT_LIVE_PLAY_MAP_NAME,
            pause_movie,
            char_select,
            has_saved_session,
        );
    }

    /// Switches map audio (`stop_map_audio` + `switch_map_music`), camera-local weather preset, and
    /// transient per-map presentation state cleanly across `Glacial_P` -> `SouthernShelf_P` ->
    /// `Ice_P` -> `Sanctuary_P` (or back to `Menumap`) with zero overlapping music beds or stale
    /// boss/menu state (Wave 2 / Wave 6; **UNVERIFIED** host tuning).
    pub fn switch_map_audio(&mut self, map_name: &str) -> (bool, bool) {
        let clean = map_name.trim();
        if clean.is_empty() {
            return (false, false);
        }
        self.map_name = clean.to_string();
        self.soundscape_active = false;
        self.pending_soundscape = None;
        self.pending_ambient_sounds = None;
        self.reset_live_acoustic_state();
        self.clear_transient_map_presentation_state(is_front_end_menu_map(clean));
        let preset = crate::ambient_vfx::AmbientWeatherPreset::for_map(clean);
        let palette = crate::ambient_vfx::AmbientBiomePalette::for_map(clean);
        if let Some(ambient) = self.ambient_vfx.take() {
            self.ambient_vfx = Some(
                ambient
                    .with_weather_preset(preset)
                    .with_biome_palette(palette),
            );
        }
        let Some(audio) = self.audio.as_mut() else {
            self.last_music_map = Some(clean.to_string());
            return (false, false);
        };
        if is_front_end_menu_map(clean) {
            audio.engine_mut().stop_map_audio();
            self.last_music_map = Some(clean.to_string());
            return (false, false);
        }
        let started = audio.engine_mut().switch_map_music(clean, 0.35, 0.45);
        self.last_music_map = Some(clean.to_string());
        self.report.borrow_mut().audio = Some(audio.stats());
        started
    }

    /// Builds the live [`crate::hud_movie::VehicleHudState`] when seated in a vehicle, preferring
    /// rich bridged state (turret heat, seat role) and falling back to `driving_vehicle_hud`,
    /// highlighting critical eject warning pulse when active (`UNVERIFIED`).
    pub fn build_live_vehicle_hud_state(&self) -> Option<crate::hud_movie::VehicleHudState> {
        let mut hud = resolve_live_vehicle_hud_state(
            self.bridged_vehicle_hud.as_ref(),
            self.driving_vehicle_hud.as_ref(),
        )?;
        if let Some(telem) = self.active_vehicle_damage_telemetry()
            && telem.eject_warning_active
            && telem.eject_warning_pulse_01.is_finite()
            && telem.eject_warning_pulse_01 > 0.5
        {
            hud.exit_prompt = "[E] EJECT NOW!".to_string();
        }
        Some(hud)
    }

    /// Builds the live [`crate::hud_movie::Bl2HudState`] from the most recent snapshot including
    /// [`crate::hud_movie::Bl2HudState::with_vehicle`] when driving an Outrunner, live weapon
    /// [`crate::weapon::ReticleFeedbackState`] via [`crate::hud_movie::Bl2HudState::apply_reticle_feedback`],
    /// and mirrored live [`crate::hud_movie::HudToastQueue`] (`UNVERIFIED`).
    pub fn build_live_bl2_hud_state(&self) -> crate::hud_movie::Bl2HudState {
        let reticle = self.last_reticle_feedback();
        let mut st = super::super::ui_layer::build_bl2_hud_state_from_snapshot_with_reticle(
            self.hud.as_ref(),
            self.loadout_hud.as_ref(),
            self.mission_tracker.as_ref(),
            self.down_phase,
            self.ffyl_remaining_ratio,
            self.second_wind_active,
            self.status_toast.as_deref(),
            self.injured_tip.as_deref(),
            self.interact_prompt.as_deref(),
            reticle.as_ref(),
        )
        .with_vehicle(self.build_live_vehicle_hud_state());
        if let Some((cur, max)) = self.grenade_counts {
            st.grenades = cur.min(max);
            st.grenades_max = max;
        }
        st.level_up_count = self.level_up_count;
        st.hud_booted = self.hud_booted;
        if let Some(toasts) = self.cloned_mirrored_hud_toasts() {
            st.hud_toasts = toasts;
        }
        st
    }

    fn with_wave13_drawer_mut<R>(&self, f: impl FnOnce(&mut DrawerWave13Entry) -> R) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE13_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.report));
            if needs_fresh {
                guard.insert(key, DrawerWave13Entry::new(&self.report));
            }
            let entry = guard
                .entry(key)
                .or_insert_with(|| DrawerWave13Entry::new(&self.report));
            f(entry)
        })
    }

    fn with_wave13_drawer_ref<R>(&self, f: impl FnOnce(Option<&DrawerWave13Entry>) -> R) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE13_DRAWER_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.report));
            f(live)
        })
    }

    fn cloned_mirrored_hud_toasts(&self) -> Option<crate::hud_movie::HudToastQueue> {
        self.with_wave13_drawer_ref(|entry| {
            entry
                .filter(|e| !e.mirrored_hud_toasts.is_empty())
                .map(|e| e.mirrored_hud_toasts.clone())
        })
    }

    /// Ingests one Wave 13 bridge frame from [`PlayWorld::step`] into this drawer: dispatches
    /// riot-shield / Tesla / MIRV / Bouncing Betty VFX into `self.vfx_state`, forwards rising-edge
    /// deduplicated HUD toasts into [`WindowedUiLayer`] / [`crate::hud_movie::Bl2HudDriver`], and
    /// caches live hitmarker kind, reticle feedback, and vehicle damage telemetry (**UNVERIFIED**).
    pub(super) fn ingest_wave13_bridge_frame(
        &mut self,
        frame: super::super::world_impl_b::Wave13BridgeFrame,
    ) {
        let (riot, tesla, mirv, betty) =
            super::draw_world::dispatch_wave13_vfx_events(&mut self.vfx_state, &frame.vfx_events);
        let mut to_push_ui: Vec<(crate::hud_movie::HudToastKind, String, Option<String>)> =
            Vec::new();
        self.with_wave13_drawer_mut(|entry| {
            entry.dispatched_vfx_counts.0 = entry.dispatched_vfx_counts.0.saturating_add(riot);
            entry.dispatched_vfx_counts.1 = entry.dispatched_vfx_counts.1.saturating_add(tesla);
            entry.dispatched_vfx_counts.2 = entry.dispatched_vfx_counts.2.saturating_add(mirv);
            entry.dispatched_vfx_counts.3 = entry.dispatched_vfx_counts.3.saturating_add(betty);
            entry.hitmarker_kind = frame.hitmarker_kind;
            if frame.reticle_feedback.is_some() {
                entry.reticle_feedback = frame.reticle_feedback;
            }
            entry.vehicle_damage_vfx = frame.vehicle_damage_vfx;
            entry.active_vehicle_telemetry = frame.active_vehicle_telemetry;
            for toast in frame.new_hud_toasts {
                if toast.id <= entry.last_bridged_toast_id {
                    continue;
                }
                entry.last_bridged_toast_id = toast.id;
                let _ = entry.mirrored_hud_toasts.push(
                    toast.kind,
                    toast.title.clone(),
                    toast.detail.clone(),
                );
                to_push_ui.push((toast.kind, toast.title, toast.detail));
            }
        });
        if let Some(ui) = self.ui.as_mut() {
            for (kind, title, detail) in to_push_ui {
                let _ = ui.push_hud_toast(kind, title, detail);
            }
        }
    }

    /// Ticks mirrored HUD toasts and emits paced vehicle damage smoke/fire/eject-warning VFX into
    /// `self.vfx_state` (**UNVERIFIED** host stand-in).
    pub(super) fn tick_wave13_drawer_vfx(&mut self, dt_sec: f32, hitmarker_cleared: bool) {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let samples_to_emit = self.with_wave13_drawer_mut(|entry| {
            if hitmarker_cleared {
                entry.hitmarker_kind = None;
            }
            if dt > 0.0 {
                entry.mirrored_hud_toasts.tick(dt);
            }
            if entry.vehicle_damage_vfx.is_empty() {
                entry.vehicle_vfx_accum_sec = VEHICLE_DAMAGE_VFX_INTERVAL_SEC;
                return Vec::new();
            }
            entry.vehicle_vfx_accum_sec += dt;
            if entry.vehicle_vfx_accum_sec >= VEHICLE_DAMAGE_VFX_INTERVAL_SEC {
                entry.vehicle_vfx_accum_sec = 0.0;
                entry.vehicle_damage_vfx.clone()
            } else {
                Vec::new()
            }
        });
        if samples_to_emit.is_empty() {
            return;
        }
        let mut smoke_n = 0usize;
        let mut fire_n = 0usize;
        let mut pulse_n = 0usize;
        for sample in &samples_to_emit {
            let (s, f, p) =
                super::draw_world::emit_vehicle_damage_telemetry_vfx(&mut self.vfx_state, sample);
            smoke_n += usize::from(s);
            fire_n += usize::from(f);
            pulse_n += usize::from(p);
        }
        if smoke_n > 0 || fire_n > 0 || pulse_n > 0 {
            self.with_wave13_drawer_mut(|entry| {
                entry.vehicle_vfx_counts.0 = entry.vehicle_vfx_counts.0.saturating_add(smoke_n);
                entry.vehicle_vfx_counts.1 = entry.vehicle_vfx_counts.1.saturating_add(fire_n);
                entry.vehicle_vfx_counts.2 = entry.vehicle_vfx_counts.2.saturating_add(pulse_n);
            });
        }
    }

    /// Active live [`crate::overlay::HitmarkerKind`] drained from `PlayWorld` (`None` when idle).
    pub fn active_hitmarker_kind(&self) -> Option<crate::overlay::HitmarkerKind> {
        let hm = self.hitmarker.as_ref()?;
        self.with_wave13_drawer_ref(|entry| entry.and_then(|e| e.hitmarker_kind))
            .or_else(|| Some(hm.default_kind()))
    }

    /// Most recent live [`crate::weapon::ReticleFeedbackState`] drained from `PlayWorld`.
    pub fn last_reticle_feedback(&self) -> Option<crate::weapon::ReticleFeedbackState> {
        self.with_wave13_drawer_ref(|entry| entry.and_then(|e| e.reticle_feedback))
    }

    /// Most recent occupied vehicle [`crate::vehicles::VehicleDamageTelemetry`] drained from `PlayWorld`.
    pub fn active_vehicle_damage_telemetry(&self) -> Option<crate::vehicles::VehicleDamageTelemetry> {
        self.with_wave13_drawer_ref(|entry| entry.and_then(|e| e.active_vehicle_telemetry))
    }

    /// Cumulative Wave 13 VFX events dispatched live into `self.vfx_state`:
    /// `(riot_shield_deflect, tesla_arc_pulse, mirv_split_burst, bouncing_betty_pulse)`.
    pub fn wave13_dispatched_vfx_counts(&self) -> (usize, usize, usize, usize) {
        self.with_wave13_drawer_ref(|entry| entry.map_or((0, 0, 0, 0), |e| e.dispatched_vfx_counts))
    }

    /// Cumulative damaged-vehicle VFX emissions dispatched live into `self.vfx_state`:
    /// `(smoke_plumes, fire_wisps, eject_warning_pulses)`.
    pub fn wave13_vehicle_vfx_counts(&self) -> (usize, usize, usize) {
        self.with_wave13_drawer_ref(|entry| entry.map_or((0, 0, 0), |e| e.vehicle_vfx_counts))
    }

    /// Enqueues a priority HUD toast directly into this drawer's mirrored queue and attached
    /// [`WindowedUiLayer`] / [`crate::hud_movie::Bl2HudDriver`] (**UNVERIFIED** host stand-in).
    pub fn push_hud_toast(
        &mut self,
        kind: crate::hud_movie::HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Option<u64> {
        let title_str = title.into();
        let id = self.with_wave13_drawer_mut(|entry| {
            entry
                .mirrored_hud_toasts
                .push(kind, title_str.clone(), detail.clone())
        });
        if let Some(ui) = self.ui.as_mut() {
            let _ = ui.push_hud_toast(kind, title_str, detail);
        }
        id
    }

    /// Number of live (non-dropped) per-drawer Wave 13 state entries on the current thread after
    /// pruning dead `Weak` owners (**UNVERIFIED** diagnostic helper).
    pub fn live_wave13_drawer_state_entries() -> usize {
        WAVE13_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    pub(super) fn with_wave14_drawer_mut<R>(
        &self,
        f: impl FnOnce(&mut DrawerWave14Entry) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE14_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.report));
            if needs_fresh {
                guard.insert(key, DrawerWave14Entry::new(&self.report));
            }
            if let Some(entry) = guard.get_mut(&key) {
                f(entry)
            } else {
                let mut fallback = DrawerWave14Entry::new(&self.report);
                f(&mut fallback)
            }
        })
    }

    pub(super) fn with_wave14_drawer_ref<R>(
        &self,
        f: impl FnOnce(Option<&DrawerWave14Entry>) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE14_DRAWER_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.report));
            f(live)
        })
    }

    /// Number of live (non-dropped) per-drawer Wave 14 state entries on the current thread after
    /// pruning dead `Weak` owners (`UNVERIFIED` diagnostic helper).
    pub fn live_wave14_drawer_state_entries() -> usize {
        WAVE14_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Ingests one frame's [`super::super::world_impl_b::Wave14BridgeFrame`] into [`PlayDrawer`]:
    /// dispatches elemental death FX into `self.vfx_state`, mirrors dissolve/flinch/agony state
    /// machines, updates world mission markers, triggers `BossTitleCardTimeline`, and returns the
    /// spatial audio cues to dispatch through `trigger_cue_3d_with_sound_volumes` (`UNVERIFIED`).
    pub(super) fn ingest_wave14_bridge_frame(
        &mut self,
        frame: super::super::world_impl_b::Wave14BridgeFrame,
    ) -> (Vec<super::super::world_impl_b::Wave14SpatialAudioCue>, bool) {
        let spawned_deaths =
            draw_world::dispatch_wave14_elemental_death_fx(&mut self.vfx_state, &frame.elemental_deaths);
        let began_draw = frame.weapon_draw_began;
        let spatial_cues = frame.spatial_audio_cues;
        let elemental_deaths = frame.elemental_deaths;
        let enemy_hits = frame.enemy_hit_reactions;
        let markers = frame.world_mission_markers;
        let tc_trigger = frame.boss_titlecard_trigger;
        let draw_blend = frame.weapon_draw_blend;
        let tilt_blend = frame.sprint_tilt_blend;
        self.with_wave14_drawer_mut(|entry| {
            entry.world_mission_markers = markers;
            entry.weapon_draw_blend = draw_blend;
            entry.sprint_tilt_blend = tilt_blend;
            entry.total_elemental_deaths_dispatched = entry
                .total_elemental_deaths_dispatched
                .saturating_add(spawned_deaths);
            for ev in elemental_deaths {
                if let Some(dk) = ev.kind {
                    if entry.dissolve_states.len() >= 64 && !entry.dissolve_states.contains_key(&ev.actor_id)
                        && let Some(oldest) = entry.dissolve_states.keys().next().cloned()
                    {
                        entry.dissolve_states.remove(&oldest);
                    }
                    entry.dissolve_states.insert(
                        ev.actor_id.clone(),
                        crate::story_actors::ElementalDeathDissolveState::new(dk),
                    );
                }
                if entry.agony_states.len() >= 64 && !entry.agony_states.contains_key(&ev.actor_id)
                    && let Some(oldest) = entry.agony_states.keys().next().cloned()
                {
                    entry.agony_states.remove(&oldest);
                }
                let agony = entry
                    .agony_states
                    .entry(ev.actor_id)
                    .or_insert_with(crate::anim::pawns::ElementalAgonyState::new);
                let _ = agony.trigger(ev.collapse_style, ev.hit_dir_local);
            }
            for hit in enemy_hits {
                if entry.hit_flinches.len() >= 64 && !entry.hit_flinches.contains_key(&hit.actor_id)
                    && let Some(oldest) = entry.hit_flinches.keys().next().cloned()
                {
                    entry.hit_flinches.remove(&oldest);
                }
                let flinch = entry
                    .hit_flinches
                    .entry(hit.actor_id.clone())
                    .or_insert_with(crate::anim::pawns::EnemyHitFlinchState::new);
                let _ = flinch.trigger(hit.kind, hit.hit_dir_local, hit.strength);
                if entry.hit_flashes.len() >= 64 && !entry.hit_flashes.contains_key(&hit.actor_id)
                    && let Some(oldest) = entry.hit_flashes.keys().next().cloned()
                {
                    entry.hit_flashes.remove(&oldest);
                }
                entry.hit_flashes.insert(
                    hit.actor_id,
                    crate::story_actors::EnemyHitReactionFlash::trigger(
                        hit.hit_dir_local,
                        hit.is_crit,
                        hit.element.map(crate::vfx::ElementalDeathKind::rim_color_rgb),
                    ),
                );
            }
            if let Some(boss_name) = tc_trigger {
                entry.last_titlecard_boss_id = Some(boss_name.clone());
                entry.boss_titlecard_timeline.trigger(&boss_name);
            }
        });
        (spatial_cues, began_draw)
    }

    /// Advances drawer-side Wave 14/15 dissolve, flinch, agony, and boss titlecard timelines
    /// by `dt_sec` (`UNVERIFIED`).
    pub(super) fn tick_wave14_drawer_state(
        &mut self,
        dt_sec: f32,
        boss_card: Option<&BossIntroCardView>,
    ) {
        self.with_wave14_drawer_mut(|entry| {
            if let Some(card) = boss_card {
                let raw = if !card.boss_id.trim().is_empty() {
                    card.boss_id.trim()
                } else {
                    card.title.trim()
                };
                let key = raw.to_string();
                if !key.is_empty() && entry.last_titlecard_boss_id.as_deref() != Some(key.as_str()) {
                    entry.last_titlecard_boss_id = Some(key.clone());
                    entry.boss_titlecard_timeline.trigger(&key);
                }
            }
            if dt_sec.is_finite() && dt_sec > 0.0 {
                entry.dissolve_states.retain(|_, d| {
                    let _ = d.advance(dt_sec);
                    !d.is_complete()
                });
                entry.hit_flinches.retain(|_, f| {
                    let _ = f.tick(dt_sec);
                    f.is_active()
                });
                entry.hit_flashes.retain(|_, f| {
                    f.advance(dt_sec);
                    f.is_active()
                });
                entry.agony_states.retain(|_, a| {
                    let s = a.tick(dt_sec);
                    !s.complete
                });
                if entry.boss_titlecard_timeline.is_active() {
                    let _ = entry.boss_titlecard_timeline.advance(dt_sec);
                }
            }
        });
    }

    /// Returns the drawer's active 3D [`crate::overlay::WorldMissionMarker`] list (`UNVERIFIED`).
    pub fn active_world_mission_markers(&self) -> Vec<crate::overlay::WorldMissionMarker> {
        read_wave14_drawer_markers(&self.report, Rc::as_ptr(&self.report) as usize)
    }

    /// Returns the drawer's active [`crate::titlecard_textures::BossTitleCardTimelineSnapshot`] (`UNVERIFIED`).
    pub fn active_boss_titlecard_snapshot(
        &self,
    ) -> crate::titlecard_textures::BossTitleCardTimelineSnapshot {
        self.with_wave14_drawer_ref(|e| {
            e.map(|st| st.boss_titlecard_timeline.snapshot())
                .unwrap_or_else(|| {
                    crate::titlecard_textures::BossTitleCardTimeline::default().snapshot()
                })
        })
    }

    /// Diagnostic counters `(elemental_deaths_dispatched, spatial_cues_dispatched, active_dissolves,
    /// active_flinches, last_synced_shelter_01)` for E2E verification (`UNVERIFIED`).
    pub fn wave14_drawer_diagnostics(&self) -> (usize, usize, usize, usize, f32) {
        self.with_wave14_drawer_ref(|e| {
            e.map_or((0, 0, 0, 0, 0.0), |st| {
                (
                    st.total_elemental_deaths_dispatched,
                    st.total_spatial_cues_dispatched,
                    st.dissolve_states.len(),
                    st.hit_flinches.len(),
                    st.last_synced_shelter_01,
                )
            })
        })
    }

    pub(super) fn with_wave32_drawer_mut<R>(
        &self,
        f: impl FnOnce(&mut DrawerWave32Entry) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        let base_fov = self.fov_deg as f32;
        WAVE32_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.report));
            if needs_fresh {
                guard.insert(key, DrawerWave32Entry::new(&self.report, base_fov));
            }
            if let Some(entry) = guard.get_mut(&key) {
                f(entry)
            } else {
                let mut fallback = DrawerWave32Entry::new(&self.report, base_fov);
                f(&mut fallback)
            }
        })
    }

    pub(super) fn with_wave32_drawer_ref<R>(
        &self,
        f: impl FnOnce(Option<&DrawerWave32Entry>) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE32_DRAWER_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.report));
            f(live)
        })
    }

    /// Cleanly resets live Wave 32 [`crate::camera::CameraFeelState`],
    /// [`crate::camera::CombatCameraFeel`], and [`crate::camera::BossCardCameraBlend`] on map
    /// load, Fast Travel, or return to Main Menu (**UNVERIFIED**).
    pub fn reset_wave32_camera_state(&mut self) {
        self.with_wave32_drawer_mut(DrawerWave32Entry::reset);
    }

    fn with_wave37_acoustic_mut<R>(
        &self,
        f: impl FnOnce(&mut DrawerWave37AcousticEntry) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE37_DRAWER_ACOUSTIC_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.report));
            if needs_fresh {
                guard.insert(key, DrawerWave37AcousticEntry::new(&self.report));
            }
            if let Some(entry) = guard.get_mut(&key) {
                f(entry)
            } else {
                let mut fallback = DrawerWave37AcousticEntry::new(&self.report);
                f(&mut fallback)
            }
        })
    }

    fn with_wave37_acoustic_ref<R>(
        &self,
        f: impl FnOnce(Option<&DrawerWave37AcousticEntry>) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE37_DRAWER_ACOUSTIC_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.report));
            f(live)
        })
    }

    /// Returns the latest live [`crate::audio::FirstHourAcousticZone`] classified by this drawer
    /// (`OutdoorBlizzard` by default and after map-transition reset; **UNVERIFIED**).
    pub fn last_live_acoustic_zone(&self) -> crate::audio::FirstHourAcousticZone {
        self.with_wave37_acoustic_ref(|e| {
            e.map_or(
                crate::audio::FirstHourAcousticZone::OutdoorBlizzard,
                |st| st.last_zone,
            )
        })
    }

    /// Returns the latest smoothed [`crate::audio::IndoorAcousticParams`] applied by this drawer
    /// (**UNVERIFIED** host DSP tuning).
    pub fn last_live_acoustic_params(&self) -> crate::audio::IndoorAcousticParams {
        self.with_wave37_acoustic_ref(|e| {
            e.map_or_else(
                || crate::audio::FirstHourAcousticZone::OutdoorBlizzard.acoustic_params(),
                |st| st.last_params,
            )
        })
    }

    /// Cleanly resets live Wave 37 indoor/outdoor acoustic zone & smoothed reverb/occlusion state
    /// back to [`crate::audio::FirstHourAcousticZone::OutdoorBlizzard`] on map load, map
    /// transition, or front-end return (**UNVERIFIED**).
    pub fn reset_live_acoustic_state(&mut self) {
        self.with_wave37_acoustic_mut(DrawerWave37AcousticEntry::reset);
        if let Some(audio) = self.audio.as_mut() {
            audio
                .engine_mut()
                .set_first_hour_acoustic_zone(crate::audio::FirstHourAcousticZone::OutdoorBlizzard);
        }
    }

    /// Classifies the live [`crate::audio::FirstHourAcousticZone`] from the active map name,
    /// roof-occlusion `weather_exposure` (`0.0` indoors .. `1.0` open sky), optional cooked
    /// `WwiseSoundVolume` interior zone / reverb hints, and front-end menu state (**UNVERIFIED**
    /// host acoustic rules).
    pub fn classify_live_first_hour_acoustic_zone(
        map_name: &str,
        weather_exposure: f32,
        sound_volume_interior_zone: Option<&str>,
        sound_volume_reverb_effect: Option<&str>,
        sound_volume_interior_blend: Option<f32>,
        front_end_menu_open: bool,
    ) -> crate::audio::FirstHourAcousticZone {
        use crate::audio::FirstHourAcousticZone;
        if front_end_menu_open || is_front_end_menu_map(map_name) {
            return FirstHourAcousticZone::OutdoorBlizzard;
        }
        let exposure = if weather_exposure.is_finite() {
            weather_exposure.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let roof_enclosure = (1.0 - exposure).clamp(0.0, 1.0);
        let volume_enclosure = sound_volume_interior_blend
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let is_indoor = sound_volume_interior_zone.is_some()
            || volume_enclosure >= ACOUSTIC_INDOOR_ENCLOSURE_THRESHOLD
            || roof_enclosure >= ACOUSTIC_INDOOR_ENCLOSURE_THRESHOLD;
        if !is_indoor {
            return FirstHourAcousticZone::OutdoorBlizzard;
        }
        if let Some(hint) = sound_volume_reverb_effect {
            let from_reverb = FirstHourAcousticZone::from_zone_hint(Some(hint));
            if from_reverb != FirstHourAcousticZone::OutdoorBlizzard {
                return from_reverb;
            }
        }
        if let Some(zone_path) = sound_volume_interior_zone {
            let from_zone = FirstHourAcousticZone::from_zone_hint(Some(zone_path));
            if from_zone != FirstHourAcousticZone::OutdoorBlizzard {
                return from_zone;
            }
        }
        let map_lc = map_name.trim().to_ascii_lowercase();
        if map_lc.contains("glacial")
            || map_lc.contains("ice")
            || map_lc.contains("windshear")
            || map_lc.contains("claptrap")
            || map_lc.contains("cave")
            || map_lc.contains("frostburn")
        {
            return FirstHourAcousticZone::IndoorCaveMetal;
        }
        if map_lc.contains("southernshelf")
            || map_lc.contains("southern_shelf")
            || map_lc.contains("flynt")
            || map_lc.contains("liar")
            || map_lc.contains("berg")
            || map_lc.contains("ship")
            || map_lc.contains("cove")
            || map_lc.contains("dock")
        {
            return FirstHourAcousticZone::IndoorShackShip;
        }
        if map_lc.contains("sanctuary")
            || map_lc.contains("moxxi")
            || map_lc.contains("marcus")
            || map_lc.contains("raider")
            || map_lc.contains("hq")
        {
            return FirstHourAcousticZone::IndoorSanctuaryInterior;
        }
        let fallback = FirstHourAcousticZone::from_zone_hint(Some(map_name));
        if fallback != FirstHourAcousticZone::OutdoorBlizzard {
            fallback
        } else {
            FirstHourAcousticZone::IndoorSanctuaryInterior
        }
    }

    /// Evaluates the live [`crate::audio::FirstHourAcousticZone`] and advances smooth indoor
    /// reverb & blizzard low-pass occlusion via [`crate::audio::AudioEngine::apply_acoustic_zone_transition`]
    /// (with headless fallback to [`crate::audio::apply_acoustic_zone_transition`], strictly
    /// finite/clamped `dt`, zero panics; **UNVERIFIED** host DSP tuning).
    pub fn step_live_acoustic_zone(
        &mut self,
        snapshot: &Snapshot,
        dt_sec: f32,
    ) -> crate::audio::IndoorAcousticParams {
        let safe_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(crate::audio::MAX_ACOUSTIC_TRANSITION_DT_SEC)
        } else {
            0.0
        };
        let (sv_zone, sv_reverb, sv_blend) = if let Some(audio) = self.audio.as_ref() {
            let svm = audio.sound_volume_manager();
            let has_volumes = self.soundscape_active || svm.volume_count() > 0;
            if has_volumes {
                (
                    svm.active_interior_zone().map(str::to_owned),
                    svm.active_reverb_effect().map(str::to_owned),
                    Some(svm.interior_blend()),
                )
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };
        let target_zone = Self::classify_live_first_hour_acoustic_zone(
            &self.map_name,
            snapshot.weather_exposure,
            sv_zone.as_deref(),
            sv_reverb.as_deref(),
            sv_blend,
            snapshot.front_end_menu.is_some(),
        );
        let prev_params = self.last_live_acoustic_params();
        let tau = crate::audio::DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC;
        let next_params = if let Some(audio) = self.audio.as_mut() {
            let engine = audio.engine_mut();
            if engine.indoor_acoustic_params() != prev_params {
                engine.set_indoor_acoustic_params(prev_params);
            }
            engine.apply_acoustic_zone_transition(target_zone, safe_dt, tau)
        } else {
            crate::audio::apply_acoustic_zone_transition(prev_params, target_zone, safe_dt, tau)
        };
        self.with_wave37_acoustic_mut(|entry| {
            entry.last_zone = target_zone;
            entry.last_params = next_params;
        });
        next_params
    }

    /// Cancels any active [`crate::camera::BossCardCameraBlend`] without disturbing player aim
    /// (used when `view.fly`, Matinee director camera, or wake-up intro takes ownership; **UNVERIFIED**).
    pub(super) fn cancel_wave32_boss_card_blend(&mut self) {
        self.with_wave32_drawer_mut(|entry| {
            if let Some(ref mut blend) = entry.boss_card_blend {
                blend.cancel();
            }
            entry.boss_card_blend = None;
            entry.active_boss_card_key = None;
        });
    }

    /// Triggers a landing-impact camera dip directly on this drawer's live
    /// [`crate::camera::CameraFeelState`] (**UNVERIFIED** host camera feel).
    pub fn trigger_camera_landing_impact(&mut self, impact_speed_uu_s: f32) -> f32 {
        self.with_wave32_drawer_mut(|entry| entry.camera_feel.trigger_landing_dip(impact_speed_uu_s))
    }

    /// Triggers a directional damage hit-flinch directly on this drawer's live
    /// [`crate::camera::CameraFeelState`] (**UNVERIFIED** host camera feel).
    pub fn trigger_camera_damage_flinch(&mut self, right: f32, forward: f32, intensity: f32) {
        self.with_wave32_drawer_mut(|entry| {
            entry
                .camera_feel
                .trigger_damage_flinch(right, forward, intensity);
        });
    }

    /// Returns the latest finite [`crate::camera::CameraFeelSample`] evaluated by this drawer
    /// (**UNVERIFIED**).
    pub fn active_camera_feel_sample(&self) -> crate::camera::CameraFeelSample {
        self.with_wave32_drawer_ref(|e| e.map_or_else(Default::default, |st| st.last_feel_sample))
    }

    /// Returns the latest finite [`crate::camera::CameraImpulseSample`] evaluated by this drawer
    /// (**UNVERIFIED**).
    pub fn active_camera_impulse_sample(&self) -> crate::camera::CameraImpulseSample {
        self.with_wave32_drawer_ref(|e| {
            e.map_or_else(Default::default, |st| st.last_impulse_sample)
        })
    }

    /// Returns the latest finite additive FOV offset (degrees) produced by live
    /// [`crate::camera::CameraFeelState`] / [`crate::camera::CombatCameraFeel`] (`0.0` when idle;
    /// **UNVERIFIED**).
    pub fn active_camera_feel_fov_offset_deg(&self) -> f32 {
        self.with_wave32_drawer_ref(|e| e.map_or(0.0, |st| st.last_feel_fov_offset_deg))
    }

    /// True while a smooth [`crate::camera::BossCardCameraBlend`] transition is active on this
    /// drawer (**UNVERIFIED**).
    pub fn is_boss_card_camera_blend_active(&self) -> bool {
        self.with_wave32_drawer_ref(|e| {
            e.and_then(|st| st.boss_card_blend.as_ref())
                .is_some_and(crate::camera::BossCardCameraBlend::is_active)
        })
    }

    /// Returns the latest evaluated [`ViewPose`] stored on this drawer (for diagnostics/E2E tests).
    pub fn current_view_pose(&self) -> Option<ViewPose> {
        self.view
    }

    /// Returns the active boss title-card / Matinee camera FOV override in degrees, if any.
    pub fn current_title_card_fov_deg(&self) -> Option<f64> {
        self.title_card_fov_deg
    }

    /// Evaluates live Wave 32 [`crate::camera::BossCardCameraBlend`] + [`crate::camera::BossCameraPose`]
    /// and [`crate::camera::CameraFeelState`] / [`crate::camera::CameraImpulseSample`] on top of
    /// `base_view` with guaranteed finite, clamped angle & FOV offsets that never block manual
    /// player aim (**UNVERIFIED** host camera feel).
    pub(super) fn evaluate_wave32_live_camera(
        &mut self,
        base_view: ViewPose,
        snapshot: &Snapshot,
        dt_sec: f32,
    ) -> (ViewPose, Option<f64>) {
        let base_fov = snapshot
            .effective_fov_deg
            .filter(|f| f.is_finite() && *f > 0.0)
            .unwrap_or(self.fov_deg as f32);
        let safe_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let live_player_pose = crate::camera::BossCameraPose::from_eye_rotator_fov(
            base_view.eye,
            base_view.rotation,
            base_fov,
        );

        // 1. Boss intro title-card smooth camera blend (`BossCardCameraBlend` + `BossCameraPose`).
        let boss_actor = snapshot.boss_intro_card.as_ref().and_then(|_| {
            snapshot
                .story_actors
                .iter()
                .find(|a| {
                    a.visible
                        && a.anim_role == StoryAnimRole::TitleCard
                        && a.archetype.is_boss()
                })
                .or_else(|| {
                    snapshot
                        .story_actors
                        .iter()
                        .find(|a| a.visible && a.anim_role == StoryAnimRole::TitleCard)
                })
        });

        let boss_result = self.with_wave32_drawer_mut(|entry| {
            if let (Some(card), Some(actor)) = (snapshot.boss_intro_card.as_ref(), boss_actor) {
                let target_fov = title_card_fov_deg(card.progress);
                let target_view = title_view(base_view, actor, target_fov);
                let boss_pose = crate::camera::BossCameraPose::from_eye_rotator_fov(
                    target_view.eye,
                    target_view.rotation,
                    target_fov as f32,
                );
                let card_key = if !card.boss_id.trim().is_empty() {
                    card.boss_id.trim()
                } else {
                    card.title.trim()
                };
                let needs_start = entry.boss_card_blend.is_none()
                    || entry.active_boss_card_key.as_deref() != Some(card_key);
                if needs_start {
                    entry.boss_card_blend = Some(crate::camera::BossCardCameraBlend::start(
                        live_player_pose,
                        boss_pose,
                        0.35,
                        1.60,
                        0.40,
                    ));
                    entry.active_boss_card_key = Some(card_key.to_string());
                }
                if let Some(ref mut blend) = entry.boss_card_blend {
                    let pose = blend.advance(safe_dt, live_player_pose);
                    let (eye, rot, fov_f32) = pose.to_eye_rotator_fov();
                    entry.last_feel_fov_offset_deg = 0.0;
                    return Some((
                        ViewPose {
                            eye,
                            rotation: rot,
                            fly: base_view.fly,
                        },
                        Some(f64::from(fov_f32).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)),
                    ));
                }
            } else if let Some(ref mut blend) = entry.boss_card_blend {
                if blend.is_active() {
                    let pose = blend.advance(safe_dt, live_player_pose);
                    let (eye, rot, fov_f32) = pose.to_eye_rotator_fov();
                    let still_active = blend.is_active();
                    if !still_active {
                        entry.boss_card_blend = None;
                        entry.active_boss_card_key = None;
                    }
                    entry.last_feel_fov_offset_deg = 0.0;
                    return Some((
                        ViewPose {
                            eye,
                            rotation: rot,
                            fly: base_view.fly,
                        },
                        still_active
                            .then(|| f64::from(fov_f32).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)),
                    ));
                } else {
                    entry.boss_card_blend = None;
                    entry.active_boss_card_key = None;
                }
            }
            None
        });
        if let Some(res) = boss_result {
            return res;
        }

        // 2. Dynamic first-person camera feel (`CameraFeelState` + `CombatCameraFeel` + `CameraImpulseSample`).
        let paused = snapshot.pause_menu.is_some()
            || snapshot.front_end_menu.is_some()
            || snapshot.inventory_ui.is_some()
            || snapshot.vendor_ui.is_some()
            || self.fast_travel_menu.is_some();
        let is_ads = snapshot.active_ads_blend.is_finite() && snapshot.active_ads_blend > 0.05;
        let feel_input = crate::camera::CameraFeelInput {
            base_fov_deg: self.fov_deg as f32,
            is_sprinting: !paused && snapshot.player_sprinting,
            is_ads: !paused && is_ads,
            ads_zoom_fov_deg: snapshot
                .effective_fov_deg
                .filter(|f| f.is_finite() && *f > 0.0)
                .unwrap_or(50.0),
        };

        let impulse = self.with_wave32_drawer_mut(|entry| {
            // Landing impact detection from vertical eye velocity settling onto ground.
            if !paused && base_view.eye[2].is_finite() {
                if let Some(prev_z) = entry.last_eye_z_uu
                    && safe_dt > 1e-4
                {
                    let dz = base_view.eye[2] - prev_z;
                    if dz.is_finite() && dz.abs() < 300.0 {
                        let cur_vz = dz / safe_dt;
                        if entry.prev_vz_uu_s <= -crate::camera::LANDING_DIP_MIN_IMPACT_SPEED_UU_S
                            && cur_vz >= -40.0
                        {
                            let _ = entry.camera_feel.trigger_landing_dip(-entry.prev_vz_uu_s);
                        }
                        entry.prev_vz_uu_s = cur_vz;
                    } else {
                        entry.prev_vz_uu_s = 0.0;
                    }
                }
                entry.last_eye_z_uu = Some(base_view.eye[2]);
            }

            if !paused {
                // Fresh incoming directional damage arc -> directional hit-flinch impulse.
                let arc_count = snapshot.directional_damage.len();
                if arc_count > entry.last_damage_arc_count {
                    for arc in snapshot
                        .directional_damage
                        .iter()
                        .skip(entry.last_damage_arc_count)
                    {
                        if arc.relative_yaw_rad.is_finite() && arc.alpha.is_finite() {
                            let right = ow_core::num::sin_f64(f64::from(arc.relative_yaw_rad)) as f32;
                            let forward = ow_core::num::cos_f64(f64::from(arc.relative_yaw_rad)) as f32;
                            let intensity = if arc.is_shield_hit { 0.55 } else { 0.85 };
                            entry.camera_feel.trigger_damage_flinch(right, forward, intensity);
                        }
                    }
                }
                entry.last_damage_arc_count = arc_count;

                // Weapon fire subtle upward recoil kick.
                if snapshot.shot.is_some_and(|s| s.this_frame) {
                    entry.camera_feel.trigger_damage_flinch(0.0, 1.0, 0.22);
                }

                // Melee punch / Phaselock cast camera impulses.
                match snapshot.arms_action {
                    Some(ArmsAction::Melee) => entry.combat_feel.trigger_melee_punch(true),
                    Some(ArmsAction::PhaselockCast) => entry.combat_feel.trigger_phaselock_pulse(),
                    _ => {}
                }

                // Nearby elemental/explosion bursts -> quadratic falloff camera trauma shake.
                for &(center, _elem, radius) in &snapshot.elemental_bursts {
                    if center.iter().all(|c| c.is_finite())
                        && base_view.eye.iter().all(|c| c.is_finite())
                    {
                        let dx = f64::from(center[0]) - f64::from(base_view.eye[0]);
                        let dy = f64::from(center[1]) - f64::from(base_view.eye[1]);
                        let dz = f64::from(center[2]) - f64::from(base_view.eye[2]);
                        let dist_sq = dx * dx + dy * dy + dz * dz;
                        if dist_sq.is_finite() {
                            let dist_uu = ow_core::num::sqrt_f64(dist_sq) as f32;
                            let shake_radius = if radius.is_finite() && radius > 0.0 {
                                (radius * 1.8).clamp(256.0, 1800.0)
                            } else {
                                600.0
                            };
                            let _ = entry
                                .camera_feel
                                .add_explosion_shake(dist_uu, shake_radius, 0.45);
                        }
                    }
                }
            }

            let step_dt = if paused { 0.0 } else { safe_dt };
            let feel_sample = entry.camera_feel.tick(&feel_input, step_dt);
            let combat_sample = entry.combat_feel.tick(step_dt);
            let combined = feel_sample.combine_with_combat_impulse(&combat_sample);
            entry.last_feel_sample = feel_sample;
            entry.last_impulse_sample = combined;
            entry.last_feel_fov_offset_deg = if combined.fov_offset_deg.is_finite() {
                combined.fov_offset_deg.clamp(-15.0, 15.0)
            } else {
                0.0
            };
            combined
        });

        let has_pose_offset = impulse.eye_height_offset_uu.abs() > 1e-4
            || impulse.pitch_offset_deg.abs() > 1e-4
            || impulse.yaw_offset_deg.abs() > 1e-4
            || impulse.roll_offset_deg.abs() > 1e-4;
        if has_pose_offset {
            let (eye, rot) = impulse.apply_to_eye_and_rotator(base_view.eye, base_view.rotation);
            (
                ViewPose {
                    eye,
                    rotation: rot,
                    fly: base_view.fly,
                },
                None,
            )
        } else {
            (base_view, None)
        }
    }

    pub(super) fn with_wave17_drawer_mut<R>(
        &self,
        f: impl FnOnce(&mut DrawerWave17Entry) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE17_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.report));
            if needs_fresh {
                guard.insert(key, DrawerWave17Entry::new(&self.report));
            }
            if let Some(entry) = guard.get_mut(&key) {
                f(entry)
            } else {
                let mut fallback = DrawerWave17Entry::new(&self.report);
                f(&mut fallback)
            }
        })
    }

    pub(super) fn with_wave17_drawer_ref<R>(
        &self,
        f: impl FnOnce(Option<&DrawerWave17Entry>) -> R,
    ) -> R {
        let key = Rc::as_ptr(&self.report) as usize;
        WAVE17_DRAWER_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.report));
            f(live)
        })
    }

    /// Number of live (non-dropped) per-drawer Wave 17C–20C state entries on the current thread
    /// after pruning dead `Weak` owners (`UNVERIFIED` diagnostic helper).
    pub fn live_wave17_drawer_state_entries() -> usize {
        WAVE17_DRAWER_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Ingests one frame's [`super::super::wave17_20_glue::Wave17BridgeFrame`] into [`PlayDrawer`]:
    /// dispatches Wave 20 VFX spawners into `self.vfx_state`, updates dual boss bars, Maya
    /// 10-skill buff strip, XP gain pulse, dynamic music signals, kiosk visual state, 3D inspect
    /// rim light, and graphics toggle telemetry (`UNVERIFIED` host stand-in).
    pub(super) fn ingest_wave17_bridge_frame(
        &mut self,
        frame: super::super::wave17_20_glue::Wave17BridgeFrame,
    ) {
        let spawned_vfx =
            draw_world::dispatch_wave17_vfx_events(&mut self.vfx_state, &frame.vfx_events);
        let is_igpu = self.is_integrated_gpu_profile_active();
        let default_opts = crate::pause_movie::HostUserOptions::default();
        let default_gfx = (
            default_opts.ssao_enabled,
            default_opts.bloom_enabled,
            default_opts.ink_outlines_enabled,
            default_opts.shadow_quality,
        );
        self.with_wave17_drawer_mut(|entry| {
            entry.boss_bars = frame.boss_bars;
            entry.skill_buffs = frame.skill_buffs;
            entry.xp_gain_pulse = frame.xp_gain_pulse;
            entry.player_level = frame.player_level.max(1);
            entry.music_signals = frame.music_signals;
            entry.dialogue_duck_hint = frame.dialogue_duck_hint;
            entry.kiosk_visual = frame.kiosk_visual;
            entry.inspect_rim_light = frame.inspect_rim_light;
            entry.total_vfx_dispatched = entry.total_vfx_dispatched.saturating_add(spawned_vfx);
            let frame_gfx = (
                frame.ssao_enabled,
                frame.bloom_enabled,
                frame.ink_outlines_enabled,
                frame.shadow_quality,
            );
            entry.graphics_toggles =
                if is_igpu && !entry.graphics_options_overridden && frame_gfx == default_gfx {
                    let igpu_opts = crate::pause_movie::HostUserOptions::for_device_type(
                        wgpu::DeviceType::IntegratedGpu,
                    );
                    (
                        igpu_opts.ssao_enabled,
                        igpu_opts.bloom_enabled,
                        frame.ink_outlines_enabled,
                        igpu_opts.shadow_quality,
                    )
                } else {
                    frame_gfx
                };
        });
    }

    /// Evaluates GPU [`crate::anim::gpu::SkinnedMesh`] elemental death dissolve & hit-flash
    /// parameters `(dissolve_vec4, hit_flash_vec4)` for `actor_id` from live drawer dissolve &
    /// hit-reaction flash states (`#1406`; `UNVERIFIED`).
    pub fn eval_actor_skinned_fx_params(&self, actor_id: &str) -> ([f32; 4], [f32; 4]) {
        self.with_wave14_drawer_ref(|e| {
            let Some(st) = e else {
                return ([0.0; 4], [0.0; 4]);
            };
            let dissolve = st.dissolve_states.get(actor_id).map_or([0.0; 4], |d| {
                let (rim, _) = d.to_dissolve_uniforms();
                crate::anim::gpu::sanitize_dissolve_params(d.progress, [rim[0], rim[1], rim[2]])
            });
            let flash = st.hit_flashes.get(actor_id).map_or([0.0; 4], |f| {
                if f.is_active() {
                    let rgb = f.emissive_boost_rgb();
                    crate::anim::gpu::sanitize_hit_flash_params(f.flash_intensity, rgb)
                } else {
                    [0.0; 4]
                }
            });
            (dissolve, flash)
        })
    }

    /// Drives [`crate::anim::gpu::SkinnedMesh::set_death_dissolve`] and
    /// [`crate::anim::gpu::SkinnedMesh::set_hit_flash`] directly from live drawer hit-reaction
    /// flashes & elemental death dissolve states for `actor_id` (`#1406`; `UNVERIFIED`).
    pub fn apply_live_skinned_fx_to_mesh(
        &self,
        actor_id: &str,
        mesh: &mut crate::anim::gpu::SkinnedMesh,
    ) -> ([f32; 4], [f32; 4]) {
        let (dissolve, flash) = self.eval_actor_skinned_fx_params(actor_id);
        mesh.set_death_dissolve(dissolve[3], [dissolve[0], dissolve[1], dissolve[2]]);
        mesh.set_hit_flash(flash[3], [flash[0], flash[1], flash[2]]);
        if dissolve[3] > 0.0 || flash[3] > 0.0 {
            self.with_wave17_drawer_mut(|entry| {
                entry.total_skinned_fx_applied = entry.total_skinned_fx_applied.saturating_add(1);
            });
        }
        (mesh.death_dissolve(), mesh.hit_flash())
    }

    /// Applies Pause Graphics & Port/Engine Toggles (`ssao_enabled`, `bloom_enabled`,
    /// `dof_enabled`, `light_shafts_enabled`, `ink_outlines_enabled`, `shadow_quality`,
    /// `render_scale_pct`, `dynamic_lights_budget`, `gpu_fast_mode`, `hud_3d_wrap`) from
    /// `self.user_options` directly onto `self.renderer` and `self.ui` (`#1399`; `UNVERIFIED`),
    /// preserving integrated GPU fast-mode defaults until the user explicitly overrides graphics
    /// options.
    pub(super) fn sync_wave17_graphics_toggles_to_renderer(&mut self) {
        let mut opts = self.user_options.sanitized();
        let is_igpu = self.is_integrated_gpu_profile_active();
        let overridden = self.with_wave17_drawer_ref(|e| {
            e.is_some_and(|st| st.graphics_options_overridden)
        });
        if is_igpu
            && !overridden
            && opts.gpu_fast_mode == crate::pause_movie::GpuFastModePreset::Auto
        {
            let default_opts = crate::pause_movie::HostUserOptions::default();
            if opts.ssao_enabled == default_opts.ssao_enabled
                && opts.bloom_enabled == default_opts.bloom_enabled
                && opts.dof_enabled == default_opts.dof_enabled
                && opts.light_shafts_enabled == default_opts.light_shafts_enabled
                && opts.ink_outlines_enabled == default_opts.ink_outlines_enabled
                && opts.shadow_quality == default_opts.shadow_quality
                && opts.render_scale_pct == default_opts.render_scale_pct
                && opts.dynamic_lights_budget == default_opts.dynamic_lights_budget
            {
                let igpu_opts = crate::pause_movie::HostUserOptions::for_device_type(
                    wgpu::DeviceType::IntegratedGpu,
                );
                opts.render_scale_pct = igpu_opts.render_scale_pct;
                opts.ssao_enabled = igpu_opts.ssao_enabled;
                opts.bloom_enabled = igpu_opts.bloom_enabled;
                opts.dof_enabled = igpu_opts.dof_enabled;
                opts.light_shafts_enabled = igpu_opts.light_shafts_enabled;
                opts.shadow_quality = igpu_opts.shadow_quality;
                opts.dynamic_lights_budget = igpu_opts.dynamic_lights_budget;
                self.user_options.render_scale_pct = opts.render_scale_pct;
                self.user_options.ssao_enabled = opts.ssao_enabled;
                self.user_options.bloom_enabled = opts.bloom_enabled;
                self.user_options.dof_enabled = opts.dof_enabled;
                self.user_options.light_shafts_enabled = opts.light_shafts_enabled;
                self.user_options.shadow_quality = opts.shadow_quality;
                self.user_options.dynamic_lights_budget = opts.dynamic_lights_budget;
            }
        }
        let effective_fast_mode = match opts.gpu_fast_mode {
            crate::pause_movie::GpuFastModePreset::Auto => is_igpu,
            crate::pause_movie::GpuFastModePreset::Off => false,
            crate::pause_movie::GpuFastModePreset::On => true,
        };
        let fast_menu = effective_fast_mode && is_front_end_menu_map(&self.map_name);
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_3d_wrap(opts.hud_3d_wrap);
            if opts.gpu_fast_mode != crate::pause_movie::GpuFastModePreset::Auto {
                ui.set_integrated_gpu(effective_fast_mode);
            }
        }
        if let Some(renderer) = self.renderer.as_mut() {
            if renderer.post_process().is_integrated_gpu_profile() != effective_fast_mode {
                renderer.set_integrated_gpu_profile(effective_fast_mode);
            }
            renderer.set_max_dynamic_lights(opts.dynamic_lights_budget.max_lights());
            let pp = renderer.post_process_mut();
            pp.set_render_scale(opts.render_scale_pct as f32 / 100.0);
            pp.set_ssao_enabled(opts.ssao_enabled);
            pp.set_bloom_enabled(opts.bloom_enabled);
            pp.set_world_dof_enabled(opts.dof_enabled);
            pp.set_world_dof_suppressed(!opts.dof_enabled || fast_menu);
            pp.set_light_shafts_enabled(opts.light_shafts_enabled);
            let mut overrides = crate::postprocess::PostProcessLiveOverrides::default();
            if !opts.ink_outlines_enabled {
                overrides.ink_overrides = Some(crate::postprocess::InkLiveOverrides {
                    ink_strength: Some(0.0),
                    depth_threshold_scale: None,
                    normal_threshold_scale: None,
                    far_fade_start_uu: None,
                    far_fade_end_uu: None,
                });
            }
            if !opts.ssao_enabled {
                overrides.ssao_strength = Some(0.0);
            }
            if !opts.bloom_enabled {
                overrides.bloom_intensity = Some(0.0);
            }
            if !overrides.is_empty() {
                pp.set_live_overrides(overrides);
            } else {
                pp.set_live_overrides(crate::postprocess::PostProcessLiveOverrides::default());
            }
        }
        self.with_wave17_drawer_mut(|entry| {
            entry.graphics_toggles = (
                opts.ssao_enabled,
                opts.bloom_enabled,
                opts.ink_outlines_enabled,
                opts.shadow_quality,
            );
        });
    }

    /// Returns the drawer's active dual boss health/shield/status bars (`#1419`; `UNVERIFIED`).
    pub fn active_boss_health_bars(&self) -> Vec<crate::overlay::BossHealthBarView> {
        self.with_wave17_drawer_ref(|e| e.map_or_else(Vec::new, |st| st.boss_bars.clone()))
    }

    /// Returns the drawer's active Maya 10-skill buff strip (`#1419`; `UNVERIFIED`).
    pub fn active_skill_buff_strip(&self) -> Vec<crate::overlay::HudBuffIconEntry> {
        self.with_wave17_drawer_ref(|e| e.map_or_else(Vec::new, |st| st.skill_buffs.clone()))
    }

    /// Returns the drawer's active XP bar gain pulse (`#1419`; `UNVERIFIED`).
    pub fn active_xp_bar_gain_pulse(&self) -> crate::overlay::XpBarGainPulse {
        self.with_wave17_drawer_ref(|e| {
            e.map_or_else(crate::overlay::XpBarGainPulse::new, |st| {
                st.xp_gain_pulse.clone()
            })
        })
    }

    /// Returns the drawer's active [`crate::audio::cues::MusicIntensityState`] (`#1420`).
    pub fn active_music_intensity_state(&self) -> crate::audio::cues::MusicIntensityState {
        if let Some(audio) = self.audio.as_ref() {
            return audio.music_intensity_state();
        }
        self.with_wave17_drawer_ref(|e| {
            e.map_or(
                crate::audio::cues::MusicIntensityState::Explore,
                |st| st.last_music_state,
            )
        })
    }

    /// Returns the active `-4.5 dB` ECHO/Dialogue priority ducking gain (`#1420`; `UNVERIFIED`).
    pub fn active_dialogue_duck_gain(&self) -> f32 {
        self.with_wave17_drawer_ref(|e| e.map_or(1.0, |st| st.last_dialogue_duck_gain))
    }

    /// Returns the most recent Fast Travel kiosk animator visual output (`#1401`).
    pub fn active_kiosk_visual_output(
        &self,
    ) -> Option<crate::fast_travel_station::FastTravelKioskVisualOutput> {
        self.with_wave17_drawer_ref(|e| e.and_then(|st| st.kiosk_visual))
    }

    /// Returns the active 3D Inspect rarity rim light (`#1413`).
    pub fn active_inspect_rim_light(&self) -> Option<crate::inventory_scene::InspectRimLight> {
        self.with_wave17_drawer_ref(|e| e.and_then(|st| st.inspect_rim_light))
    }

    /// Returns the active Pause Graphics Toggles `(ssao, bloom, ink_outlines, shadow_quality)` (`#1399`).
    pub fn active_graphics_toggles(
        &self,
    ) -> (bool, bool, bool, crate::pause_movie::ShadowQualityPreset) {
        self.with_wave17_drawer_ref(|e| {
            e.map_or(
                (
                    self.user_options.ssao_enabled,
                    self.user_options.bloom_enabled,
                    self.user_options.ink_outlines_enabled,
                    self.user_options.shadow_quality,
                ),
                |st| st.graphics_toggles,
            )
        })
    }

    /// Returns the current elapsed seconds fed into `WorldPickupMeshLayer::set_beam_fx_elapsed_s`
    /// (`#1407`; `UNVERIFIED`).
    pub fn loot_beam_fx_elapsed_s(&self) -> f32 {
        self.world_pickups.beam_fx_elapsed_s()
    }

    /// Diagnostic counters `(wave20_vfx_dispatched, skinned_fx_applied, active_boss_bars,
    /// active_skill_buffs)` for E2E verification (`UNVERIFIED`).
    pub fn wave17_drawer_diagnostics(&self) -> (usize, usize, usize, usize) {
        self.with_wave17_drawer_ref(|e| {
            e.map_or((0, 0, 0, 0), |st| {
                (
                    st.total_vfx_dispatched,
                    st.total_skinned_fx_applied,
                    st.boss_bars.len(),
                    st.skill_buffs.len(),
                )
            })
        })
    }

    // --------------------------------------------------------------------------------------------
    // Wave 21C–25C Mega Live Integration Glue accessors & triggers (UNVERIFIED host glue)
    // --------------------------------------------------------------------------------------------

    /// Number of live (non-dropped) per-drawer Wave 21C–25C state entries on the current thread
    /// after pruning dead `Weak` owners (`UNVERIFIED` diagnostic helper).
    pub fn live_wave21_25_drawer_state_entries() -> usize {
        live_wave21_25_drawer_state_entries()
    }

    /// Sets the drawer's active camera eye and rotation directly (useful for headless E2E tests
    /// and deterministic frame stepping; **UNVERIFIED**).
    pub fn set_live_view_pose(&mut self, eye: [f32; 3], rotation: Rotator) {
        if eye.iter().all(|c| c.is_finite()) {
            self.view = Some(ViewPose {
                eye,
                rotation,
                fly: false,
            });
        }
    }

    /// Steps Wave 21B locomotion blend, upper-body recoil additive, and viewmodel tactile inertia
    /// directly using `self.view` and explicit gameplay stance flags (`#1425`; **UNVERIFIED**).
    pub fn step_wave21_anim_and_viewmodel(
        &mut self,
        family: WeaponFamily,
        sprinting: bool,
        ads_blend: f32,
        fired: bool,
        dt_sec: f32,
    ) {
        let mut snap = Snapshot::default();
        snap.player_sprinting = sprinting;
        snap.active_ads_blend = ads_blend;
        if fired {
            snap.shot_vfx.push(crate::sim::ShotVfxEvent {
                end_point: [0.0; 3],
                hit_normal: None,
                weapon_family: family,
                primary_pellet: true,
            });
        }
        let view = self.view;
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.step_anim_and_viewmodel(&snap, view, family, dt_sec);
        });
    }

    /// Returns the latest live 8-way [`crate::anim::locomotion::LocomotionSample`] (`#1425`).
    pub fn wave21_locomotion_sample(&self) -> crate::anim::locomotion::LocomotionSample {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                crate::anim::locomotion::LocomotionSample::default,
                |st| st.last_locomotion_sample,
            )
        })
    }

    /// Returns the latest live [`crate::anim::locomotion::RecoilAdditiveSample`] (`#1425`).
    pub fn wave21_recoil_additive_sample(&self) -> crate::anim::locomotion::RecoilAdditiveSample {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                crate::anim::locomotion::RecoilAdditiveSample::default,
                |st| st.last_recoil_sample,
            )
        })
    }

    /// Applies the drawer's live [`crate::anim::locomotion::UpperBodyRecoilAdditive`] overlay onto
    /// `locals` while preserving root bone index `0` bit-for-bit (`#1425`; **UNVERIFIED**).
    pub fn apply_wave21_recoil_to_locals(
        &self,
        skeleton: &crate::anim::pose::Skeleton,
        locals: &mut [crate::anim::pose::Local],
        upper_body_mask: &[f64],
    ) -> usize {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or(0, |st| {
                st.recoil_additive
                    .apply_to_locals(skeleton, locals, upper_body_mask)
            })
        })
    }

    /// Triggers an explicit Wave 21B directional death-launch impulse for `actor_id` (`#1425`;
    /// **UNVERIFIED**).
    pub fn trigger_wave21_death_impulse(
        &mut self,
        actor_id: &str,
        kind: crate::anim::death_impulse::DeathLaunchKind,
        hit_dir_world: [f32; 3],
        mass_kg: f32,
        damage_scale: f32,
    ) -> crate::anim::death_impulse::DeathImpulseState {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.trigger_death_impulse(actor_id, kind, hit_dir_world, mass_kg, damage_scale)
        })
    }

    /// Advances all active Wave 21B death-launch impulses by `dt_sec` (`#1425`; **UNVERIFIED**).
    pub fn step_wave21_death_impulses(&mut self, dt_sec: f32) {
        with_wave21_25_drawer_mut(&self.report, |w| {
            if dt_sec.is_finite() && dt_sec > 0.0 {
                for state in w.active_death_impulses.values_mut() {
                    w.death_impulse_solver.step(state, dt_sec);
                }
            }
        });
    }

    /// Returns the active [`crate::anim::death_impulse::DeathImpulseState`] for `actor_id`, if any.
    pub fn wave21_death_impulse(
        &self,
        actor_id: &str,
    ) -> Option<crate::anim::death_impulse::DeathImpulseState> {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.and_then(|st| st.active_death_impulses.get(actor_id).copied())
        })
    }

    /// Evaluates coordinated `(Option<DeathImpulseState>, dissolve_vec4, hit_flash_vec4)` for
    /// `actor_id`, combining Wave 21B [`crate::anim::death_impulse::DeathImpulseSolver`] (e.g.
    /// `CryoShatter` shatter-dissolve ramp) with `#1406` live dissolve & hit-flash states
    /// (**UNVERIFIED**).
    pub fn eval_wave21_actor_death_and_fx(
        &self,
        actor_id: &str,
    ) -> (
        Option<crate::anim::death_impulse::DeathImpulseState>,
        [f32; 4],
        [f32; 4],
    ) {
        let (base_dissolve, base_flash) = self.eval_actor_skinned_fx_params(actor_id);
        with_wave21_25_drawer_ref(&self.report, |w| {
            let Some(st) = w else {
                return (None, base_dissolve, base_flash);
            };
            let impulse = st.active_death_impulses.get(actor_id).copied();
            let (dissolve, flash) =
                st.coordinate_death_impulse_with_skinned_fx(actor_id, base_dissolve, base_flash);
            (impulse, dissolve, flash)
        })
    }

    /// Drives `#1406` [`crate::anim::gpu::SkinnedMesh::set_death_dissolve`] and
    /// [`crate::anim::gpu::SkinnedMesh::set_hit_flash`] coordinated with live Wave 21B
    /// `DeathImpulseSolver` shatter/death states for `actor_id` (**UNVERIFIED**).
    pub fn apply_wave21_death_impulse_and_skinned_fx(
        &self,
        actor_id: &str,
        mesh: &mut crate::anim::gpu::SkinnedMesh,
    ) -> ([f32; 4], [f32; 4]) {
        let (_, dissolve, flash) = self.eval_wave21_actor_death_and_fx(actor_id);
        mesh.set_death_dissolve(dissolve[3], [dissolve[0], dissolve[1], dissolve[2]]);
        mesh.set_hit_flash(flash[3], [flash[0], flash[1], flash[2]]);
        if dissolve[3] > 0.0 || flash[3] > 0.0 {
            self.with_wave17_drawer_mut(|entry| {
                entry.total_skinned_fx_applied = entry.total_skinned_fx_applied.saturating_add(1);
            });
        }
        (mesh.death_dissolve(), mesh.hit_flash())
    }

    /// Returns the latest live [`crate::viewmodel::tactile::ViewmodelTactileOffset`] (`#1425`).
    pub fn wave21_viewmodel_tactile_offset(&self) -> crate::viewmodel::tactile::ViewmodelTactileOffset {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                crate::viewmodel::tactile::ViewmodelTactileOffset::default,
                |st| st.last_tactile_offset,
            )
        })
    }

    /// Returns the active weapon's [`crate::viewmodel::tactile::ViewmodelWeaponInertia`] (`#1425`).
    pub fn wave21_viewmodel_inertia(&self) -> crate::viewmodel::tactile::ViewmodelWeaponInertia {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                || crate::viewmodel::tactile::viewmodel_family_inertia(WeaponFamily::Pistol),
                |st| st.active_viewmodel_inertia(),
            )
        })
    }

    /// Returns the 5 live Sanctuary neon/hologram sign flicker samples when on `Sanctuary_P` (`#1427`).
    pub fn wave21_sanctuary_signs(
        &self,
    ) -> Option<[crate::ambient_vfx::SanctuarySignFlickerSample; 5]> {
        with_wave21_25_drawer_ref(&self.report, |w| w.and_then(|st| st.sanctuary_signs))
    }

    /// Returns the live Southern Shelf `(FlyntShipEmbers, LiarsBergChimneySmoke)` samples when on
    /// `SouthernShelf_P` (`#1427`).
    pub fn wave21_coastal_plumes(
        &self,
    ) -> Option<(
        crate::ambient_vfx::CoastalEmberSmokeSample,
        crate::ambient_vfx::CoastalEmberSmokeSample,
    )> {
        with_wave21_25_drawer_ref(&self.report, |w| w.and_then(|st| st.coastal_plumes))
    }

    /// Returns the live ground-level wind-drift snow sheet sample on arctic maps (`Ice_P`,
    /// `Glacial_P`, `SouthernShelf_P`, `TundraExpress_P`; `#1427`).
    pub fn wave21_wind_drift_snow(&self) -> Option<crate::ambient_vfx::WindDriftSnowSample> {
        with_wave21_25_drawer_ref(&self.report, |w| w.and_then(|st| st.wind_drift_snow))
    }

    /// Returns the live `(NpcIdleBehaviorState, NpcIdleGazeAngles)` for tracked story NPC
    /// `actor_id` (`#1427`).
    pub fn wave21_npc_idle_state(
        &self,
        actor_id: &str,
    ) -> Option<(
        crate::story_actors::NpcIdleBehaviorState,
        crate::story_actors::NpcIdleGazeAngles,
    )> {
        with_wave21_25_drawer_ref(&self.report, |w| w.and_then(|st| st.npc_idle_state(actor_id)))
    }

    /// Returns the count of currently tracked story NPC idle liveliness controllers (`#1427`).
    pub fn wave21_tracked_npc_count(&self) -> usize {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or(0, |st| st.npc_idle_controllers.len())
        })
    }

    /// Dispatches Wave 24 surface-typed bullet impact VFX into `self.vfx_state` (`#1449`; **UNVERIFIED**).
    pub fn dispatch_wave24_surface_bullet_impact(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        surface: crate::vfx::ImpactSurfaceKind,
    ) -> bool {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.dispatch_surface_bullet_impact(&mut self.vfx_state, pos, normal, surface)
        })
    }

    /// Dispatches Wave 24 per-element muzzle flash VFX into `self.vfx_state` (`#1449`; **UNVERIFIED**).
    pub fn dispatch_wave24_elemental_muzzle_flash(
        &mut self,
        pos: [f32; 3],
        dir: [f32; 3],
        element: VfxElement,
    ) -> bool {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.dispatch_elemental_muzzle_flash(&mut self.vfx_state, pos, dir, element)
        })
    }

    /// Dispatches Wave 24 Boom & Bewm mortar telegraph ring VFX into `self.vfx_state` (`#1449`; **UNVERIFIED**).
    pub fn dispatch_wave24_boss_mortar_telegraph(
        &mut self,
        center: [f32; 3],
        radius_uu: f32,
        urgency_01: f32,
    ) -> bool {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.dispatch_boss_mortar_telegraph(&mut self.vfx_state, center, radius_uu, urgency_01)
        })
    }

    /// Dispatches Wave 24 Captain Flynt 360-degree fire-nova ring VFX into `self.vfx_state` (`#1449`; **UNVERIFIED**).
    pub fn dispatch_wave24_flynt_fire_nova(
        &mut self,
        center: [f32; 3],
        radius_uu: f32,
        intensity: f32,
    ) -> bool {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.dispatch_flynt_fire_nova(&mut self.vfx_state, center, radius_uu, intensity)
        })
    }

    /// Dispatches Wave 24 Bullymong hurled-boulder midair shatter VFX into `self.vfx_state` (`#1449`; **UNVERIFIED**).
    pub fn dispatch_wave24_boulder_midair_shatter(
        &mut self,
        center: [f32; 3],
        incoming_dir: [f32; 3],
        scale: f32,
    ) -> bool {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.dispatch_boulder_midair_shatter(&mut self.vfx_state, center, incoming_dir, scale)
        })
    }

    /// Returns `(surface_impacts, elem_muzzles, mortar_telegraphs, flynt_novas, boulder_shatters)`
    /// dispatched through Wave 24 VFX glue (`#1449`; **UNVERIFIED**).
    pub fn wave24_vfx_dispatch_counts(&self) -> (usize, usize, usize, usize, usize) {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or((0, 0, 0, 0, 0), |st| st.wave24_vfx_counts())
        })
    }

    /// Returns the most recently evaluated Wave 24 air-absorption LPF cutoff in Hz (`#1447`).
    pub fn wave24_last_air_absorption_lpf_hz(&self) -> f32 {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or(
                crate::audio::AIR_ABSORPTION_MAX_LPF_HZ,
                |st| st.last_air_absorption_lpf_hz,
            )
        })
    }

    /// Evaluates Wave 24 spatial air-absorption LPF cutoff (Hz) from this drawer's active camera
    /// eye (defaulting to `[0, 0, 0]` before first view) to `source_pos_uu` (`#1447`; **UNVERIFIED**).
    pub fn wave24_eval_distance_lpf_hz(&mut self, source_pos_uu: [f32; 3]) -> f32 {
        let listener_eye = self.view.map_or([0.0; 3], |v| v.eye);
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.evaluate_distance_air_absorption_lpf_hz(listener_eye, source_pos_uu)
        })
    }

    /// Returns the active Wave 24 [`crate::audio::VehicleEngineAudioParams`] while driving an
    /// Outrunner or Bandit Technical (`None` when on foot; `#1447`).
    pub fn wave24_vehicle_engine_audio(&self) -> Option<crate::audio::VehicleEngineAudioParams> {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.and_then(|st| st.active_vehicle_engine_audio)
        })
    }

    /// Drives Wave 24 [`crate::audio::VehicleEngineAudioParams`] (`Outrunner` / `BanditTechnical`)
    /// directly from `(chassis_label, speed_uu, boost_active, dt_sec)` (passing an empty
    /// `chassis_label` clears engine audio back to `None`; `#1447`; **UNVERIFIED**).
    pub fn update_wave24_vehicle_engine_audio(
        &mut self,
        chassis_label: &str,
        speed_uu: f32,
        boost_active: bool,
        dt_sec: f32,
    ) -> Option<crate::audio::VehicleEngineAudioParams> {
        let view = self.view;
        with_wave21_25_drawer_mut(&self.report, |w| {
            if chassis_label.trim().is_empty() {
                return w.update_vehicle_engine_audio(None, view, dt_sec);
            }
            let hud = crate::sim::DrivingVehicleHudSnapshot {
                chassis_label: chassis_label.to_string(),
                turret_label: String::new(),
                speed_uu,
                boost_fuel: if boost_active { 0.8 } else { 1.0 },
                boost_active,
                health: 1000.0,
                max_health: 1000.0,
            };
            w.update_vehicle_engine_audio(Some(&hud), view, dt_sec)
        })
    }

    /// Returns the active Wave 23B [`crate::ink::InkDistanceProfile`] (`#1446`).
    pub fn ink_distance_profile(&self) -> crate::ink::InkDistanceProfile {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                crate::ink::InkDistanceProfile::default,
                |st| st.ink_distance_profile,
            )
        })
    }

    /// Updates the drawer's Wave 23B [`crate::ink::InkDistanceProfile`] (sanitized) and syncs
    /// far-ink dissolve uniforms immediately when `SceneRenderer` is attached (`#1446`; **UNVERIFIED**).
    pub fn set_ink_distance_profile(&mut self, profile: crate::ink::InkDistanceProfile) {
        let clean = profile.sanitized();
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.set_ink_distance_profile(clean);
            if self.renderer.is_some() {
                w.ink_profile_dirty = false;
            }
        });
        if let Some(renderer) = self.renderer.as_mut() {
            sync_ink_distance_profile_to_renderer(renderer, clean);
        }
    }

    /// Evaluates the drawer's active [`crate::ink::InkDistanceProfile`] comic ink attenuation
    /// weight in `[far_floor, 1.0]` at linear distance `distance_uu` (`#1446`).
    pub fn evaluate_ink_distance_weight(&self, distance_uu: f32) -> f32 {
        self.ink_distance_profile()
            .evaluate_ink_distance_weight(distance_uu)
    }

    /// Attenuates a Sobel comic ink edge alpha in `[0.0, 1.0]` at linear distance `distance_uu`
    /// using the drawer's active [`crate::ink::InkDistanceProfile`] (`#1446`).
    pub fn attenuate_ink_edge_at_distance(&self, edge: f32, distance_uu: f32) -> f32 {
        self.ink_distance_profile().attenuate_edge(edge, distance_uu)
    }

    /// Returns `(current_target, destination_target, is_settled_1e4)` for the live Wave 23B
    /// [`crate::postprocess::PostProcessVolumeBlender`] (`#1446`).
    pub fn pp_volume_blender_state(
        &self,
    ) -> (
        crate::postprocess::PostProcessVolumeTarget,
        crate::postprocess::PostProcessVolumeTarget,
        bool,
    ) {
        with_wave21_25_drawer_ref(&self.report, |w| {
            w.map_or_else(
                || {
                    let def = crate::postprocess::PostProcessVolumeTarget::default();
                    (def, def, true)
                },
                |st| {
                    (
                        st.pp_volume_blender.current(),
                        st.pp_volume_blender.target(),
                        st.pp_volume_blender
                            .is_settled(PP_VOLUME_UPLOAD_DELTA_THRESHOLD),
                    )
                },
            )
        })
    }

    /// Updates the exponential crossfade duration (seconds) on the drawer's live
    /// [`crate::postprocess::PostProcessVolumeBlender`] (`#1446`; **UNVERIFIED**).
    pub fn set_pp_volume_blend_duration_secs(&mut self, duration_secs: f32) {
        with_wave21_25_drawer_mut(&self.report, |w| {
            w.pp_volume_blender.set_blend_duration(duration_secs);
        });
    }

    /// Read-only access to the drawer's manufacturer-tuned [`crate::viewmodel::FiringGlowImpulse`].
    pub fn firing_glow_impulse(&self) -> &crate::viewmodel::FiringGlowImpulse {
        &self.firing_glow_impulse
    }

    /// Active Big Bertha cannon shell visuals drained on the most recent snapshot (`UNVERIFIED`).
    pub fn pending_cannon_shells(&self) -> &[crate::projectiles::CannonShellVisualSample] {
        &self.pending_cannon_shells
    }

    /// Active incoming boss/MIRV grenade fuse warning indicators drained on the most recent snapshot (`UNVERIFIED`).
    pub fn pending_grenade_warnings(&self) -> &[crate::projectiles::GrenadeWarningIndicator] {
        &self.pending_grenade_warnings
    }

    /// Most recent live [`crate::hud_movie::ActionSkillHudCue`] synced on this drawer (`UNVERIFIED`).
    pub fn last_action_skill_hud_cue(&self) -> Option<&crate::hud_movie::ActionSkillHudCue> {
        self.last_action_skill_hud_cue.as_ref()
    }

    /// Most recent live [`crate::missions_movie::MissionTurnInBanner`] synced on this drawer (`UNVERIFIED`).
    pub fn last_mission_turn_in_banner(&self) -> Option<&crate::missions_movie::MissionTurnInBanner> {
        self.last_mission_turn_in_banner.as_ref()
    }

    /// Most recent live [`crate::vendor_movie::VendorAmmoRefillCue`] synced on this drawer (`UNVERIFIED`).
    pub fn last_vendor_ammo_refill_cue(&self) -> Option<&crate::vendor_movie::VendorAmmoRefillCue> {
        self.last_vendor_ammo_refill_cue.as_ref()
    }

    /// Most recent formatted unspent skill points badge synced on this drawer (`UNVERIFIED`).
    pub fn last_unspent_points_badge(&self) -> Option<&str> {
        self.last_unspent_points_badge.as_deref()
    }

    /// Read-only access to the active [`StoryActorLayer`].
    pub fn story_actors(&self) -> &crate::story_actors::StoryActorLayer {
        &self.story_actors
    }

    /// Read-only access to the latest Pause -> `UI_Options` open flag synced from `Snapshot`.
    pub fn is_pause_options_open(&self) -> bool {
        self.pause_options_open
    }

    /// Read-only access to the latest applied [`crate::pause_movie::HostUserOptions`].
    pub fn user_options(&self) -> &crate::pause_movie::HostUserOptions {
        &self.user_options
    }

    /// Non-blocking loadout visual sync helper used by both `encode()` and `shoot()`:
    /// - When `self.async_weapon_worker` (or `self.cooked`) is present, dispatches missing weapon
    ///   slots onto the background worker thread and keeps the previous weapon mesh visible until
    ///   the decoded `WeaponVisualSlot` arrives (zero render-thread `DefStore::open`/BCn hitch!).
    /// - When `self.cooked` is `None` and no async worker is attached (synthetic unit tests),
    ///   falls back directly to `self.weapon_builder`.
    pub(super) fn poll_and_sync_loadout_visuals(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_fmt: wgpu::TextureFormat,
    ) {
        self.bind_viewmodel_directional_shadow_maps(device);
        let mut drained_any = false;
        if let Some(worker) = self.async_weapon_worker.as_mut() {
            let drained = worker.drain_ready(&mut self.prewarmed_weapon_slots);
            drained_any = drained > 0;
        }
        if let Some(updated_slots) = self.pending_loadout_sync.take() {
            if self.async_weapon_worker.is_none()
                && let Some(cooked_dir) = self.cooked.clone()
            {
                self.async_weapon_worker = AsyncWeaponVisualWorker::spawn(cooked_dir);
            }
            if let Some(worker) = self.async_weapon_worker.as_mut() {
                let mut missing = false;
                for (idx, slot) in updated_slots.iter().enumerate() {
                    let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                    let already_loaded = self.weapons.as_ref().is_some_and(|w| {
                        (0..w.slot_count()).any(|i| {
                            w.slot(i).and_then(|s| s.key.as_ref()).is_some_and(|k| k == &wanted)
                        })
                    });
                    let already_prewarmed = self
                        .prewarmed_weapon_slots
                        .iter()
                        .any(|v| v.key.as_ref() == Some(&wanted));
                    if !already_loaded && !already_prewarmed && !worker.is_failed(&wanted) {
                        if worker.enqueue(idx, slot) {
                            missing = true;
                        }
                    }
                }
                if missing {
                    // Hold pending slots and keep previous weapon mesh visible until worker completes!
                    self.pending_async_loadout_slots = Some(updated_slots);
                    return;
                }
            }
            self.pending_async_loadout_slots = Some(updated_slots);
            drained_any = true;
        }
        if !drained_any {
            return;
        }
        let Some(updated_slots) = self.pending_async_loadout_slots.clone() else {
            return;
        };
        if let Some(worker) = self.async_weapon_worker.as_ref()
            && !worker.is_disconnected()
        {
            let still_waiting = updated_slots.iter().any(|slot| {
                let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                let already_loaded = self.weapons.as_ref().is_some_and(|w| {
                    (0..w.slot_count()).any(|i| {
                        w.slot(i).and_then(|s| s.key.as_ref()).is_some_and(|k| k == &wanted)
                    })
                });
                let already_prewarmed = self
                    .prewarmed_weapon_slots
                    .iter()
                    .any(|v| v.key.as_ref() == Some(&wanted));
                !already_loaded && !already_prewarmed && !worker.is_failed(&wanted)
            });
            if still_waiting {
                return;
            }
        }
        self.pending_async_loadout_slots = None;
        if self.weapons.is_none() && !updated_slots.is_empty() {
            self.weapons = Some(LoadoutVisuals::new(Vec::new()));
        }
        let use_async_only = self.async_weapon_worker.is_some();
        if let Some(weapons) = &mut self.weapons
            && (self.weapon_builder.is_some()
                || !self.prewarmed_weapon_slots.is_empty()
                || use_async_only)
        {
            let prewarmed = &mut self.prewarmed_weapon_slots;
            let builder = &mut self.weapon_builder;
            weapons.sync_slots(&updated_slots, device, queue, scene_fmt, &mut |idx, slot| {
                let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                if let Some(pos) = prewarmed
                    .iter()
                    .position(|v| v.key.as_ref() == Some(&wanted))
                {
                    return Ok(prewarmed.remove(pos));
                }
                if !use_async_only && let Some(b) = builder.as_mut() {
                    b(idx, slot)
                } else {
                    Err("weapon visual slot still decoding or unavailable".to_string())
                }
            });
            if weapons.slot_count() == 0 {
                if let Some(arms) = &mut self.arms
                    && self.pending_active_slot.is_none()
                {
                    arms.set_unarmed(true);
                }
            } else {
                if let Some(slot_idx) = self.pending_active_slot {
                    weapons.set_active(slot_idx);
                }
                if let Some(arms) = &mut self.arms {
                    arms.set_unarmed(false);
                    arms.set_weapon_family(weapons.active_family());
                }
            }
            self.bind_viewmodel_directional_shadow_maps(device);
        }
    }

    /// Attaches pre-extracted cooked `Part_VoG_Echo` assets for [`AngelVogPass`] (Wave 5 P5-01 / P5-19).
    pub fn with_angel_vog_assets(
        mut self,
        assets: Option<ow_assets::vog_assets::VogEchoAssets>,
    ) -> PlayDrawer {
        if let Some(ref a) = assets {
            self.angel_vog_state.apply_assets(a);
        }
        self.angel_vog_assets = assets;
        self
    }

    /// Configures the Borderlands 2 install root (or `WillowGame/Movies` folder) on
    /// [`AngelVogState`] so VoG calls automatically stream Bink 1 (`BIK*`) or Bink 2 (`KB2*` via
    /// `ow-bink2-bridge.exe` + installed `bink2w32.dll`) videos when present, falling back cleanly
    /// to the RMS-animated `Tex_StaticAngelMonitor` flipbook when unavailable.
    pub fn with_angel_vog_movies_root(mut self, install_root: &Path) -> PlayDrawer {
        self.angel_vog_state.set_movies_root(install_root);
        self
    }

    /// Read-only view of the live screen-space `Part_VoG_Echo` Angel/Lilith hologram state.
    pub fn angel_vog_state(&self) -> &crate::angel_vog::AngelVogState {
        &self.angel_vog_state
    }

    /// Mutable access to the live screen-space `Part_VoG_Echo` Angel/Lilith hologram state.
    pub fn angel_vog_state_mut(&mut self) -> &mut crate::angel_vog::AngelVogState {
        &mut self.angel_vog_state
    }

    /// Read-only view of the attached `AngelVogPass` GPU renderer, if attached.
    pub fn angel_vog_pass(&self) -> Option<&crate::angel_vog::AngelVogPass> {
        self.angel_vog_pass.as_ref()
    }

    /// Attaches initial [`HostUserOptions`] and applies them live to FOV and 4-bus audio volumes
    /// (Wave 5 P5-04 / P5-13 / P5-19).
    pub fn with_user_options(mut self, options: crate::pause_movie::HostUserOptions) -> PlayDrawer {
        self.apply_user_options(&options);
        self
    }

    /// Applies sanitized [`HostUserOptions`] live onto 4-bus audio volumes (`audio.apply_user_options`),
    /// horizontal FOV (`self.fov_deg`), and `ActionBridge::set_user_options` (Wave 5 P5-04 / P5-13 / P5-19).
    ///
    /// On integrated/software GPU adapters, untouched default graphics toggles
    /// (`HostUserOptions::default()`) are adapted via [`HostUserOptions::for_device_type`] so
    /// iGPU fast mode is not clobbered on startup; any explicit user graphics toggle is honored.
    pub fn apply_user_options(&mut self, options: &crate::pause_movie::HostUserOptions) {
        let mut sanitized = options.sanitized();
        let default_opts = crate::pause_movie::HostUserOptions::default();
        let raw_gfx = (
            sanitized.ssao_enabled,
            sanitized.bloom_enabled,
            sanitized.ink_outlines_enabled,
            sanitized.shadow_quality,
            sanitized.render_scale_pct,
            sanitized.dof_enabled,
            sanitized.light_shafts_enabled,
            sanitized.dynamic_lights_budget,
            sanitized.gpu_fast_mode,
        );
        let default_gfx = (
            default_opts.ssao_enabled,
            default_opts.bloom_enabled,
            default_opts.ink_outlines_enabled,
            default_opts.shadow_quality,
            default_opts.render_scale_pct,
            default_opts.dof_enabled,
            default_opts.light_shafts_enabled,
            default_opts.dynamic_lights_budget,
            default_opts.gpu_fast_mode,
        );
        let is_igpu = self.is_integrated_gpu_profile_active();
        let overridden = self.with_wave17_drawer_mut(|entry| {
            if raw_gfx != default_gfx {
                entry.graphics_options_overridden = true;
            } else if let Some(prev) = entry.last_raw_graphics_options
                && prev != raw_gfx
            {
                entry.graphics_options_overridden = true;
            }
            entry.last_raw_graphics_options = Some(raw_gfx);
            entry.graphics_options_overridden
        });
        if is_igpu && !overridden && raw_gfx == default_gfx {
            let igpu_opts = crate::pause_movie::HostUserOptions::for_device_type(
                wgpu::DeviceType::IntegratedGpu,
            );
            sanitized.render_scale_pct = igpu_opts.render_scale_pct;
            sanitized.ssao_enabled = igpu_opts.ssao_enabled;
            sanitized.bloom_enabled = igpu_opts.bloom_enabled;
            sanitized.dof_enabled = igpu_opts.dof_enabled;
            sanitized.light_shafts_enabled = igpu_opts.light_shafts_enabled;
            sanitized.shadow_quality = igpu_opts.shadow_quality;
            sanitized.dynamic_lights_budget = igpu_opts.dynamic_lights_budget;
        }
        self.user_options = sanitized;
        self.fov_deg = f64::from(sanitized.fov_deg).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        if let Some(audio) = self.audio.as_mut() {
            audio.apply_user_options(&sanitized);
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_user_options(&sanitized);
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_3d_wrap(sanitized.hud_3d_wrap);
        }
        self.sync_wave17_graphics_toggles_to_renderer();
        if self.last_applied_options_rev == 0 {
            self.last_applied_options_rev = 1;
        }
    }

    /// Returns the live requested Borderless Fullscreen display mode once user options have been
    /// applied (`None` before first apply so startup window mode stays untouched).
    pub fn desired_borderless_fullscreen(&self) -> Option<bool> {
        (self.last_applied_options_rev > 0).then_some(self.user_options.borderless_fullscreen)
    }

    /// Applies [`HostUserOptions::borderless_fullscreen`] live onto a `winit::window::Window`
    /// whenever the current fullscreen state differs from the requested setting (**UNVERIFIED**).
    pub fn apply_borderless_fullscreen_to_window(&self, window: &winit::window::Window) {
        let Some(want_borderless) = self.desired_borderless_fullscreen() else {
            return;
        };
        let is_fs = window.fullscreen().is_some();
        if want_borderless && !is_fs {
            window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
        } else if !want_borderless && is_fs {
            window.set_fullscreen(None);
        }
    }

    /// Resolves authoritative scoped-vs-reflex ADS handoff using
    /// [`LoadoutVisuals::active_scoped_ads_handoff`] when 3D weapon slots are assembled so reflex
    /// optics (`bScoped = false`, e.g. `Pistol_Scope_Dahl`, `SG_Scope_Torgue`) keep the 3D weapon
    /// viewmodel visible at full ADS with no sniper scope overlay, while magnifying scopes
    /// (`bScoped = true`) fade across `0.72..=0.92` and hide the viewmodel at `0.827`
    /// (Wave 5A P5-03 / P5-19).
    pub(in crate::play) fn resolve_scoped_ads_handoff(&self) -> (Option<ScopeOverlayState>, bool) {
        let modal_open = self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || self.driving_vehicle_hud.is_some();
        if modal_open {
            return (None, self.hide_viewmodel_for_scope);
        }
        let Some(weapons) = self.weapons.as_ref().filter(|w| w.slot_count() > 0) else {
            return (self.scope_overlay, self.hide_viewmodel_for_scope);
        };
        let handoff = weapons.active_scoped_ads_handoff();
        if !handoff.is_scoped {
            // Iron sights or reflex optics (`bScoped = false`): never trigger magnifying sniper
            // scope overlay and never hide the 3D weapon viewmodel for scope zoom!
            return (None, false);
        }
        let blend = if self.active_ads_blend.is_finite() {
            self.active_ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alpha = handoff.scope_overlay_alpha(blend);
        let hide_vm = handoff.should_hide_viewmodel(blend);
        let scope_overlay = (alpha > 0.01).then(|| {
            if let Some(mut existing) = self.scope_overlay {
                existing.alpha = alpha;
                existing
            } else {
                let mfr = self
                    .loadout_hud
                    .as_ref()
                    .map(|h| h.manufacturer.as_str())
                    .unwrap_or("");
                let base_fov = self.fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG) as f32;
                let end_fov = handoff.zoomed_end_fov_deg.clamp(5.0, base_fov);
                ScopeOverlayState {
                    alpha,
                    zoom_magnification: (base_fov / end_fov).clamp(1.0, 16.0),
                    style: crate::overlay::ScopeReticleStyle::from_manufacturer(mfr),
                    element_rgb: None,
                    ammo_ratio: 1.0,
                }
            }
        });
        (scope_overlay, hide_vm)
    }

    /// Attaches a pre-spawned background [`crate::story_actors::StoryCastLoadHandle`] so cooked 3D
    /// opening-campaign story characters load concurrently with `Scene::load` and upload as soon as
    /// ready (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_story_cast_handle(
        mut self,
        handle: crate::story_actors::StoryCastLoadHandle,
    ) -> PlayDrawer {
        self.story_cast_handle = Some(handle);
        self
    }

    /// Attaches a pre-spawned background [`crate::loot_meshes::LootContainerMeshLoadHandle`] so
    /// cooked 3D skeletal loot containers (Bullymong piles, boxes, ammo chests, lockers) upload
    /// and render as soon as their templates finish decoding (**UNVERIFIED**).
    pub fn with_loot_container_meshes_handle(
        mut self,
        handle: crate::loot_meshes::LootContainerMeshLoadHandle,
    ) -> PlayDrawer {
        self.loot_container_meshes_handle = Some(handle);
        self
    }

    /// Attaches a pre-spawned background [`crate::loot_meshes::StaticPickupCatalogLoadHandle`]
    /// decoded from the map's already-open packages so ammo, cash, health, and eridium drops
    /// render in 3D with zero synchronous `DefStore::open` stalls on chest open (**UNVERIFIED**).
    pub fn with_static_pickup_catalog_handle(
        mut self,
        handle: crate::loot_meshes::StaticPickupCatalogLoadHandle,
    ) -> PlayDrawer {
        self.static_pickup_catalog_handle = Some(handle);
        self
    }

    /// Attaches an externally managed background pickup mesh decode channel pair `(req_tx, res_rx)`
    /// to [`WorldPickupMeshLayer`] so `!Send` decoders (`DefStore` + `ObjectSpace`) can live inside
    /// a dedicated worker thread without ever blocking the render thread (**UNVERIFIED**).
    pub fn with_async_pickup_channel(
        mut self,
        req_tx: mpsc::Sender<crate::loot_meshes::PickupDecodeRequest>,
        res_rx: mpsc::Receiver<crate::loot_meshes::PickupDecodeResponse>,
    ) -> PlayDrawer {
        self.world_pickups.attach_async_channel(req_tx, res_rx);
        self
    }

    /// Attaches a persistent background pickup mesh decode worker to [`WorldPickupMeshLayer`] so
    /// newly dropped weapons/gear never block the render thread on cache misses (**UNVERIFIED**).
    pub fn with_async_pickup_decoder<F>(mut self, decoder: F) -> PlayDrawer
    where
        F: FnMut(crate::loot_meshes::PickupDecodeRequest) -> Option<crate::viewmodel::WeaponVisualSlot>
            + Send
            + 'static,
    {
        self.world_pickups.attach_async_decoder(decoder);
        self
    }

    /// Configures the installed cooked package directory for lazy 3D inventory weapon thumbnail rendering
    /// (`None` in headless/synthetic tests; lane VP-INV3).
    pub fn with_cooked(mut self, cooked: Option<PathBuf>) -> PlayDrawer {
        self.cooked = cooked;
        self
    }

    /// Connects the shared [`ActionBridge`] so [`PlayDrawer::window_event`] routes Inventory mouse hover,
    /// clicks, drag-and-drop, wheel scroll, and Inspect orbit/zoom back to [`PlayWorld`] (lane P5).
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> PlayDrawer {
        self.kismet_camera_fade = None;
        self.live_matinee_fade_alpha = None;
        self.last_bridged_matinee_ak_events.clear();
        self.last_kismet_bridge_key = Some(wave5_bridge_key(&bridge));
        self.action_bridge = Some(bridge);
        self
    }

    /// Overrides the default 3rd-person Maya ECHO stage framing preset (lane P5).
    pub fn with_maya_stage_config(mut self, config: MayaStageConfig) -> PlayDrawer {
        self.maya_stage_config = config.sanitized();
        if let Some(maya) = self.inventory_maya.as_mut() {
            *maya.config_mut() = self.maya_stage_config;
        }
        self
    }

    /// True once [`InventoryMayaStage`] has been lazily initialized on the first visible Inventory frame.
    pub fn has_inventory_maya(&self) -> bool {
        self.inventory_maya.is_some()
    }

    /// Publishes [`LiveMayaSkillModifiers`] from `WindowedUiLayer::skill_tree()` into `ActionBridge` ONLY when
    /// `MayaSkillTreeState::revision()` advances (0 idle work per frame; lane SM2-SKILLS-LIVE-AND-POLISH).
    pub(in crate::play) fn publish_skill_modifiers_if_changed(&mut self) {
        let Some(bridge) = self.action_bridge.as_ref() else {
            return;
        };
        let Some(ui) = self.ui.as_ref() else {
            return;
        };
        let rev = ui.skill_tree().revision();
        if rev != self.last_published_skill_revision {
            let tree = ui.skill_tree();
            let mods = LiveMayaSkillModifiers::from_skill_tree(tree);
            bridge.push_skill_modifiers(mods);
            let mut allocs = Vec::new();
            let action = tree.action_skill();
            if action.rank > 0 {
                allocs.push(SaveSkillAllocation::new(action.id.clone(), action.rank));
            }
            for branch in tree.branches() {
                for node in &branch.nodes {
                    if node.rank > 0 {
                        allocs.push(SaveSkillAllocation::new(node.id.clone(), node.rank));
                    }
                }
            }
            bridge.set_skill_allocations_from_ui(tree.available_points(), allocs);
            self.last_published_skill_revision = rev;
        }
    }

    /// True once [`InventoryThumbLayer`] has been lazily initialized on the first open native inventory frame.
    pub fn has_inventory_thumbs(&self) -> bool {
        self.inventory_thumbs.is_some()
    }

    /// Routes pointer events through `WindowedUiLayer::handle_status_tab_click` first (top-bar tabs and
    /// Maya Skills Tree nodes), then through [`InventoryPointerState`] ONLY while on `StatusMenuTab::Inventory`
    /// (`wants_inventory_3d_overlay() == true`).
    pub(in crate::play) fn handle_inventory_window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
        let Some(inv_view) = self.inventory_ui.as_deref() else {
            return;
        };
        let viewport = self.size.or(self.window).unwrap_or((1280, 720));

        let prev_cursor_pos = self.last_cursor_physical_pos;
        let mut pointer_moved = false;
        if let WindowEvent::CursorMoved { position, .. } = event {
            if position.x.is_finite() && position.y.is_finite() {
                let next = (position.x as f32, position.y as f32);
                pointer_moved = prev_cursor_pos.is_some_and(|prev| prev != next);
                self.last_cursor_physical_pos = Some(next);
            }
        } else if matches!(event, WindowEvent::Focused(false)) {
            self.last_cursor_physical_pos = None;
        }

        // Route left-clicks FIRST through `WindowedUiLayer::handle_status_tab_click_outcome` (top-bar tabs
        // `Mission|Map|Inventory|Skills|Badass`, native Skills `getBounds` cells/arrows/close, and fallback nodes).
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && let Some((px, py)) = self.last_cursor_physical_pos
            && let Some(ui) = self.ui.as_mut()
        {
            let prev_tab = ui.active_status_tab();
            match ui.handle_status_tab_click_outcome(px, py, viewport) {
                ui_layer::StatusTabClickOutcome::CloseMenu => {
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.push_inventory_mouse(InventoryMouseCommand::Close);
                    }
                    return;
                }
                ui_layer::StatusTabClickOutcome::Consumed => {
                    let next_tab = ui.active_status_tab();
                    self.active_status_tab = next_tab;
                    if next_tab != prev_tab {
                        self.inventory_pointer.reset_interaction();
                        if !next_tab.is_inventory() {
                            let _ = ui.set_inventory_hover(None, None);
                        }
                        let _ = ui.clear_non_inventory_hover();
                        if next_tab == StatusMenuTab::Map {
                            sync_map_live_pose(ui, &self.map_name, self.view);
                        }
                        if let Some(bridge) = self.action_bridge.as_ref() {
                            bridge.push_inventory_mouse(InventoryMouseCommand::SelectStatusTab(next_tab));
                        }
                    }
                    self.publish_skill_modifiers_if_changed();
                    return;
                }
                ui_layer::StatusTabClickOutcome::Ignored => {}
            }
        }

        // Skip Inventory cell hit-testing/hover whenever on a non-Inventory tab (`!wants_inventory_3d_overlay()`).
        if !self.wants_inventory_3d_overlay() {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(stage_pos) = normalize_pointer_to_stage((position.x, position.y), viewport) {
                        self.inventory_pointer.set_last_pos_stage(stage_pos);
                    }
                    if let (Some((px, py)), Some(ui)) =
                        (self.last_cursor_physical_pos, self.ui.as_mut())
                    {
                        if ui.is_active_native_non_inventory_ready() {
                            if pointer_moved {
                                let _ = ui.handle_status_tab_hover(px, py, viewport);
                            }
                        } else {
                            let nav_tab = ui
                                .hit_test_status_tab(px, py, viewport)
                                .map(StatusMenuTab::index);
                            ui.set_inventory_hover(None, nav_tab);
                        }
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let y = match delta {
                        MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                        MouseScrollDelta::PixelDelta(pos) => pos.y,
                    };
                    if let Some(ui) = self.ui.as_mut() {
                        let _ = ui.handle_status_tab_wheel(y);
                    }
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let native_tab_active = self
                        .ui
                        .as_ref()
                        .is_some_and(WindowedUiLayer::is_active_native_non_inventory_ready);
                    let close_hit = !native_tab_active
                        && self.inventory_pointer.last_pos_stage().is_some_and(|(sx, sy)| {
                            self.ui
                                .as_ref()
                                .and_then(WindowedUiLayer::inventory_visual_layout)
                                .and_then(|l| l.close_button_rect)
                                .is_some_and(|r| point_in_rect(sx, sy, r))
                        });
                    if close_hit
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        bridge.push_inventory_mouse(InventoryMouseCommand::Close);
                    }
                }
                WindowEvent::Focused(false) => {
                    self.inventory_pointer.reset();
                    if let Some(ui) = self.ui.as_mut() {
                        ui.set_inventory_hover(None, None);
                        let _ = ui.clear_non_inventory_hover();
                    }
                }
                _ => {}
            }
            return;
        }

        let layout = self
            .ui
            .as_ref()
            .and_then(WindowedUiLayer::inventory_visual_layout);
        let output = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(stage_pos) = normalize_pointer_to_stage((position.x, position.y), viewport) else {
                    return;
                };
                self.inventory_pointer
                    .on_cursor_moved(stage_pos, layout, inv_view)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.inventory_pointer.on_left_button(
                *state == ElementState::Pressed,
                Instant::now(),
                layout,
                inv_view,
            ),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => self
                .inventory_pointer
                .on_right_button(*state == ElementState::Pressed, inv_view),
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(pos) => pos.y,
                };
                self.inventory_pointer.on_wheel(y, inv_view)
            }
            WindowEvent::Focused(false) => {
                self.inventory_pointer.reset();
                InventoryPointerOutput {
                    commands: Vec::new(),
                    hover_update: Some((None, None)),
                }
            }
            _ => return,
        };

        if let Some((hover_target, nav_tab)) = output.hover_update
            && let Some(ui) = self.ui.as_mut()
        {
            let cell_path = match hover_target {
                Some(InventoryHoverTarget::EquippedCell(slot)) => {
                    Bl2InventoryDriver::equipped_cell_path(slot)
                }
                Some(InventoryHoverTarget::BackpackVisible(vis_idx)) => ui
                    .inventory_backpack_cell_path(vis_idx)
                    .map(str::to_string),
                None => None,
            };
            ui.set_inventory_hover(cell_path.as_deref(), nav_tab);
        }

        if let Some(bridge) = self.action_bridge.as_ref() {
            for cmd in output.commands {
                bridge.push_inventory_mouse(cmd);
            }
        }
    }

    /// Polls non-blocking background pre-warm receivers and installs any already-completed off-thread results
    /// immediately (used on early Inventory open so background work is never duplicated).
    pub(in crate::play) fn poll_ready_prewarm_receivers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) {
        if let Some(rx) = self.prewarm_maya_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_maya_rx = None;
                    if let Ok(prepared) = res
                        && self.inventory_maya.as_ref().is_none_or(|m| !m.is_initialized())
                    {
                        let shared = self
                            .inventory_thumbs
                            .as_ref()
                            .map(InventoryThumbLayer::shared_skinned_pipelines);
                        let maya = self.inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(self.cooked.clone(), format)
                                .with_config(self.maya_stage_config)
                        });
                        maya.install_prepared(device, queue, shared, prepared);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_maya_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = self.prewarm_startup_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_startup_rx = None;
                    if let Ok(ctx) = res {
                        let thumbs = self.inventory_thumbs.get_or_insert_with(|| {
                            InventoryThumbLayer::new(device, format, self.cooked.clone())
                        });
                        thumbs.install_prewarmed_startup(ctx);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_startup_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    /// Executes AT MOST ONE lightweight Inventory pre-warm slice on a closed gameplay idle frame so closed FPS
    /// stays smooth while eliminating the first-open hitch (`1,330 ms -> < 16 ms`; lane T1-WIRE).
    pub(in crate::play) fn step_inventory_prewarm_slice(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
    ) {
        // Slice A: Construct `InventoryThumbLayer` (compiles ONE shared `Arc<SkinnedSharedPipelines>`).
        if self.inventory_thumbs.is_none() {
            self.inventory_thumbs = Some(InventoryThumbLayer::new(device, format, self.cooked.clone()));
            return;
        }

        // Slice B: Once off-thread `PreparedMayaAssets` arrives, upload onto GPU with shared pipelines (~3.8 ms).
        if let Some(rx) = self.prewarm_maya_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_maya_rx = None;
                    if let Ok(prepared) = res
                        && self.inventory_maya.as_ref().is_none_or(|m| !m.is_initialized())
                    {
                        let shared = self
                            .inventory_thumbs
                            .as_ref()
                            .map(InventoryThumbLayer::shared_skinned_pipelines);
                        let maya = self.inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(self.cooked.clone(), format)
                                .with_config(self.maya_stage_config)
                        });
                        maya.install_prepared(device, queue, shared, prepared);
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_maya_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // Slice C: Once off-thread `PrewarmedStartupContext` arrives, seed base gear meshes + `Startup.upk`.
        if let Some(rx) = self.prewarm_startup_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_startup_rx = None;
                    if let Ok(ctx) = res
                        && let Some(thumbs) = self.inventory_thumbs.as_mut()
                    {
                        thumbs.install_prewarmed_startup(ctx);
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_startup_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // Slices D..K: Incrementally load & boot `StatusMenu.swf` at 2 ticks/frame until booted.
        if let Some(ui) = self.ui.as_mut()
            && ui.has_bl2_inventory()
            && !ui.is_bl2_inventory_ready()
            && !ui.is_inventory_boot_failed()
        {
            let _ = ui.prewarm_inventory_step(viewport_size, 2);
            return;
        }

        // Slice K+: Once `StatusMenu.swf` is booted, warm `owRows` + `ItemCard` glyphs + Vulkan texture once
        // (skipped if the player already opened Inventory early so stale startup state is never re-synced).
        if !self.prewarm_ui_synced
            && !self.recorded_first_open
            && let (Some(ui), Some(view)) = (self.ui.as_mut(), self.prewarm_inventory_view.as_ref())
            && ui.is_bl2_inventory_ready()
        {
            if ui.prewarm_inventory_sync_step(device, view) {
                self.prewarm_ui_synced = true;
            }
            return;
        }

        // Slices L..L+3: Prime 1 equipped weapon thumbnail per idle frame directly from `self.weapons`.
        let max_slots = self.prewarm_loadout_slots.len().min(MAX_LOADOUT_SLOTS);
        while self.prewarm_primed_weapons < max_slots {
            let idx = self.prewarm_primed_weapons;
            self.prewarm_primed_weapons += 1;
            if let (Some(thumbs), Some(weapons)) = (self.inventory_thumbs.as_mut(), self.weapons.as_ref())
                && let Some(visual) = weapons.slot(idx)
                && let Some(slot) = self.prewarm_loadout_slots.get(idx)
                && thumbs
                    .prime_from_visual_slot(device, queue, (idx + 1) as u64, slot, visual)
                    .is_ok_and(|inserted| inserted)
            {
                return;
            }
        }

        // Mark pre-warm complete only once both background receivers have drained and all slices finished.
        let ui_ready = self.ui.as_ref().is_none_or(|u| {
            !u.has_bl2_inventory() || u.is_inventory_prewarmed() || u.is_inventory_boot_failed()
        });
        let ui_sync_ready = self.prewarm_inventory_view.is_none()
            || self.prewarm_ui_synced
            || self.ui.as_ref().is_none_or(|u| !u.has_bl2_inventory() || u.is_inventory_boot_failed());
        if self.prewarm_maya_rx.is_none()
            && self.prewarm_startup_rx.is_none()
            && ui_ready
            && ui_sync_ready
            && self.prewarm_primed_weapons >= max_slots
        {
            self.inventory_prewarm_done = true;
            self.report.borrow_mut().inventory_prewarm_done_frame = Some(self.presented);
        }
    }

    pub(in crate::play) fn shoot(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, path: &PathBuf) -> Result<PathBuf, String> {
        let (view, size) = (self.view.ok_or("no view yet")?, self.size.ok_or("no frame yet")?);
        let active_fov_deg = self
            .title_card_fov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            .unwrap_or_else(|| {
                self.effective_fov_deg
                    .filter(|f| f.is_finite())
                    .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            });
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
        let _ = self.sync_frame_dynamic_lights(queue, view.eye);
        let _ = self.sync_camera_post_process(view.eye);
        if let Some(ambient) = self.ambient_vfx.as_mut() {
            ambient.set_screen_splat_viewport_aspect(size.0 as f32 / size.1.max(1) as f32);
        }
        let active_world_discovery = self.active_world_discovery();
        let scene_fmt = self
            .renderer
            .as_ref()
            .ok_or("the scene is not attached")?
            .scene_color_format();
        {
            let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
            if !self.pending_door_updates.is_empty() {
                for u in self.pending_door_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if !self.pending_loot_updates.is_empty() {
                for u in self.pending_loot_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if self.pending_visibility_reset {
                renderer.reset_actor_visibility();
                self.pending_visibility_reset = false;
            }
            if !self.pending_visibility_overrides.is_empty() {
                for (path, visible) in self.pending_visibility_overrides.drain(..) {
                    let _ = resolve_and_apply_actor_visibility(
                        renderer,
                        self.dynamic_actors_scene.as_ref(),
                        &path,
                        visible,
                    );
                }
            }
        }
        self.poll_and_sync_loadout_visuals(device, queue, scene_fmt);
        if self.last_camera_post_process.is_none() {
            let _ = self.sync_camera_post_process(view.eye);
        }
        let lighting = apply_biome_atmosphere_to_lighting(self.lighting, self.biome_atmosphere);
        let feel_offset = self.feel_offset;
        let combat_viewmodel_pose = self.combat_viewmodel_pose;
        let has_3d_viewmodel =
            self.arms.is_some() || self.weapons.as_ref().is_some_and(|w| w.slot_count() > 0);
        let (resolved_scope_overlay, resolved_scope_hide_vm) = self.resolve_scoped_ads_handoff();
        let boss_intro_active_for_shot = self.boss_intro_card.is_some();
        let _ = self.sync_actor_status_visuals_from_bridge(0.0);
        let w13_reticle = self.last_reticle_feedback();
        let w13_veh_hud = self.build_live_vehicle_hud_state();
        let w13_toasts = self.cloned_mirrored_hud_toasts();
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        let maya_elapsed_secs = self.vfx_sim_time.as_secs_f32();
        let maya_stage_config = self.maya_stage_config;
        let live_viewmodel_hfov_deg = self.live_viewmodel_hfov_deg;
        let mission_tracker_unlocked =
            mission_tracker_unlocked_for_hud(self.hud_booted, self.hud_bootup);
        let (
            arms,
            weapons,
            vfx_renderer,
            vfx_state,
            ambient_vfx,
            pawns,
            ui,
            hud,
            loadout_hud,
            inventory_ui,
            cooked,
            inventory_thumbs,
            inventory_maya,
            weapon_builder,
            thumb_weapon_builder,
            gear_builder,
            angel_vog_pass,
            angel_vog_state,
        ) = (
            &mut self.arms,
            &mut self.weapons,
            &mut self.vfx_renderer,
            &self.vfx_state,
            self.ambient_vfx.as_ref(),
            &mut self.pawns,
            &mut self.ui,
            self.hud.as_ref(),
            self.loadout_hud.as_ref(),
            self.inventory_ui.as_deref(),
            &self.cooked,
            &mut self.inventory_thumbs,
            &mut self.inventory_maya,
            &mut self.weapon_builder,
            &mut self.thumb_weapon_builder,
            &mut self.gear_builder,
            &mut self.angel_vog_pass,
            &self.angel_vog_state,
        );
        let has_ui = ui.as_ref().is_some_and(WindowedUiLayer::has_active_movies);
        let has_hud_ui = ui.as_ref().is_some_and(WindowedUiLayer::has_active_hud_movies);
        let wants_inv_3d = ui.as_ref().map_or(
            self.active_status_tab.is_inventory(),
            WindowedUiLayer::wants_inventory_3d_overlay,
        );
        let bl2_state = ui
            .as_ref()
            .is_some_and(WindowedUiLayer::has_bl2_hud)
            .then(|| {
                let mut st = super::super::ui_layer::build_bl2_hud_state_from_snapshot_with_reticle(
                    hud,
                    loadout_hud,
                    self.mission_tracker.as_ref(),
                    self.down_phase,
                    self.ffyl_remaining_ratio,
                    self.second_wind_active,
                    self.status_toast.as_deref(),
                    self.injured_tip.as_deref(),
                    self.interact_prompt.as_deref(),
                    w13_reticle.as_ref(),
                )
                .with_vehicle(w13_veh_hud.clone());
                if let Some((cur, max)) = self.grenade_counts {
                    st.grenades = cur.min(max);
                    st.grenades_max = max;
                }
                if let Some(ref toasts) = w13_toasts {
                    st.hud_toasts = toasts.clone();
                }
                st.level_up_count = self.level_up_count;
                // Decouple crosshair/ammo HUD from 3D weapon mesh readiness: authoritative
                // equipped state comes from `loadout_hud` / `pending_active_slot`, not GPU meshes.
                if loadout_hud.is_none() && self.pending_active_slot.is_none() {
                    st.weapon_out = false;
                }
                let boss_card_active = self.boss_intro_card.is_some();
                let (live_echo, live_subtitle, live_subtitle_dur) = if boss_card_active {
                    (None, None, None)
                } else {
                    resolve_live_echo_and_subtitle(
                        self.audio.is_some(),
                        self.audio_saw_story_dialog,
                        self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                        self.audio.as_ref().is_some_and(|a| {
                            a.engine().has_pending_dialog_audio()
                                || a.engine().dialog_queue().pending_count() > 0
                        }),
                        self.echo_caller.as_ref(),
                        self.dialog_subtitle
                            .as_ref()
                            .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                    )
                };
                st.hud_booted = self.hud_booted;
                st.boss_intro_card = self.boss_intro_card.clone();
                st.world_discovery = (!boss_card_active).then(|| active_world_discovery.clone()).flatten();
                st.echo_caller = live_echo;
                st.mission_fanfare = (!boss_card_active).then(|| self.mission_fanfare.clone()).flatten();
                st.hud_bootup = (!boss_card_active).then_some(self.hud_bootup).flatten();
                st.world_waypoint = (!boss_card_active).then_some(self.world_waypoint).flatten();
                st.dialog_subtitle = live_subtitle;
                st.dialog_subtitle_duration_sec = live_subtitle_dur;
                if !boss_card_active && !self.xp_popups.is_empty() {
                    st.xp_popups = self
                        .xp_popups
                        .iter()
                        .take(crate::hud_movie::HUD_MAX_XP_POPUPS)
                        .map(|p| {
                            let max_age = if p.max_age_s.is_finite() && p.max_age_s > 1e-4 {
                                p.max_age_s
                            } else {
                                1.6
                            };
                            let age = if p.age_s.is_finite() { p.age_s } else { 0.0 };
                            (p.xp_amount, (age / max_age).clamp(0.0, 1.0))
                        })
                        .collect();
                }
                if ui
                    .as_ref()
                    .is_some_and(WindowedUiLayer::is_bl2_minimap_ready)
                    && !boss_card_active
                    && self.hud_booted
                    && let Some(ref mm) = self.minimap
                    && mm.visible
                {
                    st.show_minimap = true;
                    st.minimap = Some(hud_minimap_state_from_overlay(mm));
                }
                st
            });
        let vendor_ui = self.vendor_ui.as_ref();
        let front_end_menu = self.front_end_menu.as_ref();
        let pause_menu = self.pause_menu.as_ref();
        let fast_travel_menu = self.fast_travel_menu.as_ref();
        let vendor_details = self.vendor_details.clone();
        let vendor_thumb_payload = self.vendor_thumb_payload.as_ref();
        let rerez_visual = self.rerez_visual;
        let menu_podium_avatar = self.menu_podium_avatar;
        let active_podium_class = self.active_podium_class;
        let scope_overlay = resolved_scope_overlay;
        let scope_family = self
            .loadout_hud
            .as_ref()
            .map(|h| h.weapon_family)
            .or_else(|| weapons.as_ref().map(LoadoutVisuals::active_family))
            .unwrap_or(WeaponFamily::Pistol);
        let scope_mfr = self
            .loadout_hud
            .as_ref()
            .map(|h| h.manufacturer.clone());
        let rerez_maya = &mut self.rerez_maya;
        let podium_maya = &mut self.podium_maya;
        if let Some(handle) = self.story_cast_handle.as_mut() {
            if let Some(cast) = handle.try_take() {
                self.story_actors.ingest_loaded_cast(cast);
                self.story_cast_handle = None;
                for (archetype, controls) in &self.pending_archetype_look_at_controls {
                    let _ = self
                        .story_actors
                        .set_archetype_look_at_controls(*archetype, controls.clone());
                }
                self.last_story_cast_archetype_count = self.story_actors.loaded_archetype_count();
            } else if !handle.is_pending() {
                self.story_cast_handle = None;
            }
        }
        if let Some(handle) = self.loot_container_meshes_handle.as_mut() {
            if let Some(loaded) = handle.try_take() {
                self.loot_container_meshes.ingest_loaded(loaded);
                self.loot_container_meshes_handle = None;
            } else if !handle.is_pending() {
                self.loot_container_meshes_handle = None;
            }
        }
        if let Some(handle) = self.static_pickup_catalog_handle.as_mut() {
            if let Some(catalog) = handle.try_take() {
                let _ = self.world_pickups.ingest_prewarmed_catalog(catalog);
                self.static_pickup_catalog_handle = None;
            } else if !handle.is_pending() {
                self.static_pickup_catalog_handle = None;
            }
        }
        let story_actors = &mut self.story_actors;
        let pending_story_actors = &self.pending_story_actors;
        let loot_container_meshes = &mut self.loot_container_meshes;
        let pending_loot_container_updates = &self.pending_loot_container_updates;
        let world_pickups = &mut self.world_pickups;
        let pending_loot_pickups_3d = &self.pending_loot_pickups_3d;
        let opening_fade_from_white_alpha = self.opening_fade_from_white_alpha;
        let kismet_camera_fade = self.kismet_camera_fade.clone();
        let matinee_fade_alpha = self
            .matinee_director_camera
            .as_ref()
            .and_then(|c| c.fade_alpha)
            .or(self.live_matinee_fade_alpha);
        let bsp_renderer = &mut self.bsp_renderer;
        let active_respawn_notice = self.active_respawn_notice.as_ref();
        let in_respawn_cinematic = self.down_phase == DownPhase::Respawning
            || rerez_visual.is_some()
            || self.down_post_process.new_u_tunnel_alpha > 0.05;
        let mut bl2_hud_ready = false;
        let mut bl2_inv_ready = false;
        let mut bl2_vendor_ready = false;
        let mut bl2_front_end_ready = false;
        let mut bl2_pause_ready = false;
        let mut bl2_fast_travel_ready = false;
        let mut bl2_scope_ready = false;
        let has_vfx = vfx_renderer.is_some()
            && (!vfx_state.is_empty() || ambient_vfx.is_some_and(|a| !a.is_empty()));
        let shot_transition_t = if inventory_ui.is_some() && self.inv_presentation.transition_t() <= 0.001 {
            1.0
        } else {
            self.inv_presentation.transition_t()
        };
        let backdrop = if let Some(inv_view) = inventory_ui {
            inventory_backdrop_for_tab(Some(inv_view), wants_inv_3d).with_transition(shot_transition_t)
        } else if front_end_menu.is_some() {
            if is_front_end_menu_map(&self.map_name) {
                // Live 3D Menumap home screen renders at natural Pandora daylight without the
                // 0.58x world_gain / 0.28 desaturation / 0.44 vignette dimming backdrop.
                InventoryBackdropParams::disabled()
            } else {
                front_end_menu_backdrop()
            }
        } else if pause_menu.is_some() {
            pause_menu_backdrop()
        } else if vendor_ui.is_some() || fast_travel_menu.is_some() {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, true)
        };
        let hide_viewmodel = resolved_scope_hide_vm
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || front_end_menu.is_some()
            || inventory_ui.is_some()
            || vendor_ui.is_some()
            || pause_menu.is_some()
            || fast_travel_menu.is_some()
            || in_respawn_cinematic
            || matches!(self.down_phase, DownPhase::BleedingOut | DownPhase::Respawning);
        let shot_sway_yaw = self.inv_presentation.sway_yaw_deg();
        let shot_sway_pitch = self.inv_presentation.sway_pitch_deg();
        renderer
            .post_process_mut()
            .set_down_post_process(self.down_post_process);
        let mut rgba = match self.format {
            Some(format)
                if arms.is_some()
                    || weapons.is_some()
                    || pawns.is_some()
                    || has_vfx
                    || has_ui
                    || front_end_menu.is_some()
                    || inventory_ui.is_some()
                    || vendor_ui.is_some()
                    || pause_menu.is_some()
                    || fast_travel_menu.is_some()
                    || rerez_visual.is_some()
                    || menu_podium_avatar.is_some()
                    || !pending_story_actors.is_empty()
                    || !pending_loot_container_updates.is_empty()
                    || !pending_loot_pickups_3d.is_empty()
                    || angel_vog_state.is_visible()
                    || bsp_renderer.is_some() =>
            {
                let prewarmed_startup = inventory_thumbs
                    .as_ref()
                    .and_then(|t| t.prewarmed_startup_package().cloned());
                crate::anim::arms::capture_with(device, queue, format, size, &mut |encoder, target| {
                    draw_world(
                        device,
                        queue,
                        encoder,
                        target,
                        size,
                        &vp,
                        &view,
                        &lighting,
                        feel_offset,
                        combat_viewmodel_pose,
                        backdrop,
                        hide_viewmodel,
                        live_viewmodel_hfov_deg,
                        self.active_wake_elapsed,
                        renderer,
                        bsp_renderer,
                        arms,
                        weapons,
                        vfx_renderer,
                        vfx_state,
                        ambient_vfx,
                        pawns,
                        rerez_maya,
                        podium_maya,
                        story_actors,
                        pending_story_actors,
                        loot_container_meshes,
                        pending_loot_container_updates,
                        world_pickups,
                        pending_loot_pickups_3d,
                        &mut self.world_skeletal_props,
                        &mut self.dynamic_3d_props,
                        &self.pending_thrown_rocks,
                        self.claptrap_eye_pickup_pose,
                        maya_elapsed_secs,
                        gear_builder.as_mut(),
                        weapon_builder.as_mut(),
                        prewarmed_startup.as_deref(),
                        rerez_visual,
                        menu_podium_avatar,
                        active_podium_class,
                        cooked.as_deref(),
                    )?;
                    // Real BL2 `Part_VoG_Echo` screen-space Angel/Lilith hologram pass right after
                    // postprocess/3D scene and right before HUD/UI overlays, suppressed cleanly
                    // while Pause/Status/Vendor/FastTravel menus are open (Wave 5 P5-01 / P5-19).
                    if front_end_menu.is_none()
                        && self.pause_menu.is_none()
                        && inventory_ui.is_none()
                        && self.vendor_ui.is_none()
                        && self.fast_travel_menu.is_none()
                        && !in_respawn_cinematic
                        && !boss_intro_active_for_shot
                        && let Some(vog_pass) = angel_vog_pass.as_mut()
                    {
                        let _ = vog_pass.encode(
                            device,
                            queue,
                            encoder,
                            target,
                            size,
                            angel_vog_state,
                        );
                    }
                    if wants_inv_3d && let Some(inv_view) = inventory_ui {
                        if inv_view.inspect_open {
                            render_inspect_weapon_layer(
                                device,
                                queue,
                                encoder,
                                target,
                                format,
                                size,
                                inv_view,
                                cooked,
                                inventory_thumbs,
                                weapons.as_ref(),
                                weapon_builder.as_deref_mut(),
                                gear_builder.as_deref_mut(),
                            );
                        } else if !inv_view.compare_active && inv_view.pending_swap_label.is_none() {
                            let maya = inventory_maya.get_or_insert_with(|| {
                                InventoryMayaStage::new(cooked.clone(), format)
                                    .with_config(maya_stage_config)
                            });
                            *maya.config_mut() = maya_stage_config;
                            if !maya.is_initialized() {
                                let shared = inventory_thumbs
                                    .as_ref()
                                    .map(InventoryThumbLayer::shared_skinned_pipelines);
                                maya.ensure_loaded_with_pipelines(device, queue, shared);
                            }
                            maya.encode_into_with_lighting(
                                device,
                                queue,
                                encoder,
                                target,
                                size.0,
                                size.1,
                                maya_elapsed_secs,
                                true,
                                Some(&lighting),
                            );
                        }
                    } else if (vendor_ui.is_some() || fast_travel_menu.is_some()) && pause_menu.is_none() {
                        let profile_cfg = profile_maya_stage_config();
                        let maya = inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(cooked.clone(), format)
                                .with_config(profile_cfg)
                        });
                        *maya.config_mut() = profile_cfg;
                        if !maya.is_initialized() {
                            let shared = inventory_thumbs
                                .as_ref()
                                .map(InventoryThumbLayer::shared_skinned_pipelines);
                            maya.ensure_loaded_with_pipelines(device, queue, shared);
                        }
                        maya.encode_into_with_lighting(
                            device,
                            queue,
                            encoder,
                            target,
                            size.0,
                            size.1,
                            maya_elapsed_secs,
                            true,
                            Some(&lighting),
                        );
                    }
                    if let Some(ui_layer) = ui.as_mut() {
                        ui_layer.set_mission_tracker_unlocked(mission_tracker_unlocked);
                        if let Some(effective) = self.adapter_device_type {
                            ui_layer.set_integrated_gpu(is_integrated_or_cpu_device(effective));
                        }
                        if let Some(fe_state) = front_end_menu {
                            bl2_front_end_ready = ui_layer.encode_front_end(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                fe_state,
                            )?;
                        } else if let Some(pause_state) = pause_menu {
                            bl2_pause_ready = ui_layer.encode_pause_or_options(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                pause_state,
                                self.pause_options_open,
                                self.pause_options_menu.as_ref(),
                            )?;
                        } else if let Some(ft_state) = fast_travel_menu {
                            bl2_fast_travel_ready = ui_layer.encode_fast_travel(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                ft_state,
                            )?;
                        } else if let Some(v_view) = vendor_ui {
                            let tab_override = vendor_thumb_payload.and_then(|p| p.tab_override);
                            ui_layer.set_vendor_details(vendor_details.clone());
                            if tab_override.is_some() && ui_layer.bl2_vendor_driver().is_none() {
                                let _ = ui_layer.render_vendor(device, queue, size, v_view);
                            }
                            ui_layer.set_vendor_tab_override(tab_override);
                            bl2_vendor_ready = ui_layer.encode_vendor(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                v_view,
                            )?;
                        } else if !in_respawn_cinematic {
                            if inventory_ui.is_none()
                                && let Some(ref scope) = scope_overlay
                                && scope.alpha > 0.01
                            {
                                bl2_scope_ready = ui_layer.encode_scope(
                                    device,
                                    encoder,
                                    target,
                                    size,
                                    scope,
                                    scope_family,
                                    scope_mfr.as_deref(),
                                )?;
                            }
                            if inventory_ui.is_some() {
                                ui_layer.set_inventory_presentation(
                                    shot_sway_yaw,
                                    shot_sway_pitch,
                                    shot_transition_t,
                                );
                            }
                            if let Some(ui_snap) = ui_layer.encode_with_bl2_ui(
                                device,
                                encoder,
                                target,
                                size,
                                0.0,
                                hud,
                                bl2_state.as_ref(),
                                inventory_ui,
                            )? {
                                bl2_hud_ready = !ui_snap.movies.is_empty()
                                    && ui_snap.backend_wgpu
                                    && ui_layer.is_bl2_hud_ready();
                                bl2_inv_ready = !ui_snap.movies.is_empty()
                                    && ui_snap.backend_wgpu
                                    && (ui_layer.is_bl2_inventory_ready()
                                        || ui_layer.is_active_native_non_inventory_ready());
                            }
                            if inventory_ui.is_none() && shot_transition_t > 0.001 {
                                ui_layer.encode_inventory_closing_fade(
                                    encoder,
                                    target,
                                    size.0,
                                    size.1,
                                    shot_transition_t,
                                );
                            }
                        }
                    }
                    if bl2_vendor_ready
                        && vendor_ui.is_some()
                        && let Some(payload) = vendor_thumb_payload
                        && let Some(v_layout) = ui.as_ref().and_then(WindowedUiLayer::vendor_visual_layout)
                    {
                        encode_vendor_3d_thumbs(
                            device,
                            queue,
                            encoder,
                            target,
                            format,
                            size,
                            v_layout,
                            payload,
                            cooked,
                            inventory_thumbs,
                            thumb_weapon_builder
                                .as_deref_mut()
                                .or_else(|| weapon_builder.as_deref_mut()),
                            gear_builder.as_deref_mut(),
                        );
                    }
                    if wants_inv_3d
                        && bl2_inv_ready
                        && let Some(inv_view) = inventory_ui
                        && !inv_view.inspect_open
                        && let Some(layout) = ui.as_ref().and_then(WindowedUiLayer::inventory_visual_layout)
                    {
                        let active_tilt = ui.as_ref().and_then(WindowedUiLayer::active_inventory_tilt);
                        let thumbs = inventory_thumbs
                            .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
                        prime_equipped_weapon_thumbs(device, queue, thumbs, inv_view, weapons.as_ref());
                        thumbs.encode_with_tilt(
                            device,
                            queue,
                            encoder,
                            target,
                            format,
                            size,
                            inv_view,
                            layout,
                            active_tilt,
                            DEFAULT_MAX_THUMBS_PER_FRAME,
                            thumb_weapon_builder
                                .as_deref_mut()
                                .or_else(|| weapon_builder.as_deref_mut()),
                            gear_builder.as_deref_mut(),
                        );
                    }
                    Ok(())
                })?
            }
            _ => renderer.capture(device, queue, size, &vp, view.eye)?,
        };
        // The capture draws the scene (with pawns, VFX, arms, 3D weapon, and Ruffle UI): paint fallback overlays
        // only where the corresponding native Scaleform movie is not active.
        let mut rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
            if bl2_front_end_ready {
                Vec::new()
            } else {
                let heading = fe_state.header_title();
                crate::overlay::rects_interact_prompt(size.0, size.1, heading)
            }
        } else if let Some(pause_state) = self.pause_menu.as_ref() {
            if bl2_pause_ready {
                Vec::new()
            } else {
                crate::overlay::rects_pause_menu_overlay(size.0, size.1, pause_state)
            }
        } else if fast_travel_menu.is_some() {
            if bl2_fast_travel_ready {
                Vec::new()
            } else {
                crate::overlay::rects_interact_prompt(size.0, size.1, "FAST TRAVEL")
            }
        } else if let Some(inv_view) = self.inventory_ui.as_deref() {
            crate::overlay::rects_inventory_overlay(size.0, size.1, inv_view, bl2_inv_ready)
        } else if let Some(vendor_view) = self.vendor_ui.as_ref() {
            if bl2_vendor_ready {
                Vec::new()
            } else {
                crate::overlay::rects_vendor_overlay(size.0, size.1, vendor_view)
            }
        } else if in_respawn_cinematic {
            Vec::new()
        } else {
            let mut r = crate::overlay::rects_first_person_gated(
                size.0,
                size.1,
                self.shot.as_ref(),
                self.hud.as_ref(),
                self.loadout_hud.as_ref(),
                has_3d_viewmodel,
                !has_hud_ui,
                !bl2_hud_ready,
                &vp,
            );
            if self.hide_hip_crosshair {
                strip_center_hip_crosshair_rects(&mut r, size.0, size.1);
            }
            if !bl2_hud_ready && !self.has_native_hud_movie() && !self.enemy_health_bars.is_empty() {
                r.extend(crate::overlay::rects_enemy_health_bars(
                    size.0,
                    size.1,
                    &vp,
                    &self.enemy_health_bars,
                ));
            }
            if self.user_options.damage_numbers_enabled && !self.floating_damage.is_empty() {
                r.extend(crate::overlay::rects_floating_damage_numbers(
                    size.0,
                    size.1,
                    &vp,
                    &self.floating_damage,
                ));
            }
            let boss_card_active = self.boss_intro_card.is_some();
            let mut subtitle_top_y: Option<f32> = None;
            let live_audio_sub_active = self
                .audio
                .as_ref()
                .and_then(|a| a.engine().active_dialog())
                .is_some_and(|line| !line.subtitle_text.trim().is_empty());
            let live_audio_pending = self.audio.as_ref().is_some_and(|a| {
                a.engine().has_pending_dialog_audio()
                    || a.engine().dialog_queue().pending_count() > 0
            });
            let subtitle_active = if self.audio.is_some() {
                if live_audio_sub_active {
                    true
                } else if live_audio_pending || self.audio_saw_story_dialog {
                    false
                } else {
                    self.dialog_subtitle
                        .as_ref()
                        .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                }
            } else {
                self.dialog_subtitle
                    .as_ref()
                    .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
            };
            if !boss_card_active && subtitle_active && bl2_hud_ready {
                // Single calibrated subtitle path inside `hud_movie.rs` (`$WillowBody`); reserve
                // its exported ceiling so `+XP` / level-up banners clear wide subtitles.
                subtitle_top_y = Some(
                    size.1 as f32
                        * (crate::hud_movie::SUBTITLE_MIN_TOP_Y as f32
                            / crate::hud_movie::HUD_STAGE_HEIGHT as f32),
                );
            }
            let mut wd3 = OverlayRenderer::new();
            if !boss_card_active && self.down_phase == DownPhase::Alive {
                let _ = self.push_live_elemental_screen_fx(&mut wd3, size);
            }
            if !bl2_scope_ready
                && let Some(ref scope) = resolved_scope_overlay
            {
                wd3.push_scope_overlay(size, scope);
            }
            let bl2_minimap_ready = self
                .ui
                .as_ref()
                .is_some_and(WindowedUiLayer::is_bl2_minimap_ready);
            if !bl2_minimap_ready
                && !boss_card_active
                && self.hud_booted
                && let Some(ref mm) = self.minimap
            {
                wd3.push_minimap(size, mm);
            }
            if !bl2_hud_ready
                && !boss_card_active
                && let Some(ref hm) = self.hitmarker
            {
                let hm_kind = self
                    .active_hitmarker_kind()
                    .unwrap_or_else(|| hm.default_kind());
                wd3.push_hitmarker_with_kind(size, hm, hm_kind);
            }
            let w14_markers = self.active_world_mission_markers();
            if !bl2_hud_ready && !boss_card_active && self.hud_booted && !w14_markers.is_empty() {
                wd3.push_world_mission_markers(size, &vp, &w14_markers);
            }
            if !bl2_hud_ready && !boss_card_active && !self.directional_damage.is_empty() {
                wd3.push_directional_damage(size, &self.directional_damage);
            }
            let suppress_fallback_xp =
                bl2_hud_ready || self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_hud);
            if !suppress_fallback_xp
                && !boss_card_active
                && (!self.xp_popups.is_empty() || self.level_up_banner.is_some())
            {
                let xp_above_y = xp_banner_clearance_top_y(
                    size.1,
                    subtitle_top_y,
                    self.hud_bootup.is_some_and(|b| b.active),
                );
                wd3.push_xp_and_level_up_above(
                    size,
                    &self.xp_popups,
                    self.level_up_banner.as_ref(),
                    xp_above_y,
                );
            }
            if !bl2_hud_ready
                && let Some(ref card) = self.boss_intro_card
            {
                wd3.push_boss_intro_card(size, card);
            }
            r.extend(wd3.into_rects());
            if !bl2_hud_ready
                && let Some(prompt) = self.interact_prompt.as_deref()
            {
                r.extend(crate::overlay::rects_interact_prompt(size.0, size.1, prompt));
            }
            append_down_and_toast_overlay_rects(
                &mut r,
                size.0,
                size.1,
                self.down_phase,
                self.ffyl_remaining_ratio,
                self.second_wind_active,
                self.status_toast.as_deref(),
                bl2_hud_ready,
            );
            if !bl2_hud_ready
                && let Some((notice, _)) = active_respawn_notice
            {
                r.extend(crate::overlay::rects_reconstruction_notice_overlay(
                    size.0,
                    size.1,
                    &notice.title,
                    &notice.body,
                    notice.fee,
                    notice.remaining_cash,
                    bl2_hud_ready,
                ));
            }
            r
        };
        append_kismet_or_opening_fade_rect(
            &mut rects,
            size,
            kismet_camera_fade.as_ref(),
            opening_fade_from_white_alpha,
        );
        append_matinee_director_fade_rect(&mut rects, size, matinee_fade_alpha);
        if !rects.is_empty() {
            crate::overlay::paint(&mut rgba, size.0, size.1, &rects);
        }
        let png = ow_assets::png::encode(size.0, size.1, &rgba).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, png).map_err(|e| e.to_string())?;
        Ok(path.clone())
    }
}

#[cfg(test)]
mod igpu_user_options_tests {
    use super::super::*;
    use crate::render::Drawer;
    use crate::pause_movie::{HostUserOptions, ShadowQualityPreset};

    #[test]
    fn integrated_gpu_keeps_ssao_and_bloom_disabled_on_default_apply_until_explicit_user_toggle() {
        if resolve_effective_device_type_from_env(wgpu::DeviceType::IntegratedGpu)
            != wgpu::DeviceType::IntegratedGpu
        {
            return;
        }

        // 1. IntegratedGpu: initial apply_user_options(&HostUserOptions::default()) must NOT
        //    clobber iGPU fast-mode defaults (SSAO=false, Bloom=false, ShadowQuality=Medium).
        let mut igpu_drawer =
            PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())));
        igpu_drawer.configure_adapter(wgpu::DeviceType::IntegratedGpu);
        igpu_drawer.apply_user_options(&HostUserOptions::default());
        assert!(!igpu_drawer.user_options().ssao_enabled);
        assert!(!igpu_drawer.user_options().bloom_enabled);
        assert!(igpu_drawer.user_options().ink_outlines_enabled);
        assert_eq!(
            igpu_drawer.user_options().shadow_quality,
            ShadowQualityPreset::Medium
        );
        assert_eq!(
            igpu_drawer.active_graphics_toggles(),
            (false, false, true, ShadowQualityPreset::Medium)
        );

        // Changing a non-graphics option (e.g. FOV) on default options still preserves iGPU fast mode.
        let mut fov_only = HostUserOptions::default();
        fov_only.fov_deg = 100.0;
        igpu_drawer.apply_user_options(&fov_only);
        assert!((igpu_drawer.fov_deg() - 100.0).abs() < 1e-4);
        assert!(!igpu_drawer.user_options().ssao_enabled);
        assert!(!igpu_drawer.user_options().bloom_enabled);
        assert_eq!(
            igpu_drawer.user_options().shadow_quality,
            ShadowQualityPreset::Medium
        );

        // Explicit user toggle to enable SSAO is honored while Bloom stays disabled.
        let mut toggle_ssao = *igpu_drawer.user_options();
        assert!(toggle_ssao.toggle_ssao());
        igpu_drawer.apply_user_options(&toggle_ssao);
        assert!(igpu_drawer.user_options().ssao_enabled);
        assert!(!igpu_drawer.user_options().bloom_enabled);
        assert_eq!(
            igpu_drawer.active_graphics_toggles(),
            (true, false, true, ShadowQualityPreset::Medium)
        );

        // Explicit user toggle to enable Bloom as well is honored.
        let mut toggle_bloom = *igpu_drawer.user_options();
        assert!(toggle_bloom.toggle_bloom());
        igpu_drawer.apply_user_options(&toggle_bloom);
        assert!(igpu_drawer.user_options().ssao_enabled);
        assert!(igpu_drawer.user_options().bloom_enabled);

        // 2. DiscreteGpu: HostUserOptions::default() stays bit-identical (SSAO=true, Bloom=true, High).
        if resolve_effective_device_type_from_env(wgpu::DeviceType::DiscreteGpu)
            == wgpu::DeviceType::DiscreteGpu
        {
            let mut dgpu_drawer =
                PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())));
            dgpu_drawer.configure_adapter(wgpu::DeviceType::DiscreteGpu);
            dgpu_drawer.apply_user_options(&HostUserOptions::default());
            assert_eq!(*dgpu_drawer.user_options(), HostUserOptions::default());
            assert_eq!(
                dgpu_drawer.active_graphics_toggles(),
                (true, true, true, ShadowQualityPreset::High)
            );
        }
    }

    #[test]
    fn integrated_gpu_attached_renderer_preserves_postprocess_fast_mode_across_default_apply() {
        if resolve_effective_device_type_from_env(wgpu::DeviceType::IntegratedGpu)
            != wgpu::DeviceType::IntegratedGpu
        {
            return;
        }
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        drawer.configure_adapter(wgpu::DeviceType::IntegratedGpu);
        drawer
            .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
            .expect("attach synthetic drawer");

        // Initial apply of HostUserOptions::default() must keep PostProcessPass iGPU fast mode intact.
        drawer.apply_user_options(&HostUserOptions::default());
        {
            let pp = drawer.renderer.as_ref().expect("renderer").post_process();
            assert!(pp.is_integrated_gpu_profile());
            assert!(!pp.ssao_enabled());
            assert!(!pp.bloom_enabled());
            assert!(!pp.world_dof_enabled());
            assert!(!pp.light_shafts_enabled());
            assert!(pp.fast_ink_4tap());
        }

        // Explicit user toggle enables SSAO & Bloom on PostProcessPass.
        let mut explicit = *drawer.user_options();
        assert!(explicit.toggle_ssao());
        assert!(explicit.toggle_bloom());
        drawer.apply_user_options(&explicit);
        {
            let pp = drawer.renderer.as_ref().expect("renderer").post_process();
            assert!(pp.ssao_enabled());
            assert!(pp.bloom_enabled());
        }

        // Full Port/Engine + Video live wiring: render scale, DOF, light shafts, dynamic lights,
        // GPU fast mode override (Off -> full 8-tap ink; On -> 4-tap fast ink), borderless, FPS overlay.
        explicit.render_scale_pct = 85;
        explicit.dof_enabled = true;
        explicit.light_shafts_enabled = true;
        explicit.dynamic_lights_budget = crate::pause_movie::DynamicLightsPreset::Ultra;
        explicit.gpu_fast_mode = crate::pause_movie::GpuFastModePreset::Off;
        explicit.borderless_fullscreen = true;
        explicit.fps_overlay = crate::pause_movie::FpsOverlayPreset::Detailed;
        drawer.apply_user_options(&explicit);
        assert_eq!(drawer.desired_borderless_fullscreen(), Some(true));
        {
            let renderer = drawer.renderer.as_ref().expect("renderer");
            assert_eq!(renderer.max_dynamic_lights(), 64);
            let pp = renderer.post_process();
            assert!(!pp.is_integrated_gpu_profile());
            assert!(!pp.fast_ink_4tap());
            assert!((pp.render_scale() - 0.85).abs() < 1e-4);
            assert!(pp.world_dof_enabled());
            assert!(!pp.world_dof_suppressed());
            assert!(pp.light_shafts_enabled());
        }

        // Disable DOF & Light Shafts and force GPU Fast Mode On live.
        explicit.dof_enabled = false;
        explicit.light_shafts_enabled = false;
        explicit.render_scale_pct = 60;
        explicit.dynamic_lights_budget = crate::pause_movie::DynamicLightsPreset::Low;
        explicit.gpu_fast_mode = crate::pause_movie::GpuFastModePreset::On;
        drawer.apply_user_options(&explicit);
        {
            let renderer = drawer.renderer.as_ref().expect("renderer");
            assert_eq!(renderer.max_dynamic_lights(), 8);
            let pp = renderer.post_process();
            assert!(pp.is_integrated_gpu_profile());
            assert!(pp.fast_ink_4tap());
            assert!((pp.render_scale() - 0.60).abs() < 1e-4);
            assert!(!pp.world_dof_enabled());
            assert!(pp.world_dof_suppressed());
            assert!(!pp.light_shafts_enabled());
        }

        // Lightweight top-left FPS & Detailed overlay rect generator works cleanly.
        let fps_rects = crate::overlay::rects_fps_perf_overlay(1280, 720, 60, 167, None);
        let det_rects =
            crate::overlay::rects_fps_perf_overlay(1280, 720, 60, 167, Some((142, 12, 85)));
        assert!(!fps_rects.is_empty());
        assert!(det_rects.len() > fps_rects.len());
    }
}

