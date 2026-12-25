//! Owner: lane H4-PLAY. The play mode: walk a map in the window as the pawn, first person, with WASD, the mouse and
//! space, colliding with the world (`crate::movement`). `ow-host --game <install> --map Sanctuary --play`.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-57-*`.
//!
//! **Three parts, split along the host boundary (D18).**
//! - [`InputCollector`], host side: winit's keys and mouse motion become a [`PlayInput`] message per frame. Mouse
//!   pixels become whole rotator units here ([`TURN_PER_PIXEL`], the remainder carried to the next frame), so the
//!   message is integers and booleans only. Escape releases the cursor, a left click takes it again, F1 toggles the
//!   fly camera, losing focus releases everything. The cursor itself is grabbed by `crate::app` from
//!   [`InputCollector::wants_grab`].
//! - [`PlayWorld`], the simulation (`crate::sim::Simulation`): the mover at the fixed step of `--walk`
//!   ([`step_seconds`], decision D13's 1/60 s), on the event-loop thread, from an accumulator of real frame time,
//!   at most [`MAX_STEPS_PER_FRAME`] steps a frame (time beyond that is dropped and counted, so a stall does not
//!   fast-forward the pawn). Its snapshot carries the view: the eye interpolated between the last two steps by the
//!   accumulator's leftover, and the rotation of the last step plus the turn not yet stepped (so the mouse answers
//!   at the frame rate; the rotation is not interpolated). A script ([`ScriptCursor`]) replaces the player's input
//!   when given: one input per step, whatever the frame times, so a scripted run is a function of its script only.
//! - [`PlayDrawer`], the renderer: H2's [`SceneRenderer`] seen from the snapshot's view, with the matrices from
//!   `crate::frame`.
//! - The loaded world (lane H-WORLD, `crate::world`), when given: ticked once per step, after the mover, by the step's
//!   length, so `WorldInfo.TimeSeconds` and `DeltaSeconds` advance with the simulation and a scripted run's world is a
//!   function of its script too. Its pawns go out in the snapshot for the drawer; nothing the drawer does reaches the
//!   world or the mover. The world's state is folded into its own digest ([`WorldStats::digest`]), so the path
//!   digests mean what they meant before.
//!
//! **The view.** The eye is the pawn's centre plus `BaseEyeHeight` 70 (read live, `MovementParams::maya`, the same as
//! `--walk`'s [`Mover::eye`]); the game's eye-height easing and bob (`NATIVE_PLAYER_MOVEMENT.md` section 15) are not
//! applied. The field of view is the record's default (section 19): 70 degrees horizontal at 16:9, which the game
//! stores as the vertical angle `2 atan(tan(35 deg) x 0.5625)`, 42.996 degrees ([`vertical_fov_deg`]); kept
//! vertical at other aspects. UNVERIFIED in the running game, as is everything about the pawn's movement.
//!
//! **Host choices, not the game's:** [`TURN_PER_PIXEL`] (the game's mouse sensitivity is not read), the bindings,
//! [`MAX_STEPS_PER_FRAME`], [`NEAR`], and the headless frame pattern [`HEADLESS_FRAMES`].

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use ow_assets::bsp::BspSurfaceBatch;
use ow_assets::localization::GameTextCatalog;
use ow_assets::scene::{ExportKey, Scene};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_assets::skill_tree::VaultHunterId;
use ow_assets::terrain::TerrainMesh;
use ow_core::{DetMap, DetSet};
use ow_core::num::{atan2_f64, atan_f64, cos_f64, exp_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::rand::GameRng;
use ow_core::sim::DEFAULT_STEP_SECONDS;
use ow_core::units::Rotator;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef};
use ow_package::package::Package;
use ow_package::props::{self, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use ow_save::CampaignSaveState;
use ow_save::model::{
    HOST_SESSION_VERSION, LoadStage, MAX_LEVEL, MIN_LEVEL, PlayerSaveGame, SaveAmmoPool,
    SaveMissionRecord, SaveMissionStatus, SaveSkillAllocation,
};

use crate::ai::{
    WorldEncounterDirector, fallback_opening_zone_spawns,
};
use crate::ambient_vfx::AmbientVfxState;
use crate::anim::arms::ArmsAction;
use crate::anim::gpu::{SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines, bind_normals};
use crate::anim::pawns::{Pawn, PawnLayer, PawnPoseState, PawnRole, SyncReport, WorldPawnSnapshot, loot_marker_pawn};
use crate::anim::pose::Skeleton;
use crate::anim::skin::skin_matrices;
use crate::audio::{DialogLineRequest, action_skill_cue_for_class};
use crate::audio::cues::{AudioBridgeStats, PlayAudioBridge, PlayAudioCue, ZoneMusicTrack};
use crate::bsp_draw::BspRenderer;
use crate::camera::{Controls, FlyCamera, PITCH_LIMIT};
use crate::doors::{DoorAudioCue, DoorTransformUpdate, DoorsState, smoothstep};
use crate::down::{
    DownCameraOverlay, DownConfig, DownConstraints, DownPhase, HOST_PLAY_GIVE_UP_HOLD_SEC,
    HostPlayDownRuntime, RespawnCostNotice, RespawnSpeedMode, RespawnStage,
    compute_respawn_ammo_refill,
};
use crate::draw::DrawPlan;
use crate::early_campaign::{
    CookedChapter1Anchors, CookedChapter2Anchors, CookedChapter3Anchors, CookedEyeRipMatinee,
    CookedSanctuaryAnchors, EarlyCampaignActorPose, EarlyCampaignController,
    EarlyCampaignTravelTarget, StoryAttackKind, StoryHostileAttack,
};
use crate::fast_travel_movie::{
    FastTravelAction, FastTravelClickTarget, FastTravelLocationEntry, FastTravelMenuState,
    FastTravelMissionEntry, FastTravelMissionIcon, FastTravelSortMode,
};
use crate::fast_travel_station::{
    FastTravelStationsState, FastTravelWarpState, InstalledTravelDestination, LevelTravelPortalSet,
    MapBiomeKind, MapTransitionRequest, map_display_name, map_zone_profile_for,
    plan_fast_travel_transition,
};
use crate::frame::{self, Affine, Mat4, Placement, ToEngine, rotator_axes};
use crate::gear_visuals::GearVisualSpec;
use crate::hud_movie::{
    Bl2HudSkillClassOverlay, BossEnemyHudState, EchoCallerHudState, EnemyBarHealthKind,
    EnemyBarThreatKind, HudBootupHudState, HudGroundLootCardView, HudGroundLootStatRow,
    HudLootCompareArrow, HudSkillBuffSlot, HudVaultHunterIcon, MissionFanfareHudState,
    MissionFanfareKind, MissionTrackerState, TargetEnemyHudState, WorldDiscoveryHudState,
};
use crate::interact::{ContainerDropItemKind, LootContainerKind, LootContainerRegistry};
use crate::inventory::{
    DEFAULT_BACKPACK_CAPACITY, DEFAULT_STARTING_ERIDIUM, DroppedInventoryItem, GearItem,
    GearSlotKind, GearStatRow, InventoryActionOutcome, InventoryAddResult, InventoryDragTarget,
    InventoryNavDir, InventoryOverlayView, InventoryState, MAX_BACKPACK_CAPACITY,
};
use crate::inventory_movie::{
    BadassRankTabView, Bl2InventoryDriver, CellVisualSlot, InventoryVisualLayout, MissionEntryView,
    MissionLogTabView, MissionObjectiveView, SKILL_TRAINING_LEVEL, STATUS_MENU_STAGE_HEIGHT,
    STATUS_MENU_STAGE_WIDTH, StatusMenuTab, status_tabs::{ChallengesSubPanel, earned_points_for_level},
};
use crate::inventory_scene::{InventoryMayaStage, MayaStageConfig, PreparedMayaAssets};
use crate::inventory_thumbs::{
    DEFAULT_MAX_THUMBS_PER_FRAME, InspectViewParams, InventoryThumbLayer, PrewarmedStartupContext,
    ThumbGearAssembler,
};
use crate::lighting::{
    DynamicLight, PostProcessSettings, TransientLightPool, merge_frame_dynamic_lights,
};
use crate::overlay::{
    BossIntroCardView, DialogSubtitleView, DirectionalDamageArc, FloatingDamageView,
    HitmarkerOverlayState, LevelUpBannerState, MinimapBlip, MinimapBlipKind, MinimapOverlayState,
    OverheadEnemyBarView, OverlayRenderer, ScopeOverlayState, ScopeReticleStyle, XpPopupEntry,
};
use crate::pause_movie::{
    DEFAULT_LIVE_PLAY_MAP_NAME, FrontEndMenuAction, FrontEndMenuState, FrontEndPage,
    HostUserOptions, MenuStageLayout, OptionsMenuAction, OptionsMenuState, PauseMenuAction,
    PauseMenuEntry, PauseMenuKey, PauseMenuState, VaultHunterClass, is_front_end_menu_map,
};
use crate::postprocess::{DownPostProcessParams, InventoryBackdropParams};
use crate::loadout::{
    BadassRankProfile, BadassStat, CampaignStartProfile, EquippedGearCombatStats, LoadoutSlot,
    MAX_LOADOUT_SLOTS, PHASELOCK_COOLDOWN_SECONDS, PHASELOCK_DURATION_SECONDS, PhaselockCastResult,
    PhaselockPlayState, PhaselockTargetCandidate, PlayLoadout, WeaponFamily, WeaponFeel,
    WeaponRegistryScope, eval_amp_shot, eval_roid_melee_bonus, eval_shield_break_nova,
};
use crate::loot::{
    DEFAULT_STARTING_MONEY, LootAimTarget, LootPickupKind, LootTransformUpdate, LootWorldState,
    StaticPickupFlavor,
};
use crate::material::BspMaterialPaths;
use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, ZERO, floor_index};
use crate::movement::mover::{MoveInput, MovementParams, Mover, Physics};
use crate::movement::walk::{PathDigest, ScriptCursor, Segment};
use crate::play::script::{PlayScript, SegmentActions};
use crate::play::ui_layer::{
    HeadlessUiHost, WindowedUiLayer, build_bl2_hud_state_from_snapshot,
};
use crate::play::world_sync::{
    GameplayStep, GameplayStepRequest, HostProjectileDamage, PAWN_HIT_BRUSH_SENTINEL,
};
use crate::projectiles::{
    DirectHitEvent, ExplosionVfxEvent, GrenadeDelivery, GrenadePool, GrenadeSpec, ProjectileKind,
    ProjectileRenderSample, ProjectileWorld, SLAG_DEFAULT_DURATION_S, SplashHitEvent,
    StatusTickEvent, TargetStatusTracker, TargetSurface, element_surface_multiplier,
    grenade_aoe_damage,
};
use crate::render::{
    DrawReport, Drawer, GpuTextureSource, Lighting, SceneRenderer, TextureSource,
    resolve_bsp_material_input,
};
use crate::sanctuary_slice::{
    ActionSkillRuntime, ActiveActionSkillKind, CampaignMissionRunner, DEFAULT_RANGE_CENTER,
    DamageElement as RangeDamageElement, RANGE_SKIRMISHER_ID, RANGE_TARGET_DUMMY_ID,
    RangeKillEvent, SANCTUARY_FIRE_MISSION_PATH, SanctuaryFireMissionStage,
    SanctuaryFireMissionState, SanctuaryRangeCombatState, SanctuaryRangeCombatant,
    is_crit_hit_position, is_headshot_hit,
};
use crate::sim::{
    DrivingVehicleHudSnapshot, GameplayStop, HostCommand, HudSnapshot, InventoryMouseCommand,
    LoadoutHudView, MayaVfxEvent, PlayActions, PlayInput, ShotVfxEvent, ShotView, SimError,
    Simulation, Snapshot, StatusMenuAction, UiSnapshot, ViewPose, WorldAudioCue,
};
use crate::skill_effects::{
    ActionSkillPhase as SkillEffectsActionSkillPhase,
    ActionSkillRuntime as SkillEffectsActionSkillRuntime, LiveMayaSkillModifiers,
    MayaCombatEvent, VaultHunterCombatProfile,
};
use crate::story_actors::StoryActorDrawInstance;
use crate::terrain_draw::TerrainRenderer;
use crate::vehicles::{
    DEFAULT_VEHICLE_ENTER_RADIUS_UU, VehicleControlInput, VehicleSeatRole, VehicleSeatTransition,
    VehicleWorldManager,
};
use crate::vendor_movie::{
    BlackMarketCatalog, BlackMarketPurchaseError, BlackMarketSduKind, VendorAmmoPanelSnapshot,
    VendorAmmoPoolEntry, VendorCardDetail, VendorCardStat, VendorClickAction, VendorCompareArrow,
    VendorFunStatLine, VendorHealthShieldSnapshot, VendorMovieDetails, VendorMovieTab,
    VendorVisualLayout,
};
use crate::vendors::{
    BuyBackItemKind, VendorItemKind, VendorOverlayView, VendorPage, VendorTransactionContext,
    VendorsState, family_index,
};
use crate::vfx::{PhaselockOrb, VfxElement, VfxRenderer, VfxState};
use crate::viewmodel::{CombatViewmodelPose, LoadoutVisuals, WeaponVisualSlot};
use crate::weapon::{
    AdsState, Gun, MeleeState, PawnTarget, RangeSource, Shot, ShotHit, WeaponOpticKind, WeaponSpec,
    WeaponStats, ads_foot_speed_scale, ads_spread_modifier, foreground_fov_deg_for_family,
    infer_weapon_optic_kind, zoom_fov_for_sight_and_manufacturer,
};
use crate::weapon_firing_data::{
    DamageElement, ManufacturerQuirks, StatusEffectSpec, WeaponFireKind, WeaponFiringProfile,
    WeaponPackageQuery, extract_firing_profile_from_package_objects,
};
use crate::world::{WorldFrame, WorldTick};

pub mod script;
pub mod ui_layer;
pub mod world_sync;

/// The simulation step: `--walk`'s, decision D13's default 1/60 s, as `f64`.
pub fn step_seconds() -> f64 {
    f64::from(DEFAULT_STEP_SECONDS)
}

/// Canonical opening-campaign map loaded when clicking `NEW GAME` on `Menumap`
/// (Windshear Waste / Chapter 1; lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host flow stand-in).
pub const NEW_GAME_OPENING_MAP_NAME: &str = "Glacial_P";

/// Returns `true` when `map_name` is an opening-campaign story map orchestrated by
/// [`EarlyCampaignController`] (`Glacial_P`, `GlacialIntro_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`, `SanctuaryAir_P`; lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in).
pub fn is_early_campaign_story_map(map_name: &str) -> bool {
    let lower = map_name.trim().to_ascii_lowercase();
    let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "glacial_p"
            | "glacialintro_p"
            | "southernshelf_p"
            | "ice_p"
            | "sanctuary_p"
            | "sanctuaryair_p"
    )
}

/// The most steps one frame may take; frame time beyond them is dropped ([`PlayStats::dropped_steps`]).
pub const MAX_STEPS_PER_FRAME: u32 = 8;
/// Rotator units per pixel of mouse motion (a host choice, as `crate::camera`'s: about 0.11 degrees).
pub const TURN_PER_PIXEL: f64 = 20.0;
/// Rotator units per second for held keyboard arrow-key look backup (~110 deg/s, ~333 units per 60 Hz tick; host
/// fallback, UNVERIFIED in game).
pub const KEY_TURN_PER_SECOND: f64 = 20_000.0;
/// Maximum frame delta applied to keyboard arrow-key look so a stall frame cannot spin the view.
const MAX_KEY_TURN_DT_SECS: f64 = 0.1;
/// The most turn one frame's mouse motion may add, rotator units (four turns): a wild motion is clamped, not
/// wrapped through the int conversion.
pub const MAX_TURN_PER_FRAME: f64 = 4.0 * 65536.0;
/// The default field of view: 70 degrees horizontal at 16:9 (`NATIVE_PLAYER_MOVEMENT.md` sections 18-19).
/// Kept for first-person viewmodel projection (`view_projection_near`), `interact.rs`, and `--slice-gate`.
pub const DEFAULT_FOV_DEG: f64 = 70.0;
/// Interactive `--play` default world horizontal field of view at 16:9 (matches PC Borderlands 2's 90 deg default;
/// host choice, UNVERIFIED in the running game).
pub const PLAY_DEFAULT_FOV_DEG: f64 = 90.0;
/// Minimum allowed world horizontal field of view for `--fov` / [`vertical_fov_deg_for`], degrees.
pub const MIN_FOV_DEG: f64 = 60.0;
/// Maximum allowed world horizontal field of view for `--fov` / [`vertical_fov_deg_for`], degrees.
pub const MAX_FOV_DEG: f64 = 120.0;
/// First-person sprint speed multiplier (`440 * 1.35 = 594 uu/s`, from `GD_PlayerShared.Sprint.SprintDefinition_Default`
/// `FootSpeed` `MT_Scale +0.35`, `docs/verification/NATIVE_PLAYER_MOVEMENT.md` sections 10-11; **UNVERIFIED** live).
pub const SPRINT_SPEED_MULTIPLIER: f64 = 1.35;
/// Smooth horizontal FOV kick in degrees while sprinting (eased at `SPRINT_BLEND_RATE_PER_SEC`, clamped to
/// [`MAX_FOV_DEG`]; **UNVERIFIED** host feel calibration).
pub const SPRINT_FOV_BOOST_DEG: f32 = 8.0;
/// Sprint FOV / posture blend rate per second (`InitialFOVModifierSpeed = 10`, `NATIVE_PLAYER_MOVEMENT.md` section 1;
/// **UNVERIFIED** live).
const SPRINT_BLEND_RATE_PER_SEC: f32 = 10.0;
/// The near plane, uu (the host's; the game's is not read).
pub const NEAR: f32 = 10.0;
/// The frame times the headless runner cycles through: uneven on purpose, one beyond [`MAX_STEPS_PER_FRAME`] steps, so
/// a test of "the same path whatever the frame times" sees short, long and dropped frames.
pub const HEADLESS_FRAMES: [Duration; 6] = [
    Duration::from_micros(16_667),
    Duration::from_millis(7),
    Duration::from_millis(33),
    Duration::from_millis(4),
    Duration::from_millis(250),
    Duration::from_millis(16),
];
/// A trace sample every this many steps (a quarter second).
pub const TRACE_EVERY: u64 = 15;

/// The vertical field of view of [`DEFAULT_FOV_DEG`] at 16:9: `ToVFOV` of section 18, `2 atan(tan(h / 2) x 0.5625)`.
pub fn vertical_fov_deg() -> f64 {
    vertical_fov_deg_for(DEFAULT_FOV_DEG)
}

/// The vertical field of view at 16:9 for an arbitrary horizontal field of view `horiz_fov_deg` (clamped to
/// `MIN_FOV_DEG..=MAX_FOV_DEG`, falling back to [`PLAY_DEFAULT_FOV_DEG`] if non-finite):
/// `2 atan(tan(h / 2) x 0.5625)`.
pub fn vertical_fov_deg_for(horiz_fov_deg: f64) -> f64 {
    let clamped = if horiz_fov_deg.is_finite() {
        horiz_fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG)
    } else {
        PLAY_DEFAULT_FOV_DEG
    };
    let half = clamped.to_radians() / 2.0;
    (2.0 * atan_f64(tan_f64(half) * 0.5625)).to_degrees()
}

/// Projection times view for `view` in a `width` x `height` drawable (reverse-Z, no far plane), through
/// `crate::frame`. `None` for a zero size or a view the boundary refuses.
pub fn view_projection(view: &ViewPose, width: u32, height: u32) -> Option<Mat4> {
    view_projection_near(view, width, height, NEAR)
}

/// [`view_projection`] with another near plane, uu (the first-person arms and held weapon viewmodel use their own
/// 70 deg horizontal FOV via `crate::anim::arms`).
pub fn view_projection_near(view: &ViewPose, width: u32, height: u32, near: f32) -> Option<Mat4> {
    view_projection_fov(view, width, height, near, DEFAULT_FOV_DEG)
}

/// Minimum allowed horizontal field of view for ADS / scoped 3D rendering (`view_projection_fov_render`), degrees.
pub const MIN_RENDER_FOV_DEG: f64 = 10.0;

/// The vertical field of view at 16:9 for an arbitrary rendered horizontal field of view `horiz_fov_deg`,
/// allowing ADS zoom down to [`MIN_RENDER_FOV_DEG`] (`10.0..=MAX_FOV_DEG`, e.g. Sniper `32°`, AR/SMG `45°`,
/// Pistol `50°` confirmed in running `Borderlands2.exe` 2026-12-13):
/// `2 atan(tan(h / 2) x 0.5625)`.
pub fn vertical_fov_deg_for_render(horiz_fov_deg: f64) -> f64 {
    let clamped = if horiz_fov_deg.is_finite() {
        horiz_fov_deg.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
    } else {
        PLAY_DEFAULT_FOV_DEG
    };
    let half = clamped.to_radians() / 2.0;
    (2.0 * atan_f64(tan_f64(half) * 0.5625)).to_degrees()
}

/// Projection times view for `view` with an explicit rendered horizontal field of view `horiz_fov_deg`
/// (clamped to `MIN_RENDER_FOV_DEG..=MAX_FOV_DEG` so ADS zooms below [`MIN_FOV_DEG`] actually tighten
/// projection instead of saturating at `60°`, reverse-Z infinite far plane).
pub fn view_projection_fov_render(
    view: &ViewPose,
    width: u32,
    height: u32,
    near: f32,
    horiz_fov_deg: f64,
) -> Option<Mat4> {
    if width == 0 || height == 0 || !horiz_fov_deg.is_finite() {
        return None;
    }
    let aspect = width as f32 / height as f32;
    let projection = frame::perspective_reverse_z_infinite(
        vertical_fov_deg_for_render(horiz_fov_deg) as f32,
        aspect,
        near,
    )?;
    Some(projection.mul(&frame::view_matrix(view.eye, view.rotation)?))
}

/// Projection times view for `view` with an explicit horizontal field of view `horiz_fov_deg` (clamped to
/// `MIN_FOV_DEG..=MAX_FOV_DEG`, reverse-Z infinite far plane). Returns `None` for zero dimensions, non-finite FOV, or
/// a view the boundary refuses.
pub fn view_projection_fov(
    view: &ViewPose,
    width: u32,
    height: u32,
    near: f32,
    horiz_fov_deg: f64,
) -> Option<Mat4> {
    if width == 0 || height == 0 || !horiz_fov_deg.is_finite() {
        return None;
    }
    let aspect = width as f32 / height as f32;
    let projection =
        frame::perspective_reverse_z_infinite(vertical_fov_deg_for(horiz_fov_deg) as f32, aspect, near)?;
    Some(projection.mul(&frame::view_matrix(view.eye, view.rotation)?))
}

// ------------------------------------------------------------------------------- firing profile & projectile helpers

/// Human-readable label for [`WeaponFireKind`] used in CLI diagnostics and logs.
pub const fn fire_kind_label(kind: WeaponFireKind) -> &'static str {
    match kind {
        WeaponFireKind::InstantHit => "InstantHit",
        WeaponFireKind::LightBullet => "LightBullet",
        WeaponFireKind::RocketProjectile => "RocketProjectile",
        WeaponFireKind::Beam => "Beam",
    }
}

/// Default elemental status effect duration (seconds) used when a rolled weapon card carries status DPS/chance
/// without an explicit cooked `StatusEffectDefinition.BaseDuration` (Slag `8.0 s` live-observed in
/// `WEAPON_PROJECTILES.md` §4; Fire/Shock/Corrosive defaults are **UNVERIFIED** host stand-ins).
pub const fn default_status_duration_s(element: DamageElement) -> f64 {
    match element {
        DamageElement::Fire => 5.0,
        DamageElement::Shock => 2.0,
        DamageElement::Corrosive => 8.0,
        DamageElement::Slag => SLAG_DEFAULT_DURATION_S,
        DamageElement::Normal | DamageElement::Explosive => 0.0,
    }
}


mod combat;
mod drawer;
mod input;
mod inventory_pointer;
mod menus;
mod rerez_maya;
mod vendor_cards;
mod weapon_profiles;

pub use combat::{
    ProjectileDamageEvent, ProjectileDamageKind, ProjectileVisualFrame, element_vfx_color,
};
#[allow(unused_imports)]
use combat::*;
pub use drawer::{
    AsyncWeaponVisualWorker, Dynamic3dPropRenderer, MAX_SM3_BULLYMONG_PILES, PlayDrawer,
    RenderFrameInterpolator, WorldSkeletalPropLayer, angel_vog_live_overrides_from_params,
    classify_impact_surface_and_decal, collect_cooked_tfc_source_stamps,
    companion_camera_telemetry_path, deduplicate_world_skeletal_placements,
    extract_merged_soundscape_from_scene, filter_decoded_world_skeletal_props_against_positions,
    is_excluded_world_skeletal_prop, is_rotating_fan_name, live_render_overrides_from_params,
    load_world_map_extras_cpu, merge_soundscape_extraction, mission_tracker_unlocked_for_hud,
    post_process_live_overrides_from_params, render_projectile_visual_frame,
    render_projectile_visual_frame_with_surface, resolve_and_apply_actor_visibility,
    split_bullymong_piles_for_sm3,
};
#[allow(unused_imports)]
use drawer::*;
pub use input::{
    ActionBridge, InputCollector, RerezMayaVisual, VendorThumbItem, VendorThumbPayload,
};
pub use inventory_pointer::{
    InventoryHit, InventoryHoverTarget, InventoryPointerOutput, InventoryPointerState,
    InventoryPresentationController, hit_test_inventory, normalize_pointer_to_stage,
};
#[allow(unused_imports)]
use inventory_pointer::*;
pub use menus::{
    INVENTORY_CLOSE_TWEEN_SECS, INVENTORY_DOUBLE_CLICK_MS, INVENTORY_OPEN_TWEEN_SECS,
    INVENTORY_SWAY_MAX_PITCH_DEG, INVENTORY_SWAY_MAX_YAW_DEG, apply_status_menu_actions,
    sync_status_menu_views,
};
#[allow(unused_imports)]
use menus::*;
#[allow(unused_imports)]
use rerez_maya::*;
pub use ui_layer::title_menu_split_scissor_rects_3band;
pub use vendor_cards::HOST_PREVIEW_MIN_SKILL_POINTS;

/// Per-[`ActionBridge`] internal side-channel bridging live [`HostUserOptions`] (4-bus audio +
/// FOV) and Wave 5B combat/world VFX queues from [`PlayWorld`] into [`PlayDrawer`] without
/// altering [`Snapshot`] or `play/input.rs` (**UNVERIFIED** host wiring).
/// Live VM-native Kismet + Matinee presentation state bridged from [`PlayWorld`] to
/// [`PlayDrawer`] over the shared [`ActionBridge`] side channel (`Phase 4A`; **UNVERIFIED**).
/// Maximum buffered dynamic actor visibility overrides retained on `PlayWorld` (`UNVERIFIED`).
const MAX_PENDING_VISIBILITY_OVERRIDES: usize = 256;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct KismetPresentationBridgeUpdate {
    /// Active sanitized `SeqAct_CameraFade` state (`None` clears any previous live fade).
    pub camera_fade: Option<ow_mission::kismet::KismetCameraFadeState>,
    /// Active sanitized Matinee `InterpTrackFade` alpha (`[0.0, 1.0]`), even without a director cut.
    pub matinee_fade_alpha: Option<f32>,
    /// Active sanitized Matinee `InterpTrackColorScale` RGB multiplier.
    pub matinee_color_scale: Option<[f32; 3]>,
    /// Active sanitized Matinee `InterpTrackSlomo` scale.
    pub matinee_slomo_scale: Option<f32>,
    /// One-shot `InterpTrackAkEvent` Wwise event names fired by live Matinee tracks this frame.
    pub matinee_ak_events: Vec<String>,
    /// Dynamic actor visibility overrides (`(actor_path, visible)`) from live Kismet/Matinee
    /// (`SeqAct_ToggleHidden` / `InterpTrackVisibility`; Wave A2-1; **UNVERIFIED**).
    pub visibility_overrides: Vec<(String, bool)>,
    /// When `true`, `PlayDrawer` resets all registered dynamic actors to `initially_hidden`
    /// (emitted on map reload / reset; Wave A2-1; **UNVERIFIED**).
    pub reset_actor_visibility: bool,
}

/// Bounded live VM-native Kismet + Matinee runtime telemetry tracked inside [`PlayWorld`]
/// (`Phase 4A`; **UNVERIFIED** against the running game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KismetLiveTelemetry {
    /// True while a live non-halted VM `KismetRuntime` is executing cooked map sequences.
    pub authority_active: bool,
    /// Total simulation ticks on which a live non-halted `KismetRuntime` replied.
    pub ticks_with_live_kismet: u64,
    /// Total `KismetDialogCommand`s received from `GameplayStepReply`.
    pub dialogs_received: u64,
    /// Unique `KismetDialogCommand`s dispatched into `VoiceOverBus` / subtitle pipeline.
    pub dialogs_dispatched: u64,
    /// Duplicate `KismetDialogCommand`s suppressed by `(source, event, short_id)` dedup.
    pub dialogs_deduplicated: u64,
    /// Dispatched live Kismet dialogs carrying an exact cooked `AkEvent.ShortId`.
    pub dialogs_with_short_id: u64,
    /// Redundant hardcoded stand-in dialogs suppressed while `kismet_live_authority` is active.
    pub stand_in_dialogs_suppressed: u64,
    /// Ticks on which a non-zero live `SeqAct_CameraFade` alpha drove the fullscreen fade overlay.
    pub camera_fade_frames: u64,
    /// Ticks on which a live `MatineePresentationFrame::director_camera` drove camera presentation.
    pub matinee_director_frames: u64,
    /// Total sanitized `InterpTrackAnimControl` commands received from live Matinee.
    pub matinee_anim_controls_received: u64,
    /// Total `InterpTrackAkEvent` triggers dispatched from live Matinee.
    pub matinee_ak_events_dispatched: u64,
    /// Total sanitized `InterpTrackFloatMaterialParam` scalar updates received from live Matinee.
    pub matinee_material_scalars_received: u64,
    /// Total `KismetPopulationCommand`s received from `GameplayStepReply`.
    pub population_cmds_received: u64,
    /// `KismetPopulationCommand`s that matched and mutated at least one `WorldEncounterDirector` den.
    pub population_cmds_applied: u64,
    /// Total `KismetDoorCommand`s received from `GameplayStepReply`.
    pub door_cmds_received: u64,
    /// `KismetDoorCommand`s that matched and mutated at least one interactive `DoorsState` door.
    pub door_cmds_applied: u64,
    /// Total `KismetAiCommand`s received and recorded in the bounded AI command ring.
    pub ai_cmds_received: u64,
    /// Total `KismetMissionCommand`s received and recorded in the bounded mission command ring.
    pub mission_cmds_received: u64,
    /// Most recent bounded `KismetRuntimeDiagnostics` snapshot from `GameplayStepReply`.
    pub last_diagnostics: ow_mission::kismet::KismetRuntimeDiagnostics,
}

const MAX_KISMET_DIALOG_DEDUP: usize = 512;
const MAX_KISMET_LIVE_COMMAND_LOG: usize = 64;
const MAX_KISMET_MATINEE_ITEMS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct KismetDialogDedupKey {
    source_key: String,
    event_name: String,
    ak_event_id: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KismetDoorOp {
    Open,
    Close,
    Toggle,
    Unlock,
    Lock,
}

#[inline]
pub(super) fn sanitize_unit_f32(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else if v.is_infinite() {
        if v.is_sign_positive() { 1.0 } else { 0.0 }
    } else {
        v.clamp(0.0, 1.0)
    }
}

pub(super) fn sanitize_kismet_camera_fade(
    raw: &ow_mission::kismet::KismetCameraFadeState,
) -> ow_mission::kismet::KismetCameraFadeState {
    ow_mission::kismet::KismetCameraFadeState {
        alpha: sanitize_unit_f32(raw.alpha),
        from_alpha: sanitize_unit_f32(raw.from_alpha),
        to_alpha: sanitize_unit_f32(raw.to_alpha),
        color: [
            sanitize_unit_f32(raw.color[0]),
            sanitize_unit_f32(raw.color[1]),
            sanitize_unit_f32(raw.color[2]),
        ],
        duration_sec: if raw.duration_sec.is_finite() && raw.duration_sec >= 0.0 {
            raw.duration_sec.min(3600.0)
        } else {
            0.0
        },
        elapsed_sec: if raw.elapsed_sec.is_finite() && raw.elapsed_sec >= 0.0 {
            raw.elapsed_sec.min(3600.0)
        } else {
            0.0
        },
        hold_when_finished: raw.hold_when_finished,
        fade_audio: raw.fade_audio,
    }
}

fn sanitize_matinee_presentation(
    raw: &crate::world::matinee::MatineePresentationFrame,
) -> crate::world::matinee::MatineePresentationFrame {
    let slomo_scale = raw
        .slomo_scale
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.clamp(0.01, 10.0));
    let fade_alpha = raw.fade_alpha.map(sanitize_unit_f32);
    let color_scale = raw.color_scale.and_then(|rgb| {
        if rgb.iter().all(|c| c.is_finite()) {
            Some([
                rgb[0].clamp(0.0, 8.0),
                rgb[1].clamp(0.0, 8.0),
                rgb[2].clamp(0.0, 8.0),
            ])
        } else {
            None
        }
    });
    let director_camera = raw.director_camera.as_ref().and_then(|cam| {
        if !cam.location.iter().all(|c| c.is_finite()) {
            return None;
        }
        let fov_angle_deg = cam
            .fov_angle_deg
            .filter(|f| f.is_finite() && *f > 0.0)
            .map(|f| f.clamp(10.0, 170.0));
        let cam_fade = cam.fade_alpha.map(sanitize_unit_f32).or(fade_alpha);
        let cam_color = cam
            .color_scale
            .and_then(|rgb| {
                if rgb.iter().all(|c| c.is_finite()) {
                    Some([
                        rgb[0].clamp(0.0, 8.0),
                        rgb[1].clamp(0.0, 8.0),
                        rgb[2].clamp(0.0, 8.0),
                    ])
                } else {
                    None
                }
            })
            .or(color_scale);
        Some(crate::world::matinee::DirectorCameraState {
            view_target: cam.view_target,
            camera_group: cam.camera_group.clone(),
            transition_time: if cam.transition_time.is_finite() && cam.transition_time >= 0.0 {
                cam.transition_time.min(60.0)
            } else {
                0.0
            },
            location: cam.location,
            rotation: cam.rotation,
            fov_angle_deg,
            fade_alpha: cam_fade,
            color_scale: cam_color,
        })
    });
    let anim_controls = raw
        .anim_controls
        .iter()
        .filter(|a| {
            !a.seq_name.trim().is_empty()
                && a.time_sec.is_finite()
                && a.time_sec >= 0.0
                && a.play_rate.is_finite()
        })
        .take(MAX_KISMET_MATINEE_ITEMS)
        .cloned()
        .collect();
    let ak_events = raw
        .ak_events
        .iter()
        .filter(|e| !e.event_name.trim().is_empty() && e.time_sec.is_finite() && e.time_sec >= 0.0)
        .take(MAX_KISMET_MATINEE_ITEMS)
        .cloned()
        .collect();
    let material_scalars = raw
        .material_scalars
        .iter()
        .filter(|m| !m.param_name.trim().is_empty() && m.value.is_finite())
        .take(MAX_KISMET_MATINEE_ITEMS)
        .cloned()
        .collect();
    crate::world::matinee::MatineePresentationFrame {
        slomo_scale,
        fade_alpha,
        color_scale,
        director_camera,
        anim_controls,
        ak_events,
        material_scalars,
    }
}

fn normalize_speaker_token(raw: &str) -> String {
    let leaf = raw.trim().rsplit(['.', ':']).next().unwrap_or("").trim();
    let stripped = leaf
        .strip_prefix("DialogName_")
        .or_else(|| leaf.strip_prefix("dialogname_"))
        .or_else(|| leaf.strip_prefix("Talker_"))
        .or_else(|| leaf.strip_prefix("NPC_"))
        .or_else(|| leaf.strip_prefix("Char_"))
        .or_else(|| leaf.strip_prefix("WillowAIPawn_"))
        .unwrap_or(leaf);
    let clean = stripped.trim_matches(|c: char| c == '_' || c.is_whitespace());
    if clean.is_empty() {
        return String::new();
    }
    let lower = clean.to_ascii_lowercase();
    match lower.as_str() {
        "claptrap" | "ct" | "interplanetaryninjaclaptrap" => "Claptrap".to_string(),
        "angel" | "guardianangel" => "Angel".to_string(),
        "hammerlock" | "sirhammerlock" => "Sir Hammerlock".to_string(),
        "jack" | "handsomejack" => "Handsome Jack".to_string(),
        "roland" => "Roland".to_string(),
        "lilith" => "Lilith".to_string(),
        "marcus" => "Marcus".to_string(),
        "scooter" => "Scooter".to_string(),
        "moxxi" => "Moxxi".to_string(),
        "zed" | "drzed" => "Dr. Zed".to_string(),
        "tannis" => "Tannis".to_string(),
        "flynt" | "captainflynt" => "Captain Flynt".to_string(),
        "boom" | "boomboom" => "Boom".to_string(),
        "bewm" => "Bewm".to_string(),
        "reiss" | "corporalreiss" => "Corporal Reiss".to_string(),
        _ => clean.replace('_', " "),
    }
}

fn resolve_dialog_speaker_from_event_name(event_name: &str, is_echo: bool) -> String {
    let ev = event_name.trim();
    if let Some(last) = ev.rsplit('_').next() {
        let candidate = if last.chars().all(|c| c.is_ascii_digit()) {
            ev.rsplit('_').nth(1).unwrap_or("")
        } else {
            last
        };
        let norm = normalize_speaker_token(candidate);
        if !norm.is_empty() {
            return norm;
        }
    }
    if is_echo {
        "ECHO".to_string()
    } else {
        String::new()
    }
}

fn resolve_kismet_dialog_speaker(cmd: &ow_mission::kismet::KismetDialogCommand) -> String {
    if let Some(hint) = cmd.speaker_hint.as_deref() {
        let norm = normalize_speaker_token(hint);
        if !norm.is_empty() {
            return norm;
        }
    }
    resolve_dialog_speaker_from_event_name(&cmd.event_name, cmd.is_echo)
}

fn parse_kismet_door_action(cmd: &ow_mission::kismet::KismetDoorCommand) -> Option<KismetDoorOp> {
    let action = cmd.action.trim().to_ascii_lowercase();
    let state = cmd
        .state
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let combined = if state.is_empty() {
        action
    } else {
        format!("{action} {state}")
    };
    if combined.contains("unlock") {
        Some(KismetDoorOp::Unlock)
    } else if combined.contains("lock") {
        Some(KismetDoorOp::Lock)
    } else if combined.contains("toggle") {
        Some(KismetDoorOp::Toggle)
    } else if combined.contains("close") || combined.contains("shut") {
        Some(KismetDoorOp::Close)
    } else if combined.contains("open") {
        Some(KismetDoorOp::Open)
    } else {
        None
    }
}

fn kismet_door_matches_target(door: &crate::doors::Door, target: &str) -> bool {
    let raw = target.trim();
    if raw.len() < 2 {
        return false;
    }
    let leaf = raw.rsplit(['.', ':']).next().unwrap_or(raw).trim();
    if door
        .story_tag
        .as_deref()
        .is_some_and(|tag| tag.eq_ignore_ascii_case(raw) || (leaf.len() >= 2 && tag.eq_ignore_ascii_case(leaf)))
    {
        return true;
    }
    let door_leaf = door
        .path
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(door.path.as_str())
        .trim();
    if door.path.eq_ignore_ascii_case(raw)
        || (leaf.len() >= 2 && door_leaf.eq_ignore_ascii_case(leaf))
        || door_leaf.eq_ignore_ascii_case(raw)
    {
        return true;
    }
    !door.display_name.trim().is_empty()
        && (door.display_name.eq_ignore_ascii_case(raw)
            || (leaf.len() >= 2 && door.display_name.eq_ignore_ascii_case(leaf)))
}

/// Wave 2 live HUD/combat/map-audio side-channel state bridged from [`PlayWorld`] to [`PlayDrawer`]
/// over [`ActionBridge`] without widening `Snapshot` (`UNVERIFIED` host runtime wiring).
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Wave2PlayBridgeState {
    pub(super) cannon_shells: Vec<crate::projectiles::CannonShellVisualSample>,
    pub(super) grenade_warnings: Vec<crate::projectiles::GrenadeWarningIndicator>,
    pub(super) vehicle_hud: Option<crate::hud_movie::VehicleHudState>,
    pub(super) action_skill_cue: Option<crate::hud_movie::ActionSkillHudCue>,
    pub(super) mission_turn_in_banner: Option<crate::missions_movie::MissionTurnInBanner>,
    pub(super) vendor_ammo_refill_cue: Option<crate::vendor_movie::VendorAmmoRefillCue>,
    pub(super) unspent_points_badge: Option<String>,
    pub(super) stop_map_audio: bool,
    pub(super) switch_map_audio: Option<String>,
}

#[derive(Default)]
struct Wave5BridgeChannel {
    options: Option<(u64, HostUserOptions)>,
    vfx: Wave5VfxQueues,
    /// Wave 2 live combat visuals, vehicle HUD, UI cues, and map-audio transition commands (`UNVERIFIED`).
    wave2_live: Wave2PlayBridgeState,
    /// One-shot edge-triggered `--live-tune` camera teleport `[x, y, z, pitch_deg, yaw_deg, roll_deg]`
    /// pushed by `PlayDrawer` and consumed once by `PlayWorld::step` (Wave 7 W7-6; **UNVERIFIED**).
    pending_camera_teleport: Option<[f32; 6]>,
    /// Live VM-native Kismet + Matinee presentation state forwarded from `PlayWorld` to `PlayDrawer`
    /// (`Phase 4A`; **UNVERIFIED**).
    kismet_presentation: Option<KismetPresentationBridgeUpdate>,
    /// Live multi-category Front-End `OptionsMenuState` mirrored from `PlayWorld` into `PlayDrawer`
    /// so `WindowedUiLayer` renders the real `UI_Options.Options` SWF with live sliders/tabs.
    front_end_options_menu: Option<OptionsMenuState>,
    /// Accumulated `(delta_yaw_deg, delta_pitch_deg)` manual orbit delta pushed by `PlayDrawer`
    /// on `Menumap` (mouse drag / Q-E) and drained into `MenumapCameraRig` by `PlayWorld`.
    menumap_orbit_delta: (f32, f32),
    /// Queued click actions from `UI_Options.Options` pushed by `PlayDrawer` to `PlayWorld`.
    pending_options_actions: Vec<OptionsMenuAction>,
    /// Selected existing saved character from Track 1's `UI_Lobby_LoadCharacter.LoadCharacter`
    /// SWF pushed by `PlayDrawer` to `PlayWorld`.
    pending_loaded_character: Option<crate::load_character_movie::LoadCharacterEntry>,
    /// True while Track 1's `LoadCharacterMovieStage` owns keyboard/mouse input on
    /// `FrontEndPage::SelectCharacter`, preventing `W`/`S`/arrow/confirm leaks into `PlayWorld`.
    load_character_active: bool,
}

fn publish_front_end_options_menu(bridge: &ActionBridge, menu: Option<OptionsMenuState>) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().front_end_options_menu = menu;
    }
}

pub fn read_front_end_options_menu(bridge: &ActionBridge) -> Option<OptionsMenuState> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    map.lock().ok()?.get(&key)?.front_end_options_menu.clone()
}

pub(super) fn push_menumap_orbit_delta(bridge: &ActionBridge, delta_yaw_deg: f32, delta_pitch_deg: f32) {
    if !delta_yaw_deg.is_finite() || !delta_pitch_deg.is_finite() {
        return;
    }
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(key).or_default();
        entry.menumap_orbit_delta.0 += delta_yaw_deg;
        entry.menumap_orbit_delta.1 += delta_pitch_deg;
    }
}

fn take_menumap_orbit_delta(bridge: &ActionBridge) -> (f32, f32) {
    let key = wave5_bridge_key(bridge);
    let Some(map) = WAVE5_BRIDGE_CHANNELS.get() else {
        return (0.0, 0.0);
    };
    let Ok(mut guard) = map.lock() else {
        return (0.0, 0.0);
    };
    let Some(ch) = guard.get_mut(&key) else {
        return (0.0, 0.0);
    };
    let out = ch.menumap_orbit_delta;
    ch.menumap_orbit_delta = (0.0, 0.0);
    out
}

pub fn push_front_end_options_action(bridge: &ActionBridge, action: OptionsMenuAction) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().pending_options_actions.push(action);
    }
}

pub fn push_loaded_character_selection(
    bridge: &ActionBridge,
    entry: crate::load_character_movie::LoadCharacterEntry,
) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().pending_loaded_character = Some(entry);
    }
}

fn take_loaded_character_selection(
    bridge: &ActionBridge,
) -> Option<crate::load_character_movie::LoadCharacterEntry> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    map.lock().ok()?.get_mut(&key)?.pending_loaded_character.take()
}

pub fn set_load_character_active(bridge: &ActionBridge, active: bool) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().load_character_active = active;
    }
}

fn is_load_character_active(bridge: &ActionBridge) -> bool {
    let key = wave5_bridge_key(bridge);
    let Some(map) = WAVE5_BRIDGE_CHANNELS.get() else {
        return false;
    };
    map.lock()
        .ok()
        .and_then(|g| g.get(&key).map(|ch| ch.load_character_active))
        .unwrap_or(false)
}

fn take_front_end_options_actions(bridge: &ActionBridge) -> Vec<OptionsMenuAction> {
    let key = wave5_bridge_key(bridge);
    let Some(map) = WAVE5_BRIDGE_CHANNELS.get() else {
        return Vec::new();
    };
    let Ok(mut guard) = map.lock() else {
        return Vec::new();
    };
    let Some(ch) = guard.get_mut(&key) else {
        return Vec::new();
    };
    std::mem::take(&mut ch.pending_options_actions)
}

static WAVE5_BRIDGE_CHANNELS: std::sync::OnceLock<
    std::sync::Mutex<BTreeMap<usize, Wave5BridgeChannel>>,
> = std::sync::OnceLock::new();
// Start at 2 so the first live `publish_wave5_user_options()` call strictly exceeds
// `PlayDrawer::apply_user_options()`'s initial sentinel (`last_applied_options_rev = 1`).
static WAVE5_OPTIONS_REV_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(2);

pub(super) fn wave5_bridge_key(bridge: &ActionBridge) -> usize {
    std::sync::Arc::as_ptr(&bridge.pending_user_options) as usize
}

fn publish_wave5_user_options(bridge: &ActionBridge, opts: HostUserOptions) -> u64 {
    let rev = WAVE5_OPTIONS_REV_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().options = Some((rev, opts));
    }
    rev
}

fn read_wave5_user_options(bridge: &ActionBridge) -> Option<(u64, HostUserOptions)> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    map.lock().ok()?.get(&key)?.options
}

fn push_wave5_vfx_queues(bridge: &ActionBridge, queues: Wave5VfxQueues) {
    if queues.is_empty() {
        return;
    }
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().vfx.extend_from(queues);
    }
}

fn take_wave5_vfx_queues(bridge: &ActionBridge) -> Option<Wave5VfxQueues> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    let entry = guard.get_mut(&key)?;
    if entry.vfx.is_empty() {
        None
    } else {
        Some(std::mem::take(&mut entry.vfx))
    }
}

fn publish_kismet_presentation(bridge: &ActionBridge, mut update: KismetPresentationBridgeUpdate) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(key).or_default();
        if let Some(existing) = entry.kismet_presentation.as_mut() {
            existing.camera_fade = update.camera_fade;
            existing.matinee_fade_alpha = update.matinee_fade_alpha;
            existing.matinee_color_scale = update.matinee_color_scale;
            existing.matinee_slomo_scale = update.matinee_slomo_scale;
            for ev in update.matinee_ak_events.drain(..) {
                if existing.matinee_ak_events.len() < MAX_KISMET_MATINEE_ITEMS {
                    existing.matinee_ak_events.push(ev);
                }
            }
            if update.reset_actor_visibility {
                existing.reset_actor_visibility = true;
                existing.visibility_overrides.clear();
            }
            for ov in update.visibility_overrides.drain(..) {
                if existing.visibility_overrides.len() >= MAX_PENDING_VISIBILITY_OVERRIDES {
                    existing.visibility_overrides.remove(0);
                }
                existing.visibility_overrides.push(ov);
            }
        } else {
            update.matinee_ak_events.truncate(MAX_KISMET_MATINEE_ITEMS);
            if update.visibility_overrides.len() > MAX_PENDING_VISIBILITY_OVERRIDES {
                let drop_n = update.visibility_overrides.len() - MAX_PENDING_VISIBILITY_OVERRIDES;
                update.visibility_overrides.drain(0..drop_n);
            }
            entry.kismet_presentation = Some(update);
        }
    }
}

fn clear_kismet_presentation(bridge: &ActionBridge) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(key).or_default();
        // Preserve queued `reset_actor_visibility: true` even if `world_frame.halted` triggers
        // before `PlayDrawer` drains it (Wave A2-1 polish note; **UNVERIFIED**).
        let preserve_reset = entry
            .kismet_presentation
            .as_ref()
            .is_some_and(|existing| existing.reset_actor_visibility);
        entry.kismet_presentation = Some(KismetPresentationBridgeUpdate {
            reset_actor_visibility: preserve_reset,
            ..KismetPresentationBridgeUpdate::default()
        });
    }
}

/// Returns true if `bridge` currently holds a queued `reset_actor_visibility` flag awaiting
/// consumption by [`PlayDrawer`] (`UNVERIFIED` host diagnostic helper).
pub fn has_pending_visibility_reset(bridge: &ActionBridge) -> bool {
    let key = wave5_bridge_key(bridge);
    let Some(map) = WAVE5_BRIDGE_CHANNELS.get() else {
        return false;
    };
    map.lock()
        .ok()
        .and_then(|guard| {
            guard
                .get(&key)
                .and_then(|entry| entry.kismet_presentation.as_ref())
                .map(|update| update.reset_actor_visibility)
        })
        .unwrap_or(false)
}

/// Constructs a synthetic halted [`crate::world::WorldFrame`] for integration testing of
/// halt-handling paths (`UNVERIFIED` test helper).
pub fn synthetic_halted_world_frame(tick: u64, message: &str) -> crate::world::WorldFrame {
    let mut frame = crate::world::WorldFrame::default();
    frame.ticks = tick;
    frame.halted = Some(crate::world::Halt {
        tick,
        message: message.to_string(),
        not_yet: false,
        partial_writes: false,
    });
    frame
}

fn publish_wave2_bridge_state(bridge: &ActionBridge, state: Wave2PlayBridgeState) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(key).or_default();
        let preserve_stop = entry.wave2_live.stop_map_audio || state.stop_map_audio;
        let preserve_switch = state
            .switch_map_audio
            .or_else(|| entry.wave2_live.switch_map_audio.take());
        entry.wave2_live = Wave2PlayBridgeState {
            stop_map_audio: preserve_stop,
            switch_map_audio: preserve_switch,
            ..state
        };
    }
}

pub(super) fn take_wave2_bridge_state(bridge: &ActionBridge) -> Option<Wave2PlayBridgeState> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    let entry = guard.get_mut(&key)?;
    let out = entry.wave2_live.clone();
    entry.wave2_live.stop_map_audio = false;
    entry.wave2_live.switch_map_audio = None;
    Some(out)
}

fn queue_bridge_map_audio_stop(bridge: &ActionBridge) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().wave2_live.stop_map_audio = true;
    }
}

fn queue_bridge_map_audio_switch(bridge: &ActionBridge, map_name: String) {
    if map_name.trim().is_empty() {
        return;
    }
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(key).or_default();
        entry.wave2_live.stop_map_audio = true;
        entry.wave2_live.switch_map_audio = Some(map_name);
    }
}

pub(super) fn take_kismet_presentation(
    bridge: &ActionBridge,
) -> Option<KismetPresentationBridgeUpdate> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    guard.get_mut(&key)?.kismet_presentation.take()
}

/// Pushes a one-shot `--live-tune` camera teleport `[x, y, z, pitch_deg, yaw_deg, roll_deg]`
/// into the per-bridge side channel for [`PlayWorld::step`] (Wave 7 W7-6; **UNVERIFIED**).
pub fn push_live_tune_camera_teleport(bridge: &ActionBridge, pose_deg: [f32; 6]) {
    if !pose_deg.iter().all(|v| v.is_finite()) {
        return;
    }
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().pending_camera_teleport = Some(pose_deg);
    }
}

/// Consumes any pending one-shot `--live-tune` camera teleport for `bridge` (Wave 7 W7-6;
/// **UNVERIFIED**).
pub(super) fn take_live_tune_camera_teleport(bridge: &ActionBridge) -> Option<[f32; 6]> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    guard.get_mut(&key)?.pending_camera_teleport.take()
}

/// Converts `(pitch_deg, yaw_deg, roll_deg)` in degrees into a normalized UE3 [`Rotator`]
/// (`360° = 65536` units; non-finite axes fall back to `0`; Wave 7 W7-6; **UNVERIFIED**).
pub fn rotator_from_deg(pitch_deg: f32, yaw_deg: f32, roll_deg: f32) -> Rotator {
    let to_axis = |deg: f32| -> i32 {
        if !deg.is_finite() {
            return 0;
        }
        let wrapped = f64::from(deg).rem_euclid(360.0);
        let units = (wrapped * (65536.0 / 360.0)).round() as i32;
        frame::normalize_axis(units)
    };
    Rotator::new(to_axis(pitch_deg), to_axis(yaw_deg), to_axis(roll_deg))
}

fn remove_wave5_bridge_channel(bridge: &ActionBridge) {
    let key = wave5_bridge_key(bridge);
    if let Some(map) = WAVE5_BRIDGE_CHANNELS.get()
        && let Ok(mut guard) = map.lock()
    {
        guard.remove(&key);
    }
}
#[allow(unused_imports)]
use vendor_cards::*;
pub use weapon_profiles::{
    attach_firing_profile_to_slot, extract_slot_firing_profile_from_packages,
    extract_weapon_spec_firing_profile, fallback_firing_profile_for_slot,
    populate_loadout_firing_profiles, resolve_slot_parts_from_package,
};

/// What a play run did, shared with the caller.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayStats {
    pub steps: u64,
    pub frames: u64,
    /// Steps' worth of frame time dropped beyond [`MAX_STEPS_PER_FRAME`].
    pub dropped_steps: u64,
    pub max_steps_in_frame: u32,
    /// The path digest over every step's location (`crate::movement::walk::PathDigest`, the one `--walk` prints).
    pub digest: PathDigest,
    /// For a scripted run, one entry per script segment in script order, a segment of no tick included: its index
    /// in the script, its name, the steps and the digest at its end (for a segment of no tick, those before the next
    /// step, as `walk::run` records it).
    pub segments: Vec<(usize, String, u64, PathDigest)>,
    /// The pawn's location every [`TRACE_EVERY`] steps (step count, location).
    pub trace: Vec<(u64, V3)>,
    pub end: V3,
    /// The script ran to its end.
    pub finished: bool,
    pub fly_toggles: u32,
    /// Every shot of the weapon (lane H4-WEAPON), with the label of what it hit.
    pub shots: Vec<(Shot, String)>,
    /// A digest over every shot's step, end point and damage, so two runs that fire alike compare in one number.
    pub shot_digest: PathDigest,
    /// The loaded world's side of the run, when there is one (lane H-WORLD).
    pub world: Option<WorldStats>,
    /// Wave-2 gameplay counters and state snapshots (lane H-PLAY-SYNC).
    pub combat_hits: u64,
    pub combat_kills: u64,
    pub interact_uses: u64,
    pub phaselock_casts: u64,
    pub respawns: u64,
    pub hud: Option<HudSnapshot>,
    pub ui: Option<UiSnapshot>,
    /// Non-fatal subsystem stops (`NotYet` / errors) recorded over the run without swallowing.
    pub gameplay_stops: Vec<GameplayStop>,
}

/// What the loaded world did over a play run (lane H-WORLD).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldStats {
    /// Ticks the play loop asked for (one per step).
    pub requested: u64,
    /// What the last tick left (its halt included).
    pub last: WorldFrame,
    /// A digest over, per step: the world's completed ticks, `TimeSeconds` and `DeltaSeconds` (their bits, -1 when
    /// absent), the pawn count and every pawn's location and rotation.
    pub digest: PathDigest,
    /// Every [`TRACE_EVERY`] steps: the step, the world's completed ticks and `TimeSeconds`.
    pub trace: Vec<(u64, u64, Option<f32>)>,
}

impl WorldStats {
    /// Folds step `step`'s frame in.
    pub fn record(&mut self, step: u64, frame: WorldFrame) {
        self.requested = self.requested.saturating_add(1);
        let bits = |v: Option<f32>| v.map_or(-1.0, |f| f64::from(f.to_bits()));
        self.digest.push([frame.ticks as f64, bits(frame.time_seconds), bits(frame.delta_seconds)]);
        self.digest.push([frame.pawns.len() as f64, 0.0, 0.0]);
        for p in &frame.pawns {
            self.digest.push(p.location.map(f64::from));
            self.digest.push([f64::from(p.rotation.pitch), f64::from(p.rotation.yaw), f64::from(p.rotation.roll)]);
        }
        if step.is_multiple_of(TRACE_EVERY) {
            self.trace.push((step, frame.ticks, frame.time_seconds));
        }
        self.last = frame;
    }
}

/// The play simulation (module documentation).
pub struct PlayWorld {
    world: CollisionWorld,
    mover: Mover,
    standing_params: MovementParams,
    down_constraints: DownConstraints,
    down_constraints_active: bool,
    prev_eye: V3,
    accumulator: f64,
    script: Option<ScriptCursor>,
    script_actions: Vec<SegmentActions>,
    /// Last script segment index whose first-tick extra action was consumed.
    segment_action_fired: Option<usize>,
    held: PlayInput,
    jump: bool,
    interact_latched: bool,
    reload_latched: bool,
    phaselock_latched: bool,
    slot_select_latched: Option<u8>,
    slot_cycle_latched: i32,
    ui_nav_latched: i32,
    ui_nav_x_latched: i32,
    ui_tab_toggle_latched: bool,
    ui_confirm_latched: bool,
    ui_cancel_latched: bool,
    ui_inventory_toggle_latched: bool,
    ui_panel_switch_latched: bool,
    ui_compare_latched: bool,
    ui_sort_latched: i32,
    ui_drop_latched: bool,
    ui_unequip_latched: bool,
    ui_inspect_latched: bool,
    ui_zoom_latched: i32,
    ui_mark_fav_latched: bool,
    ui_mark_junk_latched: bool,
    ui_status_tab_hotkey_latched: Option<StatusMenuTab>,
    ui_status_tab_cycle_latched: i32,
    ui_skill_confirm_latched: bool,
    ui_skill_overview_latched: bool,
    /// Active `UI_StatusMenu` tab (`Inventory` by default; synced with `WindowedUiLayer` via `ActionBridge`; lane A6).
    active_status_tab: StatusMenuTab,
    /// Ordered `StatusMenuAction`s emitted on the most recent simulation frame (lane A6; also pushed to `ActionBridge`).
    last_status_menu_actions: Vec<StatusMenuAction>,
    pending_inv_mouse: Vec<InventoryMouseCommand>,
    action_bridge: Option<ActionBridge>,
    /// Turn received and not yet stepped, rotator units (yaw, pitch).
    turn: (i32, i32),
    fly: Option<FlyCamera>,
    viewport: (u32, u32),
    sim_time: Duration,
    stats: Rc<RefCell<PlayStats>>,
    /// The next script segment to report in [`PlayStats::segments`].
    reported: usize,
    /// The held weapon (lane H4-WEAPON), the player's trigger, and the last shot (its step, impact, damage known).
    gun: Gun,
    /// Optional Maya 4-slot rolled loadout, first-person feel spring, and Phaselock play controller (lane G4).
    loadout: Option<PlayLoadout>,
    loadout_rng: GameRng,
    weapon_feel: WeaponFeel,
    crosshair_bloom: f32,
    phaselock_play: PhaselockPlayState,
    pending_gun_swap: Option<Gun>,
    fire: bool,
    /// The trigger came in a message since the last step: a press that ended before any step still fires one (latched
    /// as the jump is; review r1 of PR #366).
    fire_latched: bool,
    last_shot: Option<(u64, Option<V3>, bool)>,
    /// What each brush's placement is called (by `Brush::source`), for the shot log.
    labels: Vec<String>,
    /// Print each shot as it fires (an interactive run).
    echo: bool,
    /// The loaded world, ticked once per step (lane H-WORLD).
    loaded: Option<Box<dyn WorldTick>>,
    /// Full Wave-2 gameplay world sync pipeline (lane H-PLAY-SYNC, `ParityMode::Off` only).
    gameplay: Option<Box<dyn GameplayStep>>,
    /// Optional non-blocking background `GameplayWorldLink` receiver (Wave 6 W6-9 instant-launch):
    /// allows Frame 1 to present immediately while `ParityMode::Off` world bring-up finishes off-thread
    /// and attaches on the first `step()` tick after completion (`UNVERIFIED`).
    pending_gameplay_world: Option<
        std::sync::mpsc::Receiver<
            Result<(world_sync::GameplayWorldLink, crate::world::LoadSummary), String>,
        >,
    >,
    /// Optional standalone headless Ruffle UI host (for `--no-world --ui-swf` or headless UI tests).
    headless_ui: Option<HeadlessUiHost>,
    last_pawn_snapshots: Option<Vec<WorldPawnSnapshot>>,
    last_hud: Option<HudSnapshot>,
    last_ui: Option<UiSnapshot>,
    /// Interactive door controller (`Engine.InterpActor` doors; lane I1, UNVERIFIED host stand-in).
    doors: DoorsState,
    /// Dynamic collision-source toggles queued for `GameplayWorld` (`(source, enabled)`, lane I1).
    pending_collision_toggles: Vec<(u32, bool)>,
    /// Interactive Sanctuary loot containers & 3D ground pickups (lane I2; UNVERIFIED host stand-in).
    loot: LootWorldState,
    /// Interactive Sanctuary vending machines & shop overlay state (lane I2; UNVERIFIED host stand-in).
    vendors: VendorsState,
    /// Maya's authoritative equipped gear & expandable backpack inventory state (lane INV2; UNVERIFIED host stand-in).
    inventory: InventoryState,
    /// Player Credits wallet (`$` balance; lane I2, UNVERIFIED host stand-in).
    player_money: u32,
    /// Player Eridium balance for Crazy Earl's Black Market SDUs (lane INV2, UNVERIFIED host stand-in).
    player_eridium: u32,
    /// Host-tracked player HP & max HP for health vials and Dr. Zed's Health Now! (synced to `HudSnapshot`).
    host_health: f32,
    host_max_health: f32,
    /// Cumulative host-side healing bonus applied on top of VM pawn health (clamped to `max_health`, lane I2).
    host_heal_bonus: f32,
    /// Host-tracked player shield pool & recharge parameters driven by equipped Shield + live Maya skills
    /// (lane SM2-SKILLS-LIVE-AND-POLISH; **UNVERIFIED** host gameplay stand-in).
    host_shield: f32,
    host_base_max_shield: f32,
    host_max_shield: f32,
    host_base_shield_delay: f32,
    host_shield_recharge_delay: f32,
    host_base_shield_rate: f32,
    host_shield_recharge_rate: f32,
    host_shield_delay_timer: f32,
    last_equipped_shield_id: Option<u64>,
    /// Live data-driven Maya skill modifiers bridged from `WindowedUiLayer::skill_tree()` (lane SM2; **UNVERIFIED**).
    live_skill_mods: LiveMayaSkillModifiers,
    /// Tracks `phaselock_play.is_active()` edge transitions so Wreck activates/deactivates dynamically.
    last_phaselock_active_for_skills: bool,
    /// Latch guaranteeing Sweet Release triggers at most once per Phaselock cast (prevents multi-pellet
    /// or direct+splash double triggers in VM-backed mode before VM HP catches up).
    sweet_release_triggered: bool,
    /// Per-family reserve ammo pools `[Pistol, SMG, AR, Shotgun, Sniper, Launcher]` and max caps (lane I2).
    ammo_reserves: [i32; 6],
    ammo_caps: [i32; 6],
    /// Monotonic loadout revision bumped on loot/vendor weapon changes so `PlayDrawer` syncs 3D Gestalt meshes.
    loadout_revision: u64,
    last_emitted_loadout_revision: u64,
    /// Horizontal world field of view in degrees at 16:9 (used for Phaselock magnetism projection; lane F2).
    fov_deg: f64,
    /// Host-side lifted enemy snapshot `(actor.path, original_z)` when `phaselock_play` locked an enemy without VM lift.
    locked_phaselock_enemy: Option<(String, f32)>,
    /// True while Aim Down Sights (right mouse button) is held (drives Dahl ADS burst & bob tightening; lane W2B).
    ads_held: bool,
    /// Deterministic Wave-1 projectile world (light bullets, gyrojets, rockets, Tediore throws, bounces/splits; lane W2B).
    projectile_world: ProjectileWorld,
    /// Dedicated authoritative [`ProjectileWorld`] for enemy ballistic projectiles (Bullymong
    /// thrown boulders & Boom's Big Bertha cannon shells), stepped strictly against `CollisionWorld`
    /// + the player cylinder so enemy ordnance never friendly-fires enemies or credits player weapons (`UNVERIFIED`).
    enemy_projectile_world: ProjectileWorld,
    /// Dedicated authoritative [`GrenadePool`] for enemy grenades (e.g. Bewm's Bonus Package MIRV
    /// grenades) stepped against `CollisionWorld` + the player position (`UNVERIFIED` host stand-in).
    enemy_grenade_pool: GrenadePool,
    /// Most recent live Big Bertha cannon shell visuals from `enemy_projectile_world` (`UNVERIFIED`).
    last_cannon_shell_visuals: Vec<crate::projectiles::CannonShellVisualSample>,
    /// Most recent live boss/MIRV grenade fuse warning indicators from `enemy_grenade_pool` (`UNVERIFIED`).
    last_grenade_warnings: Vec<crate::projectiles::GrenadeWarningIndicator>,
    /// Most recent boss & elite windup telegraphs from `WorldEncounterDirector` (`UNVERIFIED`).
    last_boss_telegraphs: Vec<crate::ai::BossTelegraphEvent>,
    /// Active Phaselock hover anchor `(target_id, base_pos_uu, elapsed_sec, duration_sec)` driving
    /// `evaluate_phaselock_orb_position` (`UNVERIFIED` host stand-in).
    phaselock_lift_anchor: Option<(u32, [f32; 3], f32, f32)>,
    /// Most recent `evaluate_phaselock_orb_position` sample while Phaselock is active (`UNVERIFIED`).
    last_phaselock_orb_motion: Option<crate::skill_effects::PhaselockOrbMotion>,
    /// Per-manufacturer critically-damped muzzle kick spring (`UNVERIFIED` host gun-feel presentation).
    muzzle_kick_spring: crate::viewmodel::MuzzleKickSpring,
    /// Most recent near-plane-safe muzzle-kick offset `(pos_uu, rot_rad)` (`UNVERIFIED`).
    last_muzzle_kick_offset: ([f32; 3], [f32; 3]),
    /// Most recent multi-phase reload pose evaluated while reloading (`UNVERIFIED`).
    last_reload_phase_pose: Option<crate::viewmodel::ReloadPhasePose>,
    /// Most recent unified ADS viewmodel lerp sample (`UNVERIFIED`).
    last_ads_viewmodel_sample: Option<crate::viewmodel::AdsViewmodelLerpSample>,
    /// Deterministic Wave-1 per-target elemental DOT (`0.33 s` clock) & Slag `2x` tracker (lane W2B).
    status_tracker: TargetStatusTracker,
    /// `FiringPatternLines` cursor advanced per pellet by [`ProjectileWorld::spawn_shot`] (reset on weapon switch).
    projectile_pattern_index: i32,
    /// Cached empty collision world used when gating trigger/burst/spin-up through [`Gun::step_combat`].
    empty_collision: CollisionWorld,
    /// Dedicated deterministic RNG stream for trigger gating so `loadout_rng` stays deterministic for projectile patterns/procs.
    trigger_rng: GameRng,
    /// Host-side combat target registry for projectile direct/splash/DOT hit resolution (host stand-in, **UNVERIFIED**).
    target_registry: HostTargetRegistry,
    /// Queued projectile, splash, Tediore throw, and elemental DOT hits targeting live VM snapshot pawns,
    /// drained into the next [`GameplayStepRequest::host_projectile_hits`] (lane A1/A3; **UNVERIFIED**).
    pending_vm_projectile_hits: Vec<HostProjectileDamage>,
    /// Bounded log of recent projectile direct, splash, and elemental DOT damage events (lane W2B).
    projectile_damage_log: Vec<ProjectileDamageEvent>,
    /// Most recent tick's active projectile render samples (accessible headlessly and published to [`PlayDrawer`]).
    last_projectile_samples: Vec<ProjectileRenderSample>,
    /// True when the previous tick published at least one live enemy-thrown rock so the next
    /// tick flushes an empty `thrown_rocks` slice over [`ActionBridge`] if the last rock despawns
    /// without an explosion.
    last_thrown_rocks_non_empty: bool,
    /// Most recent frame's projectile explosion VFX events (accessible headlessly and published to [`PlayDrawer`]).
    last_projectile_explosions: Vec<ExplosionVfxEvent>,
    /// Interactive Sanctuary Fire Mission controller (lane SL3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    sanctuary_mission: Option<SanctuaryFireMissionState>,
    /// Last `SanctuaryFireMissionState::revision()` emitted on `Snapshot::mission_log_view` (0-render idle caching).
    sanctuary_mission_synced_rev: u64,
    /// Interactive Sanctuary firing-range target dummy & hostile skirmisher combat state (lane SL3; **UNVERIFIED**).
    sanctuary_range: SanctuaryRangeCombatState,
    /// Standalone VM-optional interactive FFYL / Second Wind / New-U Respawn runtime (lane SL3; **UNVERIFIED**).
    host_down: HostPlayDownRuntime,
    /// True while `host_down` damage / FFYL / Second Wind owns `host_health` over an unchanged VM health pool.
    host_down_health_override: bool,
    /// True while `host_down` (not VM `GameplayWorld`) owns `down_constraints` (`phase != DownPhase::Alive`).
    host_down_owns_constraints: bool,
    /// Transient top-center status toast `(text, remaining_seconds)` (lane SL3; **UNVERIFIED** host stand-in).
    status_toast: Option<(String, f32)>,
    /// Previous step's pawn center location for smooth FFYL / Death Camera interpolation (Wave 2).
    prev_location: V3,
    /// Initial map spawn location/rotation used by Pause Menu -> Return to Sanctuary (Wave 2).
    spawn_location: V3,
    spawn_rotation: Rotator,
    /// Active map display label shown in Pause Menu header (Wave 2).
    map_label: String,
    /// Fixed-step accumulated gameplay simulation time in seconds for FFYL post-process & camera curves (Wave 2).
    sim_time_sec: f32,
    /// Whether interact (`[E]`) is currently held for FFYL Give Up progression (Wave 2).
    interact_held: bool,
    /// Interactive Pause Menu state (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pause_menu: PauseMenuState,
    /// True once Pause Menu -> Quit to Desktop was confirmed (sets `Snapshot::finished = true`; Wave 2).
    quit_requested: bool,
    /// Extracted `Startup.upk` `ChallengeDefinition` Badass Rank view + revision tracking (Wave 2; **UNVERIFIED**).
    badass_rank_view: Option<BadassRankTabView>,
    badass_rank_revision: u64,
    badass_rank_synced_rev: u64,
    /// Queued mouse clicks from native Scaleform Vending Machine and Pause Menu drivers (Wave 2).
    pending_vendor_clicks: Vec<VendorClickAction>,
    pending_pause_clicks: Vec<usize>,
    /// Placed Sanctuary Fast Travel stations & New-U respawn checkpoints (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fast_travel_stations: FastTravelStationsState,
    /// Interactive Fast Travel menu state driven by `Bl2FastTravelMovieDriver` (Wave 2; **UNVERIFIED**).
    fast_travel_menu: FastTravelMenuState,
    /// Queued Fast Travel click actions from `Bl2FastTravelMovieDriver` (Wave 2).
    pending_fast_travel_actions: Vec<FastTravelAction>,
    /// Active voluntary Fast Travel New-U blue wormhole tunnel timer (`Some(elapsed_sec)` while traveling).
    fast_travel_tunnel_sec: Option<f32>,
    /// Multi-map Fast Travel blue warp-tunnel state machine ramping `Snapshot::fast_travel_warp_alpha`
    /// before emitting cross-map `MapTransitionRequest` handoff (lane WFG-INT / WG1; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fast_travel_warp: FastTravelWarpState,
    /// True when the current `ReMaterializing` arrival came from voluntary Fast Travel (no death fee!).
    fast_travel_arrival_no_fee: bool,
    /// Active 3rd-person `Player_ReRez` station anchor, exit point, and outward yaw (Wave 2; **UNVERIFIED**).
    rerez_station_loc: [f32; 3],
    rerez_exit_loc: [f32; 3],
    rerez_exit_yaw_rad: f32,
    /// Most recent post-respawn `Reconstruction` cost notice emitted when `ShowRespawnDialog` fired (Wave 2).
    last_respawn_cost_notice: Option<RespawnCostNotice>,
    /// Authoritative host-tracked player level & XP persisted across OWSV v1 saves and map travel (lane WAB-INT; UNVERIFIED).
    player_level: u32,
    player_experience: i64,
    /// Active campaign start profile (`None` in bare `PlayWorld::new` / `--slice-gate` / `--walk`
    /// runs so default sandbox & gate tests remain 100% unchanged; when set, keeps HUD level, HP,
    /// shield, and grenades synchronized with the map's [`CampaignStartProfile`], including
    /// `Sanctuary_P`'s Lv 8 / 213 HP profile; lanes PARITY-WIRE / PERF-4, **UNVERIFIED**).
    campaign_start_profile: Option<CampaignStartProfile>,
    /// Host-tracked skill points & allocations bridged with `WindowedUiLayer::skill_tree()` for OWSV v1 persistence (lane WAB-INT; UNVERIFIED).
    saved_skill_points_unspent: u32,
    saved_skill_allocations: Vec<SaveSkillAllocation>,
    /// Preserved Sanctuary Fire Mission stage/tracking across non-Sanctuary maps (lane WAB-INT; UNVERIFIED).
    saved_sanctuary_mission_state: Option<(SanctuaryFireMissionStage, bool)>,
    /// Optional OWSV v1 host-session save slot index (lane WAB-INT; UNVERIFIED).
    save_slot_id: Option<u32>,
    /// Visited Fast Travel station IDs and last station persisted in `PlayerSaveGame` (lane WAB-INT; UNVERIFIED).
    visited_teleporters: Vec<String>,
    last_travel_station: String,
    /// Cumulative prior play time restored from `PlayerSaveGame` (seconds; lane WAB-INT; UNVERIFIED).
    saved_play_time_offset_sec: f64,
    /// Installed multi-map Fast Travel destinations discovered from `CookedPCConsole` (lane WAB-INT; UNVERIFIED).
    installed_travel_destinations: Vec<InstalledTravelDestination>,
    /// Optional `CookedPCConsole` directory used to validate cross-map `plan_fast_travel_transition` (lane WAB-INT; UNVERIFIED).
    cooked_dir: Option<PathBuf>,
    /// Pending cross-map Fast Travel request executed once the New-U wormhole finishes (lane WAB-INT; UNVERIFIED).
    pending_map_transition: Option<MapTransitionRequest>,
    /// Native Front-End Main Menu / Character Select state (`open: false` by default; lane WAB-INT; UNVERIFIED).
    front_end_menu: FrontEndMenuState,
    /// Package-extracted `Menumap.upk` Front-End camera & `PlayerStandIn` podium stage layout
    /// (lane WE-INT / WE3; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    menu_stage: Option<MenuStageLayout>,
    /// Deferred `OWSV` v1 save held while booting into `--front-end`; imported only on `ContinueSession`
    /// and discarded on `StartNewGame` (lane WAB-INT; UNVERIFIED).
    pending_continue_save: Option<PlayerSaveGame>,
    /// True once live gameplay has been entered (false while still on `--front-end` before Continue/New Game),
    /// guarding `Drop` so quitting directly from the title screen never overwrites a save slot (lane WAB-INT; UNVERIFIED).
    entered_live_play: bool,
    /// Queued mouse click actions from `Bl2PauseMovieDriver::front_end_click_at` (lane WAB-INT; UNVERIFIED).
    pending_front_end_actions: Vec<FrontEndMenuAction>,
    /// Active bottom-center NPC dialog subtitle banner (decays each step; lane WAB-INT; UNVERIFIED host stand-in).
    dialog_subtitle: Option<DialogSubtitleView>,
    /// FIFO queue of follow-up `(speaker, line, duration_sec)` subtitles so back-to-back VO lines
    /// (e.g. Claptrap -> Angel) play sequentially without dropping the second line (`UNVERIFIED`).
    /// Strictly bounded to [`MAX_DIALOG_SUBTITLE_QUEUE_LEN`] entries.
    dialog_subtitle_queue: std::collections::VecDeque<(String, String, f32)>,
    /// Per-frame 3D-spatialized one-shot Wwise world SFX events (e.g. per-container open/smash
    /// sounds) drained into `Snapshot::story_world_sfx_events` (`UNVERIFIED`).
    pending_world_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    /// Per-frame one-shot `PlayAudioCue` queue drained into `Snapshot::extra_audio_cues` (lane WAB-INT; UNVERIFIED).
    pending_extra_audio_cues: Vec<PlayAudioCue>,
    /// Per-frame expanding elemental nova bursts `(center, element, radius)` drained into `Snapshot::elemental_bursts` (lane WAB-INT; UNVERIFIED).
    pending_elemental_bursts: Vec<([f32; 3], VfxElement, f32)>,
    /// Ballistic grenade simulation pool (`G`; lane WD-INT / WD1; **UNVERIFIED** host stand-in).
    grenade_pool: GrenadePool,
    /// Current / maximum player grenade inventory counts (lane WD-INT / WD1; **UNVERIFIED** host stand-in).
    grenade_count: u32,
    grenade_max: u32,
    /// Latched one-shot grenade throw (`G`) trigger (lane WD-INT / WD1; **UNVERIFIED**).
    grenade_throw_latched: bool,
    /// Remaining duration (s) of the left-hand grenade toss viewmodel animation (lane WD-INT / WD1; **UNVERIFIED**).
    grenade_throw_timer_s: f32,
    /// First-person melee strike (`V`) state machine (lane WD-INT / WD1; **UNVERIFIED** host stand-in).
    melee_state: MeleeState,
    /// Latched one-shot melee strike (`V`) trigger (lane WD-INT / WD1; **UNVERIFIED**).
    melee_latched: bool,
    /// Pending Roid shield melee flat bonus captured on melee trigger (lane WD-INT / WD6; **UNVERIFIED**).
    pending_melee_roid_bonus: f32,
    /// Smooth Aim Down Sights (`RMB`) FOV, spread, and recoil controller (lane WD-INT / WD1; **UNVERIFIED**).
    ads_state: AdsState,
    /// Sub-unit fractional rotator remainder `(yaw_rem, pitch_rem)` accumulated while scaling mouse turn
    /// by `AdsState::fov_sensitivity_scale` so slow ADS movements remain smooth (lane W5-INT; **UNVERIFIED**).
    ads_turn_rem: (f64, f64),
    /// First-person sprint state (`Shift` toggle + hold, `1.35x` speed = `594 uu/s`, `NATIVE_PLAYER_MOVEMENT.md`
    /// sections 10-11; **UNVERIFIED** live).
    sprint_active: bool,
    /// Pending or latched sprint intent (`Shift` tapped before/during forward movement; cleared on stop/fire/ADS/down).
    sprint_wanted: bool,
    /// Latched rising-edge `Shift` press captured in [`Self::hear`] so quick taps between ticks are never missed.
    sprint_press_latched: bool,
    /// Previous `hear()` `PlayInput::fast` state for rising-edge latching.
    prev_heard_fast: bool,
    /// Suppresses immediate re-entry while `Shift` remains held after explicitly toggling sprint off.
    sprint_suppressed_until_release: bool,
    /// Smooth `0.0..=1.0` sprint blend driving sprint FOV kick and subtle viewmodel posture tilt.
    sprint_blend: f32,
    /// Tracks `(loadout_revision, active_slot_index)` last synchronized onto `ads_state` so per-tick
    /// stepping refreshes `(family, optic)` on slot/loadout changes without clobbering overrides (lane WE-INT).
    last_ads_weapon_key: Option<(u64, usize)>,
    /// Persistent script override for `ads_on` / `ads_off` play-script directives (lane WD-INT; **UNVERIFIED**).
    script_ads_override: Option<bool>,
    /// Map-extracted interactive loot containers registry (`E` to open + 3D pop-out drops; lane WD-INT / WD2; **UNVERIFIED**).
    loot_containers: LootContainerRegistry,
    /// Lightweight CPU-only cooked skeletal socket pose table (`SkeletalMeshSocket` + `Open`
    /// `AnimSequence` clips) for tracking perched loot pickups as containers unfold `0.0 -> 1.0`
    /// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    container_socket_poses: crate::loot_meshes::ContainerSocketPoseTable,
    /// Deterministic counter mixed into container drop RNG seeds (lane WD-INT / WD2; **UNVERIFIED**).
    loot_container_open_seq: u64,
    /// Reticle hitmarker confirmation timer `(state, remaining_s)` decaying over `0.20 s` (lane WD-INT / WD3; **UNVERIFIED**).
    hitmarker: Option<(HitmarkerOverlayState, f32)>,
    /// Directional incoming-damage warning arcs `(arc, remaining_s)` decaying over `0.90 s` (lane WD-INT / WD3; **UNVERIFIED**).
    directional_damage_arcs: Vec<(DirectionalDamageArc, f32)>,
    /// Active floating `+XP` kill/mission popups (lane WD-INT / WD3; **UNVERIFIED**).
    xp_popups: Vec<XpPopupEntry>,
    /// Active `"LEVEL UP!"` banner `(state, remaining_s)` fading over `3.5 s` (lane WD-INT / WD3; **UNVERIFIED**).
    level_up_banner: Option<(LevelUpBannerState, f32)>,
    /// Unified 6-Vault-Hunter action skill runtime (lane WD-INT / WD5; **UNVERIFIED** host stand-in).
    action_skill: ActionSkillRuntime,
    /// Fractional ammo regeneration accumulator for Salvador's Gunzerking (lane WD-INT / WD5; **UNVERIFIED**).
    gunzerk_ammo_accum: f32,
    /// One-shot rising-edge shield break flag pushed onto `Snapshot::hud_skill_class` (lane WD-INT / WD7; **UNVERIFIED**).
    shield_breaking_pulse: bool,
    /// True once non-Sanctuary outdoor auto-encounters have been seeded for this map (lane WD-INT / WD5; **UNVERIFIED**).
    outdoor_encounters_seeded: bool,
    /// Live aggregated combat stats across equipped Shield / Grenade Mod / Class Mod / Relic + Badass Rank (lane WD-INT / WD6; **UNVERIFIED**).
    equipped_gear_stats: EquippedGearCombatStats,
    /// Account-wide toggleable Badass Rank combat profile (lane WD-INT / WD6; **UNVERIFIED**).
    badass_rank: BadassRankProfile,
    /// Data-driven open-world enemy encounter director for combat maps (lane PHASE-BC-LIVE-WIRE,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in; `None` on Sanctuary hub).
    world_encounters: Option<WorldEncounterDirector>,
    /// Active in-flight enemy projectiles fired by [`WorldEncounterDirector`] ranged enemies (`UNVERIFIED`).
    enemy_projectiles: Vec<ActiveEnemyProjectile>,
    /// Data-driven multi-mission campaign runner with NPC `!`/`?` markers and turn-in payouts
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    campaign_missions: CampaignMissionRunner,
    /// Authoritative 6-Vault-Hunter [`crate::skill_effects::ActionSkillRuntime`] driving Phaselock
    /// (Converge/Helios/Ruin/Cloud Kill), Sabre Turret, Gunzerking, Decepti0n, Deathtrap, and Buzz Axe Rampage
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    skill_runtime: SkillEffectsActionSkillRuntime,
    /// Active incoming damage multiplier granted by Gunzerking / Buzz Axe Rampage (`0.5` active, `1.0` normal; `UNVERIFIED`).
    skill_damage_taken_mult: f32,
    /// Per-map Catch-A-Ride station kiosk and vehicle driving physics coordinator
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    vehicles: VehicleWorldManager,
    /// Cooldown (s) preventing repeated per-tick vehicle roadkill damage spam (`UNVERIFIED`).
    vehicle_ram_cooldown_sec: f32,
    /// Entity ID (or `sanctuary_range` index when `last_damaged_enemy_is_range` is true) of the most
    /// recently damaged enemy for native `p1.ring` post-hit linger (lane UI-PARITY-A, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host gating).
    last_damaged_enemy_id: Option<u64>,
    /// True when `last_damaged_enemy_id` indexes `self.sanctuary_range.combatants()`.
    last_damaged_enemy_is_range: bool,
    /// Remaining seconds (`3.0` s initial) to keep `last_damaged_enemy_id` visible on `p1.ring` (**UNVERIFIED**).
    last_damaged_enemy_linger_sec: f32,
    /// Most recently damaged boss entity ID in `WorldEncounterDirector` (`6.0` s linger for `p1.bossModule`; **UNVERIFIED**).
    last_damaged_boss_id: Option<u64>,
    /// Remaining seconds (`6.0` s initial) to keep an engaged boss visible on `p1.bossModule` (**UNVERIFIED**).
    last_damaged_boss_linger_sec: f32,
    /// Opening-campaign story state machine for Chapters 1–3 (`Glacial_P` -> `SouthernShelf_P` ->
    /// `Ice_P` -> `Sanctuary_P`; lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    early_campaign: Option<EarlyCampaignController>,
    /// Cooked or built-in physical level-travel portals attached to `PlayWorld` for
    /// [`EarlyCampaignController`] (lane STORY-C3; **UNVERIFIED**).
    story_portals: Option<LevelTravelPortalSet>,
    /// Dynamically discovered Chapter 1 (`Glacial_P`) landmark anchors read from the loaded
    /// `Scene`'s packages at runtime (lane REAL-PARITY-UNARMED-ANCHORS; **UNVERIFIED**).
    cooked_ch1_anchors: Option<CookedChapter1Anchors>,
    /// Dynamically discovered Chapter 1 (`Glacial_P` / `Glacial_Dynamic.upk`) Eye-Rip Matinee
    /// (`InterpData_11`) driving director cameras and paired skeletal choreography
    /// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    cooked_eye_rip_matinee: Option<CookedEyeRipMatinee>,
    /// Dynamically discovered Chapter 2 (`SouthernShelf_P`) landmark anchors read from the loaded
    /// `Scene`'s packages at runtime (lane PERF-4; **UNVERIFIED**).
    cooked_ch2_anchors: Option<CookedChapter2Anchors>,
    /// Dynamically discovered Chapter 3 (`Ice_P`) landmark anchors read from the loaded
    /// `Scene`'s packages at runtime (lane PERF-4; **UNVERIFIED**).
    cooked_ch3_anchors: Option<CookedChapter3Anchors>,
    /// Dynamically discovered Sanctuary hub NPC & patrol anchors (`discover_cooked_sanctuary_anchors_from_scene`;
    /// lane W3-INTEGRATION-HOST, **UNVERIFIED**).
    cooked_sanctuary_anchors: Option<CookedSanctuaryAnchors>,
    /// Last active boss-intro titlecard `boss_id` for bank-verified Ch.1/Ch.2 Wwise titlecard sting dedup
    /// (`titlecard_sfx_events`; lane W3-INTEGRATION-HOST, **UNVERIFIED**).
    last_boss_intro_card_id: Option<String>,
    /// True once the flavor-text secondary Wwise sting fired for `last_boss_intro_card_id` (**UNVERIFIED**).
    last_boss_intro_flavortext_played: bool,
    /// Crazy Earl's Sanctuary Black Market 9-row Eridium SDU catalog (`vendor_movie::BlackMarketCatalog`;
    /// lane W3-INTEGRATION-HOST, **UNVERIFIED**).
    black_market: BlackMarketCatalog,
    /// Currently selected row index (`0..black_market.rows.len()`) while Crazy Earl's Black Market is open.
    black_market_selected_index: usize,
    /// Transient `(message, is_error)` status toast shown inside Crazy Earl's Black Market overlay.
    black_market_toast: Option<(String, bool)>,
    /// Queued Maya Siren Phaselock & 3-tree capstone 3D VFX events drained into `Snapshot::maya_vfx_events`
    /// (lane W3-INTEGRATION-HOST, **UNVERIFIED**).
    pending_maya_vfx: Vec<MayaVfxEvent>,
    /// Center of the most recently spawned Cloud Kill corrosive cloud so each new zone triggers
    /// `VfxState::spawn_cloud_kill` exactly once (**UNVERIFIED**).
    last_cloud_kill_center: Option<[f32; 3]>,
    /// Pre-rolled cooked Level 1 Common Dahl `Basic Repeater` (`Pistol_Dahl_Starter`) held in
    /// reserve for zero-hitch Chapter 1 `Ep1_WeaponLocker` pickup when starting unarmed
    /// (lane REAL-PARITY-UNARMED-ANCHORS; **UNVERIFIED**).
    pre_rolled_starter_pistol: Option<LoadoutSlot>,
    /// Synchronized [`CampaignSaveState`] carried across `NEW GAME`, `SAVE & QUIT`, `CONTINUE`,
    /// and cross-map travel before or without an active `early_campaign` controller (lane STORY-C3;
    /// **UNVERIFIED**).
    saved_campaign_state: Option<CampaignSaveState>,
    /// Most recent visible `early_campaign` actor poses (used for weapon/melee ray hits and
    /// `p1.ring` / `p1.bossModule` HUD targeting; lane STORY-C3; **UNVERIFIED**).
    last_early_campaign_actors: Vec<EarlyCampaignActorPose>,
    /// Most recent cooked Matinee director camera cut emitted by `EarlyCampaignController`
    /// (forwarded into `Snapshot::matinee_director_camera`; lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    last_early_campaign_director_camera: Option<crate::world::matinee::DirectorCameraState>,
    /// Per-actor emissive hit-flash timers (s) after damaging an `early_campaign` actor
    /// (lane STORY-C3; **UNVERIFIED**).
    early_campaign_hit_flash_timers: DetMap<String, f32>,
    /// Most recently damaged `early_campaign` hostile actor ID for `p1.ring` linger (`3.0` s; **UNVERIFIED**).
    last_damaged_early_actor_id: Option<String>,
    /// Remaining linger seconds (`3.0` s initial) for `last_damaged_early_actor_id` (**UNVERIFIED**).
    last_damaged_early_actor_linger_sec: f32,
    /// Most recently damaged `early_campaign` boss actor ID for `p1.bossModule` linger (`6.0` s; **UNVERIFIED**).
    last_damaged_early_boss_id: Option<String>,
    /// Remaining linger seconds (`6.0` s initial) for `last_damaged_early_boss_id` (**UNVERIFIED**).
    last_damaged_early_boss_linger_sec: f32,
    /// Floating damage popups emitted when hitting `early_campaign` enemies/bosses (decays over `0.9` s; **UNVERIFIED**).
    early_campaign_floating_damage: Vec<FloatingDamageView>,
    /// Last `MissionFanfareHudState::sequence_id` for which an audio cue was fired (**UNVERIFIED**).
    last_early_campaign_fanfare_seq: u64,
    /// Runtime localized BL2 text catalog extracted from the player's installed `.int` / `.upk`
    /// files (zero game text in repo; **UNVERIFIED** host hook).
    text_catalog: Option<GameTextCatalog>,
    /// Dynamic 3D door panels of Chapter 1's `Ep1_WeaponLocker` gun cabinet
    /// (`MedicalCabinetDoorL_03` / `MedicalCabinetDoorR_03`) swung open via `DoorTransformUpdate`.
    cabinet_door_slots: Vec<CabinetDoorSlot>,
    /// Last emitted `pistol_cabinet_open_frac` so GPU door updates only emit while moving.
    last_cabinet_open_frac: f32,
    /// Cooked `Ep1_WeaponLocker` `"Item1"` socket world transform `(pos_uu, world_rot)` used to
    /// perch the physical 3D starter pistol inside Claptrap's open cabinet (**UNVERIFIED**).
    cabinet_item1_socket: Option<([f32; 3], Rotator)>,
    /// Active perched 3D starter pistol pickup ID inside `self.loot` while Claptrap's
    /// `Ep1_WeaponLocker` awaits loot/equip, cleared once equipped (**UNVERIFIED**).
    cabinet_perched_pistol_id: Option<u64>,
    /// Cooked `Startup.upk` viewmodel look-lead sway (`256 ru` clamp, `0.1x` ADS damping, `LeadingSpeed = 6.0`).
    viewmodel_sway: crate::viewmodel::ViewModelSway,
    /// Previous step `mover.view` rotator used to compute look deltas for [`Self::viewmodel_sway`].
    prev_sway_view: Option<Rotator>,
    /// Dynamic glowing Red/Green bulb slots of Chapter 1's `GenericButton` power breaker switch.
    generic_button_slots: Vec<crate::doors::GenericButtonSlot>,
    /// Last emitted `GenericButton` green-glow state (`None` before initial Frame 0 emit).
    last_generic_button_green: Option<bool>,
    /// True while an [`EarlyCampaignController`] boss-intro freeze-frame card is active
    /// (`boss_intro_card.is_some() || freeze_frame_alpha > 0.5`; lane L5-G1).
    boss_intro_freeze_active: bool,
    /// Real BL2 `Part_VoG_Echo` screen-space Angel / Lilith hologram state (Wave 5 P5-01 / P5-19).
    angel_vog: crate::angel_vog::AngelVogState,
    /// Optional cooked `Part_VoG_Echo` assets extracted from installed `Startup.upk` /
    /// `Glacial_Dynamic.upk` / `WillowGame.upk` (Wave 5 P5-01 / P5-19).
    angel_vog_assets: Option<ow_assets::vog_assets::VogEchoAssets>,
    /// Live user options (FOV, mouse sensitivity, Invert Y, Toggle Crouch, Toggle ADS, 4-bus audio;
    /// Wave 5 P5-04 / P5-19; **UNVERIFIED** defaults).
    user_options: HostUserOptions,
    /// Interactive Pause -> Options submenu controller draining dirty [`HostUserOptions`] changes
    /// live into audio, input, and horizontal FOV (Wave 5 P5-04 / P5-19; **UNVERIFIED**).
    pause_options_menu: OptionsMenuState,
    /// True when the Pause Menu is currently displaying its interactive Options submenu (`UNVERIFIED`).
    pause_options_open: bool,
    /// True once `apply_user_options` modified `fov_deg` so `Snapshot::effective_fov_deg` emits live
    /// FOV updates even at hipfire (`UNVERIFIED`).
    user_options_fov_override: bool,
    /// Previous modal-open flag used to clear held gameplay state & input buffers across modal
    /// open/close transitions so zero keys stick (Wave 5 P5-04 / P5-19).
    last_modal_open: bool,
    /// Per-frame Wave 5B combat & world VFX queues (shield hits/breaks, crit sparks, loot opens,
    /// early Phaselock target kills) drained into [`PlayDrawer`] (Wave 5B P5-14 / P5-19; **UNVERIFIED**).
    pending_wave5_vfx: Wave5VfxQueues,
    /// Monotonic stage latch (`0..=4`) ensuring each cooked `InterpData_11` Eye-Rip cinematic beat
    /// triggers its `P5-13` Wwise cue exactly once per sequence (**UNVERIFIED**).
    eye_rip_audio_stage: u8,
    /// Smooth `Menumap` front-end camera rig built via [`rerez_maya::MenumapCameraRig::from_stage`]
    /// preserving live-confirmed `+11.25 deg` pitch and `90.0 deg` horizontal FOV (Wave 5 P5-02B / P5-19).
    menumap_camera_rig: Option<rerez_maya::MenumapCameraRig>,
    /// Shared real BL2 Mission Turn-In / Accept modal state (`UI_Mission.MissionInterface`, Wave 6 W6-11 / W6-9).
    mission_turn_in: MissionTurnInHandle,
    /// When `true` (interactive desktop `--play`), searching `Ep1_WeaponLocker` (`My First Gun`) or
    /// turning in a ready mission opens the authentic 2-page `UI_Mission.MissionInterface` modal
    /// before committing rewards (`false` in headless/E2E bots so single-`[E]` scripts stay intact;
    /// Wave 6 W6-9, **UNVERIFIED**).
    mission_turn_in_modal_enabled: bool,
    /// Deferred mission turn-in commit action awaiting `[Enter]` on Page 2 (`RewardsConfirm`) of
    /// [`Self::mission_turn_in`].
    pending_mission_turn_in: Option<PendingMissionTurnIn>,
    /// Active post-turn-in HUD bootup trigger (e.g. `"weapon"` module on `My First Gun` reward grant,
    /// paired with remaining display duration in seconds; Wave 6 W6-9 / `ORACLE-LIVE-2`).
    turn_in_hud_bootup_override: Option<(HudBootupHudState, f32)>,
    /// Monotonic sequence counter for [`Self::turn_in_hud_bootup_override`].
    turn_in_hud_bootup_seq: u64,
    /// True when `world_sync` has a live non-halted VM `KismetRuntime` executing `Main_Sequence`,
    /// suppressing redundant hardcoded stand-in opening dialogs and fades (`Phase 4A`; **UNVERIFIED**).
    kismet_live_authority: bool,
    /// True until this `PlayWorld` has published a clearing `KismetPresentationBridgeUpdate`
    /// when stepping without a live `GameplayWorld` (prevents stale `PlayDrawer` fade across swaps).
    kismet_bridge_needs_clear: bool,
    /// Bounded live VM-native Kismet + Matinee consumption telemetry (`Phase 4A`; **UNVERIFIED**).
    kismet_live_telemetry: KismetLiveTelemetry,
    /// Active sanitized live `SeqAct_CameraFade` state from `GameplayStepReply` (`Phase 4A`; **UNVERIFIED**).
    live_kismet_camera_fade: Option<ow_mission::kismet::KismetCameraFadeState>,
    /// Latest sanitized live `MatineePresentationFrame` consumed from `GameplayStepReply` (`Phase 4A`; **UNVERIFIED**).
    live_matinee_presentation: crate::world::matinee::MatineePresentationFrame,
    /// Active sanitized live Matinee director camera cut (takes precedence over stand-in `early_campaign` cuts).
    live_matinee_director_camera: Option<crate::world::matinee::DirectorCameraState>,
    /// Bounded deduplication set/ring preventing the same live Kismet `(source, event, short_id)` dialog
    /// from double-firing (`Phase 4A`; **UNVERIFIED**).
    kismet_dialog_dedup_set: DetSet<KismetDialogDedupKey>,
    kismet_dialog_dedup_ring: std::collections::VecDeque<KismetDialogDedupKey>,
    /// Bounded sets of lowercased event names & `ShortId`s already dispatched by live Kismet so stand-in
    /// controllers never double-fire the same voice line (`Phase 4A`; **UNVERIFIED**).
    kismet_dispatched_event_names: DetSet<String>,
    kismet_dispatched_event_names_ring: std::collections::VecDeque<String>,
    kismet_dispatched_short_ids: DetSet<u32>,
    kismet_dispatched_short_ids_ring: std::collections::VecDeque<u32>,
    /// Monotonic `DialogLineRequest::line_id` allocator for live Kismet dialogs (distinct high range).
    next_kismet_dialog_line_id: u64,
    /// Bounded FIFO log of recent live `KismetAiCommand`s (`MAX_KISMET_LIVE_COMMAND_LOG`; **UNVERIFIED**).
    recent_kismet_ai_cmds: std::collections::VecDeque<ow_mission::kismet::KismetAiCommand>,
    /// Bounded FIFO log of recent live `KismetMissionCommand`s (`MAX_KISMET_LIVE_COMMAND_LOG`; **UNVERIFIED**).
    recent_kismet_mission_cmds: std::collections::VecDeque<ow_mission::kismet::KismetMissionCommand>,
    /// Bounded queue of live dynamic actor visibility overrides (`(actor_path, visible)`) drained by
    /// `PlayDrawer` or tests, cleared on map reload / reset (Wave A2-1; **UNVERIFIED**).
    pending_visibility_overrides: std::collections::VecDeque<(String, bool)>,
    /// Bounded FIFO log of recent live `KismetSwitchCommand`s (`ShovelSwitch`, etc.; Wave A2-1; **UNVERIFIED**).
    recent_kismet_switch_cmds:
        std::collections::VecDeque<crate::world::kismet_runtime::KismetSwitchCommand>,
    /// Bounded FIFO log of recent live `KismetAttachmentCommand`s (Wave A2-1; **UNVERIFIED**).
    recent_kismet_attachment_cmds:
        std::collections::VecDeque<crate::world::kismet_runtime::KismetAttachmentCommand>,
    /// Authoritative live Kismet `ShovelSwitch` state (`1` = held in hand, `0` = planted/hidden)
    /// synchronized in lockstep with `InterpActor_30` visibility (Wave A2-1; **UNVERIFIED**).
    live_claptrap_shovel_switch: Option<i32>,
    /// True once live Kismet unhid the planted snow shovel `InterpActor_30` (Wave A2-1; **UNVERIFIED**).
    live_planted_shovel_visible: bool,
    /// Active cinematic mode toggled by `Engine.SeqAct_ToggleCinematicMode` (Wave A2-1; **UNVERIFIED**).
    live_kismet_cinematic_mode: Option<bool>,
    /// Active player input lock toggled by `Engine.SeqAct_ToggleInput` (Wave A2-1; **UNVERIFIED**).
    live_kismet_input_locked: Option<bool>,
    /// Optional full [`crate::movement::level::LevelCollision`] holding dynamic blocking volumes,
    /// per-source labels, and dynamic door/InterpActor rigid collision transforms (Wave G2-1; **UNVERIFIED**).
    level_collision: Option<crate::movement::level::LevelCollision>,
    /// Last quantized `(progress, collision_enabled)` at which each dynamic door triggered a full
    /// `self.world = lc.with_applied_source_transforms()` BVH rebuild (avoids 60 Hz full-map BVH stalls).
    last_door_bvh_state: DetMap<ExportKey, (f32, bool)>,
    /// Optional per-source mesh/material labels (`Brush::source -> label`) for dynamic `FootstepSurface`
    /// classification from `Mover::ground_source()` (Wave G2-1; **UNVERIFIED**).
    collision_source_labels: DetMap<u32, String>,
    /// True once new-game `Glacial_P` opening white fade (`1.0 -> 0.0`) has been seeded into `KismetRuntime`.
    opening_white_fade_seeded: bool,
    /// True when async `ow-world-bringup` attached `GameplayWorld` after `t = 0.5 s` of `Glacial_P`
    /// `Act1SnowWake`, suppressing late-shifted Kismet Act 1 intro dialogs (`01a`/`02`/`04`) so they
    /// never overlap or replay after `EarlyCampaignController`'s synced opening clock (`UNVERIFIED`).
    late_attached_kismet_opening_vo_suppressed: bool,
    /// Monotonic gameplay level-up counter incremented on real level-ups for `Bl2HudState` (`p1.levelup`).
    level_up_count: u32,
    /// Index of the most recently activated downstream New-U checkpoint in `self.fast_travel_stations`.
    active_new_u_station_idx: Option<usize>,
    /// Last generic (non-Sanctuary) `MissionLogTabView` emitted on `Snapshot::mission_log_view` (idle caching).
    last_generic_mission_log_view: Option<MissionLogTabView>,
    /// Latest computed outdoor sky-visibility exposure (`0.0` indoors, `1.0` open sky).
    last_weather_exposure: f32,
    /// Latest classified floor [`crate::audio::FootstepSurface`] from `Mover::ground_source()`.
    last_footstep_surface: crate::audio::FootstepSurface,
}

/// Shared handle exposing [`crate::missions_movie::MissionTurnInState`] between [`PlayWorld`] and
/// [`PlayDrawer`] without altering `sim::Snapshot` (Wave 6 W6-9).
pub type MissionTurnInHandle = Rc<RefCell<crate::missions_movie::MissionTurnInState>>;

/// Deferred commit payload held while the player reviews Page 1 (`ReviewTurnIn`) and Page 2
/// (`RewardsConfirm`) of Borderlands 2's `UI_Mission.MissionInterface` modal (Wave 6 W6-9).
#[derive(Debug, Clone)]
enum PendingMissionTurnIn {
    /// Chapter 1 `Ep1_WeaponLocker` (`My First Gun`) reward turn-in.
    EarlyCampaignPistolCabinet {
        player_feet: [f32; 3],
        forward: [f32; 3],
    },
    /// Chapter 1 Beat 11 Claptrap's Eye return (`Blindsided`) reward turn-in.
    EarlyCampaignClaptrapEyeReturn {
        player_feet: [f32; 3],
        forward: [f32; 3],
    },
    /// Sanctuary Marcus `Rock, Paper, Genocide: Fire Weapons!` turn-in.
    SanctuaryFireMission {
        eye: [f64; 3],
        rot: Rotator,
    },
    /// Data-driven `CampaignMissionRunner` NPC `?` turn-in target.
    CampaignNpcMarker {
        mission_id: String,
        npc_name: String,
        is_story: bool,
    },
}

/// Per-frame accumulator for [`EarlyCampaignController::step`] outputs stepped inside each fixed
/// physics tick before generic combat runs (lane L5-G1; **UNVERIFIED** host stand-in).
#[derive(Default)]
struct EarlyCampaignFrameAccum {
    world_discovery: Option<WorldDiscoveryHudState>,
    echo_caller: Option<EchoCallerHudState>,
    echo_vog_movie: Option<String>,
    mission_fanfare: Option<MissionFanfareHudState>,
    hud_bootup: Option<HudBootupHudState>,
    boss_intro_card: Option<BossIntroCardView>,
    story_dialog_requests: Vec<DialogLineRequest>,
    story_world_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    mission_tracker: Option<MissionTrackerState>,
    interact_prompt: Option<String>,
    pistol_cabinet_open_frac: Option<f32>,
    eye_rip_color_scale: Option<[f32; 3]>,
    hide_rotating_fan: bool,
    eye_sparks_active: bool,
    stepped: bool,
}

/// Dynamic door panel of a synthesized `Ep1_WeaponLocker` gun cabinet (`MedicalCabinetDoorL_03` /
/// `MedicalCabinetDoorR_03`) animated around its local `+Z` hinge axis (**UNVERIFIED** host motion).
#[derive(Debug, Clone, Copy)]
pub struct CabinetDoorSlot {
    pub key: ExportKey,
    pub rest_affine: Affine,
    pub open_yaw_rad: f64,
    pub collision_source: Option<u32>,
}

/// Extracts dynamic `MedicalCabinetDoorL_03` / `MedicalCabinetDoorR_03` panels belonging to
/// `WillowGame.WillowInteractiveObject` placements so Chapter 1's pistol cabinet doors swing open
/// smoothly in 3D when searched (`-24300` / `+24151` Unreal rotator units from `Ep1_WeaponLocker`).
pub fn extract_cabinet_door_slots(
    scene: &Scene,
    collision: Option<&crate::movement::level::LevelCollision>,
) -> Vec<CabinetDoorSlot> {
    const UU_TO_RAD: f64 = std::f64::consts::TAU / 65536.0;
    let mut slots = Vec::new();
    for (&key, placement) in scene.placements.iter() {
        if placement.owner_class != "WillowGame.WillowInteractiveObject" || placement.is_hidden() {
            continue;
        }
        let mesh_lower = placement.mesh.to_ascii_lowercase();
        let open_yaw_uu = if mesh_lower.contains("medicalcabinetdoorl") {
            Some(-24300.0_f64)
        } else if mesh_lower.contains("medicalcabinetdoorr") {
            Some(24151.0_f64)
        } else {
            None
        };
        if let Some(yaw_uu) = open_yaw_uu
            && let Some(rest_affine) = crate::draw::world_affine(&placement.pose)
            && rest_affine.is_finite()
        {
            slots.push(CabinetDoorSlot {
                key,
                rest_affine,
                open_yaw_rad: yaw_uu * UU_TO_RAD,
                collision_source: collision.and_then(|c| c.placement_source(&key)),
            });
        }
    }
    slots
}

/// Extracts the cooked world-space `(location_uu, rotation)` of `Ep1_WeaponLocker`'s `"Item1"`
/// `SocketComponent` from `scene.interactive_object_sockets` so the physical 3D starter pistol
/// pickup perches accurately on top of `AutoJunkPile` inside Claptrap's gun cabinet
/// (**UNVERIFIED** against live `Borderlands2.exe`).
pub fn extract_cabinet_item1_socket(scene: &Scene) -> Option<([f32; 3], Rotator)> {
    let sock = scene.interactive_object_socket("Ep1_WeaponLocker", "Item1")?;
    if !sock.world_location.iter().all(|c| c.is_finite()) {
        return None;
    }
    Some((sock.world_location, sock.world_rotation))
}

/// Extracts the active objective diamond world coordinates (`[x, y, z]` in uu) from a stepped
/// [`Snapshot`]'s minimap payload (preferring `early_campaign.active_objective_waypoint()` over
/// lower-priority generic campaign/Sanctuary markers; **UNVERIFIED** host presentation helper for
/// Wave 2 3D waypoint projection).
pub fn snapshot_waypoint_world_uu(snapshot: &Snapshot) -> Option<[f32; 3]> {
    let minimap = snapshot.minimap.as_ref()?;
    minimap.blips.iter().rev().find_map(|b| {
        (b.kind == MinimapBlipKind::MissionObjective && b.world_pos.iter().all(|c| c.is_finite()))
            .then_some(b.world_pos)
    })
}

/// Canonical 6-pool ammo keys matching `PlayWorld::ammo_reserves` (`[Pistol, SMG, AR, Shotgun, Sniper, Launcher]`).
const AMMO_POOL_KEYS: [&str; 6] = [
    "Pistol",
    "SMG",
    "AssaultRifle",
    "Shotgun",
    "SniperRifle",
    "Launcher",
];

fn ammo_pool_key_index(key: &str) -> Option<(usize, WeaponFamily)> {
    let norm = key.trim().to_ascii_lowercase();
    match norm.as_str() {
        "pistol" => Some((0, WeaponFamily::Pistol)),
        "smg" => Some((1, WeaponFamily::Smg)),
        "assaultrifle" | "assault_rifle" | "ar" | "rifle" => Some((2, WeaponFamily::AssaultRifle)),
        "shotgun" => Some((3, WeaponFamily::Shotgun)),
        "sniperrifle" | "sniper_rifle" | "sniper" => Some((4, WeaponFamily::SniperRifle)),
        "launcher" | "rocket" | "rocketlauncher" | "rocket_launcher" => Some((5, WeaponFamily::Launcher)),
        _ => None,
    }
}

fn weapon_element_to_range(elem: DamageElement) -> RangeDamageElement {
    match elem {
        DamageElement::Normal => RangeDamageElement::Kinetic,
        DamageElement::Fire => RangeDamageElement::Fire,
        DamageElement::Shock => RangeDamageElement::Shock,
        DamageElement::Corrosive => RangeDamageElement::Corrosive,
        DamageElement::Explosive => RangeDamageElement::Explosive,
        DamageElement::Slag => RangeDamageElement::Slag,
    }
}

fn range_element_to_vfx(elem: RangeDamageElement) -> VfxElement {
    match elem {
        RangeDamageElement::Kinetic => VfxElement::Kinetic,
        RangeDamageElement::Fire => VfxElement::Fire,
        RangeDamageElement::Shock => VfxElement::Shock,
        RangeDamageElement::Corrosive => VfxElement::Corrosive,
        RangeDamageElement::Explosive => VfxElement::Explosive,
        RangeDamageElement::Slag => VfxElement::Slag,
    }
}

fn weapon_element_to_vfx(elem: DamageElement) -> VfxElement {
    range_element_to_vfx(weapon_element_to_range(elem))
}

fn vfx_element_to_range(elem: VfxElement) -> RangeDamageElement {
    match elem {
        VfxElement::Kinetic => RangeDamageElement::Kinetic,
        VfxElement::Fire => RangeDamageElement::Fire,
        VfxElement::Shock => RangeDamageElement::Shock,
        VfxElement::Corrosive => RangeDamageElement::Corrosive,
        VfxElement::Explosive => RangeDamageElement::Explosive,
        VfxElement::Slag => RangeDamageElement::Slag,
    }
}

fn element_name_to_vfx(name: &str) -> VfxElement {
    let lower = name.trim().to_ascii_lowercase();
    if lower.contains("fire") || lower.contains("incendiary") {
        VfxElement::Fire
    } else if lower.contains("shock") || lower.contains("electric") {
        VfxElement::Shock
    } else if lower.contains("corrosive") || lower.contains("acid") {
        VfxElement::Corrosive
    } else if lower.contains("slag") {
        VfxElement::Slag
    } else if lower.contains("explosive") {
        VfxElement::Explosive
    } else {
        VfxElement::Kinetic
    }
}

fn grenade_delivery_from_tag(tag: &str) -> GrenadeDelivery {
    let lower = tag.trim().to_ascii_lowercase();
    if lower.contains("longbow") {
        GrenadeDelivery::Longbow
    } else if lower.contains("homing") {
        GrenadeDelivery::Homing
    } else if lower.contains("mirv") || lower.contains("bouncing") {
        GrenadeDelivery::Mirv
    } else {
        GrenadeDelivery::Lobbed
    }
}

const fn vault_hunter_to_action_skill(class: VaultHunterClass) -> ActiveActionSkillKind {
    match class {
        VaultHunterClass::Siren => ActiveActionSkillKind::Phaselock,
        VaultHunterClass::Commando => ActiveActionSkillKind::SabreTurret,
        VaultHunterClass::Gunzerker => ActiveActionSkillKind::Gunzerking,
        VaultHunterClass::Assassin => ActiveActionSkillKind::Decepti0n,
        VaultHunterClass::Mechromancer => ActiveActionSkillKind::Deathtrap,
        VaultHunterClass::Psycho => ActiveActionSkillKind::BuzzAxeRampage,
    }
}

const fn vault_hunter_to_hud_icon(class: VaultHunterClass) -> HudVaultHunterIcon {
    match class {
        VaultHunterClass::Siren => HudVaultHunterIcon::Siren,
        VaultHunterClass::Commando => HudVaultHunterIcon::Commando,
        VaultHunterClass::Gunzerker => HudVaultHunterIcon::Gunzerker,
        VaultHunterClass::Assassin => HudVaultHunterIcon::Assassin,
        VaultHunterClass::Mechromancer => HudVaultHunterIcon::Mechromancer,
        VaultHunterClass::Psycho => HudVaultHunterIcon::Psycho,
    }
}

const fn vault_hunter_to_asset_id(class: VaultHunterClass) -> VaultHunterId {
    match class {
        VaultHunterClass::Siren => VaultHunterId::Siren,
        VaultHunterClass::Commando => VaultHunterId::Commando,
        VaultHunterClass::Gunzerker => VaultHunterId::Gunzerker,
        VaultHunterClass::Assassin => VaultHunterId::Assassin,
        VaultHunterClass::Mechromancer => VaultHunterId::Mechromancer,
        VaultHunterClass::Psycho => VaultHunterId::Psycho,
    }
}

const fn vault_hunter_class_key(class: VaultHunterClass) -> &'static str {
    match class {
        VaultHunterClass::Siren => "siren",
        VaultHunterClass::Commando => "commando",
        VaultHunterClass::Gunzerker => "gunzerker",
        VaultHunterClass::Assassin => "assassin",
        VaultHunterClass::Mechromancer => "mechromancer",
        VaultHunterClass::Psycho => "psycho",
    }
}

fn is_sanctuary_map_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    lower.is_empty() || lower.contains("sanctuary")
}

/// Cumulative XP threshold needed to advance from `level` to `level + 1` (lane WD-INT; **UNVERIFIED** host stand-in).
const fn xp_required_for_next_level(level: u32) -> i64 {
    let lv = if level < 1 { 1 } else { level as i64 };
    250 * lv
}

const GRENADE_THROW_ANIM_DURATION_S: f32 = 0.42;
const HITMARKER_DURATION_S: f32 = 0.20;
const DIRECTIONAL_DAMAGE_DURATION_S: f32 = 0.90;
const XP_POPUP_DURATION_S: f32 = 1.60;
const LEVEL_UP_BANNER_DURATION_S: f32 = 3.50;
const LOOT_CONTAINER_INTERACT_RANGE_UU: f32 = 320.0;
const MELEE_AIM_CONE_MIN_DOT: f64 = 0.40;

fn range_element_to_srgb(elem: RangeDamageElement, is_critical: bool) -> [u8; 4] {
    if is_critical && elem == RangeDamageElement::Kinetic {
        return [255, 224, 68, 255];
    }
    let rgb = elem.color_rgb();
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [ch(rgb[0]), ch(rgb[1]), ch(rgb[2]), 255]
}

fn normalize_card_status_chance(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    if raw > 1.0 {
        (raw / 100.0).clamp(0.0, 1.0)
    } else {
        raw.clamp(0.0, 1.0)
    }
}

impl Drop for PlayWorld {
    fn drop(&mut self) {
        if let Some(bridge) = self.action_bridge.as_ref() {
            if self.entered_live_play
                && self.pending_map_transition.is_none()
                && !is_front_end_menu_map(&self.map_label)
            {
                let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                bridge.set_session_save(save);
            }
            remove_wave5_bridge_channel(bridge);
        }
    }
}

impl PlayWorld {
    /// The pawn `mover` in `world`; driven by `script` when given, else by [`HostCommand::Play`] messages.
    pub fn new(world: CollisionWorld, mover: Mover, script: Option<Vec<Segment>>, stats: Rc<RefCell<PlayStats>>) -> PlayWorld {
        let prev_eye = mover.eye();
        let prev_location = mover.location;
        let spawn_location = mover.location;
        let spawn_rotation = mover.view;
        let standing_params = mover.params;
        let down_constraints = DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false);
        stats.borrow_mut().end = mover.location;
        PlayWorld {
            world,
            mover,
            standing_params,
            down_constraints,
            down_constraints_active: false,
            prev_eye,
            accumulator: 0.0,
            script: script.map(|s| ScriptCursor::new(s, step_seconds())),
            script_actions: Vec::new(),
            segment_action_fired: None,
            held: PlayInput::default(),
            jump: false,
            interact_latched: false,
            reload_latched: false,
            phaselock_latched: false,
            slot_select_latched: None,
            slot_cycle_latched: 0,
            ui_nav_latched: 0,
            ui_nav_x_latched: 0,
            ui_tab_toggle_latched: false,
            ui_confirm_latched: false,
            ui_cancel_latched: false,
            ui_inventory_toggle_latched: false,
            ui_panel_switch_latched: false,
            ui_compare_latched: false,
            ui_sort_latched: 0,
            ui_drop_latched: false,
            ui_unequip_latched: false,
            ui_inspect_latched: false,
            ui_zoom_latched: 0,
            ui_mark_fav_latched: false,
            ui_mark_junk_latched: false,
            ui_status_tab_hotkey_latched: None,
            ui_status_tab_cycle_latched: 0,
            ui_skill_confirm_latched: false,
            ui_skill_overview_latched: false,
            active_status_tab: StatusMenuTab::Inventory,
            last_status_menu_actions: Vec::new(),
            pending_inv_mouse: Vec::new(),
            action_bridge: None,
            turn: (0, 0),
            fly: None,
            viewport: (0, 0),
            sim_time: Duration::ZERO,
            stats,
            reported: 0,
            gun: Gun::new(Err(crate::weapon::equipped_weapon())),
            loadout: None,
            loadout_rng: GameRng::from_world_seed(0x5349_5245, ow_core::ParityMode::Off),
            weapon_feel: WeaponFeel::new(),
            crosshair_bloom: 0.0,
            phaselock_play: PhaselockPlayState::new(),
            pending_gun_swap: None,
            fire: false,
            fire_latched: false,
            last_shot: None,
            labels: Vec::new(),
            echo: false,
            loaded: None,
            gameplay: None,
            pending_gameplay_world: None,
            headless_ui: None,
            last_pawn_snapshots: None,
            last_hud: None,
            last_ui: None,
            doors: DoorsState::empty(),
            pending_collision_toggles: Vec::new(),
            loot: LootWorldState::empty(),
            vendors: VendorsState::empty(),
            inventory: InventoryState::new(),
            player_money: DEFAULT_STARTING_MONEY,
            player_eridium: DEFAULT_STARTING_ERIDIUM,
            host_health: crate::hud_movie::PLAY_FALLBACK_HEALTH,
            host_max_health: crate::hud_movie::PLAY_FALLBACK_HEALTH,
            host_heal_bonus: 0.0,
            host_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_base_max_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_max_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_base_shield_delay: 2.8,
            host_shield_recharge_delay: 2.8,
            host_base_shield_rate: 35.0,
            host_shield_recharge_rate: 35.0,
            host_shield_delay_timer: 0.0,
            last_equipped_shield_id: None,
            live_skill_mods: LiveMayaSkillModifiers::default(),
            last_phaselock_active_for_skills: false,
            sweet_release_triggered: false,
            ammo_reserves: [156, 270, 210, 60, 54, 9],
            ammo_caps: [210, 360, 280, 80, 72, 12],
            loadout_revision: 0,
            last_emitted_loadout_revision: 0,
            fov_deg: PLAY_DEFAULT_FOV_DEG,
            locked_phaselock_enemy: None,
            ads_held: false,
            projectile_world: ProjectileWorld::new(),
            enemy_projectile_world: ProjectileWorld::new(),
            enemy_grenade_pool: GrenadePool::new(),
            last_cannon_shell_visuals: Vec::new(),
            last_grenade_warnings: Vec::new(),
            last_boss_telegraphs: Vec::new(),
            phaselock_lift_anchor: None,
            last_phaselock_orb_motion: None,
            muzzle_kick_spring: crate::viewmodel::MuzzleKickSpring::new(
                crate::viewmodel::WeaponViewmodelClass::Pistol,
                crate::weapon::WeaponManufacturerFeel::Standard,
            ),
            last_muzzle_kick_offset: ([0.0; 3], [0.0; 3]),
            last_reload_phase_pose: None,
            last_ads_viewmodel_sample: None,
            status_tracker: TargetStatusTracker::new(),
            projectile_pattern_index: 0,
            empty_collision: CollisionWorld::new(Vec::new()),
            trigger_rng: GameRng::from_world_seed(0x5349_5246, ow_core::ParityMode::Off),
            target_registry: HostTargetRegistry::new(),
            pending_vm_projectile_hits: Vec::new(),
            projectile_damage_log: Vec::new(),
            last_projectile_samples: Vec::new(),
            last_thrown_rocks_non_empty: false,
            last_projectile_explosions: Vec::new(),
            sanctuary_mission: None,
            sanctuary_mission_synced_rev: 0,
            sanctuary_range: SanctuaryRangeCombatState::empty(),
            host_down: {
                let mut down = HostPlayDownRuntime::default();
                down.set_respawn_station(spawn_location, spawn_rotation);
                down
            },
            host_down_health_override: false,
            host_down_owns_constraints: false,
            status_toast: None,
            prev_location,
            spawn_location,
            spawn_rotation,
            map_label: "Sanctuary".to_string(),
            sim_time_sec: 0.0,
            interact_held: false,
            pause_menu: PauseMenuState::bl2_default(),
            quit_requested: false,
            badass_rank_view: None,
            badass_rank_revision: 0,
            badass_rank_synced_rev: 0,
            pending_vendor_clicks: Vec::new(),
            pending_pause_clicks: Vec::new(),
            fast_travel_stations: FastTravelStationsState::empty(),
            fast_travel_menu: FastTravelMenuState::default(),
            pending_fast_travel_actions: Vec::new(),
            fast_travel_tunnel_sec: None,
            fast_travel_warp: FastTravelWarpState::Idle,
            fast_travel_arrival_no_fee: false,
            rerez_station_loc: [
                spawn_location[0] as f32,
                spawn_location[1] as f32,
                spawn_location[2] as f32,
            ],
            rerez_exit_loc: [
                spawn_location[0] as f32,
                spawn_location[1] as f32,
                spawn_location[2] as f32,
            ],
            rerez_exit_yaw_rad: (f64::from(spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32,
            last_respawn_cost_notice: None,
            player_level: crate::loadout::DEFAULT_LOADOUT_LEVEL,
            player_experience: 0,
            campaign_start_profile: None,
            saved_skill_points_unspent: earned_points_for_level(crate::loadout::DEFAULT_LOADOUT_LEVEL),
            saved_skill_allocations: Vec::new(),
            saved_sanctuary_mission_state: None,
            save_slot_id: None,
            visited_teleporters: vec!["Sanctuary".to_string()],
            last_travel_station: "Sanctuary".to_string(),
            saved_play_time_offset_sec: 0.0,
            installed_travel_destinations: Vec::new(),
            cooked_dir: None,
            pending_map_transition: None,
            front_end_menu: FrontEndMenuState {
                open: false,
                ..FrontEndMenuState::new(false)
            },
            menu_stage: None,
            pending_continue_save: None,
            entered_live_play: true,
            pending_front_end_actions: Vec::new(),
            dialog_subtitle: None,
            dialog_subtitle_queue: std::collections::VecDeque::new(),
            pending_world_sfx_events: Vec::new(),
            pending_extra_audio_cues: Vec::new(),
            pending_elemental_bursts: Vec::new(),
            grenade_pool: GrenadePool::new(),
            grenade_count: crate::hud_movie::PLAY_FALLBACK_GRENADES,
            grenade_max: crate::hud_movie::PLAY_FALLBACK_GRENADES,
            grenade_throw_latched: false,
            grenade_throw_timer_s: 0.0,
            melee_state: MeleeState::new(crate::loadout::DEFAULT_LOADOUT_LEVEL.clamp(1, 80) as u8),
            melee_latched: false,
            pending_melee_roid_bonus: 0.0,
            ads_state: AdsState::default(),
            ads_turn_rem: (0.0, 0.0),
            sprint_active: false,
            sprint_wanted: false,
            sprint_press_latched: false,
            prev_heard_fast: false,
            sprint_suppressed_until_release: false,
            sprint_blend: 0.0,
            last_ads_weapon_key: None,
            script_ads_override: None,
            loot_containers: LootContainerRegistry::new(),
            container_socket_poses: crate::loot_meshes::ContainerSocketPoseTable::new(),
            loot_container_open_seq: 0,
            hitmarker: None,
            directional_damage_arcs: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            action_skill: ActionSkillRuntime::new(ActiveActionSkillKind::Phaselock),
            gunzerk_ammo_accum: 0.0,
            shield_breaking_pulse: false,
            outdoor_encounters_seeded: false,
            equipped_gear_stats: EquippedGearCombatStats::default(),
            badass_rank: BadassRankProfile::default(),
            world_encounters: None,
            enemy_projectiles: Vec::new(),
            campaign_missions: CampaignMissionRunner::new(),
            skill_runtime: SkillEffectsActionSkillRuntime::for_class(VaultHunterClass::Siren),
            skill_damage_taken_mult: 1.0,
            vehicles: VehicleWorldManager::for_map("Sanctuary_P", false),
            vehicle_ram_cooldown_sec: 0.0,
            last_damaged_enemy_id: None,
            last_damaged_enemy_is_range: false,
            last_damaged_enemy_linger_sec: 0.0,
            last_damaged_boss_id: None,
            last_damaged_boss_linger_sec: 0.0,
            early_campaign: None,
            story_portals: None,
            cooked_ch1_anchors: None,
            cooked_eye_rip_matinee: None,
            cooked_ch2_anchors: None,
            cooked_ch3_anchors: None,
            cooked_sanctuary_anchors: None,
            last_boss_intro_card_id: None,
            last_boss_intro_flavortext_played: false,
            black_market: BlackMarketCatalog::default_sanctuary(),
            black_market_selected_index: 0,
            black_market_toast: None,
            pending_maya_vfx: Vec::new(),
            last_cloud_kill_center: None,
            pre_rolled_starter_pistol: None,
            saved_campaign_state: None,
            last_early_campaign_actors: Vec::new(),
            last_early_campaign_director_camera: None,
            early_campaign_hit_flash_timers: DetMap::new(),
            last_damaged_early_actor_id: None,
            last_damaged_early_actor_linger_sec: 0.0,
            last_damaged_early_boss_id: None,
            last_damaged_early_boss_linger_sec: 0.0,
            early_campaign_floating_damage: Vec::new(),
            last_early_campaign_fanfare_seq: 0,
            text_catalog: None,
            cabinet_door_slots: Vec::new(),
            last_cabinet_open_frac: -1.0,
            cabinet_item1_socket: None,
            cabinet_perched_pistol_id: None,
            viewmodel_sway: crate::viewmodel::ViewModelSway::new(),
            prev_sway_view: None,
            generic_button_slots: Vec::new(),
            last_generic_button_green: None,
            boss_intro_freeze_active: false,
            angel_vog: crate::angel_vog::AngelVogState::new(),
            angel_vog_assets: None,
            user_options: HostUserOptions::default(),
            pause_options_menu: OptionsMenuState::default(),
            pause_options_open: false,
            user_options_fov_override: false,
            last_modal_open: false,
            pending_wave5_vfx: Wave5VfxQueues::default(),
            eye_rip_audio_stage: 0,
            menumap_camera_rig: None,
            mission_turn_in: Rc::new(RefCell::new(
                crate::missions_movie::MissionTurnInState::new(),
            )),
            mission_turn_in_modal_enabled: false,
            pending_mission_turn_in: None,
            turn_in_hud_bootup_override: None,
            turn_in_hud_bootup_seq: 900_000,
            kismet_live_authority: false,
            kismet_bridge_needs_clear: true,
            kismet_live_telemetry: KismetLiveTelemetry::default(),
            live_kismet_camera_fade: None,
            live_matinee_presentation: crate::world::matinee::MatineePresentationFrame::default(),
            live_matinee_director_camera: None,
            kismet_dialog_dedup_set: DetSet::new(),
            kismet_dialog_dedup_ring: std::collections::VecDeque::new(),
            kismet_dispatched_event_names: DetSet::new(),
            kismet_dispatched_event_names_ring: std::collections::VecDeque::new(),
            kismet_dispatched_short_ids: DetSet::new(),
            kismet_dispatched_short_ids_ring: std::collections::VecDeque::new(),
            next_kismet_dialog_line_id: 0x4B49_534D_0000_0001,
            recent_kismet_ai_cmds: std::collections::VecDeque::new(),
            recent_kismet_mission_cmds: std::collections::VecDeque::new(),
            pending_visibility_overrides: std::collections::VecDeque::new(),
            recent_kismet_switch_cmds: std::collections::VecDeque::new(),
            recent_kismet_attachment_cmds: std::collections::VecDeque::new(),
            live_claptrap_shovel_switch: None,
            live_planted_shovel_visible: false,
            live_kismet_cinematic_mode: None,
            live_kismet_input_locked: None,
            level_collision: None,
            last_door_bvh_state: DetMap::new(),
            collision_source_labels: DetMap::new(),
            opening_white_fade_seeded: false,
            late_attached_kismet_opening_vo_suppressed: false,
            level_up_count: 0,
            active_new_u_station_idx: None,
            last_generic_mission_log_view: None,
            last_weather_exposure: 1.0,
            last_footstep_surface: crate::audio::FootstepSurface::Concrete,
        }
    }

    /// Authoritatively toggles a collision source across BOTH `self.world` and `self.level_collision`
    /// (plus `self.pending_collision_toggles` on transitions) so a later dynamic door BVH rebuild
    /// (`lc.with_applied_source_transforms()`) can never silently re-enable a disabled source.
    fn set_collision_source_enabled(&mut self, source: u32, enabled: bool) {
        let prev = self.world.is_source_enabled(source);
        self.world.set_source_enabled(source, enabled);
        if let Some(lc) = self.level_collision.as_mut() {
            lc.set_source_enabled(source, enabled);
        }
        if prev != enabled {
            self.pending_collision_toggles.push((source, enabled));
        }
    }

    /// Attaches full [`crate::movement::level::LevelCollision`] (including `DynamicBlockingVolume`
    /// sources, per-source material/mesh labels, and dynamic door rigid transforms; Wave G2-1).
    pub fn with_level_collision(mut self, lc: crate::movement::level::LevelCollision) -> Self {
        self.world = lc.with_applied_source_transforms();
        for (&src, lbl) in &lc.extra_source_labels {
            self.collision_source_labels.insert(src, lbl.clone());
        }
        self.level_collision = Some(lc);
        self
    }

    /// Read-only access to the attached [`crate::movement::level::LevelCollision`], if any.
    pub fn level_collision(&self) -> Option<&crate::movement::level::LevelCollision> {
        self.level_collision.as_ref()
    }

    /// Attaches explicit `Brush::source -> material/mesh label` metadata for dynamic
    /// `Mover::ground_source()` -> [`crate::audio::FootstepSurface`] classification (Wave G2-1).
    pub fn with_collision_source_labels(mut self, labels: DetMap<u32, String>) -> Self {
        for (src, lbl) in labels {
            self.collision_source_labels.insert(src, lbl);
        }
        self
    }

    /// Applies Kismet `DynamicBlockingVolume` collision toggles onto [`Self::level_collision`]
    /// (or matching `self.collision_source_labels` when no `LevelCollision` is attached) and
    /// mirrors them onto `self.world` + `self.pending_collision_toggles` (Wave G2-1).
    pub fn apply_kismet_collision_toggles(
        &mut self,
        toggles: &[crate::world::kismet_runtime::KismetCollisionToggleCommand],
    ) -> usize {
        if toggles.is_empty() {
            return 0;
        }
        let mut applied = 0usize;
        if let Some(lc) = self.level_collision.as_mut() {
            applied = crate::world::apply_kismet_collision_toggles(lc, toggles);
            if applied > 0 {
                for toggle in toggles {
                    if let Some(src) = lc.dynamic_blocking_volume_source(&toggle.actor_path) {
                        let prev = self.world.is_source_enabled(src);
                        self.world.set_source_enabled(src, toggle.enabled);
                        if prev != toggle.enabled {
                            self.pending_collision_toggles.push((src, toggle.enabled));
                        }
                    }
                }
            }
            return applied;
        }
        for toggle in toggles {
            let needle_leaf = toggle
                .actor_path
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(&toggle.actor_path);
            let matched: Vec<u32> = self
                .collision_source_labels
                .iter()
                .filter_map(|(&src, lbl)| {
                    let lbl_leaf = lbl.rsplit(['.', ':']).next().unwrap_or(lbl);
                    (lbl.eq_ignore_ascii_case(&toggle.actor_path)
                        || lbl_leaf.eq_ignore_ascii_case(needle_leaf))
                    .then_some(src)
                })
                .collect();
            for src in matched {
                self.set_collision_source_enabled(src, toggle.enabled);
                applied += 1;
            }
        }
        applied
    }

    /// Returns `true` once the player has reached BL2's Action Skill unlock level
    /// (`MAYA_ACTION_SKILL_UNLOCK_LEVEL = 5`; Wave G2-1 / Wave 2; **UNVERIFIED**).
    pub fn is_action_skill_unlocked(&self) -> bool {
        self.player_level >= u32::from(crate::skill_effects::MAYA_ACTION_SKILL_UNLOCK_LEVEL)
    }

    /// Monotonic count of real gameplay level-ups for native `Bl2HudState` (`p1.levelup`).
    pub fn level_up_count(&self) -> u32 {
        self.level_up_count
    }

    /// Mutable access to the H4 player [`Mover`] for synthetic integration tests and host positioning.
    pub fn mover_mut(&mut self) -> &mut Mover {
        &mut self.mover
    }

    /// Grants player XP through the live level-up path (incrementing `level_up_count` on real level-ups).
    pub fn grant_player_xp(&mut self, xp: u32) {
        self.award_player_xp(xp);
    }

    /// Sets the carried ammo reserve for a specific [`WeaponFamily`].
    pub fn set_ammo_reserve(&mut self, family: WeaponFamily, amount: i32) {
        let idx = family_index(family);
        if idx < self.ammo_reserves.len() {
            self.ammo_reserves[idx] = amount.clamp(0, self.ammo_caps[idx]);
        }
    }

    /// Returns the carried ammo cap for a specific [`WeaponFamily`].
    pub fn ammo_cap(&self, family: WeaponFamily) -> i32 {
        self.ammo_caps[family_index(family)]
    }

    /// Sets the carried grenade count and capacity.
    pub fn set_grenade_count(&mut self, count: u32, max: u32) {
        self.grenade_max = max.max(1);
        self.grenade_count = count.min(self.grenade_max);
    }

    /// Replaces the equipped [`PlayLoadout`] and updates the active weapon gun state.
    pub fn set_loadout(&mut self, loadout: PlayLoadout) {
        if let Some(slot) = loadout.active_slot() {
            self.gun = slot.gun.clone();
            self.pending_gun_swap = Some(slot.gun.clone());
        }
        self.loadout = Some(loadout);
        self.loadout_revision = self.loadout_revision.wrapping_add(1);
        self.sync_active_weapon_manufacturer_feel();
    }

    /// Returns `true` when fast travel is unlocked for the current map/session (always `true`
    /// outside fresh pre-unlock `Glacial_P`).
    fn is_fast_travel_unlocked_for_pause(&self) -> bool {
        if !crate::ai::is_glacial_story_map(&self.map_label) {
            return true;
        }
        self.early_campaign.as_ref().is_some_and(|ec| {
            let save = ec.save_state();
            !save.unlocked_fast_travel_stations.is_empty()
                || save.has_story_flag(crate::early_campaign::FLAG_GLACIAL_EXIT_UNLOCKED)
        })
    }

    /// Casts 5 upward sky-visibility traces (`+1200 uu`: straight up + 4 angled rays) from eye
    /// position against `self.world`, returning outdoor exposure in `0.0..=1.0` (`0.0` indoors
    /// under a shelter roof, `1.0` open sky; Wave G2-1; **UNVERIFIED**).
    pub fn compute_weather_exposure(&self) -> f32 {
        if self.world.brushes().is_empty() {
            return 1.0;
        }
        let eye = self.mover.eye();
        if !eye.iter().all(|c| c.is_finite()) {
            return 1.0;
        }
        let ray_len = 1_200.0_f64;
        let zero = 0.0_f64;
        let tilt = 0.35_f64;
        let up = sqrt_f64(1.0 - tilt * tilt);
        let rays = [
            [zero, zero, 1.0],
            [tilt, zero, up],
            [-tilt, zero, up],
            [zero, tilt, up],
            [zero, -tilt, up],
        ];
        const PROBE: Shape = Shape::Cylinder {
            radius: 2.0,
            half_height: 2.0,
        };
        let start = [eye[0], eye[1], eye[2] + 16.0];
        let mut clear = 0u32;
        for dir in rays {
            let end = [
                start[0] + dir[0] * ray_len,
                start[1] + dir[1] * ray_len,
                start[2] + dir[2] * ray_len,
            ];
            let hit = self.world.trace(&PROBE, start, end);
            if !hit.start_solid && !hit.blocked() {
                clear += 1;
            }
        }
        (clear as f32 / rays.len() as f32).clamp(0.0, 1.0)
    }

    /// Classifies `Mover::ground_source()` into a [`crate::audio::FootstepSurface`] using attached
    /// source mesh/material labels, falling back to `footstep_surface_for_map(&self.map_label)`
    /// (Wave G2-1; **UNVERIFIED**).
    pub fn compute_footstep_surface(&self) -> crate::audio::FootstepSurface {
        let map_default = crate::audio::footstep_surface_for_map(&self.map_label);
        let Some(src) = self.mover.ground_source() else {
            return map_default;
        };
        let label = self
            .collision_source_labels
            .get(&src)
            .map(String::as_str)
            .or_else(|| {
                self.level_collision
                    .as_ref()
                    .and_then(|lc| lc.extra_source_labels.get(&src))
                    .map(String::as_str)
            })
            .or_else(|| self.labels.get(src as usize).map(String::as_str));
        label
            .and_then(crate::audio::cues::try_classify_footstep_surface)
            .unwrap_or(map_default)
    }

    /// Dynamically activates the nearest downstream New-U checkpoint station on proximity
    /// (`<= 420 uu`), updating `self.active_new_u_station_idx` and `self.host_down`'s respawn
    /// station so respawns always use the player's latest reached checkpoint (Wave G2-1).
    fn update_active_new_u_checkpoint(&mut self) {
        let stations = self.fast_travel_stations.stations();
        if stations.is_empty() {
            return;
        }
        const ACTIVATE_RADIUS_SQ: f64 = 420.0 * 420.0;
        let loc = self.mover.location;
        let mut nearest: Option<(usize, f64)> = None;
        for (idx, st) in stations.iter().enumerate() {
            if !st.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let dx = loc[0] - f64::from(st.location[0]);
            let dy = loc[1] - f64::from(st.location[1]);
            let dz = (loc[2] - f64::from(st.location[2])).abs();
            let d2 = dx * dx + dy * dy;
            if d2 <= ACTIVATE_RADIUS_SQ && dz <= 260.0 && nearest.is_none_or(|(_, bd)| d2 < bd) {
                nearest = Some((idx, d2));
            }
        }
        if let Some((idx, _)) = nearest
            && self.active_new_u_station_idx != Some(idx)
        {
            self.active_new_u_station_idx = Some(idx);
            if let Some(st) = self.fast_travel_stations.stations().get(idx) {
                let rot = st
                    .exit_points
                    .first()
                    .map(|ep| ep.rotation)
                    .unwrap_or(st.rotation);
                let respawn_loc = st
                    .exit_points
                    .first()
                    .map(|ep| [f64::from(ep.location[0]), f64::from(ep.location[1]), f64::from(ep.location[2])])
                    .unwrap_or([f64::from(st.location[0]), f64::from(st.location[1]), f64::from(st.location[2])]);
                self.host_down.set_respawn_station(respawn_loc, rot);
            }
        }
    }

    /// Resolves `(station_loc, exit_loc, exit_rot)` preferring the player's dynamically activated
    /// New-U checkpoint and its cooked exit/station yaw (never hardcoding `16384`; Wave G2-1).
    fn select_active_new_u_respawn_pose(
        &mut self,
        fallback_loc: [f32; 3],
        fallback_rot: Rotator,
    ) -> ([f32; 3], [f32; 3], Rotator) {
        let primary_idx = self
            .fast_travel_stations
            .primary_fast_travel()
            .and_then(|p| {
                self.fast_travel_stations
                    .stations()
                    .iter()
                    .position(|s| s.path == p.path)
            });
        // If a downstream New-U checkpoint (distinct from primary) was dynamically activated,
        // respawn from that checkpoint using its cooked exit point / yaw.
        if let Some(idx) = self.active_new_u_station_idx
            && Some(idx) != primary_idx
            && let Some(st) = self.fast_travel_stations.stations().get(idx)
        {
            let station_loc = st.location;
            if let Some(ep) = st.exit_points.first() {
                return (
                    station_loc,
                    ep.location,
                    Rotator::new(0, frame::normalize_axis(ep.rotation.yaw), 0),
                );
            }
            return (
                station_loc,
                [station_loc[0], station_loc[1], station_loc[2] + 80.0],
                Rotator::new(0, frame::normalize_axis(st.rotation.yaw), 0),
            );
        }
        if let Some(primary) = self.fast_travel_stations.primary_fast_travel() {
            let station_loc = primary.location;
            let cooked_rot = Rotator::new(0, frame::normalize_axis(primary.rotation.yaw), 0);
            if let Some((exit_loc, yaw_deg)) = self.fast_travel_stations.next_respawn_exit_point() {
                let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
                return (station_loc, exit_loc, Rotator::new(0, frame::normalize_axis(yaw_ru), 0));
            }
            return (station_loc, fallback_loc, cooked_rot);
        }
        (fallback_loc, fallback_loc, fallback_rot)
    }

    /// Formats a cooked map package stem for the Pause Menu header while preserving custom
    /// display labels verbatim (e.g. `"Glacial_P"` -> `"Windshear Waste"`, `"SynthSanctuary"` -> `"SynthSanctuary"`).
    fn pause_map_display_name(map_label: &str) -> String {
        let stem = map_label
            .rsplit([':', '/', '\\', '.'])
            .next()
            .unwrap_or(map_label)
            .trim();
        let lower = stem.to_ascii_lowercase();
        if lower == "glacial_p" || lower == "glacialintro_p" {
            return "Windshear Waste".to_string();
        }
        if lower == "southernshelf_p" {
            return "Southern Shelf".to_string();
        }
        if lower == "sanctuary_p" || lower == "sanctuaryair_p" {
            return "Sanctuary".to_string();
        }
        if lower == "interlude_p" {
            return "Three Horns - Divide".to_string();
        }
        if lower == "ice_p" {
            return "Three Horns - Valley".to_string();
        }
        if lower == "frost_p" {
            return "Frostburn Canyon".to_string();
        }
        if lower == "dam_p" {
            return "Bloodshot Stronghold".to_string();
        }
        if stem.contains('_') || map_label.contains('/') || map_label.contains('\\') || map_label.contains('.') {
            map_display_name(map_label)
        } else {
            map_label.to_string()
        }
    }

    /// Dispatches a Pause Menu action cleanly in `PlayWorld`:
    /// - `ToggleOptionsHint` opens the interactive Pause -> Options submenu (`pause_options_open = true`)
    ///   instead of silently toggling `RespawnSpeedMode`.
    /// - `ReturnToSanctuary` is blocked while on `Glacial_P` before fast-travel unlock.
    fn handle_pause_action(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::ToggleOptionsHint => {
                self.open_pause_options();
            }
            PauseMenuAction::ReturnToSanctuary if !self.is_fast_travel_unlocked_for_pause() => {
                self.pause_menu.status_note =
                    Some("Fast Travel is locked until you reach Southern Shelf.".to_string());
            }
            other => {
                self.execute_pause_action(other);
            }
        }
    }

    /// Builds a generic [`MissionLogTabView`] from `early_campaign` + `campaign_missions` so the
    /// ECHO Mission Log tab works on ALL maps (not only `Sanctuary_P`; Wave G2-1).
    fn build_generic_mission_log_view(
        &self,
        early_tracker: Option<&MissionTrackerState>,
    ) -> Option<MissionLogTabView> {
        if self.early_campaign.as_ref().is_some_and(|ec| !ec.is_hud_booted()) {
            return None;
        }
        let need = xp_required_for_next_level(self.player_level).max(1);
        let xp_pct = ((self.player_experience.max(0) * 100) / need).clamp(0, 99) as u8;
        if let Some(tracker) = early_tracker {
            let objectives: Vec<MissionObjectiveView> = tracker
                .lines
                .iter()
                .map(|l| MissionObjectiveView {
                    label: l.text.clone(),
                    completed: l.complete,
                    optional: l.optional,
                    progress: None,
                })
                .collect();
            let mut tracked_missions = vec![MissionEntryView {
                title: tracker.mission.clone(),
                level: self.player_level.max(1),
                completed: false,
                tracked: true,
            }];
            if let Some(ec) = self.early_campaign.as_ref() {
                for (mid, rec) in &ec.save_state().mission_progress {
                    if rec.status == ow_save::campaign::MissionSaveStatus::Completed {
                        let label = mid.replace('_', " ").to_ascii_uppercase();
                        if !tracked_missions
                            .iter()
                            .any(|e| e.title.eq_ignore_ascii_case(&label))
                        {
                            tracked_missions.push(MissionEntryView {
                                title: label,
                                level: 1,
                                completed: true,
                                tracked: false,
                            });
                        }
                    }
                }
            }
            let (reward_xp, reward_credits) = if tracker
                .mission
                .to_ascii_uppercase()
                .contains("MY FIRST GUN")
            {
                (
                    crate::early_campaign::MY_FIRST_GUN_REWARD_XP,
                    crate::early_campaign::MY_FIRST_GUN_REWARD_CASH,
                )
            } else if tracker
                .mission
                .to_ascii_uppercase()
                .contains("BLINDSIDED")
            {
                (
                    crate::early_campaign::BLINDSIDED_REWARD_XP,
                    crate::early_campaign::BLINDSIDED_REWARD_CASH,
                )
            } else {
                let default_reward = (150, 50);
                default_reward
            };
            return Some(MissionLogTabView {
                active_mission_title: tracker.mission.clone(),
                active_mission_summary: objectives
                    .first()
                    .map(|o| o.label.clone())
                    .unwrap_or_default(),
                active_mission_level: self.player_level.max(1),
                active_mission_reward_xp: reward_xp,
                active_mission_reward_credits: reward_credits,
                objectives,
                tracked_missions,
                player_level: self.player_level.max(1),
                xp_percent: xp_pct,
            });
        }
        if self.early_campaign.is_none() {
            return None;
        }
        let (title, lines) = self.campaign_missions.hud_tracker_lines();
        if title.is_empty() {
            return None;
        }
        let objectives: Vec<MissionObjectiveView> = lines
            .into_iter()
            .map(|l| MissionObjectiveView {
                label: l,
                completed: false,
                optional: false,
                progress: None,
            })
            .collect();
        Some(MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: objectives
                .first()
                .map(|o| o.label.clone())
                .unwrap_or_default(),
            active_mission_level: self.player_level.max(1),
            active_mission_reward_xp: 0,
            active_mission_reward_credits: 0,
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level: self.player_level.max(1),
                completed: false,
                tracked: true,
            }],
            player_level: self.player_level.max(1),
            xp_percent: xp_pct,
        })
    }

    /// Enables or disables the two-page BL2 `UI_Mission.MissionInterface` turn-in modal for
    /// interactive desktop `--play` sessions (Wave 6 W6-9 / W6-11).
    pub fn with_mission_turn_in_modal(mut self, enabled: bool) -> Self {
        self.mission_turn_in_modal_enabled = enabled;
        self
    }

    /// Returns a cloned [`MissionTurnInHandle`] shared with [`PlayDrawer`] to render real
    /// `UI_Mission.MissionInterface` (or [`crate::missions_movie::MissionTurnInFallbackOverlay`]).
    pub fn mission_turn_in_handle(&self) -> MissionTurnInHandle {
        Rc::clone(&self.mission_turn_in)
    }

    /// True when the BL2 Mission Turn-In / Accept modal is currently open.
    pub fn mission_turn_in_is_open(&self) -> bool {
        self.mission_turn_in.borrow().is_open()
    }

    /// Opens the BL2 Mission Turn-In modal directly on Page 1 (`ReviewTurnIn`; useful for live
    /// wiring and deterministic unit tests).
    pub fn open_mission_turn_in(&mut self, view: crate::missions_movie::MissionTurnInView) {
        self.mission_turn_in.borrow_mut().open_turn_in(view);
    }

    /// Configures the map display label surfaced in the Pause Menu header (Wave 2), initializes
    /// Catch-A-Ride vehicle support from [`map_zone_profile_for`], and advances any matching
    /// [`CampaignMissionRunner::record_map_arrival`] travel objectives (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_map_name(mut self, name: impl Into<String>) -> Self {
        let trimmed = name.into();
        if !trimmed.trim().is_empty() {
            let clean = trimmed.trim().to_string();
            if !self
                .visited_teleporters
                .iter()
                .any(|t| t.eq_ignore_ascii_case(&clean))
            {
                self.visited_teleporters.push(clean.clone());
            }
            self.last_travel_station = clean.clone();
            let zone_profile = map_zone_profile_for(&clean);
            self.vehicles = VehicleWorldManager::for_map(&clean, zone_profile.supports_vehicles);
            let arrival_toasts = self.campaign_missions.record_map_arrival(&clean);
            if let Some(toast) = arrival_toasts.last() {
                self.set_status_toast(toast.clone());
            }
            self.map_label = clean;
            self.kismet_bridge_needs_clear = true;
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
            }
        }
        self
    }

    /// Attaches cooked or built-in [`LevelTravelPortalSet`] gateways for opening-campaign travel
    /// (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_story_portals(mut self, portals: LevelTravelPortalSet) -> Self {
        self.story_portals = Some(portals);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 1 (`Glacial_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane REAL-PARITY-UNARMED-ANCHORS, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter1_anchors(mut self, anchors: CookedChapter1Anchors) -> Self {
        let mut sanitized = anchors.sanitized();
        if let Some(kd) = sanitized.knuckle_dragger {
            sanitized.knuckle_dragger = Some([kd[0], kd[1], self.snap_perched_den_to_floor(kd)]);
        }
        let den_n = usize::from(sanitized.bullymong_den_count).min(sanitized.bullymong_dens.len());
        for den in &mut sanitized.bullymong_dens[..den_n] {
            den[2] = self.snap_perched_den_to_floor(*den);
        }
        self.cooked_ch1_anchors = Some(sanitized);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches the dynamically discovered Chapter 1 (`Glacial_P`) cooked Eye-Rip Matinee
    /// (`InterpData_11`) to [`EarlyCampaignController`] (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    pub fn with_cooked_eye_rip_matinee(mut self, matinee: CookedEyeRipMatinee) -> Self {
        self.cooked_eye_rip_matinee = Some(matinee);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 2 (`SouthernShelf_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host placement).
    pub fn with_cooked_chapter2_anchors(mut self, anchors: CookedChapter2Anchors) -> Self {
        self.cooked_ch2_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 3 (`Ice_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host placement).
    pub fn with_cooked_chapter3_anchors(mut self, anchors: CookedChapter3Anchors) -> Self {
        self.cooked_ch3_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Sanctuary (`Sanctuary_P`) cooked NPC, Firing Range, and
    /// ambient patrol anchors to [`EarlyCampaignController`] (lane W3-INTEGRATION-HOST,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_sanctuary_anchors(mut self, anchors: CookedSanctuaryAnchors) -> Self {
        self.cooked_sanctuary_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Read-only access to Crazy Earl's Black Market Eridium SDU catalog.
    pub fn black_market(&self) -> &BlackMarketCatalog {
        &self.black_market
    }

    /// Mutable access to Crazy Earl's Black Market Eridium SDU catalog.
    pub fn black_market_mut(&mut self) -> &mut BlackMarketCatalog {
        &mut self.black_market
    }

    /// Returns `true` when Crazy Earl's `ShopKind::BlackMarket` vendor is currently open.
    pub(super) fn is_open_vendor_black_market(&self) -> bool {
        self.vendors
            .open_machine_index()
            .and_then(|idx| self.vendors.machines().get(idx))
            .is_some_and(|m| m.kind == ow_mission::vendors::ShopKind::BlackMarket)
    }

    /// Attaches a runtime [`GameTextCatalog`] extracted from the user's installed Borderlands 2
    /// files so subtitles, missions, world discovery areas, and prompts match verbatim at runtime.
    pub fn with_text_catalog(mut self, catalog: GameTextCatalog) -> Self {
        self.text_catalog = Some(catalog);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches synthesized `Ep1_WeaponLocker` 3D cabinet door slots so the cabinet doors swing
    /// open smoothly when Chapter 1's starter pistol is looted (**UNVERIFIED** host animation).
    pub fn with_cabinet_door_slots(mut self, slots: Vec<CabinetDoorSlot>) -> Self {
        self.cabinet_door_slots = slots;
        self.last_cabinet_open_frac = -1.0;
        self
    }

    /// Attaches the cooked `Ep1_WeaponLocker` `"Item1"` socket world transform so the physical 3D
    /// starter pistol pickup rests accurately on `AutoJunkPile` inside Claptrap's cabinet
    /// (**UNVERIFIED** host presentation).
    pub fn with_cabinet_item1_socket(
        mut self,
        world_pos: [f32; 3],
        world_rot: Rotator,
    ) -> Self {
        if world_pos.iter().all(|c| c.is_finite()) {
            self.cabinet_item1_socket = Some((world_pos, world_rot));
        }
        self
    }

    /// Returns the live perched 3D starter pistol pickup ID inside `self.loot`, when spawned in
    /// Claptrap's `Ep1_WeaponLocker`.
    pub fn cabinet_perched_pistol_id(&self) -> Option<u64> {
        self.cabinet_perched_pistol_id
    }

    /// Returns the current camera view kick `(pitch_rad, yaw_rad)` from BL2's `ow_combat::firing::Kick`
    /// (`WeaponFeel::view_kick_rad`, applied purely as a view offset on [`Self::view`] without mutating
    /// `mover.view`, confirmed live in `WEAPON_PROJECTILES.md` section 10).
    pub fn camera_recoil_rad(&self) -> (f32, f32) {
        self.weapon_feel.view_kick_rad()
    }

    /// Read-only access to the active [`WeaponFeel`] (accuracy pool, `ow_combat::firing::Kick`, glow impulse).
    pub fn weapon_feel(&self) -> &WeaponFeel {
        &self.weapon_feel
    }

    /// Read-only access to the active [`crate::viewmodel::ViewModelSway`] look-lead sway controller.
    pub fn viewmodel_sway(&self) -> &crate::viewmodel::ViewModelSway {
        &self.viewmodel_sway
    }

    /// Returns the active mission objective world waypoint `[x, y, z]` (uu) from
    /// `early_campaign.active_objective_waypoint()` (falling back to `sanctuary_mission` when no
    /// opening-campaign controller is attached).
    pub fn active_waypoint_world_uu(&self) -> Option<[f32; 3]> {
        if let Some(ec) = self.early_campaign.as_ref()
            && let Some((wp_pos, _)) = ec.active_objective_waypoint()
            && wp_pos.iter().all(|c| c.is_finite())
        {
            return Some(wp_pos);
        }
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let obj_loc = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted
                | SanctuaryFireMissionStage::ReadyToTurnIn => Some(mission.giver_location()),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => Some(mission.range_center()),
                SanctuaryFireMissionStage::Complete => None,
            };
            if let Some(wp_loc) = obj_loc
                && wp_loc.iter().all(|c| c.is_finite())
            {
                return Some([wp_loc[0] as f32, wp_loc[1] as f32, wp_loc[2] as f32]);
            }
        }
        None
    }

    /// Attaches synthesized `GenericButton` Red/Green glowing bulb slots so Chapter 1's power
    /// breaker switch visibly flips from glowing red to glowing green (**UNVERIFIED** host hook).
    pub fn with_generic_button_slots(
        mut self,
        slots: Vec<crate::doors::GenericButtonSlot>,
    ) -> Self {
        self.generic_button_slots = slots;
        self.last_generic_button_green = None;
        self
    }

    /// Supplies a pre-rolled cooked Level 1 starter pistol (`Pistol_Dahl_Starter`) so looting
    /// Chapter 1's `Ep1_WeaponLocker` (`INTERACTABLE_PISTOL_CABINET`) equips the 3D weapon
    /// without hitching on `[E]` (lane REAL-PARITY-UNARMED-ANCHORS; **UNVERIFIED**).
    pub fn with_starter_pistol_slot(mut self, slot: Option<LoadoutSlot>) -> Self {
        self.pre_rolled_starter_pistol = slot;
        self
    }

    /// Returns `true` when the player currently has no weapon equipped in any loadout slot (such
    /// as fresh Chapter 1 `Glacial_P` before looting Claptrap's `Ep1_WeaponLocker`; **UNVERIFIED**).
    pub fn is_unarmed(&self) -> bool {
        match self.loadout.as_ref() {
            Some(lo) => lo.is_empty(),
            None => {
                self.campaign_start_profile
                    .as_ref()
                    .is_some_and(|p| p.starts_unarmed)
                    && self.gun.stats().is_err()
            }
        }
    }

    /// Attaches an explicit [`CampaignSaveState`] for opening-campaign progression and initializes
    /// or re-syncs [`EarlyCampaignController`] when on a story map (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_campaign_save(mut self, mut save: CampaignSaveState) -> Self {
        save.sanitize();
        self.saved_campaign_state = Some(save);
        if is_early_campaign_story_map(&self.map_label) && !is_front_end_menu_map(&self.map_label) {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Read-only view of the live [`EarlyCampaignController`], when active on a story map.
    pub fn early_campaign(&self) -> Option<&EarlyCampaignController> {
        self.early_campaign.as_ref()
    }

    /// Mutable access to the live [`EarlyCampaignController`], when active on a story map.
    pub fn early_campaign_mut(&mut self) -> Option<&mut EarlyCampaignController> {
        self.early_campaign.as_mut()
    }

    /// Snaps a story actor's ground-contact Z coordinate (`feet_pos_uu[2]`) onto real walkable
    /// collision geometry beneath `(x, y)` using a bounded two-stage downward cylinder sweep
    /// `(feet_z + 90) -> (feet_z - 140)` whenever `self.world` has collision brushes:
    /// 1. Center-line probe (`Shape::Cylinder { radius: 0.0, half_height: 8.0 }`) for exact
    ///    slope-free contact on flat/sloped brushes and zero-thickness terrain triangles
    ///    (`Brush::from_triangle`, which a zero-half-height ray tunnels through because
    ///    `enter == leave` in `clip()`).
    /// 2. Character-footprint fallback (`Shape::Cylinder { radius: 24.0, half_height: 8.0 }`)
    ///    when the center-line falls through a narrow seam between discrete static-mesh
    ///    floor/ice plates (such as `Glacial_P`'s snow/ice plates over the deep canyon floor).
    ///
    /// Falls back cleanly to `feet_pos_uu[2]` when no walkable surface (`normal.z >= 0.5`) lies
    /// Probes downward for a walkable floor surface within `[pos_z - probe_down, pos_z + probe_up]`
    /// using an axis ray (`radius = 0`) followed by a 24 uu character-footprint cylinder.
    fn probe_story_actor_floor_z(
        &self,
        pos_uu: [f32; 3],
        probe_up: f64,
        probe_down: f64,
    ) -> Option<f32> {
        if !pos_uu.iter().all(|c| c.is_finite()) || self.world.brushes().is_empty() {
            return None;
        }
        const PROBE_HALF_HEIGHT_UU: f64 = 8.0;
        const PROBES: [Shape; 2] = [
            Shape::Cylinder { radius: 0.0, half_height: PROBE_HALF_HEIGHT_UU },
            Shape::Cylinder { radius: 24.0, half_height: PROBE_HALF_HEIGHT_UU },
        ];
        let x = f64::from(pos_uu[0]);
        let y = f64::from(pos_uu[1]);
        let z = f64::from(pos_uu[2]);
        let start = [x, y, z + probe_up + PROBE_HALF_HEIGHT_UU];
        let end = [x, y, z - probe_down + PROBE_HALF_HEIGHT_UU];
        for probe in &PROBES {
            let tr = self.world.trace(probe, start, end);
            if tr.fraction < 1.0
                && !tr.start_solid
                && tr.end[2].is_finite()
                && tr.normal[2].is_finite()
                && tr.normal[2] >= 0.5
            {
                let snapped = tr.end[2] - PROBE_HALF_HEIGHT_UU;
                if snapped.is_finite() {
                    return Some(snapped as f32);
                }
            }
        }
        None
    }

    /// Snaps a story actor's `feet_pos_uu` Z onto the nearest walkable collision surface beneath it
    /// within `[feet_z - 140, feet_z + 90]` or in headless/synthetic runs without collision
    /// geometry (lanes STORY-C3 / STORY-CLAPTRAP-FRAMING, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host ground-snap heuristic).
    pub(super) fn snap_story_actor_feet_z(&self, feet_pos_uu: [f32; 3]) -> f32 {
        if !feet_pos_uu.iter().all(|c| c.is_finite()) {
            return if feet_pos_uu[2].is_finite() { feet_pos_uu[2] } else { 0.0 };
        }
        self.probe_story_actor_floor_z(feet_pos_uu, 90.0, 140.0)
            .unwrap_or(feet_pos_uu[2])
    }

    /// Grounding probe for live story actors (e.g. Claptrap traversing steep snow slopes): tries the
    /// primary `[feet_z - 140, feet_z + 90]` surface probe first and, if `None`, runs a bounded
    /// downward recovery probe `[feet_z - 480, feet_z + 40]` while still rejecting deep `-1000 uu`
    /// canyon voids (lane W5-INT / W5-4; **UNVERIFIED** host ground-snap recovery).
    pub(super) fn snap_story_actor_feet_z_with_recovery(&self, feet_pos_uu: [f32; 3]) -> f32 {
        if !feet_pos_uu.iter().all(|c| c.is_finite()) {
            return if feet_pos_uu[2].is_finite() { feet_pos_uu[2] } else { 0.0 };
        }
        if let Some(snapped) = self.probe_story_actor_floor_z(feet_pos_uu, 90.0, 140.0) {
            return snapped;
        }
        self.probe_story_actor_floor_z(feet_pos_uu, 40.0, 480.0)
            .unwrap_or(feet_pos_uu[2])
    }

    /// Snaps a perched `PopulationOpportunityDen` anchor (which UE3 editors often place 150-350 uu
    /// above the arena floor) down onto walkable collision within `[-600, +110]` uu at map load,
    /// without relaxing [`Self::snap_story_actor_feet_z`]'s per-frame `[-140, +90]` uu seam/void
    /// invariant (**UNVERIFIED** host load-time den grounding).
    fn snap_perched_den_to_floor(&self, pos_uu: [f32; 3]) -> f32 {
        if !pos_uu.iter().all(|c| c.is_finite()) {
            return if pos_uu[2].is_finite() { pos_uu[2] } else { 0.0 };
        }
        if let Some(near) = self.probe_story_actor_floor_z(pos_uu, 90.0, 140.0) {
            return near;
        }
        self.probe_story_actor_floor_z(pos_uu, 110.0, 600.0)
            .unwrap_or(pos_uu[2])
    }

    /// Returns the player capsule half-height in UE3 uu (falling back to `78.0` if non-finite).
    fn player_capsule_half_height(&self) -> f64 {
        match self.mover.params.shape {
            Shape::Cylinder { half_height, .. } if half_height.is_finite() && half_height > 0.0 => {
                half_height
            }
            _ => 78.0,
        }
    }

    /// Computes the player's actual ground-contact spawn origin `[x, y, feet_z]` (never `[0, 0, 0]`
    /// unless the player actually spawned there; snapped onto floor collision when available).
    fn early_campaign_spawn_feet_origin(&self) -> [f32; 3] {
        let loc = if self.spawn_location.iter().all(|c| c.is_finite()) {
            self.spawn_location
        } else {
            self.mover.location
        };
        let half_h = self.player_capsule_half_height();
        let raw = [loc[0] as f32, loc[1] as f32, (loc[2] - half_h) as f32];
        let snapped_z = self.snap_story_actor_feet_z(raw);
        [raw[0], raw[1], snapped_z]
    }

    /// Returns `true` while an [`EarlyCampaignController`] boss-intro cinematic freeze-frame card
    /// is active so ALL hostile subsystems and incoming projectiles freeze with 0 incoming damage
    /// (lane L5-G1).
    pub(super) fn is_boss_intro_freeze_active(&self) -> bool {
        self.boss_intro_freeze_active
    }

    /// Synchronizes [`Self::early_campaign`] story gating, scripted bosses/waves, boss-intro card
    /// triggers, and active boss waypoints with the ONE unified [`Self::world_encounters`] director
    /// so ALL hostile Bullymongs, Bandits, and Bosses run with full `CollisionWorld` floor grounding,
    /// `EnemyBlueprint` cooked stats, `EnemyAnimClipKind` playback, and visible 3D thrown boulders.
    pub(super) fn sync_story_encounters_to_world_director(&mut self) {
        if self.early_campaign.is_none() {
            return;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let player_loc = self.mover.location;
        if self.world_encounters.is_none() {
            self.world_encounters = Some(
                WorldEncounterDirector::new(Vec::new(), 0x574F_524C_445F_4149)
                    .with_enemy_level(self.player_level.max(1)),
            );
        }
        let Some(ec) = self.early_campaign.as_mut() else {
            return;
        };
        ec.set_hostiles_delegated_to_world_director(true);

        // 1. Gate/enable story bosses inside `WorldEncounterDirector` (e.g. keep Knuckle Dragger
        //    hidden & non-spawning during Glacial Opening / Eye-Rip cutscene, and re-enable once
        //    Frostbite Crevasse unlocks).
        let boss_ids = [
            crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER,
            crate::early_campaign::BOSS_ID_BOOM_BEWM,
            crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT,
        ];
        let desired_spawns = ec.desired_story_encounter_spawns();
        let gated_flags: [bool; 3] = [
            ec.is_story_boss_gated_off(boss_ids[0]),
            ec.is_story_boss_gated_off(boss_ids[1]),
            ec.is_story_boss_gated_off(boss_ids[2]),
        ];

        let mut boss_live_state: Vec<(&'static str, String, [f32; 3], u64, f32, f32)> = Vec::new();
        let mut any_encounter_disabled = false;
        if let Some(director) = self.world_encounters.as_mut() {
            let has_cooked_glacial_bullymong_dens = crate::ai::is_glacial_story_map(&self.map_label)
                && director.spawns().iter().any(|s| {
                    matches!(
                        s.archetype,
                        crate::ai::WorldEnemyKind::BullymongMonglet
                            | crate::ai::WorldEnemyKind::BullymongAdult
                    ) && s.blueprint.is_some()
                });

            for (idx, &boss_id) in boss_ids.iter().enumerate() {
                let gated = gated_flags[idx];
                let touched = director.set_encounter_enabled(boss_id, !gated);
                if gated && touched > 0 {
                    any_encounter_disabled = true;
                }
                if !gated && director.enemies_matching_boss_id(boss_id).is_empty() {
                    let _ = director.force_activate_encounter(boss_id, Some(&self.world));
                }
            }

            // Ensure any active scripted story wave or boss not already covered by a cooked map den
            // exists inside `WorldEncounterDirector` (inheriting any decoded `EnemyBlueprint` for
            // that archetype from the map's `.upk` packages!).
            for mut spec in desired_spawns {
                // On real installed `Glacial_P` with cooked Bullymong dens, avoid spawning redundant
                // synthetic flank monglets alongside the real cooked Crevasse dens.
                if has_cooked_glacial_bullymong_dens
                    && spec.boss_id.is_none()
                    && (spec.scripted_id == "glacial_monglet_1"
                        || spec.scripted_id == "glacial_monglet_2")
                {
                    continue;
                }
                if let Some(ref bid) = spec.boss_id {
                    let existing = director.enemies_matching_boss_id(bid);
                    if bid == crate::early_campaign::BOSS_ID_BOOM_BEWM {
                        // Match Boom & Bewm individually so a cooked single-member den
                        // (`PopDef_Boom`, `scripted_id: None`) never causes a duplicate `"boom"`
                        // while still allowing `"bewm"` to spawn cleanly!
                        let want_member = spec.scripted_id.as_str();
                        let member_present = existing.iter().any(|e| {
                            e.scripted_id
                                .as_deref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(want_member))
                                || e.inferred_boss_member_id()
                                    .is_some_and(|m| m.eq_ignore_ascii_case(want_member))
                        });
                        if member_present || existing.len() >= 2 {
                            continue;
                        }
                    } else if !existing.is_empty() {
                        // Single-actor boss (Knuckle Dragger, Captain Flynt): reuse cooked den.
                        continue;
                    }
                }
                if spec.blueprint.is_none() {
                    spec.blueprint = director.blueprint_for_archetype(spec.archetype);
                }
                let _ = director.spawn_scripted_enemy(spec, Some(&self.world));
            }

            for &boss_id in &boss_ids {
                for enemy in director.enemies_matching_boss_id(boss_id) {
                    if !enemy.is_alive() || !enemy.location.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let (_, hh) = enemy.collision_cylinder_uu();
                    let feet = [
                        enemy.location[0] as f32,
                        enemy.location[1] as f32,
                        (enemy.location[2] - hh) as f32,
                    ];
                    let actor_key = enemy
                        .scripted_id
                        .clone()
                        .or_else(|| enemy.inferred_boss_member_id().map(str::to_string))
                        .unwrap_or_else(|| boss_id.to_string());
                    boss_live_state.push((
                        boss_id,
                        actor_key,
                        feet,
                        enemy.entity_id,
                        enemy.hp,
                        enemy.max_hp,
                    ));
                }
            }
        }

        // Clear any stale HUD damage-linger IDs if disabling a gated encounter despawned them.
        if any_encounter_disabled {
            if let Some(boss_eid) = self.last_damaged_boss_id
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(boss_eid))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_boss_id = None;
                self.last_damaged_boss_linger_sec = 0.0;
            }
            if !self.last_damaged_enemy_is_range
                && let Some(enemy_eid) = self.last_damaged_enemy_id
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(enemy_eid))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_enemy_id = None;
                self.last_damaged_enemy_linger_sec = 0.0;
            }
        }

        // 2. Sync live grounded boss positions & HP back for mission waypoints, HP-gated boss
        //    signature phases (KD enrage, Boom dismount, Flynt flame cloak), and one-shot boss
        //    intro titlecard triggers!
        let mut newly_triggered_boss_intro = false;
        if let Some(ec) = self.early_campaign.as_mut() {
            for (boss_id, actor_key, feet, _, hp, max_hp) in &boss_live_state {
                ec.sync_external_actor_position(actor_key, *feet);
                if actor_key != boss_id {
                    ec.sync_external_actor_position(boss_id, *feet);
                }
                let member_opt = (actor_key != boss_id).then_some(actor_key.as_str());
                ec.sync_external_boss_health(boss_id, member_opt, *hp, *max_hp, player_feet);
                if ec.trigger_external_boss_intro_if_in_range(boss_id, *feet, player_feet) {
                    newly_triggered_boss_intro = true;
                }
            }
        }
        if newly_triggered_boss_intro {
            self.boss_intro_freeze_active = true;
            if let Some(director) = self.world_encounters.as_mut() {
                for (_, _, _, eid, _, _) in &boss_live_state {
                    director.set_enemy_yaw_toward(*eid, player_loc);
                }
                director.suppress_enemy_attacks_for(0.85);
            }
        }
    }

    /// Builds or rebuilds [`Self::early_campaign`] for [`Self::map_label`] anchored at the player's
    /// actual ground-contact spawn origin with any saved [`CampaignSaveState`] and [`LevelTravelPortalSet`].
    pub(super) fn rebuild_early_campaign_for_current_map(&mut self) {
        self.boss_intro_freeze_active = false;
        self.last_boss_intro_card_id = None;
        self.last_boss_intro_flavortext_played = false;
        self.dialog_subtitle = None;
        self.dialog_subtitle_queue.clear();
        self.reset_kismet_dynamic_actor_state();
        if !is_early_campaign_story_map(&self.map_label) || is_front_end_menu_map(&self.map_label) {
            self.early_campaign = None;
            self.last_early_campaign_actors.clear();
            self.last_early_campaign_director_camera = None;
            return;
        }
        let origin = self.early_campaign_spawn_feet_origin();
        let lower = self.map_label.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        let save = self.saved_campaign_state.clone().unwrap_or_else(|| {
            if matches!(stem, "glacial_p" | "glacialintro_p") {
                CampaignSaveState::new_game_opening()
            } else {
                CampaignSaveState::default()
            }
        });
        let mut portals = self.story_portals.clone().unwrap_or_default();
        portals.mark_arrived_at(origin, 0.0);
        // Anchor to PlayerStart's spawn yaw (`spawn_rotation.yaw`, initialized from `mover.view`
        // at map spawn) so rebuilding after the player turns never rotates the map's actors/portals.
        let raw_yaw =
            (f64::from(self.spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let spawn_yaw_rad = if raw_yaw.is_finite() { raw_yaw } else { 0.0 };
        let mut controller = EarlyCampaignController::for_map_with_yaw(
            &self.map_label,
            origin,
            spawn_yaw_rad,
            save,
            portals,
        );
        if let Some(anchors) = self.cooked_ch1_anchors {
            controller = controller.with_cooked_chapter1_anchors(anchors);
        }
        if let Some(matinee) = self.cooked_eye_rip_matinee.clone() {
            controller = controller.with_cooked_eye_rip_matinee(matinee);
        }
        if let Some(anchors) = self.cooked_ch2_anchors {
            controller = controller.with_cooked_chapter2_anchors(anchors);
        }
        if let Some(anchors) = self.cooked_ch3_anchors {
            controller = controller.with_cooked_chapter3_anchors(anchors);
        }
        if let Some(anchors) = self.cooked_sanctuary_anchors.clone() {
            controller = controller.with_cooked_sanctuary_anchors(anchors);
        }
        if let Some(catalog) = self.text_catalog.clone() {
            controller = controller.with_text_catalog(catalog);
        }
        let already_got_first_gun = controller
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            || controller
                .save_state()
                .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        controller.set_hostiles_delegated_to_world_director(true);
        controller.set_kismet_live_authority(self.kismet_live_authority);
        self.saved_campaign_state = Some(controller.save_state().clone());
        self.early_campaign = Some(controller);
        self.last_early_campaign_actors.clear();
        self.last_early_campaign_director_camera = None;
        self.sync_story_encounters_to_world_director();
        if already_got_first_gun && self.is_unarmed() {
            let mut ignored_action = None;
            self.ensure_starter_pistol_equipped(&mut ignored_action);
        }
    }

    /// Lazily initializes [`Self::early_campaign`] on the first live gameplay step of a story map.
    fn ensure_early_campaign_initialized(&mut self) {
        if self.early_campaign.is_none()
            && is_early_campaign_story_map(&self.map_label)
            && !is_front_end_menu_map(&self.map_label)
        {
            self.rebuild_early_campaign_for_current_map();
        }
    }

    /// Advances [`Self::early_campaign`] by `ec_dt` seconds, immediately synchronizing
    /// `self.boss_intro_freeze_active` BEFORE generic world/range combat runs on the same tick
    /// (lane L5-G1; **UNVERIFIED** host stand-in).
    fn step_early_campaign_slice(
        &mut self,
        ec_dt: f32,
        accum: &mut EarlyCampaignFrameAccum,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
    ) {
        if self.front_end_menu.open
            || self.pause_menu.open
            || is_front_end_menu_map(&self.map_label)
        {
            return;
        }
        self.ensure_early_campaign_initialized();
        if self.early_campaign.is_none() {
            self.boss_intro_freeze_active = false;
            return;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let player_yaw_rad =
            (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        if let Some(ec) = self.early_campaign.as_mut() {
            ec.set_kismet_live_authority(self.kismet_live_authority);
        }
        let world_ref = &self.world;
        let mut frame_out = self
            .early_campaign
            .as_mut()
            .expect("early_campaign checked above")
            .step_with_obstacle_probe(
                ec_dt,
                player_feet,
                player_yaw_rad,
                &mut self.doors,
                |from, to| {
                    if world_ref.brushes().is_empty()
                        || !from.iter().all(|c| c.is_finite())
                        || !to.iter().all(|c| c.is_finite())
                    {
                        return false;
                    }
                    // Sweep above UE3 `MaxStepHeight` (`35 uu`): bottom at `feet_z + 36 uu`,
                    // top at `feet_z + 76 uu` so walls/rocks deflect Claptrap without snagging
                    // on stairs, doorway lips, or shelter thresholds.
                    const CLAPTRAP_PROBE: Shape = Shape::Cylinder {
                        radius: 22.0,
                        half_height: 20.0,
                    };
                    let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2]) + 56.0];
                    let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2]) + 56.0];
                    let hit = world_ref.trace(&CLAPTRAP_PROBE, start, end);
                    !hit.start_solid && hit.blocked() && hit.fraction < 0.95 && hit.normal[2].abs() < 0.5
                },
            );
        self.boss_intro_freeze_active =
            frame_out.boss_intro_card.is_some() || frame_out.freeze_frame_alpha > 0.5;
        if let Some(ec) = self.early_campaign.as_mut() {
            let suppressed = ec.take_suppressed_opening_vo_count();
            if suppressed > 0 {
                self.kismet_live_telemetry.stand_in_dialogs_suppressed = self
                    .kismet_live_telemetry
                    .stand_in_dialogs_suppressed
                    .saturating_add(suppressed);
            }
            self.saved_campaign_state = Some(ec.save_state().clone());
        }
        self.sync_glacial_shovel_lockstep();
        if frame_out.grant_starter_pistol && !*starter_pistol_granted_this_step {
            *starter_pistol_granted_this_step = true;
            self.ensure_starter_pistol_equipped(frame_arms_action);
        }
        if !frame_out.hostile_attacks.is_empty() && !self.boss_intro_freeze_active {
            self.apply_early_campaign_hostile_attacks(&frame_out.hostile_attacks);
        }
        if let Some(fanfare) = frame_out.mission_fanfare.as_ref()
            && fanfare.sequence_id > self.last_early_campaign_fanfare_seq
        {
            self.last_early_campaign_fanfare_seq = fanfare.sequence_id;
            let cue = match fanfare.kind {
                MissionFanfareKind::Completed => PlayAudioCue::MissionComplete,
                _ => PlayAudioCue::MissionObjective,
            };
            self.push_audio_cue(cue);
        }
        if !self.quit_requested
            && let Some(target) = frame_out.pending_level_travel.take()
        {
            self.trigger_early_campaign_level_travel(target);
        }
        let mut filtered_dialogs = Vec::with_capacity(frame_out.dialog_requests.len());
        for dialog in frame_out.dialog_requests {
            let duplicate_of_live_kismet = self.kismet_live_authority
                && (dialog
                    .ak_event_id
                    .is_some_and(|sid| self.kismet_dispatched_short_ids.contains(&sid))
                    || dialog.event_name.as_deref().is_some_and(|ev| {
                        self.kismet_dispatched_event_names
                            .contains(&ev.trim().to_ascii_lowercase())
                            || self
                                .early_campaign
                                .as_ref()
                                .is_some_and(|ec| ec.was_live_kismet_vo_fired(ev))
                    }));
            if duplicate_of_live_kismet {
                self.kismet_live_telemetry.stand_in_dialogs_suppressed = self
                    .kismet_live_telemetry
                    .stand_in_dialogs_suppressed
                    .saturating_add(1);
                continue;
            }
            let trimmed = dialog.subtitle_text.trim();
            if !trimmed.is_empty() {
                let reading_dur = Self::dialog_subtitle_duration_sec(trimmed, None);
                let dur = if dialog.fallback_duration_sec.is_finite()
                    && dialog.fallback_duration_sec > 0.0
                {
                    reading_dur.max(dialog.fallback_duration_sec.clamp(1.2, 22.0))
                } else {
                    reading_dur
                };
                // Enqueue cleanly in bounded FIFO order for headless/no-audio fallback without
                // clobbering multi-line bursts (when audio is attached, `VoiceOverBus` is the sole authority).
                self.enqueue_dialog_subtitle(&dialog.speaker, trimmed, dur);
            }
            filtered_dialogs.push(dialog);
        }
        frame_out.dialog_requests = filtered_dialogs;
        accum.world_discovery = frame_out.world_discovery;
        accum.echo_caller = frame_out.echo_caller;
        accum.echo_vog_movie = frame_out.echo_vog_movie;
        accum.mission_fanfare = frame_out.mission_fanfare;
        accum.hud_bootup = frame_out.hud_bootup;
        if let Some(card) = frame_out.boss_intro_card.as_ref() {
            let is_new_card =
                self.last_boss_intro_card_id.as_deref() != Some(card.boss_id.as_str());
            if is_new_card {
                self.last_boss_intro_card_id = Some(card.boss_id.clone());
                self.last_boss_intro_flavortext_played = false;
                self.push_audio_cue(PlayAudioCue::BossIntroFreezeStinger);
                if let Some((main_sting, _)) =
                    crate::audio::cues::titlecard_sfx_events(&card.boss_id)
                    && !frame_out
                        .world_sfx_events
                        .iter()
                        .any(|ev| ev.event_name == main_sting)
                {
                    accum.story_world_sfx_events.push(
                        crate::early_campaign::StoryWorldSfxEvent {
                            event_name: main_sting,
                            position_uu: player_feet,
                            gain: 1.0,
                            max_distance_uu: 10_000.0,
                        },
                    );
                }
            }
            if !self.last_boss_intro_flavortext_played && card.progress >= 0.22 {
                self.last_boss_intro_flavortext_played = true;
                if let Some((_, flavor_sting)) =
                    crate::audio::cues::titlecard_sfx_events(&card.boss_id)
                    && !frame_out
                        .world_sfx_events
                        .iter()
                        .any(|ev| ev.event_name == flavor_sting)
                {
                    accum.story_world_sfx_events.push(
                        crate::early_campaign::StoryWorldSfxEvent {
                            event_name: flavor_sting,
                            position_uu: player_feet,
                            gain: 0.95,
                            max_distance_uu: 10_000.0,
                        },
                    );
                }
            }
        } else {
            self.last_boss_intro_card_id = None;
            self.last_boss_intro_flavortext_played = false;
        }
        // Fire Wave 5B P5-13 Wwise cues across cooked `InterpData_11` Eye-Rip ambush beats
        // (`0.0 s` onset/roar, `3.5 s` ice smash, `6.5 s` grab/tear, `8.2 s` eye-off panic sparks;
        // timing beats beyond `0.0/3.5/8.2 s` are UNVERIFIED host choreography).
        if let Some(eye_rip) = self
            .early_campaign
            .as_ref()
            .and_then(EarlyCampaignController::active_eye_rip_cutscene)
        {
            if self.eye_rip_audio_stage < 1 {
                self.eye_rip_audio_stage = 1;
                self.push_audio_cue(PlayAudioCue::EyeRipCinematic);
                self.push_audio_cue(PlayAudioCue::BullymongRoar);
            }
            if self.eye_rip_audio_stage < 2
                && (eye_rip.active_camera_index >= 1 || eye_rip.elapsed_sec >= 3.5)
            {
                self.eye_rip_audio_stage = 2;
                self.push_audio_cue(PlayAudioCue::BullymongIceSmash);
            }
            if self.eye_rip_audio_stage < 3 && eye_rip.elapsed_sec >= 6.5 {
                self.eye_rip_audio_stage = 3;
                self.push_audio_cue(PlayAudioCue::BullymongGrabTear);
            }
            if self.eye_rip_audio_stage < 4
                && (eye_rip.eye_toggled_off || eye_rip.elapsed_sec >= 8.2)
            {
                self.eye_rip_audio_stage = 4;
                self.push_audio_cue(PlayAudioCue::ClaptrapPanicSparks);
            }
        } else {
            self.eye_rip_audio_stage = 0;
        }
        for sfx in &frame_out.world_sfx_events {
            if let Some(cue) = crate::audio::cues::eye_rip_cue_for_token(sfx.event_name)
                && !self.pending_extra_audio_cues.contains(&cue)
            {
                self.push_audio_cue(cue);
            }
        }
        accum.boss_intro_card = frame_out.boss_intro_card;
        accum.mission_tracker = frame_out.mission_tracker;
        accum.interact_prompt = frame_out.interact_prompt;
        accum.pistol_cabinet_open_frac = Some(frame_out.pistol_cabinet_open_frac);
        accum.eye_rip_color_scale = frame_out.eye_rip_color_scale;
        accum.hide_rotating_fan = frame_out.hide_rotating_fan;
        accum.eye_sparks_active = frame_out.eye_sparks_active;
        accum.story_dialog_requests.extend(frame_out.dialog_requests);
        accum.story_world_sfx_events.extend(frame_out.world_sfx_events);
        self.last_early_campaign_actors = frame_out.actors;
        self.last_early_campaign_director_camera = frame_out.director_camera;
        accum.stepped = true;
    }

    /// Ensures the player holds a usable starter pistol in loadout slot 0 when Chapter 1's pistol
    /// cabinet is looted, delegating to [`crate::early_campaign::apply_starter_pistol_cabinet_grant`]
    /// and rolling a cooked `Pistol_Dahl_Starter` from `self.cooked_dir` when unarmed (lanes STORY-C3 /
    /// PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn ensure_starter_pistol_equipped(&mut self, frame_arms_action: &mut Option<ArmsAction>) {
        let unarmed = self.loadout.as_ref().is_none_or(PlayLoadout::is_empty);
        let cooked_starter_pistol = if unarmed {
            self.pre_rolled_starter_pistol.take().or_else(|| {
                self.cooked_dir.as_deref().and_then(|cooked| {
                    let slot = crate::loadout::roll_bl2_starter_pistol(
                        cooked,
                        1,
                        crate::loadout::DEFAULT_LOADOUT_SEED,
                    )
                    .ok()?;
                    let mut single = PlayLoadout::new(vec![slot]);
                    populate_loadout_firing_profiles(
                        &mut single,
                        cooked,
                        WeaponRegistryScope::BaseStartupOnly,
                        None,
                    );
                    single.slots.into_iter().next()
                })
            })
        } else {
            None
        };
        let grant = crate::early_campaign::apply_starter_pistol_cabinet_grant(
            &mut self.loadout,
            cooked_starter_pistol,
            &mut self.ammo_reserves[0],
            self.ammo_caps[0],
        );
        self.apply_ammo_reserve_to_loadout(WeaponFamily::Pistol);
        if grant.equipped_new_pistol {
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                let gun = slot.gun.clone();
                self.gun = gun.clone();
                self.pending_gun_swap = Some(gun);
            }
            self.loadout_revision = self.loadout_revision.wrapping_add(1);
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            *frame_arms_action = Some(ArmsAction::Equip);
        } else if grant.selected_slot_zero {
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                let gun = slot.gun.clone();
                self.gun = gun.clone();
                self.pending_gun_swap = Some(gun);
            }
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            *frame_arms_action = Some(ArmsAction::Equip);
        }
        self.clear_cabinet_perched_pistol();
        self.set_status_toast(grant.toast);
    }

    /// Removes any live perched starter pistol pickup from `self.loot`.
    fn clear_cabinet_perched_pistol(&mut self) {
        if let Some(id) = self.cabinet_perched_pistol_id.take() {
            let _ = self.loot.remove_pickup(id);
        }
    }

    /// Keeps a stationary, perched 3D starter pistol pickup resting at `Ep1_WeaponLocker`'s cooked
    /// `"Item1"` socket (falling back to the cabinet anchor + synthetic vertical offset when no
    /// socket table is attached) while the cabinet awaits looting, gated behind the cabinet doors
    /// until opened so single-interact `[E]` cabinet scripts remain intact (**UNVERIFIED**).
    fn sync_cabinet_perched_pistol(&mut self, cab_open_frac: f32) {
        let cabinet_anchor = self.early_campaign.as_ref().and_then(|ec| {
            if ec
                .save_state()
                .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            {
                return None;
            }
            ec.interactables()
                .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
                .map(|it| it.position_uu)
        });
        let Some(anchor_pos) = cabinet_anchor else {
            self.clear_cabinet_perched_pistol();
            return;
        };
        if !self.is_unarmed() {
            self.clear_cabinet_perched_pistol();
            return;
        }
        let id = match self.cabinet_perched_pistol_id {
            Some(existing) if self.loot.pickups().iter().any(|p| p.id == existing) => existing,
            _ => {
                let (pos, rot) = if let Some((sock_pos, sock_rot)) = self.cabinet_item1_socket {
                    (sock_pos, sock_rot)
                } else {
                    // Synthetic fallback offset above the cabinet anchor when socket table is absent (UNVERIFIED).
                    ([anchor_pos[0], anchor_pos[1], anchor_pos[2] + 48.0], Rotator::default())
                };
                let yaw_deg = (f64::from(frame::normalize_axis(rot.yaw)) * (360.0 / 65536.0)) as f32;
                let pitch_deg = (f64::from(frame::normalize_axis(rot.pitch)) * (360.0 / 65536.0)) as f32;
                let display_slot = self.pre_rolled_starter_pistol.clone().unwrap_or_else(|| {
                    let mut stats = crate::weapon::WeaponStats::new(15.0, 0.22, Some(1.0), Some(4500.0));
                    stats.clip_size = Some(12);
                    stats.initial_clip = Some(12);
                    stats.reload_time = Some(1.6);
                    let mut slot = LoadoutSlot::new(
                        "Basic Repeater",
                        "Dahl",
                        WeaponFamily::Pistol,
                        "Common",
                        1,
                        stats,
                        crate::loadout::GestaltParts::default(),
                    );
                    slot.balance_path = Some(crate::early_campaign::STARTER_PISTOL_BALANCE_PATH.to_string());
                    slot
                });
                let spawned = self
                    .loot
                    .spawn_perched_weapon_pickup(pos, yaw_deg, pitch_deg, display_slot);
                // Preserve full cooked `"Item1"` socket orientation (including roll!).
                let [fwd, right, up] = rotator_axes(rot);
                let basis = [
                    [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32],
                    [right[0] as f32, right[1] as f32, right[2] as f32],
                    [up[0] as f32, up[1] as f32, up[2] as f32],
                ];
                if basis.iter().flatten().all(|c| c.is_finite()) {
                    let _ = self.loot.set_pickup_orientation(spawned, Some(basis));
                }
                self.cabinet_perched_pistol_id = Some(spawned);
                spawned
            }
        };
        let doors_opened = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.is_pistol_cabinet_doors_opened());
        let doors_closed = !doors_opened && (!cab_open_frac.is_finite() || cab_open_frac <= 0.05);
        let _ = self.loot.set_pickup_display_gate(id, doors_closed, doors_closed);
    }

    /// Equips a Level 2 Pangolin starter shield into the Shield gear slot when Sir Hammerlock
    /// rewards the player for turning in *Cleaning Up the Berg* at Liar's Berg and no shield is
    /// equipped yet (**UNVERIFIED** host progression stand-in).
    fn ensure_liars_berg_starter_shield_equipped(&mut self) {
        let shield_idx = GearSlotKind::Shield.index();
        if self.inventory.equipped_gear[shield_idx].is_some() {
            return;
        }
        let level = self.player_level.clamp(2, 80);
        let cap = 65.0 + (level.saturating_sub(2) as f32) * 18.0;
        let shield_id = self.inventory.alloc_id();
        let shield = GearItem::new(
            shield_id,
            GearSlotKind::Shield,
            "Liar's Berg Starter Shield",
            "Pangolin",
            "Common",
            level,
            (level as i32) * 28,
            vec![
                GearStatRow::new(
                    "capacity",
                    "Capacity",
                    cap,
                    format!("{}", cap.round() as i32),
                    0,
                    Some(true),
                ),
                GearStatRow::new("rechargerate", "Recharge Rate", 18.0, "18", 0, Some(true)),
                GearStatRow::new("rechargedelay", "Recharge Delay", 3.1, "3.10", 2, Some(false)),
            ],
            None,
        );
        self.inventory.equipped_gear[shield_idx] = Some(shield);
        self.sync_equipped_shield_base_stats(false);
        self.recompute_equipped_gear_stats(false);
        self.host_shield = self.host_max_shield;
        if let Some(hud) = self.last_hud.as_mut() {
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(self.host_max_shield);
        }
        self.set_status_toast(format!(
            "Equipped Starter Shield (+{} Capacity)",
            cap.round() as i32
        ));
    }

    /// Routes incoming hostile story attacks (Bullymongs, Knuckle Dragger, Bandits, Boom & Bewm,
    /// Big Bertha cannon, Captain Flynt fire bursts) through [`Self::apply_incoming_world_enemy_damage`]
    /// so menus, respawn/fast-travel cinematics, VM down states, Zer0 stealth cloak, Gunzerking /
    /// Buzz Axe Rampage damage reduction, and Outrunner vehicle hull absorption are all honored
    /// (**UNVERIFIED** host combat stand-in).
    fn apply_early_campaign_hostile_attacks(&mut self, attacks: &[StoryHostileAttack]) {
        if attacks.is_empty()
            || self.fly.is_some()
            || self.quit_requested
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.fast_travel_menu.open
            || self.host_down.phase() != DownPhase::Alive
            || self.is_player_downed_by_vm()
            || self.is_in_respawn_cinematic()
            || self.is_player_cloaked()
            || self.is_boss_intro_freeze_active()
        {
            return;
        }
        for atk in attacks {
            if !atk.damage.is_finite() || atk.damage <= 0.0 {
                continue;
            }
            if atk.kind == StoryAttackKind::RangedBallistic {
                // NEVER deal instant hitscan damage for ballistic throws — ALWAYS launch a real
                // visible 3D ballistic rock through `self.enemy_projectile_world` + `CollisionWorld`!
                if atk.origin_uu.iter().all(|c| c.is_finite())
                    && atk.target_uu.iter().all(|c| c.is_finite())
                {
                    let origin = [
                        f64::from(atk.origin_uu[0]),
                        f64::from(atk.origin_uu[1]),
                        f64::from(atk.origin_uu[2]),
                    ];
                    let target = [
                        f64::from(atk.target_uu[0]),
                        f64::from(atk.target_uu[1]),
                        f64::from(atk.target_uu[2]),
                    ];
                    if let Some((vel, _)) = crate::ai::solve_ballistic_velocity(
                        origin,
                        target,
                        f64::from(crate::ai::BOULDER_NOMINAL_SPEED_UU_S),
                        f64::from(crate::ai::BOULDER_GRAVITY_UU_S2),
                    ) {
                        let _ = self.enemy_projectile_world.spawn_enemy_thrown_rock(
                            origin,
                            vel,
                            f64::from(crate::ai::BOULDER_GRAVITY_UU_S2),
                            f64::from(atk.damage),
                            crate::projectiles::THROWN_ROCK_DEFAULT_RADIUS_UU,
                            DamageElement::Normal,
                            None,
                        );
                    }
                }
                continue;
            }
            let attacker_pos = if atk.origin_uu.iter().all(|c| c.is_finite()) {
                let snapped_z = self.snap_story_actor_feet_z(atk.origin_uu);
                [
                    f64::from(atk.origin_uu[0]),
                    f64::from(atk.origin_uu[1]),
                    f64::from(snapped_z + 64.0),
                ]
            } else {
                [f64::NAN, f64::NAN, f64::NAN]
            };
            self.apply_incoming_ai_enemy_damage(
                atk.damage,
                attacker_pos,
                &atk.source_id,
                "early_campaign",
                false,
            );
            match atk.kind {
                StoryAttackKind::ExplosiveCannon => {
                    self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
                }
                StoryAttackKind::IncendiaryFlame | StoryAttackKind::Melee => {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                StoryAttackKind::RangedBallistic => {}
            }
            if self.host_down.phase() != DownPhase::Alive {
                break;
            }
        }
    }

    /// Exports synchronized [`PlayerSaveGame`] (carrying the target [`CampaignSaveState`]) and
    /// triggers a seamless cross-map [`MapTransitionRequest`] onto [`ActionBridge`] (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fn trigger_early_campaign_level_travel(&mut self, target: EarlyCampaignTravelTarget) {
        self.entered_live_play = true;
        self.dialog_subtitle = None;
        self.dialog_subtitle_queue.clear();
        self.reset_kismet_dynamic_actor_state();
        self.saved_campaign_state = Some(target.campaign_save.clone());
        let dest_map = target.destination_map.clone();
        let target_upk_path = self
            .cooked_dir
            .as_deref()
            .and_then(|dir| {
                ow_core::install::resolve(dir, &format!("{dest_map}.upk"))
                    .ok()
                    .flatten()
            })
            .unwrap_or_else(|| PathBuf::from(format!("{dest_map}.upk")));
        let station_id = target
            .destination_station
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| dest_map.clone());
        let display_name = map_display_name(&dest_map);
        let req = MapTransitionRequest {
            target_map_name: dest_map.clone(),
            target_station_id: station_id,
            target_display_name: display_name,
            target_upk_path,
            is_same_map: false,
        };
        let mut carryover = self.export_host_save(self.save_slot_id.unwrap_or(0), &dest_map);
        carryover.campaign = target.campaign_save;
        carryover.normalize_for_load();
        self.pending_map_transition = Some(req.clone());
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_session_save(carryover);
            bridge.set_map_transition(req);
        }
        self.fire = false;
        self.fire_latched = false;
        self.jump = false;
        self.turn = (0, 0);
        self.ads_held = false;
        self.interact_held = false;
        self.quit_requested = true;
    }

    /// Processes hits, kills, destructible unlocks, hitmarkers, floating damage numbers, and HUD
    /// linger timers from [`EarlyCampaignController::apply_weapon_damage_at`] (lane STORY-C3; **UNVERIFIED**).
    fn apply_early_campaign_damage_outcome(
        &mut self,
        outcome: &crate::early_campaign::EarlyCampaignDamageOutcome,
        impact_hint: [f32; 3],
    ) {
        if outcome.hit_actor_ids.is_empty() && outcome.destroyed_interactable_ids.is_empty() {
            return;
        }
        let killed_any = !outcome.defeated_actor_ids.is_empty();
        self.trigger_hitmarker(outcome.is_critical, killed_any, None);
        if killed_any {
            self.push_audio_cue(PlayAudioCue::EnemyDeath);
        } else {
            self.push_audio_cue(PlayAudioCue::EnemyHit);
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.combat_hits = stats
                .combat_hits
                .saturating_add(outcome.hit_actor_ids.len().max(1) as u64);
            stats.combat_kills = stats
                .combat_kills
                .saturating_add(outcome.defeated_actor_ids.len() as u64);
        }
        if outcome.total_damage_dealt > 0.0 && impact_hint.iter().all(|c| c.is_finite()) {
            let popup_rgba = if outcome.is_critical {
                [255, 214, 72, 255]
            } else {
                [255, 245, 224, 255]
            };
            let popup = FloatingDamageView::new(
                [impact_hint[0], impact_hint[1], impact_hint[2] + 42.0],
                outcome.total_damage_dealt.round().max(1.0),
                popup_rgba,
                outcome.is_critical,
                false,
                0.0,
            );
            if self.early_campaign_floating_damage.len() >= 24 {
                self.early_campaign_floating_damage.remove(0);
            }
            self.early_campaign_floating_damage.push(popup);
        }
        for id in &outcome.hit_actor_ids {
            self.early_campaign_hit_flash_timers.insert(id.clone(), 0.14);
            let is_defeated = outcome.defeated_actor_ids.iter().any(|d| d == id);
            if is_defeated {
                if self.last_damaged_early_actor_id.as_deref() == Some(id.as_str()) {
                    self.last_damaged_early_actor_id = None;
                    self.last_damaged_early_actor_linger_sec = 0.0;
                }
                if self.last_damaged_early_boss_id.as_deref() == Some(id.as_str()) {
                    self.last_damaged_early_boss_id = None;
                    self.last_damaged_early_boss_linger_sec = 0.0;
                }
            } else {
                self.last_damaged_early_actor_id = Some(id.clone());
                self.last_damaged_early_actor_linger_sec = 3.0;
                let is_boss = self
                    .last_early_campaign_actors
                    .iter()
                    .any(|a| a.id == *id && a.is_boss);
                if is_boss {
                    self.last_damaged_early_boss_id = Some(id.clone());
                    self.last_damaged_early_boss_linger_sec = 6.0;
                }
            }
        }
        if outcome.xp_reward > 0 {
            self.award_player_xp(outcome.xp_reward);
        }
        for &drop_pos in &outcome.loot_drop_positions {
            if drop_pos.iter().all(|c| c.is_finite()) {
                let snapped_z = self.snap_story_actor_feet_z(drop_pos);
                let base_z = f64::from(snapped_z) + 18.0;
                self.spawn_range_weapon_drop([
                    f64::from(drop_pos[0]),
                    f64::from(drop_pos[1]),
                    base_z,
                ]);
                // Celebratory BL2 boss loot fountain (ammo, cash, health vials; UNVERIFIED).
                let origin = [drop_pos[0], drop_pos[1], snapped_z + 36.0];
                let fountain: [([f32; 2], LootPickupKind); 5] = [
                    (
                        [58.0, 28.0],
                        LootPickupKind::Ammo {
                            family: WeaponFamily::Pistol,
                            amount: 24,
                        },
                    ),
                    (
                        [-54.0, 32.0],
                        LootPickupKind::Ammo {
                            family: WeaponFamily::Smg,
                            amount: 24,
                        },
                    ),
                    ([36.0, -56.0], LootPickupKind::Cash { amount: 18 }),
                    ([-40.0, -48.0], LootPickupKind::Cash { amount: 14 }),
                    ([0.0, 64.0], LootPickupKind::Health { amount: 35.0 }),
                ];
                for ([ox, oy], kind) in fountain {
                    let rest = [drop_pos[0] + ox, drop_pos[1] + oy, snapped_z + 10.0];
                    self.loot.spawn_pickup_with_arc(origin, rest, kind, None);
                }
            }
        }
        // Drop ammo/cash/health from defeated non-boss hostile story enemies (e.g. Frostbite
        // Crevasse Bullymong Monglets; **UNVERIFIED** host loot table).
        for defeated_id in &outcome.defeated_actor_ids {
            if outcome.defeated_boss_ids.iter().any(|b| b == defeated_id) {
                continue;
            }
            if let Some(actor) = self
                .last_early_campaign_actors
                .iter()
                .find(|a| a.id == *defeated_id && !a.is_boss)
                && actor.feet_pos_uu.iter().all(|c| c.is_finite())
            {
                let drop_pos = actor.feet_pos_uu;
                let snapped_z = self.snap_story_actor_feet_z(drop_pos);
                let origin = [drop_pos[0], drop_pos[1], snapped_z + 32.0];
                let rest = [drop_pos[0] + 28.0, drop_pos[1] - 20.0, snapped_z + 10.0];
                self.loot_container_open_seq = self.loot_container_open_seq.wrapping_add(1);
                let kind = match self.loot_container_open_seq % 3 {
                    0 => LootPickupKind::Ammo {
                        family: WeaponFamily::Pistol,
                        amount: 18,
                    },
                    1 => LootPickupKind::Cash { amount: 9 },
                    _ => LootPickupKind::Health { amount: 30.0 },
                };
                self.loot.spawn_pickup_with_arc(origin, rest, kind, None);
            }
        }
        for defeated_id in &outcome.defeated_actor_ids {
            if let Some(actor) = self
                .last_early_campaign_actors
                .iter()
                .find(|a| a.id == *defeated_id)
            {
                let tag = match actor.archetype {
                    ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger => {
                        "knuckledragger"
                    }
                    ow_assets::story_cast::StoryActorArchetype::BullymongMonglet
                    | ow_assets::story_cast::StoryActorArchetype::BullymongAdult => "bullymong",
                    ow_assets::story_cast::StoryActorArchetype::BanditPsycho
                    | ow_assets::story_cast::StoryActorArchetype::BanditMarauder => "bandit",
                    ow_assets::story_cast::StoryActorArchetype::BossBoom
                    | ow_assets::story_cast::StoryActorArchetype::BossBewm => "boom_bewm",
                    ow_assets::story_cast::StoryActorArchetype::BossCaptainFlynt => "captain_flynt",
                    ow_assets::story_cast::StoryActorArchetype::SkagPup => "skag",
                    _ => actor.id.as_str(),
                };
                let _ = self.campaign_missions.record_kill(tag, &self.map_label);
                let _ = self
                    .campaign_missions
                    .record_kill(&actor.display_name, &self.map_label);
            }
        }
        if killed_any {
            self.maybe_trigger_host_second_wind();
        }
    }

    /// Routes non-`ProjectileWorld` weapon rays (VM `reply.shot`) and vehicle impacts/explosions
    /// into [`EarlyCampaignController::apply_weapon_damage_at`] using ground-snapped actor hit
    /// spheres so players can shoot enemies, bosses, fuse boxes, and turrets accurately even on
    /// sloped terrain without double-hitting targets already routed by `ProjectileWorld`
    /// (lanes STORY-C3 / W6-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn apply_early_campaign_weapon_hits(
        &mut self,
        eye: [f64; 3],
        new_shots: &[ShotVfxEvent],
        new_impacts: &[([f32; 3], [f32; 3], DamageElement)],
        new_explosions: &[ExplosionVfxEvent],
    ) {
        let eye_rip_active = match self.early_campaign.as_ref() {
            Some(ec) => ec.active_eye_rip_cutscene().is_some(),
            None => return,
        };
        let weapon_dmg = self
            .gun
            .stats()
            .as_ref()
            .ok()
            .map(|s| s.damage as f32)
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(24.0);
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];

        // 1. Test each new shot ray segment `[eye, end_point]` against ground-snapped visible
        //    hostile story actors and intact destructible story props, falling back to `end_point`.
        for shot in new_shots {
            let end_f = shot.end_point;
            if !eye_f.iter().all(|c| c.is_finite()) || !end_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let seg = [
                f64::from(end_f[0] - eye_f[0]),
                f64::from(end_f[1] - eye_f[1]),
                f64::from(end_f[2] - eye_f[2]),
            ];
            let seg_len_sq = seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2];
            let mut best_ray_target: Option<(f64, [f32; 3], [f32; 3])> = None;

            if seg_len_sq > 1.0 {
                // Check visible alive hostile story actors (at their ground-snapped visual torso).
                for actor in &self.last_early_campaign_actors {
                    if !actor.hostile
                        || !actor.alive
                        || (eye_rip_active && actor.id == "knuckle_dragger")
                    {
                        continue;
                    }
                    let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
                    let torso_height = 0.5 * actor.archetype.capsule_height_uu();
                    let hit_r = f64::from(crate::early_campaign::actor_cylinder_radius_uu(actor.archetype));
                    let vis_center = [
                        actor.feet_pos_uu[0],
                        actor.feet_pos_uu[1],
                        snapped_z + torso_height,
                    ];
                    let to_c = [
                        f64::from(vis_center[0] - eye_f[0]),
                        f64::from(vis_center[1] - eye_f[1]),
                        f64::from(vis_center[2] - eye_f[2]),
                    ];
                    let t = ((to_c[0] * seg[0] + to_c[1] * seg[1] + to_c[2] * seg[2]) / seg_len_sq)
                        .clamp(0.0, 1.0);
                    let closest = [
                        f64::from(eye_f[0]) + seg[0] * t,
                        f64::from(eye_f[1]) + seg[1] * t,
                        f64::from(eye_f[2]) + seg[2] * t,
                    ];
                    let dx = closest[0] - f64::from(vis_center[0]);
                    let dy = closest[1] - f64::from(vis_center[1]);
                    let dz = closest[2] - f64::from(vis_center[2]);
                    let perp_sq = dx * dx + dy * dy + dz * dz;
                    if perp_sq <= hit_r * hit_r
                        && best_ray_target.as_ref().is_none_or(|(bt, _, _)| t < *bt)
                    {
                        let logical_hit = [
                            closest[0] as f32,
                            closest[1] as f32,
                            (closest[2] as f32) - snapped_z + actor.feet_pos_uu[2],
                        ];
                        let vis_hit = [closest[0] as f32, closest[1] as f32, closest[2] as f32];
                        best_ray_target = Some((t, logical_hit, vis_hit));
                    }
                }
                // Check intact destructible story interactables (fuse boxes, cannon turrets).
                if let Some(ec) = self.early_campaign.as_ref() {
                    for item in ec.interactables().items() {
                        if !matches!(
                            item.kind,
                            crate::doors::StoryInteractableKind::DestructibleFuseBox
                                | crate::doors::StoryInteractableKind::CannonTurret
                        ) || item.state == crate::doors::StoryInteractableState::Destroyed
                        {
                            continue;
                        }
                        let pos = item.position_uu;
                        let to_c = [
                            f64::from(pos[0] - eye_f[0]),
                            f64::from(pos[1] - eye_f[1]),
                            f64::from(pos[2] - eye_f[2]),
                        ];
                        let t = ((to_c[0] * seg[0] + to_c[1] * seg[1] + to_c[2] * seg[2])
                            / seg_len_sq)
                            .clamp(0.0, 1.0);
                        let closest = [
                            f64::from(eye_f[0]) + seg[0] * t,
                            f64::from(eye_f[1]) + seg[1] * t,
                            f64::from(eye_f[2]) + seg[2] * t,
                        ];
                        let dx = closest[0] - f64::from(pos[0]);
                        let dy = closest[1] - f64::from(pos[1]);
                        let dz = closest[2] - f64::from(pos[2]);
                        let hit_r = f64::from(item.hit_radius_uu.clamp(48.0, 120.0));
                        if dx * dx + dy * dy + dz * dz <= hit_r * hit_r
                            && best_ray_target.as_ref().is_none_or(|(bt, _, _)| t < *bt)
                        {
                            best_ray_target = Some((t, pos, pos));
                        }
                    }
                }
            }

            let (query_pos, visual_pos, radius) = match best_ray_target {
                Some((_, logical, vis)) => (logical, vis, 56.0f32),
                None => (end_f, end_f, 48.0f32),
            };
            let outcome = if let Some(ec) = self.early_campaign.as_mut() {
                ec.apply_weapon_damage_at(query_pos, radius, weapon_dmg, &mut self.doors)
            } else {
                continue;
            };
            self.apply_early_campaign_damage_outcome(&outcome, visual_pos);
        }

        // 2. Route non-`ProjectileWorld` impact points & splash explosions into `early_campaign`.
        if !eye_rip_active {
            for &(pos, _, _) in new_impacts {
                if let Some(ec) = self.early_campaign.as_mut() {
                    let outcome = ec.apply_weapon_damage_at(pos, 52.0, weapon_dmg, &mut self.doors);
                    self.apply_early_campaign_damage_outcome(&outcome, pos);
                }
            }
            for exp in new_explosions {
                let pos = [exp.origin[0] as f32, exp.origin[1] as f32, exp.origin[2] as f32];
                let radius = if exp.radius.is_finite() && exp.radius > 0.0 {
                    (exp.radius as f32).clamp(64.0, 600.0)
                } else {
                    220.0
                };
                if let Some(ec) = self.early_campaign.as_mut() {
                    let outcome =
                        ec.apply_weapon_damage_at(pos, radius, (weapon_dmg * 1.5).max(30.0), &mut self.doors);
                    self.apply_early_campaign_damage_outcome(&outcome, pos);
                }
            }
        }
    }

    /// Routes front-cone melee strikes into [`EarlyCampaignController::apply_weapon_damage_at`]
    /// when no Sanctuary range or open-world encounter enemy was struck (lane STORY-C3; **UNVERIFIED**).
    fn apply_early_campaign_melee_hit(
        &mut self,
        eye: [f64; 3],
        fwd: [f64; 3],
        max_range: f64,
        total_damage: f32,
    ) {
        let Some(ec) = self.early_campaign.as_ref() else {
            return;
        };
        if ec.active_eye_rip_cutscene().is_some()
            || !total_damage.is_finite()
            || total_damage <= 0.0
        {
            return;
        }
        let mut best: Option<([f32; 3], [f32; 3], f64)> = None;
        for actor in &self.last_early_campaign_actors {
            if !actor.hostile || !actor.alive {
                continue;
            }
            let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
            let vis_pt = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(snapped_z + 52.0),
            ];
            let dx = vis_pt[0] - eye[0];
            let dy = vis_pt[1] - eye[1];
            let dz = vis_pt[2] - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > max_range + 64.0 {
                continue;
            }
            let dot = if dist <= 1e-4 {
                1.0
            } else {
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
            };
            if dot < MELEE_AIM_CONE_MIN_DOT {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                best = Some((
                    [
                        actor.feet_pos_uu[0],
                        actor.feet_pos_uu[1],
                        actor.feet_pos_uu[2] + 52.0,
                    ],
                    [vis_pt[0] as f32, vis_pt[1] as f32, vis_pt[2] as f32],
                    dist,
                ));
            }
        }
        let (hit_pos, vis_pos, radius) = match best {
            Some((logical, vis, _)) => (logical, vis, 64.0f32),
            None => {
                let reach = (max_range * 0.65).clamp(80.0, 160.0);
                let pt = [
                    (eye[0] + fwd[0] * reach) as f32,
                    (eye[1] + fwd[1] * reach) as f32,
                    (eye[2] + fwd[2] * reach) as f32,
                ];
                (pt, pt, 110.0f32)
            }
        };
        let outcome = if let Some(ec) = self.early_campaign.as_mut() {
            ec.apply_weapon_damage_at(hit_pos, radius, total_damage, &mut self.doors)
        } else {
            return;
        };
        if !outcome.hit_actor_ids.is_empty() || !outcome.destroyed_interactable_ids.is_empty() {
            self.push_audio_cue(PlayAudioCue::MeleeImpact);
            self.apply_early_campaign_damage_outcome(&outcome, vis_pos);
        }
    }

    /// Resolves `[E]` interaction with [`Self::early_campaign`] NPCs, story pickups, switches,
    /// Catch-A-Ride consoles, turrets, and unlocked physical [`LevelTravelPortal`]s (lane STORY-C3;
    /// **UNVERIFIED**).
    fn try_interact_early_campaign(
        &mut self,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
    ) -> bool {
        if self.early_campaign.is_none() {
            return false;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let [fwd_d, _, _] = rotator_axes(self.mover.view);
        let forward = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
        // Interactive two-page `UI_Mission.MissionInterface` turn-in screen on `Ep1_WeaponLocker`
        // (`My First Gun`, Wave 6 W6-11 / W6-9): opens Page 1 (`ReviewTurnIn`) before committing
        // the weapon grant so `[Escape]` cancels cleanly and `[Enter]` -> `[Enter]` grants the
        // reward pistol, triggers `"weapon"` HUD bootup, and flashes `p1.xpbar` without a kill `+XP` popup.
        if self.mission_turn_in_modal_enabled
            && !self.mission_turn_in.borrow().is_open()
            && self.should_open_pistol_cabinet_turn_in_modal(player_feet)
        {
            let view = self.build_my_first_gun_turn_in_view();
            self.mission_turn_in.borrow_mut().open_turn_in(view);
            self.pending_mission_turn_in = Some(PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                player_feet,
                forward,
            });
            {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            return true;
        }
        // Beat 11 Eye Return turn-in modal when returning Claptrap's Eye (`BLINDSIDED`).
        if self.mission_turn_in_modal_enabled
            && !self.mission_turn_in.borrow().is_open()
            && self.should_open_claptrap_eye_return_turn_in_modal(player_feet)
        {
            let view = crate::missions_movie::MissionTurnInView {
                title: "Blindsided".to_string(),
                is_story: true,
                level: 1,
                difficulty: "normal".to_string(),
                summary: "Return Claptrap's eye to him.".to_string(),
                description: "Hand Claptrap his recovered eye so he can open the barge gate to Southern Shelf.".to_string(),
                turn_in_giver: "Claptrap".to_string(),
                xp_reward: crate::early_campaign::BLINDSIDED_REWARD_XP,
                cash_reward: crate::early_campaign::BLINDSIDED_REWARD_CASH,
                gear_reward: None,
                is_accept_vs_turnin: false,
            };
            self.mission_turn_in.borrow_mut().open_turn_in(view);
            self.pending_mission_turn_in = Some(PendingMissionTurnIn::EarlyCampaignClaptrapEyeReturn {
                player_feet,
                forward,
            });
            {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            return true;
        }
        let outcome = match self.early_campaign.as_mut() {
            Some(ec) => ec.interact(player_feet, forward, &mut self.doors),
            None => None,
        };
        let Some(outcome) = outcome else {
            return false;
        };
        {
            let mut stats = self.stats.borrow_mut();
            stats.interact_uses = stats.interact_uses.saturating_add(1);
        }
        self.apply_early_campaign_interact_outcome(
            outcome,
            frame_arms_action,
            starter_pistol_granted_this_step,
            false,
        );
        true
    }

    fn is_near_unlocked_pistol_cabinet(&self, player_feet: [f32; 3]) -> bool {
        let Some(ec) = self.early_campaign.as_ref() else {
            return false;
        };
        if ec
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            || !ec.is_pistol_cabinet_unlocked()
        {
            return false;
        }
        let Some(cab) = ec
            .interactables()
            .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
        else {
            return false;
        };
        if cab.state != crate::doors::StoryInteractableState::Ready {
            return false;
        }
        let dx = f64::from(cab.position_uu[0] - player_feet[0]);
        let dy = f64::from(cab.position_uu[1] - player_feet[1]);
        let dz = f64::from(cab.position_uu[2] - player_feet[2]);
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        let range = f64::from(cab.hit_radius_uu.max(180.0));
        dist.is_finite() && dist <= range
    }

    fn should_open_pistol_cabinet_turn_in_modal(&self, player_feet: [f32; 3]) -> bool {
        self.early_campaign
            .as_ref()
            .is_some_and(|ec| ec.is_pistol_cabinet_doors_opened())
            && self.is_near_unlocked_pistol_cabinet(player_feet)
    }

    fn should_open_claptrap_eye_return_turn_in_modal(&self, player_feet: [f32; 3]) -> bool {
        let Some(ec) = self.early_campaign.as_ref() else {
            return false;
        };
        if !ec.is_ready_to_return_claptrap_eye() {
            return false;
        }
        let Some(ct_pos) = ec.actor_position("claptrap") else {
            return false;
        };
        let dx = f64::from(ct_pos[0] - player_feet[0]);
        let dy = f64::from(ct_pos[1] - player_feet[1]);
        let dz = f64::from(ct_pos[2] - player_feet[2]);
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        dist.is_finite() && dist <= 260.0
    }

    fn build_my_first_gun_turn_in_view(&self) -> crate::missions_movie::MissionTurnInView {
        let gear_reward = Some(match self.pre_rolled_starter_pistol.as_ref() {
            Some(slot) => {
                let mut stats_rows = Vec::new();
                if let Ok(ws) = slot.gun.stats() {
                    stats_rows.push((
                        "Damage".to_string(),
                        ow_core::fmt::fmt_f(ws.damage.max(1.0), 0),
                    ));
                    let fire_rate = if ws.fire_interval > 1e-4 {
                        1.0 / ws.fire_interval
                    } else {
                        0.0
                    };
                    stats_rows.push((
                        "Fire Rate".to_string(),
                        ow_core::fmt::fmt_f(fire_rate, 1),
                    ));
                    if let Some(clip) = ws.clip_size {
                        stats_rows.push(("Magazine Size".to_string(), clip.to_string()));
                    }
                    if let Some(reload) = ws.reload_time {
                        stats_rows.push((
                            "Reload Speed".to_string(),
                            ow_core::fmt::fmt_f(reload, 1),
                        ));
                    }
                }
                crate::missions_movie::MissionTurnInGearReward {
                    name: slot.formatted_title(),
                    rarity_label: slot.rarity_name.clone(),
                    rarity_color_hex: "#FFFFFF".to_string(),
                    item_type: slot.weapon_type.label().to_string(),
                    manufacturer: slot.manufacturer.clone(),
                    level: slot.level.max(1),
                    stats: stats_rows,
                    special_text: None,
                    sell_value: 14,
                }
            }
            None => crate::missions_movie::MissionTurnInGearReward {
                name: "Basic Repeater".to_string(),
                rarity_label: "Common".to_string(),
                rarity_color_hex: "#FFFFFF".to_string(),
                item_type: "Pistol".to_string(),
                manufacturer: "Dahl".to_string(),
                level: 1,
                stats: vec![
                    ("Damage".to_string(), "15".to_string()),
                    ("Fire Rate".to_string(), "4.5".to_string()),
                    ("Magazine Size".to_string(), "12".to_string()),
                ],
                special_text: None,
                sell_value: 14,
            },
        });
        let title = self
            .text_catalog
            .as_ref()
            .map(|c| c.mission_title_or("M_Ep1_Champion", "My First Gun").to_string())
            .unwrap_or_else(|| "My First Gun".to_string());
        crate::missions_movie::MissionTurnInView {
            title,
            is_story: true,
            level: 1,
            difficulty: "normal".to_string(),
            summary: "Collect your starter weapon from the cabinet.".to_string(),
            description: "Take the pistol inside to equip your first firearm and initialize your weapon HUD."
                .to_string(),
            turn_in_giver: "Cabinet".to_string(),
            xp_reward: crate::early_campaign::MY_FIRST_GUN_REWARD_XP,
            cash_reward: crate::early_campaign::MY_FIRST_GUN_REWARD_CASH,
            gear_reward,
            is_accept_vs_turnin: false,
        }
    }

    fn apply_early_campaign_interact_outcome(
        &mut self,
        outcome: crate::early_campaign::EarlyCampaignInteractOutcome,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
        trigger_weapon_bootup: bool,
    ) {
        if outcome.grant_starter_pistol && !*starter_pistol_granted_this_step {
            *starter_pistol_granted_this_step = true;
            self.ensure_starter_pistol_equipped(frame_arms_action);
            if trigger_weapon_bootup {
                self.turn_in_hud_bootup_seq = self.turn_in_hud_bootup_seq.wrapping_add(1);
                let bootup = HudBootupHudState::for_module(
                    crate::hud_movie::HudBootupModule::Weapon,
                    self.turn_in_hud_bootup_seq,
                );
                self.turn_in_hud_bootup_override = Some((
                    bootup,
                    crate::hud_movie::HudBootupModule::Weapon.duration_sec(),
                ));
            }
        }
        if outcome.xp_reward > 0 {
            // Plot mission turn-in XP advances progression & triggers `p1.xpbar.flash` WITHOUT
            // spawning a floating `p1.xp` kill popup (`ORACLE-LIVE-2` `mission_turnin_truth.json`).
            self.award_player_xp_with_popup(outcome.xp_reward, false);
        }
        if outcome.cash_reward > 0 {
            self.player_money = self.player_money.saturating_add(outcome.cash_reward);
        }
        if outcome.grant_starter_shield {
            self.ensure_liars_berg_starter_shield_equipped();
        }
        if matches!(
            outcome.kind,
            crate::early_campaign::EarlyCampaignInteractKind::ActivatedCatchARide
        ) || self.early_campaign.as_ref().is_some_and(|ec| {
            ec.save_state()
                .has_story_flag(crate::early_campaign::FLAG_SANCTUARY_GATE_POWERED)
        }) {
            let unlocked = self.vehicles.socket_power_core();
            if unlocked > 0 {
                self.set_status_toast("Catch-A-Ride Online — Power Core Installed!");
            }
        }
        if let Some(target) = outcome.level_travel
            && !self.quit_requested
        {
            if let Some(bridge) = self.action_bridge.as_ref() {
                queue_bridge_map_audio_switch(bridge, target.destination_map.clone());
            }
            self.trigger_early_campaign_level_travel(target);
        }
    }

    fn commit_pending_mission_turn_in(
        &mut self,
        pending: PendingMissionTurnIn,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
        early_campaign_dirty_after_step: &mut bool,
    ) {
        match pending {
            PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                player_feet,
                forward,
            }
            | PendingMissionTurnIn::EarlyCampaignClaptrapEyeReturn {
                player_feet,
                forward,
            } => {
                let outcome = self
                    .early_campaign
                    .as_mut()
                    .and_then(|ec| ec.interact(player_feet, forward, &mut self.doors));
                if let Some(outcome) = outcome {
                    self.apply_early_campaign_interact_outcome(
                        outcome,
                        frame_arms_action,
                        starter_pistol_granted_this_step,
                        true,
                    );
                    *early_campaign_dirty_after_step = true;
                }
            }
            PendingMissionTurnIn::SanctuaryFireMission { eye, rot } => {
                if let Some(interaction) = self
                    .sanctuary_mission
                    .as_mut()
                    .and_then(|m| m.try_interact(eye, rot))
                    && interaction.completed
                {
                    self.apply_sanctuary_mission_completion(
                        interaction.reward_xp,
                        interaction.reward_credits,
                        interaction.reward_drop_pos,
                        interaction.status_toast,
                    );
                }
            }
            PendingMissionTurnIn::CampaignNpcMarker {
                mission_id,
                npc_name,
                is_story,
            } => {
                if let Some(payout) = self.campaign_missions.turn_in_mission(&mission_id) {
                    self.player_money = self.player_money.saturating_add(payout.money);
                    self.player_eridium = self.player_eridium.saturating_add(payout.eridium);
                    if payout.xp > 0 {
                        // Plot mission turn-ins flash `p1.xpbar` without spawning a floating
                        // `p1.xp` kill popup (`ORACLE-LIVE-2` `hud_bootup_truth.json`).
                        self.award_player_xp_with_popup(payout.xp, !is_story);
                    }
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or_else(|| {
                        format!(
                            "Mission Complete: {} (+{} XP, +${})",
                            payout.mission_title, payout.xp, payout.money
                        )
                    });
                    self.push_audio_cue(PlayAudioCue::MissionComplete);
                    let sub_dur = Self::dialog_subtitle_duration_sec(&display, None);
                    self.set_dialog_subtitle(npc_name, display.clone(), sub_dur);
                    self.set_status_toast(display);
                }
            }
        }
    }

    /// Selects fallback native `p1.ring` ([`TargetEnemyHudState`]) and `p1.bossModule`
    /// ([`BossEnemyHudState`]) payloads from visible alive hostile `early_campaign` actors when
    /// `world_encounters` / `sanctuary_range` did not already claim the bar (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn select_early_campaign_enemy_hud_bars(
        &self,
        view: ViewPose,
    ) -> (Option<TargetEnemyHudState>, Option<BossEnemyHudState>) {
        if self.last_early_campaign_actors.is_empty()
            || self
                .early_campaign
                .as_ref()
                .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some())
        {
            return (None, None);
        }
        let eye = [
            f64::from(view.eye[0]),
            f64::from(view.eye[1]),
            f64::from(view.eye[2]),
        ];
        if !eye.iter().all(|c| c.is_finite()) {
            return (None, None);
        }
        let [fwd, _, _] = rotator_axes(view.rotation);
        let min_cos = cos_f64(6.0 * (std::f64::consts::PI / 180.0));

        let mut best_aim: Option<(&EarlyCampaignActorPose, f64, f64)> = None;
        let mut best_boss: Option<(&EarlyCampaignActorPose, f64)> = None;

        for actor in &self.last_early_campaign_actors {
            if !actor.hostile || !actor.alive || actor.max_health <= 0.0 {
                continue;
            }
            let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
            let chest_z = snapped_z + if actor.is_boss { 75.0 } else { 52.0 };
            let dx = f64::from(actor.feet_pos_uu[0]) - eye[0];
            let dy = f64::from(actor.feet_pos_uu[1]) - eye[1];
            let dz = f64::from(chest_z) - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > 3200.0 {
                continue;
            }
            let dot = if dist <= 1e-4 {
                1.0
            } else {
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
            };
            if dot >= min_cos
                && best_aim
                    .as_ref()
                    .is_none_or(|(_, bd, bdist)| dot > *bd + 1e-6 || ((dot - *bd).abs() <= 1e-6 && dist < *bdist))
            {
                best_aim = Some((actor, dot, dist));
            }
            if actor.is_boss
                && !actor.suppress_boss_bar
                && dist <= 2800.0
                && best_boss.as_ref().is_none_or(|(_, bdist)| dist < *bdist)
            {
                best_boss = Some((actor, dist));
            }
        }

        let target_actor = best_aim.map(|(a, _, _)| a).or_else(|| {
            if self.last_damaged_early_actor_linger_sec <= 0.0 {
                return None;
            }
            let id = self.last_damaged_early_actor_id.as_deref()?;
            self.last_early_campaign_actors
                .iter()
                .find(|a| a.id == id && a.hostile && a.alive && a.max_health > 0.0)
        });
        let target_hud = target_actor.map(|a| {
            let hp_frac = (a.health / a.max_health).clamp(0.0, 1.0);
            let has_shield = a.max_shield > 0.0 && a.shield > 0.0;
            let shield_frac = if a.max_shield > 0.0 {
                (a.shield / a.max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let diff = a.level as i32 - self.player_level as i32;
            let threat = if diff >= 5 {
                EnemyBarThreatKind::Deadly
            } else if diff >= 3 {
                EnemyBarThreatKind::Dangerous
            } else {
                EnemyBarThreatKind::Normal
            };
            TargetEnemyHudState {
                display_name: a.display_name.clone(),
                level: a.level.max(1),
                health_frac: hp_frac,
                shield_frac,
                has_shield,
                health_kind: EnemyBarHealthKind::Flesh,
                threat,
            }
        });

        let boss_actor = best_boss.map(|(a, _)| a).or_else(|| {
            if self.last_damaged_early_boss_linger_sec <= 0.0 {
                return None;
            }
            let id = self.last_damaged_early_boss_id.as_deref()?;
            self.last_early_campaign_actors
                .iter()
                .find(|a| {
                    a.id == id
                        && a.hostile
                        && a.is_boss
                        && !a.suppress_boss_bar
                        && a.alive
                        && a.max_health > 0.0
                })
        });
        let boss_hud = boss_actor.map(|b| {
            let hp_frac = (b.health / b.max_health).clamp(0.0, 1.0);
            let has_shield = b.max_shield > 0.0 && b.shield > 0.0;
            let shield_frac = if b.max_shield > 0.0 {
                (b.shield / b.max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            BossEnemyHudState {
                display_name: b.display_name.clone(),
                level: b.level.max(1),
                health_frac: hp_frac,
                shield_frac,
                has_shield,
            }
        });

        (target_hud, boss_hud)
    }

    /// Attaches a data-driven [`WorldEncounterDirector`] for combat maps (lane PHASE-BC-LIVE-WIRE,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_world_encounters(mut self, director: WorldEncounterDirector) -> Self {
        self.world_encounters = Some(director);
        self
    }

    /// Read-only access to the live [`CollisionWorld`] held by this `PlayWorld`.
    pub fn collision_world(&self) -> &CollisionWorld {
        &self.world
    }

    /// Read-only access to the attached [`WorldEncounterDirector`], if any.
    pub fn world_encounters(&self) -> Option<&WorldEncounterDirector> {
        self.world_encounters.as_ref()
    }

    /// Mutable access to the attached [`WorldEncounterDirector`], if any.
    pub fn world_encounters_mut(&mut self) -> Option<&mut WorldEncounterDirector> {
        self.world_encounters.as_mut()
    }

    /// Replaces the [`CampaignMissionRunner`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_campaign_missions(mut self, runner: CampaignMissionRunner) -> Self {
        self.campaign_missions = runner;
        let _ = self.campaign_missions.record_map_arrival(&self.map_label);
        self
    }

    /// Hydrates `PlayWorld`'s [`CampaignMissionRunner`] from installed `CookedPCConsole` packages
    /// (gracefully retaining clean-room fallbacks if absent; lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_cooked_campaign_missions(mut self, cooked: &Path) -> Self {
        let _ = self.campaign_missions.hydrate_from_cooked(cooked);
        let _ = self.campaign_missions.record_map_arrival(&self.map_label);
        self.try_init_angel_vog_from_cooked(cooked);
        self
    }

    /// Initializes `angel_vog` from cooked `Startup.upk` / `Glacial_Dynamic.upk` / `WillowGame.upk`
    /// when `Startup.upk` is present under `cooked_or_game_dir`, preserving [`AngelVogState::new`]
    /// cleanly when unavailable (Wave 5 P5-01 / P5-19).
    fn try_init_angel_vog_from_cooked(&mut self, cooked_or_game_dir: &Path) {
        if self.angel_vog_assets.is_some() {
            return;
        }
        if let Ok(assets) = ow_assets::vog_assets::extract_vog_echo_assets(cooked_or_game_dir) {
            self.angel_vog.apply_assets(&assets);
            self.angel_vog_assets = Some(assets);
        }
    }

    /// Attaches pre-extracted cooked `Part_VoG_Echo` assets to [`PlayWorld`] (Wave 5 P5-01 / P5-19).
    pub fn with_angel_vog_assets(
        mut self,
        assets: ow_assets::vog_assets::VogEchoAssets,
    ) -> Self {
        self.angel_vog.apply_assets(&assets);
        self.angel_vog_assets = Some(assets);
        self
    }

    /// Attempts to extract cooked `Part_VoG_Echo` assets from `cooked_or_game_dir` (builder form),
    /// falling back silently to [`AngelVogState::new`] when packages are absent.
    pub fn with_angel_vog_from_cooked(mut self, cooked_or_game_dir: &Path) -> Self {
        self.try_init_angel_vog_from_cooked(cooked_or_game_dir);
        self
    }

    /// Read-only view of the live screen-space Angel / Lilith `Part_VoG_Echo` hologram state
    /// (Wave 5 P5-01 / P5-19).
    pub fn angel_vog_state(&self) -> &crate::angel_vog::AngelVogState {
        &self.angel_vog
    }

    /// Mutable access to the live screen-space Angel / Lilith `Part_VoG_Echo` hologram state.
    pub fn angel_vog_state_mut(&mut self) -> &mut crate::angel_vog::AngelVogState {
        &mut self.angel_vog
    }

    /// Extracted cooked `Part_VoG_Echo` textures, material parameters, and emote tables, if loaded.
    pub fn angel_vog_assets(&self) -> Option<&ow_assets::vog_assets::VogEchoAssets> {
        self.angel_vog_assets.as_ref()
    }

    /// Synchronizes [`Self::angel_vog`] with the active ECHO / story dialog speaker and advances
    /// its `0.5 s` fade opacity & shader phase by `dt_sec` (Wave 5 P5-01 / P5-19).
    fn sync_and_tick_angel_vog(
        &mut self,
        echo_caller: Option<&EchoCallerHudState>,
        dt_sec: f32,
    ) {
        let active_speaker = if self.boss_intro_freeze_active || self.front_end_menu.open {
            None
        } else if let Some(ec) = echo_caller.filter(|e| e.active) {
            Some(ec.caller_name.as_str())
        } else {
            self.dialog_subtitle.as_ref().map(|sub| sub.speaker.as_str())
        };
        match active_speaker.and_then(crate::angel_vog::VogCaller::from_speaker_name) {
            Some(caller) => {
                if self.angel_vog.active_caller() != Some(caller)
                    || !self.angel_vog.desired_visible()
                {
                    self.angel_vog.begin_call(caller, None);
                }
            }
            None => {
                if self.angel_vog.desired_visible() {
                    self.angel_vog.end_call();
                }
            }
        }
        self.angel_vog.tick(dt_sec);
    }

    /// Applies sanitized [`HostUserOptions`] live onto horizontal FOV, respawn speed mode,
    /// `ActionBridge::set_user_options` (mouse sensitivity, Invert Y, Toggle Crouch, Toggle ADS),
    /// and the Wave 5 `PlayDrawer` audio/FOV side-channel (Wave 5 P5-04 / P5-19; **UNVERIFIED**).
    pub fn apply_user_options(&mut self, options: HostUserOptions) {
        let sanitized = options.sanitized();
        self.user_options = sanitized;
        self.fov_deg = f64::from(sanitized.fov_deg).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        self.user_options_fov_override = true;
        let speed_mode = if sanitized.fast_warp_respawn {
            RespawnSpeedMode::FastWarp
        } else {
            RespawnSpeedMode::ClassicBl2
        };
        self.host_down.set_speed_mode(speed_mode);
        self.pause_menu.fast_warp_respawn = sanitized.fast_warp_respawn;
        self.pause_options_menu.set_options(sanitized);
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_user_options(&sanitized);
            let _ = publish_wave5_user_options(bridge, sanitized);
        }
    }

    /// Applies sanitized [`HostUserOptions`] live onto both [`PlayWorld`] (FOV + `ActionBridge`
    /// input settings) and an optional [`PlayAudioBridge`] (4-bus Master/SFX/Music/Dialogue
    /// volumes; Wave 5 P5-04 / P5-13 / P5-19).
    pub fn apply_user_options_with_audio(
        &mut self,
        options: HostUserOptions,
        audio: Option<&mut PlayAudioBridge>,
    ) {
        self.apply_user_options(options);
        if let Some(audio_bridge) = audio {
            audio_bridge.apply_user_options(&self.user_options);
        }
    }

    /// Builder attaching initial [`HostUserOptions`] live onto [`PlayWorld`] (Wave 5 P5-04 / P5-19).
    pub fn with_user_options(mut self, options: HostUserOptions) -> Self {
        self.apply_user_options(options);
        self
    }

    /// Loads [`HostUserOptions`] from `path` (binding `path` for persistence on edits) and applies
    /// them live onto FOV, input settings, and the Wave 5 audio/FOV bridge.
    pub fn load_user_options_from_path(&mut self, path: &Path) -> HostUserOptions {
        let loaded = HostUserOptions::load_from_path(path);
        self.pause_options_menu.config_path = Some(path.to_path_buf());
        self.apply_user_options(loaded);
        self.user_options
    }

    /// Loads [`HostUserOptions`] from [`HostUserOptions::default_config_path`] and applies them live.
    pub fn load_user_options_from_default_config(&mut self) -> HostUserOptions {
        let path = HostUserOptions::default_config_path();
        self.load_user_options_from_path(&path)
    }

    /// Active sanitized [`HostUserOptions`].
    pub fn user_options(&self) -> &HostUserOptions {
        &self.user_options
    }

    /// Read-only view of the interactive Pause -> Options submenu state.
    pub fn pause_options_menu(&self) -> &OptionsMenuState {
        &self.pause_options_menu
    }

    /// Mutable access to the interactive Pause -> Options submenu state (changes made here are
    /// drained automatically on the next [`PlayWorld::step`] via `take_options_changed`).
    pub fn pause_options_menu_mut(&mut self) -> &mut OptionsMenuState {
        &mut self.pause_options_menu
    }

    /// True while the Pause -> Options submenu is currently active inside the Pause Menu.
    pub const fn is_pause_options_open(&self) -> bool {
        self.pause_menu.open && self.pause_options_open
    }

    /// Opens the Pause -> Options submenu (opening the Pause Menu if closed).
    pub fn open_pause_options(&mut self) {
        self.pause_menu.open = true;
        self.pause_options_open = true;
        self.pause_options_menu.set_options(self.user_options);
        self.refresh_pause_options_status_note();
    }

    /// Closes the Pause -> Options submenu back to the root Pause Menu.
    pub fn close_pause_options(&mut self) {
        self.pause_options_open = false;
        self.pause_menu.status_note = None;
    }

    fn refresh_pause_options_status_note(&mut self) {
        let cat = self.pause_options_menu.category.header_title();
        let row = self.pause_options_menu.selected_row();
        let row_caption = self.pause_options_menu.format_row_label(row);
        self.pause_menu.status_note = Some(format!(
            "{cat}  |  {row_caption}  |  [A/D] Adjust  [Tab] Category  [Esc] Back"
        ));
    }

    /// Read-only view of the live `Menumap` camera rig constructed via
    /// [`rerez_maya::MenumapCameraRig::from_stage`], if a `MenuStageLayout` is attached.
    pub fn menumap_camera_pose(&self) -> Option<([f32; 3], Rotator, f32)> {
        self.menumap_camera_rig.as_ref().map(|rig| {
            let p = rig.pose();
            (p.eye, p.rotation, p.fov_deg)
        })
    }

    /// Applies manual orbital camera yaw/pitch deltas (degrees) onto `Menumap`'s orbital rig.
    pub fn apply_menumap_orbit(&mut self, delta_yaw_deg: f32, delta_pitch_deg: f32) {
        if let Some(rig) = self.menumap_camera_rig.as_mut() {
            rig.apply_manual_orbit(delta_yaw_deg, delta_pitch_deg);
        }
    }

    /// Advances `Menumap`'s orbital camera rig by `dt_secs` (useful for tests & vista captures).
    pub fn advance_menumap_camera(&mut self, dt_secs: f32) -> Option<([f32; 3], Rotator, f32)> {
        self.menumap_camera_rig.as_mut().map(|rig| {
            let p = rig.advance(dt_secs);
            (p.eye, p.rotation, p.fov_deg)
        })
    }

    /// Installs a pre-hydrated [`CampaignMissionRunner`] built off the main thread during map
    /// preparation and records arrival on the current map.
    pub fn with_prehydrated_campaign_missions(mut self, mut runner: CampaignMissionRunner) -> Self {
        let _ = runner.record_map_arrival(&self.map_label);
        self.campaign_missions = runner;
        self
    }

    /// Read-only access to the data-driven [`CampaignMissionRunner`].
    pub fn campaign_missions(&self) -> &CampaignMissionRunner {
        &self.campaign_missions
    }

    /// Mutable access to the data-driven [`CampaignMissionRunner`].
    pub fn campaign_missions_mut(&mut self) -> &mut CampaignMissionRunner {
        &mut self.campaign_missions
    }

    /// Read-only access to the 6-Vault-Hunter [`crate::skill_effects::ActionSkillRuntime`].
    pub fn skill_runtime(&self) -> &SkillEffectsActionSkillRuntime {
        &self.skill_runtime
    }

    /// Mutable access to the 6-Vault-Hunter [`crate::skill_effects::ActionSkillRuntime`].
    pub fn skill_runtime_mut(&mut self) -> &mut SkillEffectsActionSkillRuntime {
        &mut self.skill_runtime
    }

    /// Replaces the map's [`VehicleWorldManager`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_vehicles(mut self, manager: VehicleWorldManager) -> Self {
        self.vehicles = manager;
        self
    }

    /// Read-only access to the map's [`VehicleWorldManager`].
    pub fn vehicles(&self) -> &VehicleWorldManager {
        &self.vehicles
    }

    /// Mutable access to the map's [`VehicleWorldManager`].
    pub fn vehicles_mut(&mut self) -> &mut VehicleWorldManager {
        &mut self.vehicles
    }

    /// Locks all Catch-A-Ride stations on the current map (`Ice_P`) until the Power Core is socketed
    /// (`UNVERIFIED` live).
    pub fn lock_catch_a_ride_for_power_core(&mut self, reason: impl Into<String>) {
        self.vehicles.lock_stations_for_power_core(reason);
    }

    /// Sockets the Reiss Power Core, unlocking all locked Catch-A-Ride stations on `Ice_P` and
    /// returning how many stations transitioned to unlocked (`UNVERIFIED` live).
    pub fn socket_catch_a_ride_power_core(&mut self) -> usize {
        let unlocked = self.vehicles.socket_power_core();
        if unlocked > 0 {
            self.set_status_toast("Catch-A-Ride Online — Power Core Installed!");
        }
        unlocked
    }

    /// Executes **Refill All Ammo** on the currently open vending machine via
    /// [`VendorsState::confirm_refill_all_ammo`], syncing reserves onto equipped slots (`UNVERIFIED`).
    pub fn trigger_vendor_refill_all_ammo(
        &mut self,
    ) -> Option<crate::vendors::VendorConfirmOutcome> {
        let mut audio_cues = Vec::new();
        self.refill_all_open_vendor_ammo(&mut audio_cues)
    }

    fn refill_all_open_vendor_ammo(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> Option<crate::vendors::VendorConfirmOutcome> {
        if !self.vendors.is_open() || self.is_open_vendor_black_market() {
            return None;
        }
        let mut ctx = VendorTransactionContext {
            player_money: &mut self.player_money,
            player_eridium: &mut self.player_eridium,
            ammo_reserves: &mut self.ammo_reserves,
            ammo_caps: &self.ammo_caps,
            player_health: &mut self.host_health,
            player_max_health: self.host_max_health,
            loadout: self.loadout.as_mut(),
            inventory: Some(&mut self.inventory),
        };
        let outcome = self.vendors.confirm_refill_all_ammo(&mut ctx)?;
        frame_world_audio_cues.push(outcome.audio_cue);
        if outcome.succeeded {
            for fam in [
                WeaponFamily::Pistol,
                WeaponFamily::AssaultRifle,
                WeaponFamily::Smg,
                WeaponFamily::Shotgun,
                WeaponFamily::SniperRifle,
                WeaponFamily::Launcher,
            ] {
                self.apply_ammo_reserve_to_loadout(fam);
            }
        }
        self.set_status_toast(outcome.toast.clone());
        Some(outcome)
    }

    /// Builds the rich [`crate::hud_movie::VehicleHudState`] for the actively driven vehicle
    /// (Outrunner health, boost bar, turret heat, seat role, and exit/switch-seat prompts; `UNVERIFIED`).
    pub fn active_vehicle_hud_state(&self) -> Option<crate::hud_movie::VehicleHudState> {
        let veh = self.vehicles.active_vehicle()?;
        let seat = match veh.active_seat().unwrap_or(VehicleSeatRole::Driver) {
            VehicleSeatRole::Driver => crate::hud_movie::VehicleSeatKind::Driver,
            VehicleSeatRole::Gunner => crate::hud_movie::VehicleSeatKind::Gunner,
            VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => {
                crate::hud_movie::VehicleSeatKind::Passenger
            }
        };
        let mut hud = crate::hud_movie::VehicleHudState::new_outrunner(
            veh.health,
            veh.max_health,
            veh.boost_fraction(),
            veh.boost_active,
            seat,
        );
        hud.vehicle_name = veh.chassis.label().to_ascii_uppercase();
        let active_wpn = veh.active_weapon_state();
        hud.turret_heat_frac = active_wpn.heat.clamp(0.0, 1.0);
        hud.turret_overheated = active_wpn.overheated;
        Some(hud)
    }

    /// Computes the live [`crate::hud_movie::ActionSkillHudCue`] (`[F] Phaselock`, active bar,
    /// cooldown percentage, or `LOCKED (LV 5)` below Level 5; `UNVERIFIED`).
    pub fn active_action_skill_hud_cue(&self) -> crate::hud_movie::ActionSkillHudCue {
        let class = self.front_end_menu.selected_class;
        let class_icon = vault_hunter_to_hud_icon(class);
        let (cd_rem, active_rem) = if class == VaultHunterClass::Siren {
            if self.phaselock_play.is_active() && self.phaselock_play.duration > 0.0 {
                let frac = (self.phaselock_play.active_remaining / self.phaselock_play.duration)
                    .clamp(0.0, 1.0);
                (1.0_f32, Some(frac))
            } else if self.phaselock_play.is_on_cooldown() && self.phaselock_play.cooldown > 0.0 {
                (
                    (self.phaselock_play.cooldown_remaining / self.phaselock_play.cooldown)
                        .clamp(0.0, 1.0),
                    None,
                )
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
                (1.0, Some(self.skill_runtime.active_fraction()))
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Cooldown {
                (self.skill_runtime.cooldown_fraction(), None)
            } else {
                (0.0, None)
            }
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
            (1.0, Some(self.skill_runtime.active_fraction()))
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Cooldown {
            (self.skill_runtime.cooldown_fraction(), None)
        } else {
            (0.0, self.action_skill.active_fraction())
        };
        crate::hud_movie::action_skill_hud_cue(class_icon, self.player_level, cd_rem, active_rem)
    }

    /// Computes the active [`crate::missions_movie::MissionTurnInBanner`] when a tracked mission
    /// is in `TurnIn` or `Complete` status (`UNVERIFIED`).
    pub fn active_mission_turn_in_banner(&self) -> Option<crate::missions_movie::MissionTurnInBanner> {
        let log = self
            .sanctuary_mission
            .as_ref()
            .map(SanctuaryFireMissionState::to_mission_log_view)
            .or_else(|| self.build_generic_mission_log_view(None))?;
        let mut records = crate::missions_movie::mission_records_from_tab_view(&log);
        let sanctuary_ready = self
            .sanctuary_mission
            .as_ref()
            .is_some_and(|m| m.stage() == SanctuaryFireMissionStage::ReadyToTurnIn);
        for rec in &mut records {
            if rec.status == crate::missions_movie::MissionStatus::Active {
                let has_turn_in_obj = rec.objectives.iter().any(|o| {
                    !o.done && o.text.to_ascii_lowercase().starts_with("turn in")
                });
                if (sanctuary_ready && rec.tracked) || has_turn_in_obj {
                    rec.status = crate::missions_movie::MissionStatus::TurnIn;
                    if rec.turn_in.is_empty()
                        && let Some(obj) = rec.objectives.iter().find(|o| {
                            !o.done && o.text.to_ascii_lowercase().starts_with("turn in")
                        })
                    {
                        rec.turn_in = obj.text.clone();
                    }
                }
            }
        }
        let m = records.iter().find(|m| {
            matches!(
                m.status,
                crate::missions_movie::MissionStatus::TurnIn
                    | crate::missions_movie::MissionStatus::Complete
            )
        })?;
        let reward = crate::missions_movie::MissionRewardPreview::from_mission(m);
        crate::missions_movie::build_mission_turn_in_banner(m, &reward)
    }

    /// Computes the live [`crate::vendor_movie::VendorAmmoRefillCue`] for the currently open ammo
    /// vending machine, deriving exact pool count, cost, and affordability directly from
    /// [`crate::vendors::VendorsState::refill_all_ammo_quote`] so the HUD cue always matches
    /// [`crate::vendors::VendorsState::confirm_refill_all_ammo`] (`UNVERIFIED`).
    pub fn open_vendor_ammo_refill_cue(&self) -> Option<crate::vendor_movie::VendorAmmoRefillCue> {
        if !self.vendors.is_open() || self.is_open_vendor_black_market() {
            return None;
        }
        let quote = self.vendors.refill_all_ammo_quote(
            self.player_money,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        // Populate only stocked non-grenade ammo families into the panel snapshot so unstocked
        // pools and grenades never inflate `total_missing_rounds` or skew cue pricing.
        let mut stocked = [false; 6];
        if let Some(machine) = self
            .vendors
            .open_machine_index()
            .and_then(|idx| self.vendors.machines().get(idx))
        {
            for item in &machine.stock {
                if item.sold_out || item.title.to_ascii_lowercase().contains("grenade") {
                    continue;
                }
                if let crate::vendors::VendorItemKind::Ammo { family, .. } = item.kind {
                    stocked[family_index(family)] = true;
                }
            }
        }
        let pool_entry = |family: WeaponFamily| -> VendorAmmoPoolEntry {
            let fi = family_index(family);
            let max = self.ammo_caps[fi];
            let current = if stocked[fi] { self.ammo_reserves[fi] } else { max };
            VendorAmmoPoolEntry { current, max }
        };
        let grenade_cap = i32::try_from(self.grenade_max).unwrap_or(3);
        let panel = VendorAmmoPanelSnapshot {
            pistol: pool_entry(WeaponFamily::Pistol),
            ar: pool_entry(WeaponFamily::AssaultRifle),
            shotgun: pool_entry(WeaponFamily::Shotgun),
            smg: pool_entry(WeaponFamily::Smg),
            sniper: pool_entry(WeaponFamily::SniperRifle),
            launcher: pool_entry(WeaponFamily::Launcher),
            grenade: VendorAmmoPoolEntry { current: grenade_cap, max: grenade_cap },
            highlighted: None,
        };
        let zero_unit = i32::default();
        let base_cue = crate::vendor_movie::compute_ammo_refill_cue(&panel, self.player_money, zero_unit);
        let estimated_cost = i32::try_from(quote.total_cost).unwrap_or(i32::MAX);
        let affordable = quote.all_full || quote.can_afford_all;
        let label = if quote.all_full || quote.pools_missing == 0 {
            "ALL AMMO FULL".to_string()
        } else if quote.can_afford_all {
            format!("[R] Refill All Ammo (${estimated_cost})")
        } else {
            format!("[R] Refill All Ammo (${estimated_cost}) - Insufficient Funds")
        };
        Some(crate::vendor_movie::VendorAmmoRefillCue {
            pools_needing_refill: quote.pools_missing,
            total_missing_rounds: if quote.all_full { 0 } else { base_cue.total_missing_rounds },
            estimated_cost,
            affordable,
            label,
        })
    }

    /// Formats the unspent skill points badge (`"1 UNSPENT POINT"` / `"N UNSPENT POINTS"`) from
    /// live unspent points (`UNVERIFIED`).
    pub fn unspent_skill_points_badge(&self) -> Option<String> {
        crate::skills_movie::format_unspent_points_badge(self.saved_skill_points_unspent)
    }

    /// Resolves the canonical equipped gear cell index (`4..=7`: Shield->4, GrenadeMod->5,
    /// ClassMod->6, Relic->7) for the currently selected Inventory item via
    /// [`crate::inventory_movie::resolve_compare_equipped_cell_index`] (`UNVERIFIED`).
    pub fn resolve_inventory_compare_equipped_cell(&self) -> Option<usize> {
        let view = self.inventory.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        let card = view.selected_card.as_ref()?;
        crate::inventory_movie::resolve_compare_equipped_cell_index(card)
    }

    /// Validates and attempts to drop the currently selected Inventory item, enforcing Favorite-star
    /// drop protection via [`crate::inventory_movie::format_drop_feedback`] (`UNVERIFIED`).
    pub fn try_drop_selected_inventory_item(
        &mut self,
    ) -> Option<crate::inventory_movie::InventoryDropFeedback> {
        let mut audio_cues = Vec::new();
        let mut arms_action = None;
        self.drop_selected_inventory_item_guarded(&mut audio_cues, &mut arms_action)
    }

    fn drop_selected_inventory_item_guarded(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) -> Option<crate::inventory_movie::InventoryDropFeedback> {
        if !self.inventory.is_open() {
            return None;
        }
        let view = self.inventory.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        let card = view.selected_card.as_ref()?;
        let feedback = crate::inventory_movie::format_drop_feedback(
            card.id,
            &card.title,
            card.mark,
            card.equipped,
        );
        if !feedback.allowed {
            self.inventory.set_toast(feedback.toast_text.clone(), true);
            self.set_status_toast(feedback.toast_text.clone());
            frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
            return Some(feedback);
        }
        if let Some((dropped, loadout_changed)) = self.inventory.drop_selected(&mut self.loadout) {
            let title = dropped.title();
            let [fwd, _, _] = rotator_axes(self.mover.view);
            let eye = self.mover.eye();
            match dropped {
                DroppedInventoryItem::Weapon(slot) => {
                    self.loot.spawn_dropped_weapon(*slot, eye, fwd, &self.world);
                }
                DroppedInventoryItem::Gear(gear) => {
                    self.loot.spawn_dropped_gear(gear, eye, fwd, &self.world);
                }
            }
            self.inventory.set_toast(feedback.toast_text.clone(), false);
            self.set_status_toast(feedback.toast_text.clone());
            frame_world_audio_cues.push(WorldAudioCue::InventoryDrop);
            if loadout_changed {
                self.sync_loadout_mutation(frame_arms_action);
            }
            if self.echo {
                println!("inventory: dropped {title} to ground");
            }
            Some(feedback)
        } else {
            None
        }
    }

    /// Synchronizes `skill_runtime` with the selected [`VaultHunterClass`], level, max health,
    /// shield amount, and [`LiveMayaSkillModifiers`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub(super) fn sync_skill_runtime_profile(&mut self) {
        let class = self.front_end_menu.selected_class;
        let base_profile = VaultHunterCombatProfile::for_class(class);
        let mut profile = if class == VaultHunterClass::Siren {
            let mut p = base_profile.with_maya_skill_modifiers(&self.live_skill_mods);
            // Fleet's shield-depleted move bonus is applied dynamically inside
            // `skill_runtime.live_move_speed_multiplier()` from `cached_maya_mods.active_fleet_move_bonus`,
            // so keep `profile.move_speed_scale` at the Siren baseline to avoid double-applying Fleet.
            p.move_speed_scale = base_profile.move_speed_scale;
            p
        } else {
            base_profile
        };
        if self.equipped_gear_stats.cooldown_rate_bonus.is_finite()
            && self.equipped_gear_stats.cooldown_rate_bonus != 0.0
        {
            let cd_mult = (1.0 / (1.0 + self.equipped_gear_stats.cooldown_rate_bonus).max(0.25))
                .clamp(0.25, 2.0);
            profile.base_action_cooldown_sec =
                (profile.base_action_cooldown_sec * cd_mult).clamp(0.5, 300.0);
        }
        let class_changed = self.skill_runtime.class() != class;
        self.skill_runtime.set_profile(profile);
        if class_changed {
            self.skill_damage_taken_mult = 1.0;
        }
        self.skill_runtime
            .set_player_level(self.player_level.clamp(1, 80) as u8);
        self.skill_runtime
            .set_player_max_health(self.host_max_health.max(1.0));
        self.skill_runtime.set_shield_current(self.host_shield);
        self.skill_runtime.set_maya_modifiers(self.live_skill_mods);
    }

    /// Configures the optional OWSV v1 save slot index for session persistence (lane WAB-INT; **UNVERIFIED**).
    pub fn with_save_slot(mut self, slot_id: Option<u32>) -> Self {
        self.save_slot_id = slot_id;
        self
    }

    /// Attaches a package-extracted `Menumap.upk` Front-End stage layout (camera rig & `PlayerStandIn`
    /// podium; lane WE-INT / WE3 / P5-02B / P5-19; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_menu_stage(mut self, stage: Option<MenuStageLayout>) -> Self {
        self.menumap_camera_rig = stage
            .as_ref()
            .map(rerez_maya::MenumapCameraRig::from_stage);
        self.menu_stage = stage;
        self
    }

    /// Read-only view of the attached `Menumap` Front-End stage layout, if any (lane WE-INT).
    pub fn menu_stage(&self) -> Option<&MenuStageLayout> {
        self.menu_stage.as_ref()
    }

    /// Configures initial Front-End Main Menu state (`--front-end`; lane WAB-INT; **UNVERIFIED**).
    pub fn with_front_end_open(
        mut self,
        open: bool,
        has_saved_session: bool,
        saved_slot_id: u32,
        saved_summary: Option<String>,
    ) -> Self {
        let prev_mods = self.front_end_menu.loaded_mods_count;
        let prev_labels = std::mem::take(&mut self.front_end_menu.localized_labels);
        let mut fe = FrontEndMenuState::new(has_saved_session);
        fe.open = open;
        fe.loaded_mods_count = prev_mods;
        fe.localized_labels = prev_labels;
        if has_saved_session {
            fe.saved_slot_id = saved_slot_id;
            if let Some(summary) = saved_summary.filter(|s| !s.trim().is_empty()) {
                fe.saved_character_summary = summary;
            }
        }
        fe.fast_warp_respawn = self.host_down.speed_mode() == RespawnSpeedMode::FastWarp;
        self.front_end_menu = fe;
        if open {
            self.entered_live_play = false;
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.set_modal_open(true);
            }
        }
        self
    }

    /// Stashes a loaded `OWSV` v1 save to apply only if the player selects `Continue` in the Front-End
    /// menu (lane WAB-INT; **UNVERIFIED**).
    pub fn with_pending_continue_save(mut self, save: Option<PlayerSaveGame>) -> Self {
        if let Some(ref s) = save {
            let mission = s
                .missions
                .iter()
                .find(|m| m.active_tracked)
                .or_else(|| s.missions.first())
                .map(|m| m.mission_path.trim())
                .filter(|m| !m.is_empty())
                .map(|m| m.rsplit('.').next().unwrap_or(m).replace('_', " "))
                .or_else(|| {
                    let map_m = s.world.last_map_name.trim();
                    (!map_m.is_empty() && !is_front_end_menu_map(map_m)).then(|| {
                        if map_m.eq_ignore_ascii_case("Glacial_P") {
                            "Windshear Waste".to_string()
                        } else if map_m.eq_ignore_ascii_case("Sanctuary_P") {
                            "Sanctuary".to_string()
                        } else {
                            map_m.to_string()
                        }
                    })
                });
            if let Some(m) = mission {
                self.front_end_menu.active_mission_name = m;
            }
        }
        self.pending_continue_save = save;
        self
    }

    /// Updates the loaded mod count displayed on the Front-End `MODS` menu entry.
    pub fn with_loaded_mods_count(mut self, count: usize) -> Self {
        self.front_end_menu.loaded_mods_count = count;
        self
    }

    /// Attaches discovered installed Fast Travel destinations and `CookedPCConsole` root for real
    /// multi-map Fast Travel planning (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub fn with_installed_travel_destinations(
        mut self,
        destinations: Vec<InstalledTravelDestination>,
        cooked_dir: Option<PathBuf>,
    ) -> Self {
        self.installed_travel_destinations = destinations;
        if let Some(ref dir) = cooked_dir {
            self.try_init_angel_vog_from_cooked(dir);
            let loc = crate::pause_movie::load_front_end_labels_from_cooked(dir);
            if !loc.is_empty() {
                self.front_end_menu.localized_labels = loc;
            }
        }
        self.cooked_dir = cooked_dir;
        self
    }

    /// Read-only view of the interactive Front-End Title Menu state (lane WAB-INT; **UNVERIFIED**).
    pub fn front_end_menu(&self) -> &FrontEndMenuState {
        &self.front_end_menu
    }

    /// Queues a Front-End Title Menu click action directly (for host tests without a window).
    pub fn push_front_end_action(&mut self, action: FrontEndMenuAction) {
        self.pending_front_end_actions.push(action);
    }

    /// Active pending cross-map Fast Travel transition request, if any (lane WAB-INT / WFG-INT; **UNVERIFIED**).
    pub fn pending_map_transition(&self) -> Option<&MapTransitionRequest> {
        self.pending_map_transition
            .as_ref()
            .or_else(|| self.fast_travel_warp.pending_request())
    }

    /// Read-only view of the live [`FastTravelWarpState`] warp-tunnel state machine (lane WFG-INT / WG1;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn fast_travel_warp(&self) -> &FastTravelWarpState {
        &self.fast_travel_warp
    }

    /// Completed cross-map [`MapTransitionRequest`] emitted ONLY after the Fast Travel warp tunnel
    /// finishes ramping (or directly from Menumap; lane WFG-INT / WG1; **UNVERIFIED**).
    pub fn completed_map_transition(&self) -> Option<&MapTransitionRequest> {
        self.pending_map_transition.as_ref()
    }

    /// Active NPC dialog subtitle banner, if any (lane WAB-INT; **UNVERIFIED** host stand-in).
    pub fn dialog_subtitle(&self) -> Option<&DialogSubtitleView> {
        self.dialog_subtitle.as_ref()
    }

    /// Host-tracked player level persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub const fn player_level(&self) -> u32 {
        self.player_level
    }

    /// Configures player level and matching earned unspent skill points for live play & tests
    /// (`UNVERIFIED` host builder).
    pub fn with_player_level(mut self, level: u32) -> Self {
        let clamped = level.clamp(1, 80);
        self.player_level = clamped;
        self.saved_skill_points_unspent = earned_points_for_level(clamped);
        self.sync_skill_runtime_profile();
        self
    }

    /// Host-tracked player experience points persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub const fn player_experience(&self) -> i64 {
        self.player_experience
    }

    /// Visited Fast Travel teleporter identifiers persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub fn visited_teleporters(&self) -> &[String] {
        &self.visited_teleporters
    }


    /// Attaches the interactive Sanctuary Fire Mission controller (lane SL3; **UNVERIFIED** host stand-in).
    pub fn with_sanctuary_mission(mut self, mission: SanctuaryFireMissionState) -> Self {
        self.sanctuary_mission = Some(mission);
        self.sanctuary_mission_synced_rev = 0;
        self
    }

    /// Attaches the interactive Sanctuary firing-range combatant state (lane SL3; **UNVERIFIED** host stand-in).
    pub fn with_sanctuary_range(mut self, range: SanctuaryRangeCombatState) -> Self {
        self.sanctuary_range = range;
        self
    }

    /// Attaches the standalone interactive FFYL / Second Wind / New-U respawn runtime (lane SL3; **UNVERIFIED**).
    pub fn with_host_down_runtime(mut self, runtime: HostPlayDownRuntime) -> Self {
        self.host_down = runtime;
        self
    }

    /// Configures the live respawn & voluntary Fast Travel timing mode (`ClassicBl2` vs `FastWarp`;
    /// Wave 2 Q4, AI-assisted (Antigravity / Gemini 4 Neon); `FastWarp` timings are **UNVERIFIED**).
    pub fn with_respawn_speed_mode(mut self, mode: RespawnSpeedMode) -> Self {
        self.host_down.set_speed_mode(mode);
        self
    }

    /// Returns the currently active respawn & Fast Travel timing mode (`ClassicBl2` vs `FastWarp`).
    pub fn respawn_speed_mode(&self) -> RespawnSpeedMode {
        self.host_down.speed_mode()
    }

    /// Read-only view of the interactive Sanctuary Fire Mission controller, if attached.
    pub fn sanctuary_mission(&self) -> Option<&SanctuaryFireMissionState> {
        self.sanctuary_mission.as_ref()
    }

    /// Read-only view of the interactive Sanctuary firing-range combat state.
    pub fn sanctuary_range(&self) -> &SanctuaryRangeCombatState {
        &self.sanctuary_range
    }

    /// Read-only view of the standalone interactive FFYL / Second Wind / New-U runtime.
    pub fn host_down(&self) -> &HostPlayDownRuntime {
        &self.host_down
    }

    /// Configures the horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> PlayWorld {
        if fov_deg.is_finite() {
            let clamped = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
            self.fov_deg = clamped;
            self.user_options.fov_deg = (clamped as f32).clamp(
                crate::pause_movie::HOST_OPTION_FOV_MIN_DEG,
                crate::pause_movie::HOST_OPTION_FOV_MAX_DEG,
            );
            self.pause_options_menu.set_options(self.user_options);
        }
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
    }

    /// Applies an exact `[x, y, z, pitch_deg, yaw_deg, roll_deg]` camera eye pose to this world
    /// (converting eye Z to pawn cylinder center Z via standing `BaseEyeHeight` and updating the
    /// active fly camera if enabled; Wave 7 W7-6 `--camera` / `--live-tune` teleport;
    /// **UNVERIFIED** host dev tooling).
    ///
    /// Returns `false` and leaves state unchanged if any component is non-finite.
    pub fn apply_camera_pose_deg(&mut self, pose_deg: [f32; 6]) -> bool {
        if !pose_deg.iter().all(|v| v.is_finite()) {
            return false;
        }
        let eye_height = self.standing_params.base_eye_height;
        let raw_rot = rotator_from_deg(pose_deg[3], pose_deg[4], pose_deg[5]);
        let pitch = raw_rot
            .pitch
            .clamp(self.standing_params.view_pitch_min, self.standing_params.view_pitch_max);
        let rot = Rotator::new(
            pitch,
            frame::normalize_axis(raw_rot.yaw),
            frame::normalize_axis(raw_rot.roll),
        );
        let loc = [
            f64::from(pose_deg[0]),
            f64::from(pose_deg[1]),
            f64::from(pose_deg[2]) - eye_height,
        ];
        self.mover = Mover::spawn(self.standing_params, loc, rot);
        self.mover.velocity = ZERO;
        self.mover.physics = Physics::Walking;
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        self.turn = (0, 0);
        self.stats.borrow_mut().end = self.mover.location;
        if self.fly.is_some() {
            self.fly = Some(FlyCamera::at([pose_deg[0], pose_deg[1], pose_deg[2]], rot));
        }
        true
    }

    /// Builder form of [`Self::apply_camera_pose_deg`] for exact `--camera` / `--camera-u16`
    /// launch poses (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub fn with_camera_pose_deg(mut self, pose_deg: [f32; 6]) -> PlayWorld {
        let _ = self.apply_camera_pose_deg(pose_deg);
        self
    }

    /// Seeds initial world pawn snapshots (useful for host-side tests without a live `GameplayWorld`; lane F2).
    pub fn with_pawn_snapshots(mut self, snapshots: Vec<WorldPawnSnapshot>) -> PlayWorld {
        self.last_pawn_snapshots = Some(snapshots);
        self
    }

    /// Attaches interactive doors discovered from the loaded scene (lane I1; UNVERIFIED host stand-in).
    pub fn with_doors(mut self, doors: DoorsState) -> PlayWorld {
        self.doors = doors;
        self
    }

    /// Read-only view of the interactive door controller.
    pub fn doors(&self) -> &DoorsState {
        &self.doors
    }

    /// Mutable access to the interactive door controller.
    pub fn doors_mut(&mut self) -> &mut DoorsState {
        &mut self.doors
    }

    /// Attaches interactive Sanctuary loot containers and 3D ground pickups (lane I2; UNVERIFIED host stand-in).
    pub fn with_loot(mut self, loot: LootWorldState) -> PlayWorld {
        self.loot = loot;
        self
    }

    /// Read-only view of the interactive loot container & pickup controller.
    pub fn loot(&self) -> &LootWorldState {
        &self.loot
    }

    /// Attaches a WD2 [`LootContainerRegistry`] for interactive chests, ammo crates, and lockers
    /// (lane WD-INT / WD2; **UNVERIFIED** host stand-in).
    pub fn with_loot_containers(mut self, containers: LootContainerRegistry) -> PlayWorld {
        self.loot_containers = containers;
        self
    }

    /// Read-only view of the WD2 interactive loot container registry (lane WD-INT / WD2).
    pub fn loot_containers(&self) -> &LootContainerRegistry {
        &self.loot_containers
    }

    /// Attaches a lightweight CPU-only cooked [`crate::loot_meshes::ContainerSocketPoseTable`] for
    /// tracking perched loot pickups across unfolding container trays (lane W6B-INT-WIRE-ALL;
    /// **UNVERIFIED**).
    pub fn with_container_socket_poses(
        mut self,
        poses: crate::loot_meshes::ContainerSocketPoseTable,
    ) -> PlayWorld {
        self.container_socket_poses = poses;
        self
    }

    /// Read-only view of the CPU-only cooked container socket pose table (lane W6B-INT-WIRE-ALL).
    pub fn container_socket_poses(&self) -> &crate::loot_meshes::ContainerSocketPoseTable {
        &self.container_socket_poses
    }

    /// Current player grenade count (lane WD-INT / WD1; **UNVERIFIED**).
    pub const fn grenade_count(&self) -> u32 {
        self.grenade_count
    }

    /// Maximum player grenade capacity (lane WD-INT / WD1; **UNVERIFIED**).
    pub const fn grenade_max(&self) -> u32 {
        self.grenade_max
    }

    /// Read-only view of live thrown grenades (lane WD-INT / WD1).
    pub fn grenade_pool(&self) -> &GrenadePool {
        &self.grenade_pool
    }

    /// Read-only view of the smooth Aim Down Sights controller (lane WD-INT / WD1).
    pub fn ads_state(&self) -> &AdsState {
        &self.ads_state
    }

    /// Marks whether native cooked `.upk` first-person arms clips are active so procedural
    /// `WeaponFeel` reload/equip dip offsets are suppressed and native reload clips stay visible
    /// (lane W5-INT / W5-2; **UNVERIFIED**).
    pub fn set_native_arms_active(&mut self, active: bool) {
        self.weapon_feel.set_native_arms_active(active);
    }

    /// Effective horizontal camera FOV in degrees after Outrunner turbo-boost chase FOV kick,
    /// ADS zoom (`evaluate_ads_viewmodel_lerp`), and sprint FOV interpolation (lane WD-INT / Wave 2;
    /// **UNVERIFIED** live).
    pub fn effective_fov_deg(&self) -> f32 {
        let base_fov = self.fov_deg as f32;
        if let Some(veh_fov) = self.vehicles.active_chase_fov_deg(base_fov) {
            return veh_fov.clamp(MIN_FOV_DEG as f32, MAX_FOV_DEG as f32);
        }
        if self.ads_state.blend > 1e-4 {
            let (w, h) = self.viewport;
            let aspect = if w > 0 && h > 0 {
                w as f32 / h.max(1) as f32
            } else {
                16.0 / 9.0
            };
            let lerp = crate::viewmodel::evaluate_ads_viewmodel_lerp(
                self.active_weapon_family(),
                self.ads_state.blend,
                base_fov,
                self.ads_state.zoom_fov_deg,
                aspect,
            );
            lerp.effective_fov_deg
        } else if self.sprint_blend > 1e-4 {
            (base_fov + self.sprint_blend * SPRINT_FOV_BOOST_DEG).clamp(MIN_FOV_DEG as f32, MAX_FOV_DEG as f32)
        } else {
            base_fov
        }
    }

    /// True while the player pawn is actively sprinting (`Shift` + forward movement; **UNVERIFIED** live).
    pub fn is_sprinting(&self) -> bool {
        self.sprint_active
    }

    /// Read-only view of the first-person melee strike state machine (lane WD-INT / WD1).
    pub fn melee_state(&self) -> &MeleeState {
        &self.melee_state
    }

    /// Read-only view of the 6-Vault-Hunter action skill runtime (lane WD-INT / WD5).
    pub fn action_skill(&self) -> &ActionSkillRuntime {
        &self.action_skill
    }

    /// Read-only view of the live aggregated non-weapon gear combat stats (lane WD-INT / WD6).
    pub fn equipped_gear_stats(&self) -> &EquippedGearCombatStats {
        &self.equipped_gear_stats
    }

    /// Read-only view of the toggleable Badass Rank combat profile (lane WD-INT / WD6).
    pub fn badass_rank(&self) -> &BadassRankProfile {
        &self.badass_rank
    }

    /// Configures the account-wide Badass Rank combat profile and recomputes live gear stats
    /// (lane WD-INT / WD6; **UNVERIFIED** host stand-in).
    pub fn with_badass_rank(mut self, profile: BadassRankProfile) -> PlayWorld {
        self.badass_rank = profile;
        self.recompute_equipped_gear_stats(true);
        self
    }

    /// Replaces the Badass Rank combat profile at runtime and recomputes live gear stats.
    pub fn set_badass_rank(&mut self, profile: BadassRankProfile) {
        self.badass_rank = profile;
        self.recompute_equipped_gear_stats(true);
    }

    /// Currently selected Vault Hunter class (`Siren` / Maya by default; lane WD-INT).
    pub const fn selected_vault_hunter(&self) -> VaultHunterClass {
        self.front_end_menu.selected_class
    }

    /// Switches the active Vault Hunter class, resetting the action skill runtime to the matching
    /// class skill and notifying `PlayDrawer` / `WindowedUiLayer` to refresh the Skills tab when
    /// installed class packages exist (lane WD-INT / WD4 / WD5 / WD7; **UNVERIFIED** host stand-in).
    pub fn select_vault_hunter(&mut self, class: VaultHunterClass) {
        self.front_end_menu.selected_class = class;
        let kind = vault_hunter_to_action_skill(class);
        if self.action_skill.kind != kind {
            self.action_skill = ActionSkillRuntime::new(kind);
            self.gunzerk_ammo_accum = 0.0;
        }
        self.sync_skill_runtime_profile();
        self.sync_active_weapon_skill_modifiers();
        self.sync_fleet_move_speed();
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_selected_vault_hunter(vault_hunter_to_asset_id(class));
        }
        self.front_end_menu.status_hint = Some(format!(
            "Selected {} ({} - {})",
            class.display_name(),
            class.class_title(),
            class.action_skill_name(),
        ));
    }

    /// Attaches interactive Sanctuary vending machines (lane I2; UNVERIFIED host stand-in).
    pub fn with_vendors(mut self, vendors: VendorsState) -> PlayWorld {
        self.vendors = vendors;
        self
    }

    /// Read-only view of the interactive vending machine controller.
    pub fn vendors(&self) -> &VendorsState {
        &self.vendors
    }

    /// Overrides the starting `$` wallet balance (default [`DEFAULT_STARTING_MONEY`] = `$250`).
    pub fn with_money(mut self, money: u32) -> PlayWorld {
        self.player_money = money;
        self
    }

    /// Current `$` Credits wallet balance.
    pub fn player_money(&self) -> u32 {
        self.player_money
    }

    /// Applies a per-chapter [`CampaignStartProfile`] (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
    /// or `Sanctuary_P`) to player level, skill points, melee scaling, grenades, currencies,
    /// health, shield, and HUD vitals so HUD display matches the map's rolled weapon level &
    /// profile (including `Sanctuary_P`'s Lv 8 / 213 HP sandbox profile). Bare [`PlayWorld::new`]
    /// callers (`--slice-gate`, `--walk`, and synthetic tests that do not apply a campaign
    /// profile) remain 100% untouched (lanes PARITY-WIRE / PERF-4, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn apply_campaign_start_profile(&mut self, profile: &CampaignStartProfile) {
        self.campaign_start_profile = Some(profile.clone());

        let level = profile.level.clamp(1, 80);
        self.player_level = level;
        self.saved_skill_points_unspent = profile.starting_skill_points();
        self.melee_state = MeleeState::new(level as u8);

        self.grenade_count = profile.starting_grenades;
        self.grenade_max = profile.starting_grenades;
        let g_i32 = i32::try_from(profile.starting_grenades).unwrap_or(0);
        self.inventory.set_grenades(g_i32, g_i32);

        self.player_money = profile.starting_money;
        self.player_eridium = profile.starting_eridium;

        let max_hp = if profile.max_health.is_finite() && profile.max_health > 0.0 {
            profile.max_health
        } else {
            crate::loadout::bl2_player_max_health_for_level(level)
        };
        self.host_max_health = max_hp;
        self.host_health = max_hp;
        self.host_heal_bonus = 0.0;

        if !profile.equip_starter_shield
            && self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_none()
        {
            self.last_equipped_shield_id = None;
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            self.sync_equipped_shield_base_stats(true);
            self.recompute_equipped_gear_stats(true);
        }

        if let Some(director) = self.world_encounters.as_mut() {
            director.set_enemy_level(level);
        }
        // Pre-roll the Chapter 1 starter pistol at startup when `cooked_dir` is already attached and
        // no pre-rolled slot was supplied yet so looting `Ep1_WeaponLocker` never hitches synchronously.
        if profile.starts_unarmed
            && self.pre_rolled_starter_pistol.is_none()
            && let Some(cooked) = self.cooked_dir.as_deref()
            && let Ok(slot) = crate::loadout::roll_bl2_starter_pistol(
                cooked,
                level,
                crate::loadout::DEFAULT_LOADOUT_SEED,
            )
        {
            let mut single = PlayLoadout::new(vec![slot]);
            populate_loadout_firing_profiles(
                &mut single,
                cooked,
                crate::loadout::WeaponRegistryScope::BaseStartupOnly,
                None,
            );
            self.pre_rolled_starter_pistol = single.slots.into_iter().next();
        }
        self.sync_skill_runtime_profile();
        if let Some(mut hud) = self.last_hud.take() {
            self.apply_campaign_vitals_to_hud(&mut hud);
            self.last_hud = Some(hud);
        }
    }

    /// Builder wrapper around [`Self::apply_campaign_start_profile`] (lanes PARITY-WIRE / PERF-4,
    /// **UNVERIFIED**).
    pub fn with_campaign_start_profile(mut self, profile: &CampaignStartProfile) -> PlayWorld {
        self.apply_campaign_start_profile(profile);
        self
    }

    /// Active [`CampaignStartProfile`], if one was applied (`None` on bare `PlayWorld::new`).
    pub fn campaign_start_profile(&self) -> Option<&CampaignStartProfile> {
        self.campaign_start_profile.as_ref()
    }

    /// Synchronizes authoritative campaign-profile host vitals & player level onto `hud` when a
    /// [`CampaignStartProfile`] is active (complete no-op on bare `PlayWorld::new` / `--slice-gate`).
    fn apply_campaign_vitals_to_hud(&self, hud: &mut HudSnapshot) {
        if self.campaign_start_profile.is_none() {
            return;
        }
        hud.health = Some(self.host_health);
        hud.max_health = Some(self.host_max_health);
        hud.shield = Some(self.host_shield);
        hud.max_shield = Some(self.host_max_shield);
        hud.exp_level = Some(i32::try_from(self.player_level.clamp(1, 80)).unwrap_or(1));
        if let Some(ammo) = self.gun.ammo() {
            hud.ammo_in_clip = Some(ammo.in_clip);
            hud.ammo_clip_size = Some(ammo.clip_size);
            hud.ammo_total = ammo.total_ammo;
        }
        hud.reloading = self.gun.is_reloading();
    }

    /// Builds a one-off initial [`InventoryOverlayView`] matching [`PlayWorld::step`]'s starting loadout,
    /// wallet, eridium, and ammo pools so `PlayDrawer`'s idle pre-warm can warm `StatusMenu.swf` before
    /// the player ever presses `Tab`/`I` with zero diff on first open (lane T1-WIRE).
    pub fn build_prewarm_inventory_view(&self) -> Option<InventoryOverlayView> {
        let mut inv = self.inventory.clone();
        let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
        let _ = inv.open(active_slot);
        inv.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )
    }

    pub fn with_inventory(mut self, inventory: InventoryState) -> PlayWorld {
        self.inventory = inventory;
        if self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_none() {
            self.last_equipped_shield_id = None;
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            self.sync_equipped_shield_base_stats(true);
        }
        self.recompute_equipped_gear_stats(true);
        self
    }

    /// Read-only view of Maya's inventory and backpack state.
    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
    }

    /// Mutable access to Maya's interactive inventory state.
    pub fn inventory_mut(&mut self) -> &mut InventoryState {
        &mut self.inventory
    }

    /// Currently active `UI_StatusMenu` tab (`Inventory` by default; lane A6, **UNVERIFIED**).
    pub const fn active_status_tab(&self) -> StatusMenuTab {
        self.active_status_tab
    }

    /// Ordered [`StatusMenuAction`] commands emitted during the most recent simulation frame (lane A6).
    pub fn last_status_menu_actions(&self) -> &[StatusMenuAction] {
        &self.last_status_menu_actions
    }

    /// Overrides the starting Eridium balance (default [`DEFAULT_STARTING_ERIDIUM`] = `8`).
    pub fn with_eridium(mut self, eridium: u32) -> PlayWorld {
        self.player_eridium = eridium;
        self
    }

    /// Current Eridium balance.
    pub fn player_eridium(&self) -> u32 {
        self.player_eridium
    }

    /// Overrides host-tracked player health / max health (useful for testing Health Vial / Dr. Zed healing).
    pub fn with_host_health(mut self, health: f32, max_health: f32) -> PlayWorld {
        if max_health.is_finite() && max_health > 0.0 {
            self.host_max_health = max_health;
            self.host_health = if health.is_finite() {
                health.clamp(0.0, max_health)
            } else {
                max_health
            };
        }
        self
    }

    /// Current host-tracked player health.
    pub fn host_health(&self) -> f32 {
        self.host_health
    }

    /// Overrides host-tracked player shield pool & recharge parameters (useful for Ward / Fleet tests; **UNVERIFIED**).
    pub fn with_host_shield(
        mut self,
        shield: f32,
        max_shield: f32,
        recharge_delay: f32,
        recharge_rate: f32,
    ) -> PlayWorld {
        if max_shield.is_finite() && max_shield > 0.0 {
            self.host_base_max_shield = max_shield;
            let eff_max = (max_shield * self.live_skill_mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = eff_max;
            self.host_shield = if shield.is_finite() {
                shield.clamp(0.0, eff_max)
            } else {
                eff_max
            };
        }
        if recharge_delay.is_finite() && recharge_delay > 0.0 {
            self.host_base_shield_delay = recharge_delay;
            self.host_shield_recharge_delay =
                (recharge_delay * self.live_skill_mods.shield_recharge_delay_multiplier()).max(0.1);
        }
        if recharge_rate.is_finite() && recharge_rate > 0.0 {
            self.host_base_shield_rate = recharge_rate;
            self.host_shield_recharge_rate =
                (recharge_rate * self.live_skill_mods.shield_recharge_rate_multiplier()).max(1.0);
        }
        self
    }

    /// Current host-tracked player shield charge.
    pub fn host_shield(&self) -> f32 {
        self.host_shield
    }

    /// Current host-tracked player maximum shield capacity (after live skill multipliers).
    pub fn host_max_shield(&self) -> f32 {
        self.host_max_shield
    }

    /// Current host-tracked player shield recharge delay in seconds (after live skill multipliers).
    pub fn host_shield_recharge_delay(&self) -> f32 {
        self.host_shield_recharge_delay
    }

    /// Current host-tracked player shield recharge rate per second (after live skill multipliers).
    pub fn host_shield_recharge_rate(&self) -> f32 {
        self.host_shield_recharge_rate
    }

    /// Applies host-side shield damage and resets the shield recharge delay timer (**UNVERIFIED** host stand-in).
    pub fn damage_host_shield(&mut self, amount: f32) {
        if amount.is_finite() && amount > 0.0 {
            let prev = self.host_shield;
            self.host_shield = (self.host_shield - amount).max(0.0);
            self.host_shield_delay_timer = self.host_shield_recharge_delay;
            self.on_player_shield_damaged(prev);
        }
    }

    /// Recomputes live aggregated gear combat stats (Shield, Grenade Mod, Class Mod, Relic + Badass Rank)
    /// from `self.inventory.equipped_gear` (lane WD-INT / WD6; **UNVERIFIED** host stand-in).
    fn recompute_equipped_gear_stats(&mut self, preserve_shield_ratio: bool) {
        let stats = EquippedGearCombatStats::from_equipped_cards(&self.inventory.equipped_gear)
            .with_badass_rank(&self.badass_rank);
        let has_grenade_mod =
            self.inventory.equipped_gear[GearSlotKind::GrenadeMod.index()].is_some();
        let base_grenades = match self.campaign_start_profile.as_ref() {
            Some(p) if !p.is_sanctuary_sandbox && !p.equip_starter_grenade_mod && !has_grenade_mod => {
                p.starting_grenades
            }
            _ => crate::hud_movie::PLAY_FALLBACK_GRENADES,
        };
        let next_max_grenades = if base_grenades == 0 && stats.grenade.max_grenades_bonus == 0 {
            0
        } else {
            base_grenades
                .saturating_add(u32::from(stats.grenade.max_grenades_bonus))
                .clamp(1, 30)
        };
        let prev_max_grenades = self.grenade_max;
        self.grenade_max = next_max_grenades;
        if next_max_grenades > prev_max_grenades && self.grenade_count == prev_max_grenades {
            self.grenade_count = next_max_grenades;
        } else {
            self.grenade_count = self.grenade_count.min(self.grenade_max);
        }
        self.inventory.set_grenades(
            i32::try_from(self.grenade_count).unwrap_or(0),
            i32::try_from(self.grenade_max).unwrap_or(0),
        );

        let has_equipped_shield =
            self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_some();
        if has_equipped_shield && stats.shield.capacity > 0.0 {
            let prev_max = self.host_max_shield;
            let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
                (self.host_shield / prev_max).clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.host_base_max_shield = stats.shield.capacity;
            if stats.shield.recharge_delay_s > 0.0 {
                self.host_base_shield_delay = stats.shield.recharge_delay_s;
            }
            if stats.shield.recharge_rate > 0.0 {
                self.host_base_shield_rate = stats.shield.recharge_rate;
            }
            if preserve_shield_ratio {
                let next_max = (self.host_base_max_shield
                    * self.live_skill_mods.shield_capacity_multiplier())
                .max(1.0);
                self.host_max_shield = next_max;
                self.host_shield = (next_max * ratio).clamp(0.0, next_max);
                self.host_shield_recharge_delay = (self.host_base_shield_delay
                    * self.live_skill_mods.shield_recharge_delay_multiplier())
                .max(0.1);
                self.host_shield_recharge_rate = (self.host_base_shield_rate
                    * self.live_skill_mods.shield_recharge_rate_multiplier())
                .max(1.0);
            }
        } else if !has_equipped_shield
            && self
                .campaign_start_profile
                .as_ref()
                .is_some_and(|p| !p.equip_starter_shield)
        {
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        }
        self.equipped_gear_stats = stats;
        self.sync_fleet_move_speed();
    }

    /// Triggers reticle hitmarker confirmation and plays the matching hitmarker Wwise cue
    /// (lane WD-INT / WD3 / WD8; **UNVERIFIED** host stand-in).
    fn trigger_hitmarker(&mut self, is_crit: bool, is_kill: bool, element_rgb: Option<[f32; 3]>) {
        let prev_kill = self
            .hitmarker
            .as_ref()
            .is_some_and(|(hm, rem)| *rem > 0.0 && hm.is_kill);
        let prev_crit = self
            .hitmarker
            .as_ref()
            .is_some_and(|(hm, rem)| *rem > 0.0 && hm.is_crit);
        self.hitmarker = Some((
            HitmarkerOverlayState {
                alpha: 1.0,
                is_crit: is_crit || prev_crit,
                is_kill: is_kill || prev_kill,
                element_rgb,
            },
            HITMARKER_DURATION_S,
        ));
        if is_crit {
            self.push_audio_cue(PlayAudioCue::HitmarkerCrit);
        } else {
            self.push_audio_cue(PlayAudioCue::HitmarkerNormal);
        }
    }

    /// Pushes a directional incoming-damage arc around the center reticle ring computed from the
    /// attacker's world position relative to the player's position and yaw (lane WD-INT / WD3; **UNVERIFIED**).
    fn push_directional_damage_arc(&mut self, attacker_pos: [f64; 3], is_shield_hit: bool) {
        if !attacker_pos.iter().all(|c| c.is_finite())
            || !self.mover.location.iter().all(|c| c.is_finite())
        {
            return;
        }
        let dx = attacker_pos[0] - self.mover.location[0];
        let dy = attacker_pos[1] - self.mover.location[1];
        let yaw_rad = f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0;
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let rel_fwd = dx * fwd_x + dy * fwd_y;
        let rel_right = dx * right_x + dy * right_y;
        let relative_yaw_rad = if (rel_fwd * rel_fwd + rel_right * rel_right) > 1e-6 {
            atan2_f64(rel_right, rel_fwd) as f32
        } else {
            0.0
        };
        if !relative_yaw_rad.is_finite() {
            return;
        }
        if self.directional_damage_arcs.len() >= 8 {
            self.directional_damage_arcs.remove(0);
        }
        self.directional_damage_arcs.push((
            DirectionalDamageArc {
                relative_yaw_rad,
                alpha: 1.0,
                is_shield_hit,
            },
            DIRECTIONAL_DAMAGE_DURATION_S,
        ));
    }

    /// Awards XP, emits a floating `+XP` popup, and triggers a celebratory `"LEVEL UP!"` banner +
    /// skill point + full heal when crossing a level threshold (lane WD-INT / WD3; **UNVERIFIED**).
    fn award_player_xp(&mut self, xp: u32) {
        self.award_player_xp_with_popup(xp, true);
    }

    /// Awards XP with explicit control over floating `p1.xp` kill popups: combat kills pass
    /// `emit_floating_popup = true`, while plot mission turn-ins pass `false` (`ORACLE-LIVE-2`
    /// `hud_bootup_truth.json` / `mission_turnin_truth.json`: plot turn-in XP flashes `p1.xpbar`
    /// without spawning a floating kill `+XP` popup).
    fn award_player_xp_with_popup(&mut self, xp: u32, emit_floating_popup: bool) {
        if xp == 0 {
            return;
        }
        self.player_experience = self.player_experience.saturating_add(i64::from(xp));
        if emit_floating_popup {
            if self.xp_popups.len() >= 6 {
                self.xp_popups.remove(0);
            }
            self.xp_popups.push(XpPopupEntry {
                xp_amount: xp,
                age_s: 0.0,
                max_age_s: XP_POPUP_DURATION_S,
            });
        }
        self.push_audio_cue(PlayAudioCue::XpGain);
        let mut leveled_up = false;
        while self.player_level < MAX_LEVEL {
            let need = xp_required_for_next_level(self.player_level);
            if self.player_experience >= need {
                self.player_experience -= need;
                self.player_level = self.player_level.saturating_add(1).min(MAX_LEVEL);
                self.saved_skill_points_unspent = self.saved_skill_points_unspent.saturating_add(1);
                self.level_up_count = self.level_up_count.saturating_add(1);
                leveled_up = true;
            } else {
                break;
            }
        }
        if let Some(mission) = self.sanctuary_mission.as_mut() {
            let need = xp_required_for_next_level(self.player_level).max(1);
            let pct = ((self.player_experience.max(0) * 100) / need).clamp(0, 99) as u8;
            mission.set_player_progression(self.player_level, pct);
        }
        if leveled_up {
            self.melee_state
                .set_player_level(self.player_level.clamp(1, 80) as u8);
            if self.campaign_start_profile.is_some() {
                self.host_max_health =
                    crate::loadout::bl2_player_max_health_for_level(self.player_level);
            }
            self.host_health = self.host_max_health;
            self.host_shield = self.host_max_shield;
            self.level_up_banner = Some((
                LevelUpBannerState {
                    new_level: self.player_level.clamp(1, 80) as u8,
                    alpha: 1.0,
                    skill_point_awarded: true,
                },
                LEVEL_UP_BANNER_DURATION_S,
            ));
            self.push_audio_cue(PlayAudioCue::LevelUp);
            self.set_status_toast(format!("LEVEL UP! LV {}", self.player_level));
        }
    }

    /// Evaluates shield-break rising edge (`prev_shield > 0.0 && host_shield <= 0.0`), pulsing HUD
    /// `p1.shielddown` and triggering any equipped Nova Shield burst (lane WD-INT / WD6 / WD7; **UNVERIFIED**).
    fn on_player_shield_damaged(&mut self, prev_shield: f32) {
        if !(prev_shield.is_finite() && prev_shield > 0.0 && self.host_shield <= 0.0) {
            return;
        }
        self.shield_breaking_pulse = true;
        let nova = eval_shield_break_nova(prev_shield, self.host_shield, &self.equipped_gear_stats.shield)
            .map(|(dmg, rad, elem)| (dmg, rad, elem.to_string()));
        if let Some((nova_dmg, nova_rad, elem_name)) = nova {
            let center = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let vfx_elem = element_name_to_vfx(&elem_name);
            let range_elem = vfx_element_to_range(vfx_elem);
            self.pending_elemental_bursts.push((center, vfx_elem, nova_rad));
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);

            let targets: Vec<(String, [f64; 3])> = self
                .sanctuary_range
                .combatants()
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.id.clone(), c.location))
                .collect();
            let rad_sq = f64::from(nova_rad) * f64::from(nova_rad);
            let mut hit_any = false;
            let mut killed_any = false;
            for (id, loc) in targets {
                let dx = loc[0] - self.mover.location[0];
                let dy = loc[1] - self.mover.location[1];
                let dz = loc[2] - self.mover.location[2];
                if dx * dx + dy * dy + dz * dz <= rad_sq
                    && let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        &id,
                        f64::from(nova_dmg),
                        range_elem,
                        false,
                        f64::from(nova_dmg) * 0.25,
                        0.45,
                        Some(loc),
                    )
                {
                    self.record_damaged_range_enemy(&id, dmg_ev.killed);
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
                    if !dmg_ev.killed {
                        let _ = self.sanctuary_range.notify_enemy_hit_stagger(&id, 0.35);
                    }
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
            }
            if hit_any {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                self.trigger_hitmarker(false, killed_any, Some(range_elem.color_rgb()));
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            // Also apply Shield Break Nova to live `WorldEncounterDirector` enemies (lane PHASE-BC-LIVE-WIRE; UNVERIFIED).
            let world_elem = match vfx_elem {
                VfxElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
                VfxElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
                VfxElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
                VfxElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
                VfxElement::Kinetic | VfxElement::Explosive => None,
            };
            self.damage_enemies_in_radius(
                self.mover.location,
                f64::from(nova_rad),
                nova_dmg,
                world_elem,
            );
        }
    }

    /// Builds a [`GrenadeSpec`] from equipped Grenade Mod + Badass Rank and throws it via [`GrenadePool`]
    /// (lane WD-INT / WD1 / WD6; **UNVERIFIED** host stand-in).
    fn throw_active_grenade(&mut self) -> bool {
        if self.grenade_count == 0 {
            return false;
        }
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let origin = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let dir = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        let floor_z = (self.mover.location[2] - self.mover.params.shape.half_height()) as f32;
        self.grenade_pool.set_floor_z(floor_z);

        let g = &self.equipped_gear_stats.grenade;
        let lv = self.player_level.clamp(1, 80);
        let mut lv_scale = 1.0_f64;
        for _ in 1..lv {
            lv_scale *= 1.13;
        }
        let base_damage = if g.damage.is_finite() && g.damage > 0.0 {
            // `equipped_gear_stats.grenade.damage` already folds in BadassStat::GrenadeDamage.
            g.damage
        } else {
            let bar_mult = 1.0 + self.badass_rank.effective_bonus_fraction(BadassStat::GrenadeDamage);
            (120.0 * lv_scale) as f32 * bar_mult
        };
        let spec = GrenadeSpec {
            damage: base_damage,
            blast_radius_uu: g.blast_radius_uu,
            fuse_time_s: g.fuse_time_s,
            element: element_name_to_vfx(&g.element_name),
            delivery: grenade_delivery_from_tag(&g.delivery_tag),
            child_count: 4,
        }
        .sanitized();

        let mod_hint = self
            .inventory
            .equipped_gear[GearSlotKind::GrenadeMod.index()]
            .as_ref()
            .map(|item| format!("{} {}", item.title, g.delivery_tag))
            .unwrap_or_else(|| g.delivery_tag.clone());
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let thrown = self.grenade_pool.throw_mod_with_trace(
            origin,
            dir,
            &mod_hint,
            spec,
            |from, to| {
                let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                let tr = world.trace(&RAY_SHAPE, start, end);
                if tr.blocked() && !tr.start_solid {
                    Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ))
                } else {
                    None
                }
            },
        );
        if thrown.is_some() {
            self.grenade_count = self.grenade_count.saturating_sub(1);
            self.grenade_throw_timer_s = GRENADE_THROW_ANIM_DURATION_S;
            self.push_audio_cue(PlayAudioCue::GrenadeThrow);
            true
        } else {
            false
        }
    }

    /// Steps live ballistic grenades, emitting bounce/explosion audio, elemental bursts, AoE damage,
    /// hitmarkers, and kill XP (lane WD-INT / WD1 / WD3 / WD8; **UNVERIFIED** host stand-in).
    fn step_grenades(&mut self, dt: f32) {
        if self.grenade_throw_timer_s > 0.0 {
            self.grenade_throw_timer_s = (self.grenade_throw_timer_s - dt).max(0.0);
        }
        if self.grenade_pool.is_empty() {
            return;
        }
        let prev_bounces: u32 = self
            .grenade_pool
            .active()
            .iter()
            .map(|g| u32::from(g.bounce_count))
            .sum();
        let mut enemy_positions: Vec<[f32; 3]> = self
            .sanctuary_range
            .combatants()
            .iter()
            .filter(|c| c.alive)
            .map(|c| [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32])
            .collect();
        if let Some(director) = self.world_encounters.as_ref() {
            for e in director.enemies().values() {
                if e.is_alive() && e.location.iter().all(|c| c.is_finite()) {
                    enemy_positions.push([e.location[0] as f32, e.location[1] as f32, e.location[2] as f32]);
                }
            }
        }
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let report = self
            .grenade_pool
            .step_with_signals(dt, &enemy_positions, |from, to| {
                let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                let tr = world.trace(&RAY_SHAPE, start, end);
                if tr.blocked() && !tr.start_solid {
                    Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ))
                } else {
                    None
                }
            });
        let detonations = report.detonations;
        let next_bounces: u32 = self
            .grenade_pool
            .active()
            .iter()
            .map(|g| u32::from(g.bounce_count))
            .sum();
        if next_bounces > prev_bounces {
            self.push_audio_cue(PlayAudioCue::GrenadeBounce);
        }
        for det in detonations {
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
            self.pending_elemental_bursts
                .push((det.pos, det.element, det.blast_radius_uu));
            let range_elem = vfx_element_to_range(det.element);
            let status_chance = if matches!(
                range_elem,
                RangeDamageElement::Fire
                    | RangeDamageElement::Shock
                    | RangeDamageElement::Corrosive
                    | RangeDamageElement::Slag
            ) {
                0.45
            } else {
                0.0
            };
            let targets: Vec<(String, [f64; 3])> = self
                .sanctuary_range
                .combatants()
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.id.clone(), c.location))
                .collect();
            let mut hit_any = false;
            let mut killed_any = false;
            for (id, loc) in targets {
                let target_f32 = [loc[0] as f32, loc[1] as f32, loc[2] as f32];
                let dmg = grenade_aoe_damage(&det, target_f32);
                if dmg > 0.0
                    && let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        &id,
                        f64::from(dmg),
                        range_elem,
                        false,
                        f64::from(dmg) * 0.25,
                        status_chance,
                        Some(loc),
                    )
                {
                    self.record_damaged_range_enemy(&id, dmg_ev.killed);
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
                    if !dmg_ev.killed {
                        let _ = self.sanctuary_range.notify_enemy_hit_stagger(&id, 0.35);
                    }
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
            }
            if hit_any {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                self.trigger_hitmarker(false, killed_any, Some(range_elem.color_rgb()));
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            // Also apply grenade AoE detonation to live `WorldEncounterDirector` enemies (lane PHASE-BC-LIVE-WIRE; UNVERIFIED).
            let world_targets: Vec<(u64, [f64; 3])> = self
                .world_encounters
                .as_ref()
                .map(|d| {
                    d.enemies()
                        .iter()
                        .filter_map(|(&id, e)| e.is_alive().then_some((id, e.location)))
                        .collect()
                })
                .unwrap_or_default();
            let world_elem = match det.element {
                VfxElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
                VfxElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
                VfxElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
                VfxElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
                VfxElement::Kinetic | VfxElement::Explosive => None,
            };
            for (eid, loc) in world_targets {
                let target_f32 = [loc[0] as f32, loc[1] as f32, loc[2] as f32];
                let dmg = grenade_aoe_damage(&det, target_f32);
                if dmg > 0.0 {
                    let _ = self.damage_world_enemy(
                        eid,
                        dmg,
                        world_elem,
                        false,
                        dmg * 0.25,
                        3.0,
                        Some(loc),
                    );
                }
            }
        }
        // Handle WB-3 grenade mod archetype signals: Bouncing Betty pop cue, Singularity pull VFX,
        // and Transfusion heal orbs (`report.detonations` above already handles pulse/nova AoE
        // damage and primary burst VFX without double-applying; UNVERIFIED host stand-in).
        for _pulse in &report.bouncing_betty_pulses {
            self.push_audio_cue(PlayAudioCue::GrenadeBounce);
        }
        for pull in &report.singularity_pulls {
            let pulled_positions: Vec<[f32; 3]> = pull
                .target_impulses
                .iter()
                .filter_map(|imp| enemy_positions.get(imp.target_index).copied())
                .collect();
            self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                center: pull.origin,
                pull_radius_uu: pull.pull_radius_uu,
                pulled_positions,
            });
        }
        let player_eye = self.mover.eye();
        let player_pos_f32 = [player_eye[0] as f32, player_eye[1] as f32, player_eye[2] as f32];
        for trans in &report.transfusion_spawns {
            let r_sq = trans.blast_radius_uu.max(1.0) * trans.blast_radius_uu.max(1.0);
            let hit_enemy = enemy_positions.iter().any(|p| {
                let dx = p[0] - trans.origin[0];
                let dy = p[1] - trans.origin[1];
                let dz = p[2] - trans.origin[2];
                dx * dx + dy * dy + dz * dz <= r_sq
            });
            if hit_enemy {
                let heal = trans.heal_per_orb.max(0.0) * f32::from(trans.orb_count.max(1));
                self.heal_host_player(heal);
                self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                    origin: trans.origin,
                    target: player_pos_f32,
                    orb_count: usize::from(trans.orb_count.max(1)),
                });
            }
        }
    }

    /// Triggers a first-person melee strike (`V`) incorporating level scaling, equipped gear / BAR melee
    /// bonus, Roid shield depleted bonus, and Decepti0n / Buzz Axe Rampage multipliers (lane WD-INT / WD1 / WD5 / WD6; **UNVERIFIED**).
    fn trigger_melee_strike(&mut self) -> bool {
        // `equipped_gear_stats.melee_damage_bonus` already folds in BadassStat::MeleeDamage.
        let skill_melee_mult = self.equipped_gear_stats.melee_damage_bonus;
        let bladed_bonus = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map_or(0.0, |slot| {
                let t = slot.display_name.to_ascii_lowercase();
                if t.contains("bayonet") || t.contains("bladed") || t.contains("rapier") || t.contains("law") {
                    0.50
                } else {
                    0.0
                }
            });
        let level = self.player_level.clamp(1, 80) as u8;
        if self.melee_state.trigger_at_level(level, skill_melee_mult, bladed_bonus) {
            self.pending_melee_roid_bonus =
                eval_roid_melee_bonus(self.host_shield, &self.equipped_gear_stats.shield);
            self.push_audio_cue(PlayAudioCue::MeleeSwing);
            true
        } else {
            false
        }
    }

    /// Steps [`MeleeState`] and resolves front-cone melee impact (`<= 185 UU`) with Roid + Decepti0n /
    /// Buzz Axe multipliers, stagger, audio, floating damage, and hitmarker (lane WD-INT / WD1; **UNVERIFIED**).
    fn step_melee(&mut self, dt: f32) {
        let Some(strike) = self.melee_state.step(dt) else {
            return;
        };
        let roid_bonus = std::mem::take(&mut self.pending_melee_roid_bonus);
        let was_stealth = self.skill_runtime.is_cloaked() || self.action_skill.stealth_active();
        let action_melee_mult = if was_stealth {
            let m = if self.skill_runtime.is_cloaked() {
                let (_, melee_mult) = self.skill_runtime.break_cloak_bonus();
                let mut dummy = ProjectileVisualFrame::default();
                let evs = self.skill_runtime.on_player_attack();
                self.process_skill_runtime_events(evs, &mut dummy);
                let _ = self.action_skill.break_deception_on_attack();
                melee_mult
            } else {
                self.action_skill.break_deception_on_attack().1
            };
            m
        } else {
            self.skill_runtime
                .live_melee_multiplier()
                .max(self.action_skill.melee_damage_multiplier())
        };
        let total_damage = ((strike.damage + roid_bonus) * action_melee_mult).max(1.0);

        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let max_range = f64::from(strike.range_uu);

        let mut best: Option<(String, [f64; 3], f64)> = None;
        for c in self.sanctuary_range.combatants() {
            if !c.alive || !c.location.iter().all(|v| v.is_finite()) {
                continue;
            }
            let target_pt = [c.location[0], c.location[1], c.location[2] + 32.0];
            let dx = target_pt[0] - eye[0];
            let dy = target_pt[1] - eye[1];
            let dz = target_pt[2] - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > max_range {
                continue;
            }
            let dot = if dist <= 1e-4 {
                1.0
            } else {
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
            };
            if dot < MELEE_AIM_CONE_MIN_DOT {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                best = Some((c.id.clone(), target_pt, dist));
            }
        }

        if let Some((target_id, hit_pt, _)) = best {
            let crit_zone = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.id == target_id)
                .is_some_and(|c| {
                    let half_h = if c.capsule_half_height_uu.is_finite() && c.capsule_half_height_uu > 0.0 {
                        c.capsule_half_height_uu
                    } else {
                        82.0
                    };
                    let enemy_pos = [
                        c.location[0] as f32,
                        c.location[1] as f32,
                        (c.location[2] - half_h) as f32,
                    ];
                    let enemy_height = (2.0 * half_h) as f32;
                    let hit_f = [hit_pt[0] as f32, hit_pt[1] as f32, hit_pt[2] as f32];
                    is_crit_hit_position(enemy_pos, enemy_height, hit_f)
                });
            let is_melee_crit = was_stealth || crit_zone;
            // When `strike.stagger` is set without an actual critical hit, apply non-crit damage
            // and trigger `notify_enemy_hit_stagger` directly so melee stagger animates without
            // falsely marking body melee hits as critical (lane WFG-INT / WF6; UNVERIFIED).
            let (raw_arg, crit_arg) = (f64::from(total_damage), is_melee_crit);
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &target_id,
                raw_arg,
                RangeDamageElement::Kinetic,
                crit_arg,
                0.0,
                0.0,
                Some(hit_pt),
            ) {
                self.record_damaged_range_enemy(&target_id, dmg_ev.killed);
                if strike.stagger && !dmg_ev.killed {
                    let _ = self.sanctuary_range.notify_enemy_hit_stagger(&target_id, 0.45);
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                self.push_audio_cue(PlayAudioCue::MeleeImpact);
                self.trigger_hitmarker(is_melee_crit, dmg_ev.killed, None);
                if dmg_ev.killed && self.skill_runtime.is_melee_rampage() {
                    let mut dummy = ProjectileVisualFrame::default();
                    let evs = self.skill_runtime.on_melee_kill();
                    self.process_skill_runtime_events(evs, &mut dummy);
                }
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            return;
        }
        // Check `WorldEncounterDirector` enemies inside melee cone when no Sanctuary range target was hit.
        let mut best_world: Option<(u64, [f64; 3], f64)> = None;
        if let Some(director) = self.world_encounters.as_ref() {
            for (&eid, e) in director.enemies() {
                if !e.is_alive() || !e.location.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let target_pt = [e.location[0], e.location[1], e.location[2] + 32.0];
                let dx = target_pt[0] - eye[0];
                let dy = target_pt[1] - eye[1];
                let dz = target_pt[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if !dist.is_finite() || dist > max_range {
                    continue;
                }
                let dot = if dist <= 1e-4 {
                    1.0
                } else {
                    (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
                };
                if dot < MELEE_AIM_CONE_MIN_DOT {
                    continue;
                }
                if best_world.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                    best_world = Some((eid, target_pt, dist));
                }
            }
        }
        if let Some((eid, hit_pt, _)) = best_world
            && let Some(outcome) = self.damage_world_enemy(
                eid,
                total_damage,
                None,
                was_stealth,
                0.0,
                0.0,
                Some(hit_pt),
            )
        {
            self.push_audio_cue(PlayAudioCue::MeleeImpact);
            if outcome.killed && self.skill_runtime.is_melee_rampage() {
                let mut dummy = ProjectileVisualFrame::default();
                let evs = self.skill_runtime.on_melee_kill();
                self.process_skill_runtime_events(evs, &mut dummy);
            }
            return;
        }
        // Check `EarlyCampaignController` hostile actors & destructibles when no range/world enemy was hit.
        self.apply_early_campaign_melee_hit(eye, fwd, max_range, total_damage);
        // Melee smashing a Bullymong pile pops it open with authentic Wwise audio & 3D loot drops.
        if !self.loot_containers.is_empty() {
            let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
            let melee_end = [
                (eye[0] + fwd[0] * max_range) as f32,
                (eye[1] + fwd[1] * max_range) as f32,
                (eye[2] + fwd[2] * max_range - 20.0) as f32,
            ];
            if let Some(cid) = self
                .loot_containers
                .nearest_closed_smashable_on_segment(eye_f, melee_end, 85.0)
            {
                let mut ignored_cues = Vec::new();
                if self.open_loot_container_by_id(cid, &mut ignored_cues) {
                    self.push_audio_cue(PlayAudioCue::MeleeImpact);
                }
            }
        }
    }

    /// Spawns real 3D [`LootPickup`] items from WD2 [`ContainerLootDropSpec`] entries: stationary
    /// socket-bound perched items when `drop_spec.is_perched()` is `true` (all lockers, cabinets,
    /// safes, boxes, crates, dumpsters, toilets, weapon chests) tracking live unfolding tray poses
    /// via [`Self::container_socket_poses`], and parabolic arc-ejected items when
    /// `!drop_spec.is_perched()` (`BullymongPile`; lanes WD-INT / W5-INT / W5-5 / W6B-INT-WIRE-ALL;
    /// **UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    fn spawn_container_loot_drops(
        &mut self,
        container_id: u32,
        mesh_hint: crate::interact::LootContainerMeshHint,
        container_pos: [f32; 3],
        container_yaw_rad: f32,
        initial_open_fraction: f32,
        drops: &[crate::interact::ContainerLootDropSpec],
    ) {
        let level = self.player_level.max(1);
        let container_yaw_deg = if container_yaw_rad.is_finite() {
            container_yaw_rad.to_degrees()
        } else {
            0.0
        };
        for (idx, drop_spec) in drops.iter().enumerate() {
            let origin = drop_spec.origin;
            let perched = drop_spec.is_perched();
            let attachment_socket = drop_spec.attachment_socket;
            let (spawn_pos, spawn_yaw_deg, spawn_pitch_deg, spawn_basis) = if perched
                && let Some(sock) = attachment_socket
                && let Some((sock_pos, sock_yaw, sock_pitch, sock_basis)) = self
                    .container_socket_poses
                    .evaluate_socket_world_pose_with_basis(
                        mesh_hint,
                        container_pos,
                        container_yaw_rad,
                        sock,
                        initial_open_fraction,
                    )
                && sock_pos.iter().all(|c| c.is_finite())
                && sock_yaw.is_finite()
                && sock_pitch.is_finite()
            {
                (sock_pos, sock_yaw, sock_pitch, Some(sock_basis))
            } else {
                (origin, container_yaw_deg, 0.0, None)
            };
            let drop_probe_up = 64.0;
            let drop_probe_down = 600.0;
            let floor_z_fallback = self
                .probe_story_actor_floor_z(
                    [
                        origin[0] + drop_spec.velocity[0] * 0.35,
                        origin[1] + drop_spec.velocity[1] * 0.35,
                        origin[2],
                    ],
                    drop_probe_up,
                    drop_probe_down,
                )
                .map(|z| z + crate::loot::LOOT_REST_Z_OFFSET_UU)
                .unwrap_or(origin[2] - 28.0);
            let spawn_ballistic_item =
                |loot: &mut LootWorldState,
                 kind: LootPickupKind,
                 flavor: Option<crate::loot::StaticPickupFlavor>| {
                    let _ = loot.spawn_pickup_ballistic(
                        origin,
                        drop_spec.velocity,
                        floor_z_fallback,
                        kind,
                        flavor,
                        None,
                    );
                };
            let spawn_perched_item =
                |loot: &mut LootWorldState,
                 kind: LootPickupKind,
                 flavor: Option<crate::loot::StaticPickupFlavor>| {
                    let pid = if let Some(sock) = attachment_socket {
                        loot.spawn_perched_container_pickup(
                            spawn_pos,
                            spawn_yaw_deg,
                            spawn_pitch_deg,
                            kind,
                            flavor,
                            container_id,
                            sock,
                            initial_open_fraction,
                        )
                    } else {
                        loot.spawn_perched_pickup(
                            spawn_pos,
                            spawn_yaw_deg,
                            spawn_pitch_deg,
                            kind,
                            flavor,
                            None,
                        )
                    };
                    if let Some(basis) = spawn_basis {
                        loot.set_pickup_orientation(pid, Some(basis));
                    }
                };
            match drop_spec.item_kind {
                ContainerDropItemKind::AmmoBox => {
                    let fam = match (self.loot_container_open_seq as usize + idx) % 4 {
                        0 => WeaponFamily::Pistol,
                        1 => WeaponFamily::Smg,
                        2 => WeaponFamily::AssaultRifle,
                        _ => WeaponFamily::Shotgun,
                    };
                    let amount = match fam {
                        WeaponFamily::Pistol | WeaponFamily::AssaultRifle => 18,
                        WeaponFamily::Smg => 24,
                        WeaponFamily::Shotgun => 8,
                        WeaponFamily::SniperRifle => 6,
                        WeaponFamily::Launcher => 3,
                    };
                    let kind = LootPickupKind::Ammo { family: fam, amount };
                    if perched {
                        spawn_perched_item(
                            &mut self.loot,
                            kind,
                            Some(crate::loot::StaticPickupFlavor::AmmoBox(fam)),
                        );
                    } else {
                        spawn_ballistic_item(
                            &mut self.loot,
                            kind,
                            Some(crate::loot::StaticPickupFlavor::AmmoBox(fam)),
                        );
                    }
                }
                ContainerDropItemKind::GrenadePickup => {
                    let kind = LootPickupKind::Grenade { amount: 1 };
                    let flavor = Some(crate::loot::StaticPickupFlavor::GrenadePickup);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::HealthVial => {
                    let kind = LootPickupKind::Health { amount: 35.0 };
                    let flavor = Some(crate::loot::StaticPickupFlavor::HealthVial);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::MoneyStack(amount) => {
                    let kind = LootPickupKind::Cash { amount: amount.max(1) };
                    let flavor = Some(crate::loot::StaticPickupFlavor::CashStack);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::EridiumBar(amount) => {
                    let flavor = if amount >= 4 {
                        crate::loot::StaticPickupFlavor::EridiumContainer
                    } else {
                        crate::loot::StaticPickupFlavor::EridiumBar
                    };
                    let kind = LootPickupKind::Eridium { amount: amount.max(1) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, Some(flavor));
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, Some(flavor));
                    }
                }
                ContainerDropItemKind::RolledWeapon => {
                    let pick_idx = (self.loot_container_open_seq as usize).wrapping_add(idx);
                    let slot = if let Some(pooled) = self.loot.pick_pooled_weapon(pick_idx) {
                        pooled
                    } else if let Some(loadout) = self.loadout.as_ref()
                        && !loadout.slots.is_empty()
                    {
                        let pick = pick_idx % loadout.slots.len();
                        loadout.slots[pick].clone()
                    } else {
                        let mut ws = WeaponStats::new(36.0 + f64::from(level) * 4.0, 0.20, Some(1.0), Some(4200.0));
                        ws.clip_size = Some(16);
                        ws.initial_clip = Some(16);
                        ws.initial_total_ammo = Some(210);
                        ws.reload_time = Some(1.5);
                        LoadoutSlot::new(
                            "Chest Rolled Repeater",
                            "Dahl",
                            WeaponFamily::Pistol,
                            "Rare",
                            level,
                            ws,
                            crate::loadout::GestaltParts::default(),
                        )
                    };
                    let kind = LootPickupKind::Weapon { slot: Box::new(slot) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
                ContainerDropItemKind::RolledShield => {
                    let cap = 160.0 + (level as f32) * 24.0;
                    let item = GearItem::new(
                        0,
                        GearSlotKind::Shield,
                        "Chest Protective Shield",
                        "Pangolin",
                        "Uncommon",
                        level,
                        (level as i32) * 45,
                        vec![
                            GearStatRow::new("capacity", "Capacity", cap, format!("{}", cap.round() as i32), 0, Some(true)),
                            GearStatRow::new("rechargerate", "Recharge Rate", 32.0, "32", 0, Some(true)),
                            GearStatRow::new("rechargedelay", "Recharge Delay", 2.8, "2.80", 2, Some(false)),
                        ],
                        None,
                    );
                    let kind = LootPickupKind::Gear { item: Box::new(item) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
                ContainerDropItemKind::RolledGrenadeMod => {
                    let dmg = 115.0 + (level as f32) * 20.0;
                    let item = GearItem::new(
                        0,
                        GearSlotKind::GrenadeMod,
                        "Chest Lobbed Explosive",
                        "Torgue",
                        "Uncommon",
                        level,
                        (level as i32) * 40,
                        vec![
                            GearStatRow::new("damage", "Grenade Damage", dmg, format!("{}", dmg.round() as i32), 0, Some(true)),
                            GearStatRow::new("radius", "Blast Radius", 380.0, "380", 0, Some(true)),
                            GearStatRow::new("fuse", "Fuse Time", 1.4, "1.4", 1, Some(false)),
                        ],
                        None,
                    );
                    let kind = LootPickupKind::Gear { item: Box::new(item) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
            }
        }
    }

    /// Synchronizes all container-socket-bound perched pickups with their live cooked skeletal
    /// socket poses at world timestamp `now_s` as containers unfold `0.0 -> 1.0`
    /// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    fn sync_perched_container_pickups_at(&mut self, now_s: f64) {
        if self.loot_containers.is_empty() || self.loot.pickups().is_empty() {
            return;
        }
        let containers = &self.loot_containers;
        let socket_poses = &self.container_socket_poses;
        let _ = self.loot.sync_perched_container_pickups_with_basis(|cid, sock| {
            let container = containers.get(cid)?;
            let open_frac = containers.linear_open_fraction_at(cid, now_s);
            let (pos, yaw_deg, pitch_deg, basis) = socket_poses
                .evaluate_socket_world_pose_with_basis(
                    container.mesh_hint,
                    container.pos,
                    container.yaw_rad,
                    sock,
                    open_frac,
                )?;
            Some((open_frac, pos, yaw_deg, pitch_deg, Some(basis)))
        });
    }

    /// Opens a closed WD2 container by `id`, emitting `ChestOpen` audio, 3D socket-perched or
    /// ejected drops, and a status toast (lanes WD-INT / WD2 / W6B-INT-WIRE-ALL; **UNVERIFIED**).
    fn open_loot_container_by_id(
        &mut self,
        id: u32,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> bool {
        let (kind, mesh_hint, pos, yaw_rad) = match self.loot_containers.get(id) {
            Some(c) if c.is_closed() => (c.kind, c.mesh_hint, c.pos, c.yaw_rad),
            _ => return false,
        };
        self.loot_container_open_seq = self.loot_container_open_seq.wrapping_add(1);
        let seed = crate::loot::DEFAULT_LOOT_SEED
            ^ self.loot_container_open_seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let level = self.player_level.clamp(1, 80) as u8;
        let now_s = f64::from(self.sim_time_sec);
        let socket_poses = &self.container_socket_poses;
        let Some(drops) = self.loot_containers.open_container_at_with_socket_pose(
            id,
            level,
            seed,
            now_s,
            |hint, c_pos, c_yaw, sock| {
                socket_poses
                    .evaluate_socket_world_pose(hint, c_pos, c_yaw, sock, 0.0)
                    .map(|(p, _, _)| p)
            },
        ) else {
            return false;
        };
        let initial_open_frac = self.loot_containers.linear_open_fraction_at(id, now_s);
        self.spawn_container_loot_drops(id, mesh_hint, pos, yaw_rad, initial_open_frac, &drops);
        frame_world_audio_cues.push(WorldAudioCue::ChestOpen);
        if pos.iter().all(|c| c.is_finite()) {
            let loot_open_rgb = match kind {
                LootContainerKind::GoldenChest => crate::loot::LOOT_BEAM_COLOR_VERY_RARE,
                LootContainerKind::RedWeaponChest => crate::loot::LOOT_BEAM_COLOR_RARE,
                LootContainerKind::WhiteWeaponChest => crate::loot::LOOT_BEAM_COLOR_UNCOMMON,
                LootContainerKind::AmmoCrate => crate::loot::LOOT_BEAM_COLOR_AMMO,
                LootContainerKind::MoneyBox => crate::loot::LOOT_BEAM_COLOR_CASH,
                LootContainerKind::Locker
                | LootContainerKind::CardboardBox
                | LootContainerKind::TrashPile => crate::loot::LOOT_BEAM_COLOR_COMMON,
            };
            self.pending_wave5_vfx
                .loot_opens
                .push(([pos[0], pos[1], pos[2] + 14.0], loot_open_rgb));
            // Emit the 3D spatial `StoryWorldSfxEvent` for all finite world containers, and suppress
            // redundant 2D `PlayAudioCue::Loot*` stacking (keeping `PlayAudioCue::ChestOpen` for
            // weapon chests whose legacy host cue is distinct from `PlayAudioCue::Loot*`).
            self.pending_world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                event_name: mesh_hint.open_wwise_event(),
                position_uu: pos,
                gain: 0.84,
                max_distance_uu: 1_500.0,
            });
            if matches!(
                kind,
                LootContainerKind::RedWeaponChest
                    | LootContainerKind::WhiteWeaponChest
                    | LootContainerKind::GoldenChest
            ) {
                self.push_audio_cue(PlayAudioCue::ChestOpen);
            }
        } else {
            let container_cue = match (mesh_hint, kind) {
                (crate::interact::LootContainerMeshHint::BullymongPile, _)
                | (_, LootContainerKind::TrashPile) => PlayAudioCue::LootIcePileBreak,
                (crate::interact::LootContainerMeshHint::StorageLocker, _)
                | (_, LootContainerKind::Locker) => PlayAudioCue::LootLockerOpen,
                (
                    crate::interact::LootContainerMeshHint::DahlAmmo
                    | crate::interact::LootContainerMeshHint::HyperionAmmo
                    | crate::interact::LootContainerMeshHint::CardboardBox
                    | crate::interact::LootContainerMeshHint::CashBox
                    | crate::interact::LootContainerMeshHint::StrongBox
                    | crate::interact::LootContainerMeshHint::HyperionMinibox
                    | crate::interact::LootContainerMeshHint::HyperionSmallBox
                    | crate::interact::LootContainerMeshHint::Mailbox
                    | crate::interact::LootContainerMeshHint::Dumpster
                    | crate::interact::LootContainerMeshHint::Toilet,
                    _,
                )
                | (
                    _,
                    LootContainerKind::AmmoCrate
                    | LootContainerKind::MoneyBox
                    | LootContainerKind::CardboardBox,
                ) => PlayAudioCue::LootCrateOpen,
                _ => crate::audio::cues::loot_container_cue_for_token(mesh_hint.open_wwise_event()),
            };
            self.push_audio_cue(container_cue);
        }
        let toast = if mesh_hint.is_smashable() {
            "SMASHED BULLYMONG PILE".to_string()
        } else {
            format!("OPENED {}", kind.display_name().to_ascii_uppercase())
        };
        self.set_status_toast(toast);
        {
            let mut stats = self.stats.borrow_mut();
            stats.interact_uses = stats.interact_uses.saturating_add(1);
        }
        true
    }

    /// Deterministic `open_chest` script helper: opens the nearest aimed closed container, or nearest closed
    /// container, or seeds and opens a nearby fallback Red Weapon Chest (lane WD-INT / WD2; **UNVERIFIED**).
    fn open_nearest_or_fallback_chest(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> bool {
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let fwd_f = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        if let Some((id, _, _)) =
            self.loot_containers
                .nearest_closed_in_range(eye_f, fwd_f, LOOT_CONTAINER_INTERACT_RANGE_UU)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        if let Some(id) = self
            .loot_containers
            .containers()
            .iter()
            .filter(|c| c.is_closed())
            .min_by(|a, b| {
                let dxa = a.pos[0] - eye_f[0];
                let dya = a.pos[1] - eye_f[1];
                let dza = a.pos[2] - eye_f[2];
                let da = dxa * dxa + dya * dya + dza * dza;
                let dxb = b.pos[0] - eye_f[0];
                let dyb = b.pos[1] - eye_f[1];
                let dzb = b.pos[2] - eye_f[2];
                let db = dxb * dxb + dyb * dyb + dzb * dzb;
                da.total_cmp(&db)
            })
            .map(|c| c.id)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        let pos_f = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        let yaw_rad = (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let reg = std::mem::take(&mut self.loot_containers);
        self.loot_containers = reg.with_fallback_sanctuary_and_map_containers(&self.map_label, pos_f, yaw_rad);
        if let Some(id) = self
            .loot_containers
            .containers()
            .iter()
            .find(|c| c.is_closed() && c.kind == LootContainerKind::RedWeaponChest)
            .or_else(|| self.loot_containers.containers().iter().find(|c| c.is_closed()))
            .map(|c| c.id)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        false
    }

    /// Seeds outdoor map enemy encounters once on non-Sanctuary maps at live play start
    /// (lane WD-INT / WD5; **UNVERIFIED** host stand-in).
    fn maybe_seed_outdoor_encounters(&mut self) {
        if self.outdoor_encounters_seeded
            || is_sanctuary_map_label(&self.map_label)
            || is_front_end_menu_map(&self.map_label)
        {
            return;
        }
        self.outdoor_encounters_seeded = true;
        // If `main.rs` (or a test) already attached a real `WorldEncounterDirector` with spawns,
        // do not duplicate synthetic enemies into `sanctuary_range`. On Glacial_P and SouthernShelf_P,
        // `sync_story_encounters_to_world_director` owns all hostile encounters inside
        // `WorldEncounterDirector` without seeding `sanctuary_range`.
        let is_ch12_story_map = crate::ai::is_glacial_story_map(&self.map_label)
            || crate::ai::is_southern_shelf_story_map(&self.map_label);
        let has_explicit_world_spawns = self
            .world_encounters
            .as_ref()
            .is_some_and(|d| !d.spawns().is_empty());
        if !has_explicit_world_spawns {
            if !is_ch12_story_map && self.sanctuary_range.combatants().is_empty() {
                let pos = [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ];
                let yaw_rad =
                    (f64::from(self.spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                let level = self.player_level.clamp(1, 80) as u8;
                let count = self
                    .sanctuary_range
                    .spawn_map_encounters(&self.map_label, pos, yaw_rad, level);
                if count > 0 {
                    self.sync_sanctuary_range_snapshots();
                }
            }
            if self.world_encounters.is_none() {
                let spawns = if is_ch12_story_map {
                    Vec::new()
                } else {
                    fallback_opening_zone_spawns(&self.map_label)
                };
                self.world_encounters = Some(
                    WorldEncounterDirector::new(spawns, 0x574F_524C_445F_4149)
                        .with_enemy_level(self.player_level.max(1)),
                );
            }
        }
    }

    /// Builds the live rotating top-right minimap snapshot from enemies, deployables, vendors,
    /// Fast Travel stations, mission objective, rare/legendary loot, and friendly NPCs
    /// (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    fn build_minimap_overlay(&self, visible: bool) -> MinimapOverlayState {
        let mut blips: Vec<MinimapBlip> = Vec::new();
        for c in self.sanctuary_range.combatants() {
            if c.alive && c.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32],
                    kind: MinimapBlipKind::Enemy,
                    host_label: Some(c.name.clone()),
                });
            }
        }
        if let Some(director) = self.world_encounters.as_ref() {
            for enemy in director.enemies().values() {
                if enemy.is_alive() && enemy.location.iter().all(|v| v.is_finite()) {
                    blips.push(MinimapBlip {
                        world_pos: [
                            enemy.location[0] as f32,
                            enemy.location[1] as f32,
                            enemy.location[2] as f32,
                        ],
                        kind: MinimapBlipKind::Enemy,
                        host_label: Some(enemy.display_name().to_string()),
                    });
                }
            }
        }
        if let Some(actor) = self.skill_runtime.deployed_actor()
            && actor.position.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: actor.position,
                kind: MinimapBlipKind::TurretOrCompanion,
                host_label: Some(self.skill_runtime.class().action_skill_name().to_string()),
            });
        } else if self.action_skill.is_active()
            && let Some(pos) = self.action_skill.deployable_pos
            && pos.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: pos,
                kind: MinimapBlipKind::TurretOrCompanion,
                host_label: Some(self.action_skill.kind.display_name().to_string()),
            });
        }
        for m in self.vendors.machines() {
            if m.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: m.location,
                    kind: MinimapBlipKind::Vendor,
                    host_label: Some(m.display_name.clone()),
                });
            }
        }
        for s in self.fast_travel_stations.stations() {
            if s.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: s.location,
                    kind: MinimapBlipKind::FastTravel,
                    host_label: Some("Fast Travel".to_string()),
                });
            }
        }
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let obj_loc = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted
                | SanctuaryFireMissionStage::ReadyToTurnIn => Some(mission.giver_location()),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => Some(mission.range_center()),
                SanctuaryFireMissionStage::Complete => None,
            };
            if let Some(loc) = obj_loc
                && loc.iter().all(|v| v.is_finite())
            {
                blips.push(MinimapBlip {
                    world_pos: [loc[0] as f32, loc[1] as f32, loc[2] as f32],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(mission.mission_title().to_string()),
                });
            }
        }
        for marker in self.campaign_missions.npc_markers_for_map(&self.map_label) {
            if (self.sanctuary_mission.is_some() || is_sanctuary_map_label(&self.map_label))
                && marker.mission_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
            {
                continue;
            }
            if marker.location_uu.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: [
                        marker.location_uu[0] as f32,
                        marker.location_uu[1] as f32,
                        marker.location_uu[2] as f32,
                    ],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(marker.npc_name),
                });
            }
        }
        if let Some((wp_loc, wp_label)) = self.campaign_missions.active_waypoint_for_map(&self.map_label)
            && wp_loc.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: [wp_loc[0] as f32, wp_loc[1] as f32, wp_loc[2] as f32],
                kind: MinimapBlipKind::MissionObjective,
                host_label: Some(wp_label),
            });
        }
        for p in self.loot.pickups() {
            if !p.position.iter().all(|v| v.is_finite()) {
                continue;
            }
            let rarity = match &p.kind {
                LootPickupKind::Weapon { slot } => Some(slot.rarity_name.as_str()),
                LootPickupKind::Gear { item } => Some(item.rarity_name.as_str()),
                _ => None,
            };
            if let Some(r) = rarity {
                let lower = r.to_ascii_lowercase();
                if lower.contains("legendary")
                    || lower.contains("orange")
                    || lower.contains("pearl")
                    || lower.contains("seraph")
                {
                    blips.push(MinimapBlip {
                        world_pos: p.position,
                        kind: MinimapBlipKind::LootLegendary,
                        host_label: Some(p.kind.display_label()),
                    });
                } else if lower.contains("rare")
                    || lower.contains("blue")
                    || lower.contains("epic")
                    || lower.contains("purple")
                {
                    blips.push(MinimapBlip {
                        world_pos: p.position,
                        kind: MinimapBlipKind::LootRare,
                        host_label: Some(p.kind.display_label()),
                    });
                }
            }
        }
        if let Some(snaps) = self.last_pawn_snapshots.as_ref() {
            for snap in snaps {
                if snap.role != PawnRole::LootMarker
                    && world_sync::is_friendly_npc_hint(
                        &snap.actor.path,
                        snap.actor.archetype.as_deref(),
                    )
                    && snap.actor.location.iter().all(|v| v.is_finite())
                {
                    blips.push(MinimapBlip {
                        world_pos: snap.actor.location,
                        kind: MinimapBlipKind::FriendlyNpc,
                        host_label: None,
                    });
                }
            }
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            for (pos, hostile, name) in ec.minimap_actors() {
                blips.push(MinimapBlip {
                    world_pos: pos,
                    kind: if hostile {
                        MinimapBlipKind::Enemy
                    } else {
                        MinimapBlipKind::FriendlyNpc
                    },
                    host_label: Some(name),
                });
            }
            if let Some((wp_pos, wp_label)) = ec.active_objective_waypoint()
                && wp_pos.iter().all(|c| c.is_finite())
            {
                blips.push(MinimapBlip {
                    world_pos: wp_pos,
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(wp_label),
                });
            }
        }
        MinimapOverlayState {
            visible,
            player_pos: [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ],
            player_yaw_rad: (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0)
                as f32,
            radar_range_uu: 2400.0,
            area_label: self.map_label.clone(),
            blips,
        }
    }

    /// Builds the native `UI_HUD.HUD` 6-Vault-Hunter class icon, active drain bar, active buff slots,
    /// and shield-break pulse overlay (lane WD-INT / WD7; **UNVERIFIED** live for non-Siren classes).
    fn build_hud_skill_class_overlay(&mut self) -> Bl2HudSkillClassOverlay {
        let class = self.front_end_menu.selected_class;
        let class_icon = vault_hunter_to_hud_icon(class);
        let action_skill_active_frac = if class == VaultHunterClass::Siren {
            if self.phaselock_play.is_active() && self.phaselock_play.duration > 0.0 {
                Some(
                    (self.phaselock_play.active_remaining / self.phaselock_play.duration)
                        .clamp(0.0, 1.0),
                )
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
                Some(self.skill_runtime.active_fraction())
            } else {
                None
            }
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
            Some(self.skill_runtime.active_fraction())
        } else {
            self.action_skill.active_fraction()
        };

        let mut active_buffs: Vec<HudSkillBuffSlot> = Vec::new();
        if let Some(rem) = action_skill_active_frac {
            let label = match class {
                VaultHunterClass::Siren => "WRECK",
                VaultHunterClass::Commando => "SABRE TURRET",
                VaultHunterClass::Gunzerker => "GUNZERKING",
                VaultHunterClass::Assassin => "DECEPTI0N",
                VaultHunterClass::Mechromancer => "DEATHTRAP",
                VaultHunterClass::Psycho => "RAMPAGE",
            };
            if class != VaultHunterClass::Siren
                || self.live_skill_mods.wreck_fire_rate_bonus > 0.0
                || self.live_skill_mods.wreck_gun_damage_bonus > 0.0
            {
                active_buffs.push(HudSkillBuffSlot::new(label, rem, 0, false));
            }
            if class == VaultHunterClass::Siren
                && self.live_skill_mods.phaselock_health_regen_pct > 0.0
            {
                active_buffs.push(HudSkillBuffSlot::new("ELATED", rem, 0, false));
            }
        }
        if self.live_skill_mods.move_speed_bonus > 0.0 && self.host_shield <= 0.0 {
            active_buffs.push(HudSkillBuffSlot::new("FLEET", 1.0, 0, false));
        }
        if eval_roid_melee_bonus(self.host_shield, &self.equipped_gear_stats.shield) > 0.0 {
            active_buffs.push(HudSkillBuffSlot::new("ROID", 1.0, 0, false));
        }
        active_buffs.truncate(5);

        Bl2HudSkillClassOverlay {
            class_icon,
            action_skill_active_frac,
            active_buffs,
            shield_breaking_pulse: std::mem::take(&mut self.shield_breaking_pulse),
        }
    }

    /// Currently active [`LiveMayaSkillModifiers`] applied to this play simulation.
    pub fn live_skill_modifiers(&self) -> LiveMayaSkillModifiers {
        self.live_skill_mods
    }

    /// Read-only view of Maya's host Phaselock play controller.
    pub fn phaselock_play(&self) -> &PhaselockPlayState {
        &self.phaselock_play
    }

    /// Read-only view of Maya's active held [`Gun`].
    pub fn active_gun(&self) -> &Gun {
        &self.gun
    }

    /// Applies updated [`LiveMayaSkillModifiers`] onto Phaselock duration/cooldown, active weapon modifiers
    /// (including Phaselock-active Wreck gating), and host shield capacity/delay/rate while preserving shield ratio
    /// cleanly across invest/respec transitions (lane SM2-SKILLS-LIVE-AND-POLISH; **UNVERIFIED**).
    pub fn apply_skill_modifiers(&mut self, mods: LiveMayaSkillModifiers) {
        let prev_max = self.host_max_shield;
        let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
            (self.host_shield / prev_max).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.live_skill_mods = mods;
        self.sync_equipped_shield_base_stats(false);
        if self.host_base_max_shield <= 0.0 {
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            let next_max = (self.host_base_max_shield * mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = next_max;
            self.host_shield = (next_max * ratio).clamp(0.0, next_max);
        }
        self.host_shield_recharge_delay =
            (self.host_base_shield_delay * mods.shield_recharge_delay_multiplier()).max(0.1);
        self.host_shield_recharge_rate =
            (self.host_base_shield_rate * mods.shield_recharge_rate_multiplier()).max(1.0);
        if self.host_shield_delay_timer > self.host_shield_recharge_delay {
            self.host_shield_delay_timer = self.host_shield_recharge_delay;
        }

        let pl_duration = mods.phaselock_duration(PHASELOCK_DURATION_SECONDS);
        let pl_cooldown = mods.phaselock_cooldown(PHASELOCK_COOLDOWN_SECONDS);
        self.phaselock_play.apply_skill_tuning(pl_duration, pl_cooldown);
        self.sync_skill_runtime_profile();
        self.sync_active_weapon_skill_modifiers();
        self.sync_fleet_move_speed();
    }

    /// Reads equipped Shield card stats into `host_base_*` whenever the equipped shield item changes.
    fn sync_equipped_shield_base_stats(&mut self, preserve_ratio_now: bool) {
        let shield_item = self.inventory.equipped_gear[GearSlotKind::Shield.index()].as_ref();
        let next_id = shield_item.map(|g| g.id);
        if next_id == self.last_equipped_shield_id {
            if shield_item.is_none()
                && self
                    .campaign_start_profile
                    .as_ref()
                    .is_some_and(|p| !p.equip_starter_shield)
            {
                self.host_base_max_shield = 0.0;
                self.host_max_shield = 0.0;
                self.host_shield = 0.0;
                self.host_shield_delay_timer = 0.0;
            }
            return;
        }
        let had_equipped_shield = self.last_equipped_shield_id.is_some();
        self.last_equipped_shield_id = next_id;
        let Some(item) = shield_item else {
            if had_equipped_shield {
                self.host_base_max_shield = 0.0;
                self.host_max_shield = 0.0;
                self.host_shield = 0.0;
                self.host_shield_delay_timer = 0.0;
                self.sync_fleet_move_speed();
            }
            return;
        };
        let prev_max = self.host_max_shield;
        let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
            (self.host_shield / prev_max).clamp(0.0, 1.0)
        } else {
            1.0
        };
        for stat in &item.stats {
            if !stat.value.is_finite() || stat.value <= 0.0 {
                continue;
            }
            let key = stat.key.to_ascii_lowercase();
            if key == "capacity" {
                self.host_base_max_shield = stat.value;
            } else if key == "rechargedelay" {
                self.host_base_shield_delay = stat.value;
            } else if key == "rechargerate" {
                self.host_base_shield_rate = stat.value;
            }
        }
        if preserve_ratio_now {
            let next_max =
                (self.host_base_max_shield * self.live_skill_mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = next_max;
            self.host_shield = (next_max * ratio).clamp(0.0, next_max);
            self.host_shield_recharge_delay = (self.host_base_shield_delay
                * self.live_skill_mods.shield_recharge_delay_multiplier())
            .max(0.1);
            self.host_shield_recharge_rate = (self.host_base_shield_rate
                * self.live_skill_mods.shield_recharge_rate_multiplier())
            .max(1.0);
            self.sync_fleet_move_speed();
        }
    }

    /// Synchronizes current [`WeaponSkillModifiers`] (including dynamic Phaselock-active Wreck bonus) onto
    /// `self.gun`, every slot in `self.loadout`, and any queued `pending_gun_swap` (also queuing a VM
    /// hitscan gun swap whenever modifiers change on a VM-handled hitscan weapon).
    fn sync_active_weapon_skill_modifiers(&mut self) {
        let pl_active = self.phaselock_play.is_active()
            || (self.front_end_menu.selected_class == VaultHunterClass::Siren
                && self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active);
        let prev_wmods = self.gun.skill_modifiers();
        let wmods = if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            self.live_skill_mods.to_weapon_modifiers(pl_active)
        } else {
            self.skill_runtime.live_weapon_multipliers()
        };
        self.last_phaselock_active_for_skills = pl_active;
        self.gun.set_skill_modifiers(wmods);
        if let Some(loadout) = self.loadout.as_mut() {
            for slot in &mut loadout.slots {
                slot.gun.set_skill_modifiers(wmods);
            }
        }
        if let Some(swap) = self.pending_gun_swap.as_mut() {
            swap.set_skill_modifiers(wmods);
        } else if wmods != prev_wmods
            && self.gameplay.is_some()
            && !gun_uses_projectile_pipeline(&self.gun)
        {
            let synced_gun = self
                .loadout
                .as_ref()
                .and_then(PlayLoadout::active_slot)
                .map(|slot| slot.gun.clone())
                .unwrap_or_else(|| self.gun.clone());
            if synced_gun.stats().is_ok() {
                self.pending_gun_swap = Some(synced_gun);
            }
        }
        if let (Some(hud), Some(ammo)) = (self.last_hud.as_mut(), self.gun.ammo()) {
            hud.ammo_clip_size = Some(ammo.clip_size);
            if hud.ammo_in_clip.is_some_and(|c| c > ammo.clip_size) {
                hud.ammo_in_clip = Some(ammo.in_clip);
            }
        }
    }

    fn heal_host_player(&mut self, amount: f32) {
        if !(amount.is_finite() && amount > 0.0) {
            return;
        }
        let before = self.host_health;
        self.host_health = (self.host_health + amount).min(self.host_max_health);
        let gained = (self.host_health - before).max(0.0);
        if gained > 0.0 {
            self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.health = Some(self.host_health);
                hud.max_health = Some(self.host_max_health);
            }
        }
    }

    fn is_locked_phaselock_target(&self, target_name: &str) -> bool {
        self.phaselock_play.is_active()
            && self
                .locked_phaselock_enemy
                .as_ref()
                .is_some_and(|(path, _)| path == target_name)
    }

    /// Triggers Maya's Sweet Release burst heal at most once per Phaselock cast when the Phaselocked enemy is
    /// killed (**UNVERIFIED** host stand-in).
    fn maybe_trigger_sweet_release_heal(&mut self, killed_target_name: &str) {
        if self.sweet_release_triggered {
            return;
        }
        let pct = self.live_skill_mods.phaselock_kill_heal_pct;
        if pct.is_finite() && pct > 0.0 && self.is_locked_phaselock_target(killed_target_name) {
            self.sweet_release_triggered = true;
            let heal = self.host_max_health * pct;
            self.heal_host_player(heal);
            let player_target = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32 + 40.0,
            ];
            let orb_origin = self
                .phaselock_play
                .orb_position
                .unwrap_or([player_target[0] + 120.0, player_target[1], player_target[2] + 40.0]);
            let orb_count = usize::from(self.live_skill_mods.sweet_release_rank.max(1)).min(5);
            self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                origin: orb_origin,
                target: player_target,
                orb_count,
            });
        }
    }

    /// Applies Fleet movement speed bonus while Maya's shield is depleted (restores `standing_params.ground_speed`
    /// cleanly when shield recharges or on respec; stays disabled while downed/dead; **UNVERIFIED** host stand-in).
    fn sync_fleet_move_speed(&mut self) {
        if self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive {
            return;
        }
        self.skill_runtime.set_shield_current(self.host_shield);
        self.skill_runtime.set_maya_modifiers(self.live_skill_mods);
        let rt_move_mult = f64::from(self.skill_runtime.live_move_speed_multiplier().clamp(0.5, 3.0));
        let legacy_skill_mult = f64::from(self.action_skill.move_speed_multiplier().clamp(0.5, 3.0));
        let combined_skill_mult = if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            rt_move_mult
        } else {
            rt_move_mult.max(legacy_skill_mult)
        };
        let ads_speed_mult = if self.ads_state.blend.is_finite() && self.ads_state.blend > 0.1 {
            f64::from(ads_foot_speed_scale(self.active_weapon_sight_part()))
        } else {
            1.0
        };
        let sprint_mult = if self.sprint_active {
            SPRINT_SPEED_MULTIPLIER
        } else {
            1.0
        };
        let target_speed = self.standing_params.ground_speed * combined_skill_mult * ads_speed_mult * sprint_mult;
        if target_speed.is_finite() && target_speed > 0.0 {
            self.mover.params.ground_speed = target_speed;
        }
    }

    /// Steps BL2-style first-person sprint state (`Shift` toggle + hold, `NATIVE_PLAYER_MOVEMENT.md` sections 10-11;
    /// **UNVERIFIED** live):
    /// - Forward cone: `input.forward > 0.0` (`W`, `W+A`, `W+D` — dot >= `0.7071` with forward).
    /// - Entry requires walking on ground (`Physics::Walking`), alive, no modal/fly/vehicle/fire/ADS/melee.
    /// - Once active, continues through a jump (`Physics::Falling`) until forward input stops or a blocker occurs.
    /// Immediately cancels any active or queued sprint state (used when entering modal overlays
    /// such as Pause or Front-End menus that skip gameplay movement stepping).
    fn cancel_sprint_immediately(&mut self) {
        self.sprint_active = false;
        self.sprint_wanted = false;
        self.sprint_press_latched = false;
        self.sprint_suppressed_until_release = false;
        self.sprint_blend = 0.0;
    }

    fn step_sprint_state(&mut self, input: MoveInput, fire_held: bool, dt: f32) {
        let fast_held = self.held.fast;
        let fast_pressed = std::mem::take(&mut self.sprint_press_latched);
        if !fast_held {
            self.sprint_suppressed_until_release = false;
        }

        let alive = self.host_down.phase() == DownPhase::Alive
            && !(self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive);
        let modal_open = self.front_end_menu.open
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.is_in_respawn_cinematic();
        let blocked = !alive
            || modal_open
            || self.fly.is_some()
            || self.vehicles.is_driving()
            || self.script.is_some()
            || fire_held
            || self.fire
            || self.fire_latched
            || self.ads_held
            || self.melee_latched
            || self.melee_state.swing_t > 0.0;

        let forward_cone = input.forward.is_finite() && input.forward > 0.0;

        if blocked {
            self.sprint_active = false;
            self.sprint_wanted = false;
        } else {
            if !forward_cone {
                self.sprint_active = false;
                self.sprint_wanted = false;
            } else {
                if fast_pressed {
                    if self.sprint_active {
                        self.sprint_active = false;
                        self.sprint_wanted = false;
                        if fast_held {
                            self.sprint_suppressed_until_release = true;
                        }
                    } else {
                        self.sprint_wanted = true;
                    }
                }
                if !self.sprint_active
                    && !self.sprint_suppressed_until_release
                    && (self.sprint_wanted || fast_held)
                    && self.mover.physics == Physics::Walking
                {
                    self.sprint_active = true;
                    self.sprint_wanted = false;
                }
            }
        }

        let target_blend = if self.sprint_active { 1.0 } else { 0.0 };
        if dt.is_finite() && dt > 0.0 {
            let alpha = (dt * SPRINT_BLEND_RATE_PER_SEC).clamp(0.0, 1.0);
            self.sprint_blend = (self.sprint_blend + (target_blend - self.sprint_blend) * alpha).clamp(0.0, 1.0);
        }
        if self.sprint_blend < 1e-4 && target_blend == 0.0 {
            self.sprint_blend = 0.0;
        }
    }

    /// Steps host shield recharge delay/recovery, Elated/passive health regeneration, and Fleet move speed.
    fn step_host_shield_and_skill_regen(&mut self, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let standing_alive = self.host_down.phase() == DownPhase::Alive
            && !(self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive);
        if standing_alive && self.host_max_shield > 0.0 && self.host_shield < self.host_max_shield {
            if self.host_shield_delay_timer > 0.0 {
                self.host_shield_delay_timer = (self.host_shield_delay_timer - dt).max(0.0);
            } else {
                self.host_shield = (self.host_shield + self.host_shield_recharge_rate * dt).min(self.host_max_shield);
            }
        }
        let shield_skill_active = self.live_skill_mods.shield_capacity_bonus.abs() > 1e-6
            || self.live_skill_mods.shield_recharge_delay_bonus.abs() > 1e-6
            || self.live_skill_mods.shield_recharge_rate_bonus.abs() > 1e-6
            || self.host_shield < self.host_max_shield
            || !standing_alive;
        if shield_skill_active
            && let Some(hud) = self.last_hud.as_mut()
        {
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(self.host_max_shield);
        }

        if standing_alive {
            let regen_pct = self.live_skill_mods.passive_health_regen_pct
                + if self.phaselock_play.is_active() {
                    self.live_skill_mods.phaselock_health_regen_pct
                } else {
                    0.0
                };
            if regen_pct.is_finite() && regen_pct > 0.0 && self.host_health < self.host_max_health {
                self.heal_host_player(self.host_max_health * regen_pct * dt);
            }
        }
        self.sync_fleet_move_speed();
    }

    // ------------------------------------------------------------------------------------ Sanctuary slice & host down helpers

    const STATUS_TOAST_DURATION_SEC: f32 = 3.5;

    /// Computes audio-synced subtitle display duration (seconds): uses `(clip_dur + 0.35).clamp(1.2, 22.0)`
    /// when a decoded Wwise clip duration is available, or reading-rate `(1.4 + len / 15.0).clamp(2.2, 12.0)`
    /// when headless or audio is absent.
    pub fn dialog_subtitle_duration_sec(line: &str, clip_duration_sec: Option<f32>) -> f32 {
        crate::audio::cues::subtitle_duration_for_dialog_line(line, clip_duration_sec)
    }

    fn set_status_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !text.trim().is_empty() {
            self.status_toast = Some((text, Self::STATUS_TOAST_DURATION_SEC));
        }
    }

    /// Sets a neutral own-words host stand-in NPC dialog subtitle (`UNVERIFIED`, zero game prose; `AGENTS.md` rule 1),
    /// immediately advancing past any fading prior line so subtitles never lag behind speech.
    fn set_dialog_subtitle(&mut self, speaker: impl Into<String>, line: impl Into<String>, duration_sec: f32) {
        let line = line.into();
        if !line.trim().is_empty() && duration_sec.is_finite() && duration_sec > 0.0 {
            self.dialog_subtitle = Some(DialogSubtitleView::new(speaker, line, duration_sec));
        }
    }

    /// Enqueues a headless/no-audio fallback subtitle in FIFO order bounded by
    /// [`MAX_DIALOG_SUBTITLE_QUEUE_LEN`] (`32`), evicting the oldest queued item if full (`UNVERIFIED`).
    fn enqueue_dialog_subtitle(
        &mut self,
        speaker: impl Into<String>,
        line: impl Into<String>,
        duration_sec: f32,
    ) {
        const MAX_DIALOG_SUBTITLE_QUEUE_LEN: usize = 32;
        let line = line.into();
        if line.trim().is_empty() || !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        if self.dialog_subtitle.is_none() {
            self.set_dialog_subtitle(speaker, line, duration_sec);
        } else {
            while self.dialog_subtitle_queue.len() >= MAX_DIALOG_SUBTITLE_QUEUE_LEN {
                self.dialog_subtitle_queue.pop_front();
            }
            self.dialog_subtitle_queue
                .push_back((speaker.into(), line, duration_sec));
        }
    }

    fn push_audio_cue(&mut self, cue: PlayAudioCue) {
        if self.pending_extra_audio_cues.len() < 64 {
            self.pending_extra_audio_cues.push(cue);
        }
    }

    fn active_card_element_and_status(&self) -> (RangeDamageElement, f64, f32) {
        let profile = self.gun.effective_firing_profile();
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let elem = if profile.element != DamageElement::Normal {
            weapon_element_to_range(profile.element)
        } else {
            RangeDamageElement::from_card_element(slot.and_then(|s| s.card_element.as_deref()))
        };
        let (dps, chance) = if let Some(spec) = profile.status {
            (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
        } else if let Some(s) = slot {
            (
                s.card_status_dps.map_or(0.0, f64::from),
                s.card_status_chance.map_or(0.0, normalize_card_status_chance),
            )
        } else {
            (0.0, 0.0)
        };
        (elem, dps, chance)
    }

    fn active_vfx_element(&self) -> Option<VfxElement> {
        let profile = self.gun.effective_firing_profile();
        if profile.element != DamageElement::Normal {
            return Some(weapon_element_to_vfx(profile.element));
        }
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        let range_elem = RangeDamageElement::from_card_element(slot.card_element.as_deref());
        Some(range_element_to_vfx(range_elem))
    }

    fn is_sanctuary_range_target(&self, path: &str) -> bool {
        self.sanctuary_range.combatants().iter().any(|c| c.id == path)
    }

    fn default_range_spawn_locations(&self) -> ([f64; 3], [f64; 3]) {
        let center = self
            .sanctuary_mission
            .as_ref()
            .map_or(DEFAULT_RANGE_CENTER, SanctuaryFireMissionState::range_center);
        let dummy_loc = center;
        let skirmisher_loc = [center[0] + 140.0, center[1] + 120.0, center[2]];
        (dummy_loc, skirmisher_loc)
    }

    fn spawn_default_range_targets(&mut self) {
        let (dummy_loc, skirmisher_loc) = self.default_range_spawn_locations();
        self.sanctuary_range.spawn_target_dummy(dummy_loc);
        self.sanctuary_range
            .spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(skirmisher_loc).with_shield(80.0));
    }

    fn ensure_default_range_targets(&mut self) {
        let (dummy_loc, skirmisher_loc) = self.default_range_spawn_locations();
        let has_alive_dummy = self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
        if !has_alive_dummy {
            self.sanctuary_range.spawn_target_dummy(dummy_loc);
        }
        let has_alive_skirmisher = self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive);
        if !has_alive_skirmisher {
            self.sanctuary_range
                .spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(skirmisher_loc).with_shield(80.0));
        }
    }

    /// Merges live `SanctuaryRangeCombatState` animated pawn snapshots into `self.last_pawn_snapshots`
    /// without overwriting or duplicating VM pawns (lanes SL3 / WFG-INT / WF6; **UNVERIFIED** host stand-in).
    fn sync_sanctuary_range_snapshots(&mut self) {
        if self.sanctuary_range.combatants().is_empty() {
            return;
        }
        let range_snaps = self.sanctuary_range.to_animated_pawn_snapshots();
        let snaps = self.last_pawn_snapshots.get_or_insert_with(Vec::new);
        snaps.retain(|existing| !range_snaps.iter().any(|rs| rs.actor.path == existing.actor.path));
        snaps.extend(range_snaps);
    }

    /// Synchronizes live `SanctuaryRangeCombatState` combatants directly into `target_registry` so
    /// animated enemy snapshots (`PawnPoseState::Animated` from `to_animated_pawn_snapshots()`) always
    /// remain hittable by projectiles while alive and non-hittable while playing death clips
    /// (lane WFG-INT / WF6; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fn sync_sanctuary_range_targets_into_registry(&mut self) {
        if self.sanctuary_range.combatants().is_empty() {
            return;
        }
        for c in self.sanctuary_range.combatants() {
            if !c.location.iter().all(|v| v.is_finite()) {
                continue;
            }
            if let Some(existing) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| t.from_snapshot && t.name == c.id)
            {
                existing.location = c.location;
                existing.present = c.alive;
                existing.alive = c.alive;
                if c.max_hp.is_finite() && c.max_hp > 0.0 {
                    existing.max_hp = c.max_hp;
                }
                existing.hp = if c.hp.is_finite() { c.hp.max(0.0) } else { 0.0 };
            } else if c.alive {
                let safe_max_hp = if c.max_hp.is_finite() && c.max_hp > 0.0 {
                    c.max_hp.max(1.0)
                } else {
                    1.0
                };
                let obj = self.target_registry.register(
                    c.id.clone(),
                    c.location,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    safe_max_hp,
                    TargetSurface::Flesh,
                    true,
                );
                if let Some(added) = self
                    .target_registry
                    .targets
                    .iter_mut()
                    .find(|t| t.obj == obj)
                {
                    added.hp = if c.hp.is_finite() { c.hp.max(0.0) } else { 0.0 };
                }
            }
        }
    }

    /// Spawns a rolled weapon ground pickup at `location` (uu) so Maya can `[E]` pick it up and equip it
    /// (lane SL3; **UNVERIFIED** host stand-in).
    fn spawn_range_weapon_drop(&mut self, location: [f64; 3]) {
        if !location.iter().all(|c| c.is_finite()) {
            return;
        }
        let pos = [location[0] as f32, location[1] as f32, location[2] as f32];
        if !pos.iter().all(|c| c.is_finite()) {
            return;
        }
        let drop_slot = if let Some(pooled) =
            self.loot.pick_pooled_weapon(self.loot.pickups().len() + 1)
        {
            pooled
        } else if let Some(loadout) = self.loadout.as_ref()
            && !loadout.slots.is_empty()
        {
            let pick = (self.loot.pickups().len() + 1) % loadout.slots.len();
            loadout.slots[pick].clone()
        } else {
            let mut ws = WeaponStats::new(34.0, 0.22, Some(1.0), Some(4000.0));
            ws.clip_size = Some(14);
            ws.initial_clip = Some(14);
            ws.initial_total_ammo = Some(210);
            ws.reload_time = Some(1.5);
            LoadoutSlot::new(
                "Range Drop Sidearm",
                "Dahl",
                WeaponFamily::Pistol,
                "Uncommon",
                crate::loadout::DEFAULT_LOADOUT_LEVEL,
                ws,
                crate::loadout::GestaltParts::default(),
            )
        };
        let _ = self
            .loot
            .spawn_pickup(pos, LootPickupKind::Weapon { slot: Box::new(drop_slot) }, None);
    }

    fn apply_host_second_wind(&mut self, health_fraction: f32, shield_fraction: f32) {
        let max_hp = self.host_max_health.max(1.0);
        let max_sh = self.host_max_shield.max(0.0);
        self.host_health = (max_hp * health_fraction).clamp(1.0, max_hp);
        self.host_shield = (max_sh * shield_fraction).clamp(0.0, max_sh);
        self.host_shield_delay_timer = 0.0;
        self.host_down_health_override = true;
        if let Some(hud) = self.last_hud.as_mut() {
            hud.health = Some(self.host_health);
            hud.max_health = Some(max_hp);
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(max_sh);
            hud.down_phase = DownPhase::Alive;
            hud.bleedout_remaining = 0.0;
        }
        self.set_status_toast("SECOND WIND!");
    }

    /// True when the VM (`GameplayWorld`) owns an active non-Alive down state while `host_down` is `Alive`.
    fn is_player_downed_by_vm(&self) -> bool {
        self.gameplay.is_some()
            && !self.host_down_owns_constraints
            && self.down_constraints.phase != DownPhase::Alive
    }

    fn maybe_trigger_host_second_wind(&mut self) {
        let sw = self.host_down.notify_enemy_killed();
        if let Some((hf, sf)) = sw.second_wind {
            self.apply_host_second_wind(hf, sf);
        }
    }

    fn handle_range_kill_event(&mut self, ev: RangeKillEvent) {
        self.mark_snapshot_dead_if_needed(&ev.path);
        self.maybe_trigger_sweet_release_heal(&ev.path);
        if self.action_skill.on_kill_during_skill() {
            // Krieg's Buzz Axe Rampage restores full health on kill (UNVERIFIED host stand-in).
            self.heal_host_player(self.host_max_health);
        }
        self.push_audio_cue(PlayAudioCue::EnemyDeath);
        let kill_xp = 75u32.saturating_add(self.player_level.saturating_mul(15));
        self.award_player_xp(kill_xp);
        if let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.on_range_target_killed(ev.was_fire)
        {
            self.push_audio_cue(PlayAudioCue::MissionObjective);
            self.set_status_toast("Objective Complete - Return to Marcus");
        }
        self.maybe_trigger_host_second_wind();
        if ev.spawn_loot_drop {
            self.spawn_range_weapon_drop(ev.location);
        }
    }

    fn apply_sanctuary_mission_completion(
        &mut self,
        reward_xp: u32,
        reward_credits: u32,
        reward_drop_pos: Option<[f64; 3]>,
        status_toast: String,
    ) {
        self.player_money = self.player_money.saturating_add(reward_credits);
        if reward_xp > 0 {
            self.award_player_xp_with_popup(reward_xp, false);
        }
        if let Some(drop_pos) = reward_drop_pos {
            self.spawn_range_weapon_drop(drop_pos);
        }
        self.push_audio_cue(PlayAudioCue::MissionComplete);
        let completion_line = "Good shooting. Here is your payout for completing the training drill.";
        self.set_dialog_subtitle(
            "Marcus",
            completion_line,
            Self::dialog_subtitle_duration_sec(completion_line, None),
        );
        self.set_status_toast(status_toast);
    }

    fn apply_sanctuary_slice_script_directives(&mut self, actions: &SegmentActions) {
        if actions.spawn_range_targets {
            self.spawn_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.set_status_toast("Firing Range Targets Spawned");
        }
        if actions.spawn_encounters {
            let pos = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let yaw_rad =
                (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
            let level = self.player_level.clamp(1, 80) as u8;
            let count = self
                .sanctuary_range
                .spawn_map_encounters(&self.map_label, pos, yaw_rad, level);
            self.outdoor_encounters_seeded = true;
            self.sync_sanctuary_range_snapshots();
            if count > 0 {
                self.set_status_toast(format!("Encounters Spawned ({count})"));
            }
        }
        if let Some(class) = actions.select_class {
            self.select_vault_hunter(class);
            self.set_status_toast(format!(
                "{} ({} - {})",
                class.display_name(),
                class.class_title(),
                class.action_skill_name()
            ));
        }
        if actions.ads_on {
            self.script_ads_override = Some(true);
            self.ads_held = true;
        }
        if actions.ads_off {
            self.script_ads_override = None;
            self.ads_held = false;
        }
        if actions.mission_accept
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.stage() == SanctuaryFireMissionStage::NotStarted
        {
            mission.force_stage(SanctuaryFireMissionStage::GoToRange);
            let title = mission.mission_title().to_string();
            self.ensure_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.push_audio_cue(PlayAudioCue::MissionAccept);
            let accept_line = "Head to the firing range and test your weapon on the target.";
            self.set_dialog_subtitle(
                "Marcus",
                accept_line,
                Self::dialog_subtitle_duration_sec(accept_line, None),
            );
            self.set_status_toast(format!("Mission Accepted: {title}"));
        }
        if actions.mission_go_range
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && matches!(
                mission.stage(),
                SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::GoToRange
            )
        {
            mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
            self.ensure_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.push_audio_cue(PlayAudioCue::MissionObjective);
            let range_line = "You are at the range. Take down the target to complete the drill.";
            self.set_dialog_subtitle(
                "Marcus",
                range_line,
                Self::dialog_subtitle_duration_sec(range_line, None),
            );
            self.set_status_toast("Firing Range Reached - Defeat Target");
        }
        if actions.mission_kill_target {
            let dummy_alive = self
                .sanctuary_range
                .combatants()
                .iter()
                .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
            if !dummy_alive {
                let (dummy_loc, _) = self.default_range_spawn_locations();
                self.sanctuary_range.spawn_target_dummy(dummy_loc);
            }
            if let Some(ev) = self
                .sanctuary_range
                .apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 1_000_000.0, true)
            {
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
                self.handle_range_kill_event(ev);
                self.sync_sanctuary_range_snapshots();
            }
        }
        if actions.mission_turn_in
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.stage() == SanctuaryFireMissionStage::ReadyToTurnIn
        {
            let reward_xp = mission.reward_xp();
            let reward_credits = mission.reward_credits();
            let title = mission.mission_title().to_string();
            let drop_pos = Some(mission.giver_location());
            mission.force_stage(SanctuaryFireMissionStage::Complete);
            let toast = if reward_credits > 0 {
                format!("Mission Complete: {title} (+{reward_xp} XP, +${reward_credits})")
            } else {
                format!("Mission Complete: {title} (+{reward_xp} XP)")
            };
            self.apply_sanctuary_mission_completion(reward_xp, reward_credits, drop_pos, toast);
        }
        if actions.force_down && !self.is_player_downed_by_vm() {
            let ev = self.host_down.force_down(&mut self.host_health);
            if ev.entered_ffyl {
                self.host_down_health_override = true;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(0.0);
                    hud.down_phase = DownPhase::Downed;
                }
                self.set_status_toast("FIGHT FOR YOUR LIFE!");
            }
        }
        if actions.give_up && self.host_down.phase() == DownPhase::Downed {
            let ev = self.host_down.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC);
            if ev.bled_out {
                self.status_toast = None;
            }
        }
        if actions.face_fast_travel
            && let Some(station) = self.fast_travel_stations.primary_fast_travel().cloned()
        {
            let floor_z = station
                .exit_points
                .first()
                .map(|ep| f64::from(ep.location[2]))
                .unwrap_or_else(|| f64::from(station.location[2]) + 80.0);
            let [fwd, _, _] = rotator_axes(station.rotation);
            let fwd_d = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
            let (out_x, out_y) = if fwd_d.is_finite() && fwd_d > 1e-4 {
                (fwd[0] / fwd_d, fwd[1] / fwd_d)
            } else if let Some(ep) = station.exit_points.first() {
                let dx = f64::from(ep.location[0]) - f64::from(station.location[0]);
                let dy = f64::from(ep.location[1]) - f64::from(station.location[1]);
                let d = sqrt_f64(dx * dx + dy * dy);
                if d.is_finite() && d > 1.0 {
                    (dx / d, dy / d)
                } else {
                    (0.0, 1.0)
                }
            } else {
                (0.0, 1.0)
            };
            // Stand 240 uu dead-center in front of the deployed station with a gentle +6.2 deg upward pitch
            // so wings, 4 projector pods, console pad, top Eye lens, and floating map banner stay framed (UNVERIFIED).
            let stand_loc = [
                f64::from(station.location[0]) + out_x * 240.0,
                f64::from(station.location[1]) + out_y * 240.0,
                floor_z,
            ];
            self.mover.params = self.standing_params;
            self.mover.location = stand_loc;
            self.mover.velocity = ZERO;
            self.mover.physics = Physics::Walking;
            self.mover.lift_out_of_solid(&self.world);
            let eye = self.mover.eye();
            let target = [
                f64::from(station.location[0]),
                f64::from(station.location[1]),
                eye[2] + 26.0,
            ];
            let dir = [
                (target[0] - eye[0]) as f32,
                (target[1] - eye[1]) as f32,
                (target[2] - eye[2]) as f32,
            ];
            let look = frame::direction_to_rotator(dir);
            let pitch = frame::normalize_axis(look.pitch)
                .clamp(self.mover.params.view_pitch_min, self.mover.params.view_pitch_max);
            self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            self.stats.borrow_mut().end = self.mover.location;
        }
        if actions.face_vendor && !self.vendors.machines().is_empty() {
            // Prefer an unobstructed Weapons / Items / Health machine whose sightline isn't occluded
            // by a wall or overlapped by an NPC mission prompt (e.g. Marcus standing beside his shop
            // machine). Try candidates ordered by kind so Sanctuary's open-plaza machines win cleanly.
            let mut order: Vec<usize> = (0..self.vendors.machines().len()).collect();
            order.sort_by_key(|&idx| match self.vendors.machines()[idx].kind {
                ow_mission::vendors::ShopKind::Items => 0u8,
                ow_mission::vendors::ShopKind::Health => 1,
                ow_mission::vendors::ShopKind::Weapons => 2,
                _ => 3,
            });
            let mut chosen: Option<([f64; 3], Rotator)> = None;
            let mut fallback: Option<([f64; 3], Rotator)> = None;
            for idx in order {
                let machine = &self.vendors.machines()[idx];
                let [fwd, right, _] = rotator_axes(machine.rotation);
                let norm_xy = |v: [f64; 3]| -> Option<(f64, f64)> {
                    let d = sqrt_f64(v[0] * v[0] + v[1] * v[1]);
                    (d.is_finite() && d > 1e-4).then_some((v[0] / d, v[1] / d))
                };
                let (fx, fy) = norm_xy(fwd).unwrap_or((1.0, 0.0));
                let (rx, ry) = norm_xy(right).unwrap_or((-fy, fx));
                let target = [
                    f64::from(0.5 * (machine.world_min[0] + machine.world_max[0])),
                    f64::from(0.5 * (machine.world_min[1] + machine.world_max[1])),
                    f64::from(0.5 * (machine.world_min[2] + machine.world_max[2])),
                ];
                let min_z = machine.world_min[2].min(machine.world_max[2]);
                let floor_z = f64::from(min_z) + self.standing_params.shape.half_height() + 2.0;
                if !target.iter().all(|v| v.is_finite()) || !floor_z.is_finite() {
                    continue;
                }
                for &(ox, oy) in &[(fx, fy), (-fx, -fy), (rx, ry), (-rx, -ry)] {
                    let stand = [target[0] + ox * 145.0, target[1] + oy * 145.0, floor_z];
                    let mut probe = self.mover.clone();
                    probe.params = self.standing_params;
                    probe.location = stand;
                    probe.velocity = ZERO;
                    probe.physics = Physics::Walking;
                    probe.lift_out_of_solid(&self.world);
                    // Reject stand positions that collided/lifted far away from the floor or produced non-finite Z.
                    let shift_z = (probe.location[2] - floor_z).abs();
                    if !shift_z.is_finite() || shift_z > 48.0 {
                        continue;
                    }
                    let eye = probe.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch)
                        .clamp(probe.params.view_pitch_min, probe.params.view_pitch_max);
                    let rot = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    let aimed_idx = self.vendors.update_aim(&self.world, eye, rot).map(|(i, _)| i);
                    let npc_blocks = self
                        .sanctuary_mission
                        .as_ref()
                        .and_then(|m| m.aim_prompt(eye, rot))
                        .is_some();
                    if aimed_idx == Some(idx) && !npc_blocks {
                        chosen = Some((probe.location, rot));
                        break;
                    }
                    if fallback.is_none() && aimed_idx.is_some() {
                        fallback = Some((probe.location, rot));
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
            if let Some((loc, rot)) = chosen.or(fallback) {
                self.mover.params = self.standing_params;
                self.mover.location = loc;
                self.mover.velocity = ZERO;
                self.mover.physics = Physics::Walking;
                self.mover.view = rot;
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.stats.borrow_mut().end = self.mover.location;
            }
            // Refresh vendor aim cache to match Maya's final pose so probe iterations leave no stale aim state.
            let _ = self.vendors.update_aim(&self.world, self.mover.eye(), self.mover.view);
        }
        if actions.face_pistol_cabinet {
            let cab_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.pistol_cabinet)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| {
                            ec.interactables()
                                .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
                        })
                        .map(|it| it.position_uu)
                });
            if let Some(cab) = cab_pos
                && cab.iter().all(|v| v.is_finite())
            {
                let (fx, fy) = self
                    .cabinet_door_slots
                    .first()
                    .map(|s| {
                        let r = s.rest_affine.rows[0];
                        let len = sqrt_f64(r[0] * r[0] + r[1] * r[1]);
                        if len.is_finite() && len > 1e-4 {
                            (r[0] / len, r[1] / len)
                        } else {
                            (1.0, 0.0)
                        }
                    })
                    .unwrap_or((1.0, 0.0));
                let target = [f64::from(cab[0]), f64::from(cab[1]), f64::from(cab[2]) + 45.0];
                let stand = [
                    target[0] + fx * 155.0,
                    target[1] + fy * 155.0,
                    f64::from(cab[2]) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_power_switch {
            let sw_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.power_switch)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| {
                            ec.interactables()
                                .get_by_id(crate::early_campaign::INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                        })
                        .map(|it| it.position_uu)
                });
            if let Some(sw) = sw_pos
                && sw.iter().all(|v| v.is_finite())
            {
                let target = [f64::from(sw[0]), f64::from(sw[1]), f64::from(sw[2])];
                let mut best_stand: Option<([f64; 3], f64)> = None;
                let ray = Shape::Cylinder {
                    radius: 2.0,
                    half_height: 2.0,
                };
                let body = Shape::Cylinder {
                    radius: 22.0,
                    half_height: 34.0,
                };
                let floor_z_probe = f64::from(sw[2]) - 18.0;
                for step_i in 0..24 {
                    let rad = (f64::from(step_i) * 15.0).to_radians();
                    let dx = cos_f64(rad);
                    let dy = sin_f64(rad);
                    for dist in [105.0f64, 130.0f64, 85.0f64] {
                        let cand = [
                            target[0] + dx * dist,
                            target[1] + dy * dist,
                            floor_z_probe + self.standing_params.shape.half_height(),
                        ];
                        if !cand.iter().all(|v| v.is_finite()) {
                            continue;
                        }
                        let body_tr = self.world.trace(&body, cand, target);
                        if body_tr.start_solid || body_tr.fraction < 0.70 {
                            continue;
                        }
                        let eye = [
                            cand[0],
                            cand[1],
                            cand[2] - self.standing_params.shape.half_height()
                                + f64::from(self.mover.base_eye_height()),
                        ];
                        // Check center + left/right frustum shoulders so no adjacent wall clips into the view.
                        let right_x = -dy;
                        let right_y = dx;
                        let c_tr = self.world.trace(&ray, eye, target);
                        let l_eye = [eye[0] - right_x * 34.0, eye[1] - right_y * 34.0, eye[2]];
                        let r_eye = [eye[0] + right_x * 34.0, eye[1] + right_y * 34.0, eye[2]];
                        let l_tr = self.world.trace(&ray, l_eye, target);
                        let r_tr = self.world.trace(&ray, r_eye, target);
                        let l_side = self.world.trace(&ray, eye, l_eye);
                        let r_side = self.world.trace(&ray, eye, r_eye);
                        if !c_tr.start_solid
                            && c_tr.fraction >= 0.96
                            && !l_tr.start_solid
                            && l_tr.fraction >= 0.92
                            && !r_tr.start_solid
                            && r_tr.fraction >= 0.92
                            && !l_side.start_solid
                            && l_side.fraction >= 0.98
                            && !r_side.start_solid
                            && r_side.fraction >= 0.98
                        {
                            // Prefer the vantage with the deepest unobstructed clearance behind the camera.
                            let back = [eye[0] + dx * 90.0, eye[1] + dy * 90.0, eye[2]];
                            let back_tr = self.world.trace(&ray, eye, back);
                            let score = back_tr.fraction * 100.0 + body_tr.fraction * 40.0
                                - (dist - 105.0).abs() * 0.25;
                            if best_stand.is_none_or(|(_, s)| score > s) {
                                best_stand = Some((cand, score));
                            }
                        }
                    }
                }
                let stand = best_stand.map(|(c, _)| c).unwrap_or([
                    target[0] - 115.0,
                    target[1] - 40.0,
                    f64::from(sw[2]) + self.standing_params.shape.half_height() - 28.0,
                ]);
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    // Aim `+34 uu` above the power-switch anchor Z (`UNVERIFIED` host capture
                    // framing offset) so the wall-mounted glowing `GenericButton` sits cleanly
                    // near center-frame while preserving the 3-ray frustum clearance check above.
                    let look_target_z = f64::from(sw[2]) + 34.0;
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (look_target_z - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_smashable_pile && !self.loot_containers.is_empty() {
            let origin = self.mover.location;
            let chosen = self
                .loot_containers
                .containers()
                .iter()
                .filter(|c| {
                    c.is_closed()
                        && c.mesh_hint.is_smashable()
                        && c.pos.iter().all(|v| v.is_finite())
                        && c.yaw_rad.is_finite()
                })
                .min_by(|a, b| {
                    let dax = f64::from(a.pos[0]) - origin[0];
                    let day = f64::from(a.pos[1]) - origin[1];
                    let da = dax * dax + day * day;
                    let dbx = f64::from(b.pos[0]) - origin[0];
                    let dby = f64::from(b.pos[1]) - origin[1];
                    let db = dbx * dbx + dby * dby;
                    da.total_cmp(&db).then_with(|| a.id.cmp(&b.id))
                })
                .map(|c| (c.pos, c.yaw_rad));
            if let Some((cpos, cyaw)) = chosen {
                let target = [f64::from(cpos[0]), f64::from(cpos[1]), f64::from(cpos[2]) + 28.0];
                let stand = [
                    target[0] + cos_f64(f64::from(cyaw)) * 135.0,
                    target[1] + sin_f64(f64::from(cyaw)) * 135.0,
                    f64::from(cpos[2]) + self.standing_params.shape.half_height() + 8.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_knuckle_dragger {
            let kd_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.knuckle_dragger)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| ec.actor_position("knuckle_dragger"))
                });
            if let Some(kd) = kd_pos
                && kd.iter().all(|v| v.is_finite())
            {
                let snapped_kd_z = self.snap_perched_den_to_floor(kd);
                let target = [f64::from(kd[0]), f64::from(kd[1]), f64::from(snapped_kd_z) + 80.0];
                let stand_xy = [kd[0] - 420.0, kd[1] + 220.0, snapped_kd_z];
                let stand_z = self.snap_perched_den_to_floor(stand_xy);
                let stand = [
                    f64::from(stand_xy[0]),
                    f64::from(stand_xy[1]),
                    f64::from(stand_z) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_loot_container && !self.loot_containers.is_empty() {
            let origin = self.mover.location;
            let chosen = self
                .loot_containers
                .containers()
                .iter()
                .filter(|c| {
                    c.is_closed()
                        && c.pos.iter().all(|v| v.is_finite())
                        && c.yaw_rad.is_finite()
                })
                .min_by(|a, b| {
                    let prio = |c: &crate::interact::LootContainer| -> u8 {
                        match c.mesh_hint {
                            crate::interact::LootContainerMeshHint::HyperionChest
                            | crate::interact::LootContainerMeshHint::TreasureChest => 0,
                            crate::interact::LootContainerMeshHint::BullymongPile => 1,
                            _ => 2,
                        }
                    };
                    let dax = f64::from(a.pos[0]) - origin[0];
                    let day = f64::from(a.pos[1]) - origin[1];
                    let da = dax * dax + day * day;
                    let dbx = f64::from(b.pos[0]) - origin[0];
                    let dby = f64::from(b.pos[1]) - origin[1];
                    let db = dbx * dbx + dby * dby;
                    prio(a)
                        .cmp(&prio(b))
                        .then_with(|| da.total_cmp(&db))
                        .then_with(|| a.id.cmp(&b.id))
                })
                .map(|c| (c.pos, c.yaw_rad));
            if let Some((cpos, cyaw)) = chosen {
                let fx = cos_f64(f64::from(cyaw));
                let fy = sin_f64(f64::from(cyaw));
                let target = [f64::from(cpos[0]), f64::from(cpos[1]), f64::from(cpos[2]) + 28.0];
                let stand = [
                    target[0] + fx * 145.0,
                    target[1] + fy * 145.0,
                    f64::from(cpos[2]) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.fast_travel_open {
            self.open_fast_travel_menu();
        }
        if actions.force_rerez {
            if self.vendors.is_open() {
                let _ = self.vendors.close();
            }
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            self.fast_travel_tunnel_sec = None;
            self.fast_travel_arrival_no_fee = false;
            let (station_loc, exit_loc, exit_rot) = self.select_active_new_u_respawn_pose(
                [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ],
                self.spawn_rotation,
            );
            self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
            let rerez_dur = self.host_down.rerez_duration_sec();
            self.host_down.force_rerez_stage();
            let _ = self.host_down.step(rerez_dur * 0.45);
        }
        if actions.force_respawn_notice {
            if self.vendors.is_open() {
                let _ = self.vendors.close();
            }
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            self.fast_travel_tunnel_sec = None;
            self.fast_travel_arrival_no_fee = false;
            let (station_loc, exit_loc, exit_rot) = self.select_active_new_u_respawn_pose(
                [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ],
                self.spawn_rotation,
            );
            self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
            let cash = self.player_money.max(250);
            self.player_money = cash;
            self.host_down.set_respawn_cash_before_fee(cash);
            let rerez_dur = self.host_down.rerez_duration_sec();
            self.host_down.force_rerez_stage();
            let _ = self.host_down.step(rerez_dur + 0.05);
        }
        if actions.second_wind && self.host_down.phase() == DownPhase::Downed {
            let victim_id = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.alive && c.id == RANGE_SKIRMISHER_ID)
                .or_else(|| self.sanctuary_range.combatants().iter().find(|c| c.alive))
                .map(|c| c.id.clone());
            if let Some(id) = victim_id {
                if let Some(ev) = self.sanctuary_range.apply_damage_by_path(&id, 1_000_000.0, false) {
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.combat_hits = stats.combat_hits.saturating_add(1);
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                    self.handle_range_kill_event(ev);
                    self.sync_sanctuary_range_snapshots();
                }
            } else {
                let sw = self.host_down.notify_enemy_killed();
                if let Some((hf, sf)) = sw.second_wind {
                    self.apply_host_second_wind(hf, sf);
                }
            }
        }
    }

    fn sync_host_down_constraints(&mut self) {
        let phase = self.host_down.phase();
        if phase != DownPhase::Alive {
            self.down_constraints = self.host_down.constraints();
            self.down_constraints_active = true;
            self.host_down_owns_constraints = true;
            self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
        } else if self.host_down_owns_constraints {
            // Host down just recovered to Alive: restore standing constraints (VM may re-apply next tick).
            self.down_constraints = self.host_down.constraints();
            self.host_down_owns_constraints = false;
            self.down_constraints_active = self.gameplay.is_some();
            self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
        }
    }

    /// Triggers bounded Helios (`Fire`) and Ruin (`Slag` / `Shock` / `Corrosive`) elemental lock bursts when
    /// `trigger_host_phaselock` locks an enemy (**UNVERIFIED** host gameplay stand-in).
    fn trigger_phaselock_elemental_burst(&mut self, step: u64, target_path: &str, orb_position: [f32; 3]) {
        let helios_rank = self.live_skill_mods.helios_rank;
        let ruin_rank = self.live_skill_mods.ruin_rank;
        if helios_rank == 0 && ruin_rank == 0 {
            return;
        }
        let Some(target) = self.target_registry.find_by_name(target_path) else {
            return;
        };
        let point = [
            f64::from(orb_position[0]),
            f64::from(orb_position[1]),
            f64::from(orb_position[2]),
        ];
        let mut discarded_impacts = Vec::new();
        if helios_rank > 0 {
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Fire, 180.0));
            self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                center: orb_position,
                radius_uu: 180.0,
            });
            let rank = f64::from(helios_rank);
            let burst = DirectHitEvent {
                projectile_id: 0,
                kind: ProjectileKind::LightBullet,
                target: Some(target),
                point,
                normal: [0.0, 0.0, 1.0],
                direction: [1.0, 0.0, 0.0],
                damage: 25.0 * rank,
                is_crit: false,
                bone_name: None,
                element: DamageElement::Fire,
                status: Some(StatusEffectSpec {
                    element: DamageElement::Fire,
                    dps: 12.0 * rank,
                    duration_s: default_status_duration_s(DamageElement::Fire),
                    base_chance: 1.0,
                }),
                owner_pawn: None,
            };
            self.apply_direct_hit(step, &burst, None, &mut discarded_impacts);
        }
        if ruin_rank > 0 {
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Fire, 160.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Shock, 190.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Corrosive, 210.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Slag, 230.0));
            self.pending_maya_vfx.push(MayaVfxEvent::RuinBurst {
                center: orb_position,
                radius_uu: 230.0,
            });
            let rank = f64::from(ruin_rank);
            if self.is_sanctuary_range_target(target_path) {
                for (elem, dps) in [
                    (RangeDamageElement::Slag, 0.0),
                    (RangeDamageElement::Shock, 10.0 * rank),
                    (RangeDamageElement::Corrosive, 10.0 * rank),
                ] {
                    if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        target_path,
                        5.0 * rank,
                        elem,
                        false,
                        dps,
                        1.0,
                        Some(point),
                    ) {
                        self.record_damaged_range_enemy(target_path, dmg_ev.killed);
                    }
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(ev);
                }
            } else {
                // Apply Slag, Shock, and Corrosive status effects for non-range targets (UNVERIFIED stand-in).
                for (elem, dps) in [
                    (DamageElement::Slag, 0.0),
                    (DamageElement::Shock, 10.0 * rank),
                    (DamageElement::Corrosive, 10.0 * rank),
                ] {
                    let spec = StatusEffectSpec {
                        element: elem,
                        dps,
                        duration_s: default_status_duration_s(elem),
                        base_chance: 1.0,
                    };
                    self.status_tracker
                        .roll_and_apply(target, spec, 1.0, 1.0, None, &mut self.loadout_rng);
                }
            }
            let burst = DirectHitEvent {
                projectile_id: 0,
                kind: ProjectileKind::LightBullet,
                target: Some(target),
                point,
                normal: [0.0, 0.0, 1.0],
                direction: [1.0, 0.0, 0.0],
                damage: 20.0 * rank,
                is_crit: false,
                bone_name: None,
                element: DamageElement::Slag,
                status: None,
                owner_pawn: None,
            };
            self.apply_direct_hit(step, &burst, None, &mut discarded_impacts);
        }
    }

    /// Current per-family reserve ammo pool for `family`.
    pub fn ammo_reserve_for(&self, family: WeaponFamily) -> i32 {
        self.ammo_reserves[family_index(family)]
    }

    /// Read-only view of Maya's live 4-slot loadout, if attached.
    pub fn loadout(&self) -> Option<&PlayLoadout> {
        self.loadout.as_ref()
    }

    /// Current monotonic loadout revision counter.
    pub fn loadout_revision(&self) -> u64 {
        self.loadout_revision
    }

    /// Explicitly sets Aim Down Sights (ADS) hold state (for headless/scripted tests without a window; lane W2B).
    pub fn set_ads_held(&mut self, ads: bool) {
        self.ads_held = ads;
        self.gun.set_aiming_down_sights(ads);
    }

    /// True while Aim Down Sights (ADS) is held.
    pub fn ads_held(&self) -> bool {
        self.ads_held
    }

    /// Read-only view of the active held [`Gun`].
    pub fn gun(&self) -> &Gun {
        &self.gun
    }

    /// Read-only view of the live [`ProjectileWorld`] simulation.
    pub fn projectile_world(&self) -> &ProjectileWorld {
        &self.projectile_world
    }

    /// Read-only view of the dedicated enemy ballistic [`ProjectileWorld`] (e.g. Bullymong thrown
    /// ice/rock boulders; **UNVERIFIED** host simulation).
    pub fn enemy_projectile_world(&self) -> &ProjectileWorld {
        &self.enemy_projectile_world
    }

    /// Read-only view of the live elemental [`TargetStatusTracker`].
    pub fn status_tracker(&self) -> &TargetStatusTracker {
        &self.status_tracker
    }

    /// Registers a targetable host enemy/dummy in [`PlayWorld`]'s projectile target registry and returns its
    /// deterministic [`ObjRef`] handle (host stand-in for testing & non-VM combat targets, **UNVERIFIED**).
    pub fn register_projectile_target(
        &mut self,
        name: impl Into<String>,
        location: V3,
        shape: Shape,
        max_hp: f64,
        surface: TargetSurface,
    ) -> ObjRef {
        self.target_registry
            .register(name, location, shape, max_hp, surface, false)
    }

    /// Current HP of a registered projectile combat target, if present.
    pub fn target_health(&self, target: ObjRef) -> Option<f64> {
        self.target_registry.target_health(target)
    }

    /// Bounded log of projectile direct, splash, and elemental DOT damage events recorded during this run.
    pub fn projectile_damage_log(&self) -> &[ProjectileDamageEvent] {
        &self.projectile_damage_log
    }

    /// Active projectile render samples from the latest simulation frame.
    pub fn last_projectile_samples(&self) -> &[ProjectileRenderSample] {
        &self.last_projectile_samples
    }

    /// Explosion VFX events emitted during the latest simulation frame.
    pub fn last_projectile_explosions(&self) -> &[ExplosionVfxEvent] {
        &self.last_projectile_explosions
    }

    /// Connects an [`ActionBridge`] populated by [`InputCollector::take`] so interactive `E`/`R`/`F` presses reach
    /// [`PlayWorld::step`] alongside [`HostCommand::PlayActions`].
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> PlayWorld {
        if let Some(prev) = self.action_bridge.as_ref()
            && wave5_bridge_key(prev) != wave5_bridge_key(&bridge)
        {
            remove_wave5_bridge_channel(prev);
        }
        bridge.set_user_options(&self.user_options);
        if self.user_options_fov_override {
            let _ = publish_wave5_user_options(&bridge, self.user_options);
        }
        clear_kismet_presentation(&bridge);
        self.kismet_bridge_needs_clear = true;
        self.action_bridge = Some(bridge);
        self
    }

    /// Replaces the script with an extended [`PlayScript`] (preserving `walk` segments plus per-segment
    /// `interact`, `reload`, and `phaselock` actions).
    pub fn with_play_script(mut self, play_script: PlayScript) -> PlayWorld {
        self.script = Some(ScriptCursor::new(play_script.segments, step_seconds()));
        self.script_actions = play_script.actions;
        self.segment_action_fired = None;
        self
    }

    /// The same play run on a loaded world (lane H-WORLD): `world` is ticked once per step, after the mover, and
    /// `pawns` (the world as loaded) go out in the snapshots until the first tick.
    pub fn with_world(mut self, world: Box<dyn WorldTick>, pawns: Vec<crate::world::PawnActor>) -> PlayWorld {
        self.loaded = Some(world);
        let last = WorldFrame { pawns, ..WorldFrame::default() };
        self.stats.borrow_mut().world = Some(WorldStats { last, ..WorldStats::default() });
        self
    }

    /// Attaches a full Wave-2 [`GameplayStep`] driver (lane H-PLAY-SYNC, `ParityMode::Off` only):
    /// syncs H4 `Mover` <-> world player pawn, gates inputs/movement/view through `DownConstraints`,
    /// and drives AI, weapon combat, interact/Phaselock, down-state/respawn, pawn snapshots, and headless UI.
    pub fn with_gameplay_world(mut self, gameplay: Box<dyn GameplayStep>) -> PlayWorld {
        self.attach_gameplay_world(gameplay);
        self
    }

    /// Attaches a non-blocking background `GameplayWorldLink` receiver (Wave 6 W6-9 instant-launch):
    /// Frame 1 presents immediately while `ParityMode::Off` world bring-up finishes off-thread and
    /// attaches automatically on the first `step()` tick after completion (`UNVERIFIED`).
    pub fn with_pending_gameplay_world(
        mut self,
        rx: std::sync::mpsc::Receiver<
            Result<(world_sync::GameplayWorldLink, crate::world::LoadSummary), String>,
        >,
    ) -> PlayWorld {
        self.pending_gameplay_world = Some(rx);
        self
    }

    fn attach_gameplay_world(&mut self, gameplay: Box<dyn GameplayStep>) {
        let initial_frame = gameplay.initial_frame();
        let initial_pawns = gameplay.initial_pawn_snapshots();
        let initial_constraints = gameplay.initial_down_constraints();
        let mut initial_hud = gameplay.initial_hud();
        self.apply_campaign_vitals_to_hud(&mut initial_hud);
        let initial_ui = gameplay.initial_ui();
        let initial_kismet_active = gameplay.initial_kismet_active();
        self.down_constraints = initial_constraints;
        self.down_constraints_active = true;
        self.last_pawn_snapshots = Some(initial_pawns);
        self.last_hud = Some(initial_hud.clone());
        self.last_ui = initial_ui.clone();
        self.live_kismet_camera_fade = None;
        self.live_matinee_presentation = crate::world::matinee::MatineePresentationFrame::default();
        self.live_matinee_director_camera = None;
        self.kismet_live_telemetry = KismetLiveTelemetry::default();
        self.kismet_dialog_dedup_set.clear();
        self.kismet_dialog_dedup_ring.clear();
        self.kismet_dispatched_event_names.clear();
        self.kismet_dispatched_event_names_ring.clear();
        self.kismet_dispatched_short_ids.clear();
        self.kismet_dispatched_short_ids_ring.clear();
        self.recent_kismet_ai_cmds.clear();
        self.recent_kismet_mission_cmds.clear();
        self.late_attached_kismet_opening_vo_suppressed = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_opening_late_attach_grace);
        self.set_kismet_live_authority_internal(initial_kismet_active);
        self.kismet_bridge_needs_clear = true;
        if let Some(bridge) = self.action_bridge.as_ref() {
            clear_kismet_presentation(bridge);
            if self.live_planted_shovel_visible {
                publish_kismet_presentation(
                    bridge,
                    KismetPresentationBridgeUpdate {
                        visibility_overrides: vec![(
                            "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                            true,
                        )],
                        ..KismetPresentationBridgeUpdate::default()
                    },
                );
            }
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.world = Some(WorldStats { last: initial_frame, ..WorldStats::default() });
            stats.hud = Some(initial_hud);
            stats.ui = initial_ui;
        }
        self.gameplay = Some(gameplay);
    }

    /// Returns `true` while a live non-halted VM `KismetRuntime` holds authority over map opening
    /// dialogs, fades, Matinee presentation, and Kismet commands (`Phase 4A`; **UNVERIFIED**).
    pub fn kismet_live_authority(&self) -> bool {
        self.kismet_live_authority
    }

    /// Borrows the bounded live VM-native Kismet + Matinee telemetry snapshot (`Phase 4A`; **UNVERIFIED**).
    pub fn kismet_live_telemetry(&self) -> &KismetLiveTelemetry {
        &self.kismet_live_telemetry
    }

    /// Borrows the active sanitized live `SeqAct_CameraFade` state, if any (`Phase 4A`; **UNVERIFIED**).
    pub fn live_kismet_camera_fade(&self) -> Option<&ow_mission::kismet::KismetCameraFadeState> {
        self.live_kismet_camera_fade.as_ref()
    }

    /// Borrows the latest sanitized live `MatineePresentationFrame` (`Phase 4A`; **UNVERIFIED**).
    pub fn live_matinee_presentation(&self) -> &crate::world::matinee::MatineePresentationFrame {
        &self.live_matinee_presentation
    }

    /// Borrows the bounded FIFO log of recent live `KismetAiCommand`s (`Phase 4A`; **UNVERIFIED**).
    pub fn recent_kismet_ai_cmds(
        &self,
    ) -> &std::collections::VecDeque<ow_mission::kismet::KismetAiCommand> {
        &self.recent_kismet_ai_cmds
    }

    /// Borrows the bounded FIFO log of recent live `KismetMissionCommand`s (`Phase 4A`; **UNVERIFIED**).
    pub fn recent_kismet_mission_cmds(
        &self,
    ) -> &std::collections::VecDeque<ow_mission::kismet::KismetMissionCommand> {
        &self.recent_kismet_mission_cmds
    }

    /// Drains all buffered dynamic actor visibility overrides (`(actor_path, visible)`) queued by
    /// live Kismet `SeqAct_ToggleHidden` / Matinee `InterpTrackVisibility` (Wave A2-1; **UNVERIFIED**).
    pub fn take_pending_visibility_overrides(&mut self) -> Vec<(String, bool)> {
        self.pending_visibility_overrides.drain(..).collect()
    }

    /// Read-only view of queued dynamic actor visibility overrides awaiting drain (Wave A2-1; **UNVERIFIED**).
    pub fn pending_visibility_overrides(&self) -> &std::collections::VecDeque<(String, bool)> {
        &self.pending_visibility_overrides
    }

    /// Authoritative live Kismet `ShovelSwitch` value (`1` = held in hand, `0` = planted/hidden),
    /// if received from `Behavior_ChangeInstanceDataSwitch` (Wave A2-1; **UNVERIFIED**).
    pub fn live_claptrap_shovel_switch(&self) -> Option<i32> {
        self.live_claptrap_shovel_switch
    }

    /// True once live Kismet unhid the planted snow shovel `InterpActor_30` (Wave A2-1; **UNVERIFIED**).
    pub fn live_planted_shovel_visible(&self) -> bool {
        self.live_planted_shovel_visible
    }

    /// Active cinematic mode toggled by `Engine.SeqAct_ToggleCinematicMode` (Wave A2-1; **UNVERIFIED**).
    pub fn live_kismet_cinematic_mode(&self) -> Option<bool> {
        self.live_kismet_cinematic_mode
    }

    /// Active player input lock toggled by `Engine.SeqAct_ToggleInput` (Wave A2-1; **UNVERIFIED**).
    pub fn live_kismet_input_locked(&self) -> Option<bool> {
        self.live_kismet_input_locked
    }

    /// Borrows the bounded FIFO log of recent live `KismetSwitchCommand`s (Wave A2-1; **UNVERIFIED**).
    pub fn recent_kismet_switch_cmds(
        &self,
    ) -> &std::collections::VecDeque<crate::world::kismet_runtime::KismetSwitchCommand> {
        &self.recent_kismet_switch_cmds
    }

    /// Borrows the bounded FIFO log of recent live `KismetAttachmentCommand`s (Wave A2-1; **UNVERIFIED**).
    pub fn recent_kismet_attachment_cmds(
        &self,
    ) -> &std::collections::VecDeque<crate::world::kismet_runtime::KismetAttachmentCommand> {
        &self.recent_kismet_attachment_cmds
    }

    /// Clears buffered dynamic actor visibility overrides, `ShovelSwitch` lockstep state, and
    /// Kismet cinematic/input flags on map reload or reset (Wave A2-1; **UNVERIFIED**).
    pub fn reset_kismet_dynamic_actor_state(&mut self) {
        self.pending_visibility_overrides.clear();
        self.recent_kismet_switch_cmds.clear();
        self.recent_kismet_attachment_cmds.clear();
        self.live_claptrap_shovel_switch = None;
        self.live_planted_shovel_visible = false;
        self.live_kismet_cinematic_mode = None;
        self.live_kismet_input_locked = None;
        if let Some(bridge) = self.action_bridge.as_ref() {
            queue_bridge_map_audio_stop(bridge);
            publish_kismet_presentation(
                bridge,
                KismetPresentationBridgeUpdate {
                    reset_actor_visibility: true,
                    ..KismetPresentationBridgeUpdate::default()
                },
            );
        }
    }

    fn push_pending_visibility_override(&mut self, actor_path: String, visible: bool) {
        if actor_path.trim().is_empty() {
            return;
        }
        if self.pending_visibility_overrides.len() >= MAX_PENDING_VISIBILITY_OVERRIDES {
            self.pending_visibility_overrides.pop_front();
        }
        self.pending_visibility_overrides.push_back((actor_path, visible));
    }

    /// Lockstep animation-clock shovel handoff on `Glacial_P` (`UNVERIFIED`):
    /// at `Act1SnowWake.elapsed_sec >= OPENING_ACT1_SHOVEL_DETACH_SEC` (`22.75 s`) or upon
    /// entering `Act2WelcomeEcho` / `Complete`, immediately unhide planted snow shovel
    /// `InterpActor_30` and detach Claptrap's held hand shovel (`ShovelSwitch = 0`) even if
    /// async `ow-world-bringup` is still loading, attached late, or halted.
    fn sync_glacial_shovel_lockstep(&mut self) {
        if !crate::ai::is_glacial_story_map(&self.map_label) || self.live_planted_shovel_visible {
            return;
        }
        if !self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach)
        {
            return;
        }
        let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
        self.live_planted_shovel_visible = true;
        self.live_claptrap_shovel_switch = Some(0);
        self.push_pending_visibility_override(planted_path.clone(), true);
        if let Some(bridge) = self.action_bridge.as_ref() {
            publish_kismet_presentation(
                bridge,
                KismetPresentationBridgeUpdate {
                    visibility_overrides: vec![(planted_path, true)],
                    ..KismetPresentationBridgeUpdate::default()
                },
            );
        }
    }

    fn set_kismet_live_authority_internal(&mut self, active: bool) {
        self.kismet_live_authority = active;
        self.kismet_live_telemetry.authority_active = active;
        if let Some(ec) = self.early_campaign.as_mut() {
            ec.set_kismet_live_authority(active);
        }
        self.campaign_missions.set_kismet_live_authority(active);
    }

    /// Consumes ALL 7 live VM-native Kismet + Matinee output channels plus diagnostics returned on
    /// [`GameplayStepReply`] (`Phase 4A`; **UNVERIFIED** in game):
    /// 1. `kismet_dialogs` -> deduplicated 1:1 `VoiceOverBus` (`ak_event_id`) + bounded subtitle queue
    /// 2. `kismet_camera_fade` -> finite-clamped fullscreen camera fade overlay (`PlayWorld` + `PlayDrawer`)
    /// 3. `matinee_presentation` -> finite-guarded director camera, fade, slomo, color scale, anim controls, AkEvents, material scalars
    /// 4. `kismet_population_cmds` -> `WorldEncounterDirector` (`Enable`/`Disable`/`Spawn`/`ResetCount`)
    /// 5. `kismet_door_cmds` -> `DoorsState` (`Open`/`Close`/`Toggle`/`Lock`/`Unlock`) + audio cues
    /// 6. `kismet_ai_cmds` -> bounded runtime log + telemetry
    /// 7. `kismet_mission_cmds` -> bounded runtime log + telemetry
    fn consume_live_kismet_reply(
        &mut self,
        reply: &world_sync::GameplayStepReply,
        frame_story_dialogs: &mut Vec<DialogLineRequest>,
        frame_door_audio_cues: &mut Vec<DoorAudioCue>,
    ) {
        let diag = &reply.kismet_diagnostics;
        self.kismet_live_telemetry.last_diagnostics = diag.clone();

        if reply.world_frame.halted.is_some() {
            let preserve_planted_shovel = self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
            self.set_kismet_live_authority_internal(false);
            self.live_kismet_camera_fade = None;
            self.live_matinee_director_camera = None;
            self.live_matinee_presentation =
                crate::world::matinee::MatineePresentationFrame::default();
            self.pending_visibility_overrides.clear();
            if preserve_planted_shovel {
                self.live_claptrap_shovel_switch = Some(0);
                self.live_planted_shovel_visible = true;
            } else {
                self.live_claptrap_shovel_switch = None;
                self.live_planted_shovel_visible = false;
            }
            self.live_kismet_cinematic_mode = None;
            self.live_kismet_input_locked = None;
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
                if preserve_planted_shovel {
                    publish_kismet_presentation(
                        bridge,
                        KismetPresentationBridgeUpdate {
                            visibility_overrides: vec![(
                                "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                                true,
                            )],
                            ..KismetPresentationBridgeUpdate::default()
                        },
                    );
                }
                self.kismet_bridge_needs_clear = false;
            }
            return;
        } else {
            let reply_has_live_kismet = diag.sequences_indexed > 0
                || diag.ops_indexed > 0
                || diag.impulses_executed > 0
                || !reply.kismet_dialogs.is_empty()
                || reply.kismet_camera_fade.is_some()
                || !reply.kismet_population_cmds.is_empty()
                || !reply.kismet_door_cmds.is_empty()
                || !reply.kismet_ai_cmds.is_empty()
                || !reply.kismet_mission_cmds.is_empty()
                || !reply.visibility_overrides.is_empty()
                || !reply.switch_commands.is_empty()
                || !reply.attachment_commands.is_empty()
                || reply.cinematic_mode.is_some()
                || reply.input_locked.is_some()
                || reply.matinee_presentation.director_camera.is_some()
                || reply.matinee_presentation.fade_alpha.is_some()
                || reply.matinee_presentation.slomo_scale.is_some()
                || reply.matinee_presentation.color_scale.is_some()
                || !reply.matinee_presentation.anim_controls.is_empty()
                || !reply.matinee_presentation.ak_events.is_empty()
                || !reply.matinee_presentation.material_scalars.is_empty();
            if reply_has_live_kismet {
                self.set_kismet_live_authority_internal(true);
                self.kismet_live_telemetry.ticks_with_live_kismet = self
                    .kismet_live_telemetry
                    .ticks_with_live_kismet
                    .saturating_add(1);
            }
        }

        // 1. Live cooked `KismetDialogCommand`s -> 1:1 `VoiceOverBus` (`ak_event_id`) + bounded subtitle queue.
        for cmd in &reply.kismet_dialogs {
            self.kismet_live_telemetry.dialogs_received = self
                .kismet_live_telemetry
                .dialogs_received
                .saturating_add(1);
            let event_trimmed = cmd.event_name.trim();
            if cmd.ak_event_id.is_none() && event_trimmed.is_empty() {
                continue;
            }
            // When async `ow-world-bringup` attached late (`T_attach > 0.5 s` into Act 1),
            // suppress shifted-late Kismet Act 1 intro dialogs (`01a` / `02` / `04`) BEFORE
            // recording them in `kismet_dispatched_*` or `early_campaign` so
            // `EarlyCampaignController`'s synced opening clock still plays any unplayed lines
            // cleanly on beat (`UNVERIFIED`).
            if self.late_attached_kismet_opening_vo_suppressed
                && self.early_campaign.as_ref().is_some_and(|ec| {
                    ec.is_act1_intro_dialog_event(
                        cmd.ak_event_id,
                        (!event_trimmed.is_empty()).then_some(event_trimmed),
                    )
                })
            {
                self.kismet_live_telemetry.dialogs_deduplicated = self
                    .kismet_live_telemetry
                    .dialogs_deduplicated
                    .saturating_add(1);
                continue;
            }
            let source_key = cmd
                .tag_path
                .as_deref()
                .or(cmd.group_path.as_deref())
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let event_lower = event_trimmed.to_ascii_lowercase();
            let dedup_key = KismetDialogDedupKey {
                source_key,
                event_name: event_lower.clone(),
                ak_event_id: cmd.ak_event_id,
            };
            let dup_exact = self.kismet_dialog_dedup_set.contains(&dedup_key);
            let dup_short_id = cmd
                .ak_event_id
                .is_some_and(|sid| self.kismet_dispatched_short_ids.contains(&sid));
            if dup_exact || dup_short_id {
                self.kismet_live_telemetry.dialogs_deduplicated = self
                    .kismet_live_telemetry
                    .dialogs_deduplicated
                    .saturating_add(1);
                continue;
            }
            if self.kismet_dialog_dedup_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                && let Some(evicted) = self.kismet_dialog_dedup_ring.pop_front()
            {
                self.kismet_dialog_dedup_set.remove(&evicted);
            }
            self.kismet_dialog_dedup_set.insert(dedup_key.clone());
            self.kismet_dialog_dedup_ring.push_back(dedup_key);
            if !event_lower.is_empty() && !self.kismet_dispatched_event_names.contains(&event_lower) {
                if self.kismet_dispatched_event_names_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                    && let Some(evicted) = self.kismet_dispatched_event_names_ring.pop_front()
                {
                    self.kismet_dispatched_event_names.remove(&evicted);
                }
                self.kismet_dispatched_event_names.insert(event_lower.clone());
                self.kismet_dispatched_event_names_ring.push_back(event_lower);
            }
            if let Some(sid) = cmd.ak_event_id
                && !self.kismet_dispatched_short_ids.contains(&sid)
            {
                if self.kismet_dispatched_short_ids_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                    && let Some(evicted) = self.kismet_dispatched_short_ids_ring.pop_front()
                {
                    self.kismet_dispatched_short_ids.remove(&evicted);
                }
                self.kismet_dispatched_short_ids.insert(sid);
                self.kismet_dispatched_short_ids_ring.push_back(sid);
            }
            // Wire bidirectional per-event VO dedup into `early_campaign` so live Kismet dialog
            // and fallback opening VO never silence unrelated lines or double-play fired lines.
            if let Some(ec) = self.early_campaign.as_mut() {
                let newly_fired = ec.mark_live_kismet_vo_pair(
                    cmd.ak_event_id,
                    (!event_trimmed.is_empty()).then_some(event_trimmed),
                );
                if !newly_fired {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
            }

            let speaker = resolve_kismet_dialog_speaker(cmd);
            let subtitle = if !event_trimmed.is_empty() {
                self.text_catalog
                    .as_ref()
                    .and_then(|cat| cat.subtitle_for_event(event_trimmed))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            let delay_dur = if cmd.output_delay_sec.is_finite() && cmd.output_delay_sec > 0.0 {
                cmd.output_delay_sec.clamp(0.5, 22.0)
            } else {
                0.0
            };
            let duration_sec = if !subtitle.is_empty() {
                Self::dialog_subtitle_duration_sec(&subtitle, None)
                    .max(delay_dur)
                    .clamp(1.2, 22.0)
            } else if delay_dur > 0.0 {
                delay_dur.clamp(1.2, 22.0)
            } else {
                2.5
            };

            let line_id = self.next_kismet_dialog_line_id;
            self.next_kismet_dialog_line_id = self.next_kismet_dialog_line_id.saturating_add(1);
            let req = DialogLineRequest {
                line_id,
                speaker: speaker.clone(),
                subtitle_text: subtitle.clone(),
                portrait_hint: (!speaker.is_empty()).then(|| speaker.clone()),
                wem_source_id: None,
                ak_event_id: cmd.ak_event_id,
                event_name: (!event_trimmed.is_empty()).then(|| event_trimmed.to_string()),
                is_echo: cmd.is_echo,
                priority: 96,
                fallback_duration_sec: duration_sec,
            };
            frame_story_dialogs.push(req);
            if !subtitle.is_empty() {
                self.enqueue_dialog_subtitle(&speaker, &subtitle, duration_sec);
            }
            self.kismet_live_telemetry.dialogs_dispatched = self
                .kismet_live_telemetry
                .dialogs_dispatched
                .saturating_add(1);
            if cmd.ak_event_id.is_some() {
                self.kismet_live_telemetry.dialogs_with_short_id = self
                    .kismet_live_telemetry
                    .dialogs_with_short_id
                    .saturating_add(1);
            }
        }

        // 2. Live `KismetCameraFadeState` -> sanitized finite `[0.0, 1.0]` overlay state.
        self.live_kismet_camera_fade = reply
            .kismet_camera_fade
            .as_ref()
            .map(sanitize_kismet_camera_fade);
        if self
            .live_kismet_camera_fade
            .as_ref()
            .is_some_and(|f| f.alpha > 0.001)
        {
            self.kismet_live_telemetry.camera_fade_frames = self
                .kismet_live_telemetry
                .camera_fade_frames
                .saturating_add(1);
        }

        // 3. Live `MatineePresentationFrame` -> director camera, fade, slomo, color scale, anim controls, AkEvents, scalars.
        let clean_matinee = sanitize_matinee_presentation(&reply.matinee_presentation);
        if clean_matinee.director_camera.is_some() {
            self.kismet_live_telemetry.matinee_director_frames = self
                .kismet_live_telemetry
                .matinee_director_frames
                .saturating_add(1);
        }
        if !clean_matinee.anim_controls.is_empty() {
            self.kismet_live_telemetry.matinee_anim_controls_received = self
                .kismet_live_telemetry
                .matinee_anim_controls_received
                .saturating_add(clean_matinee.anim_controls.len() as u64);
        }
        if !clean_matinee.material_scalars.is_empty() {
            self.kismet_live_telemetry.matinee_material_scalars_received = self
                .kismet_live_telemetry
                .matinee_material_scalars_received
                .saturating_add(clean_matinee.material_scalars.len() as u64);
        }
        let mut matinee_ak_names = Vec::new();
        for ev in &clean_matinee.ak_events {
            let trimmed = ev.event_name.trim();
            if trimmed.is_empty() {
                continue;
            }
            if crate::audio::is_vo_event_name(trimmed) {
                let lower = trimmed.to_ascii_lowercase();
                let alt_lower = lower
                    .strip_prefix("ak_")
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("ak_{lower}"));
                let already_dispatched = self.kismet_dispatched_event_names.contains(&lower)
                    || self.kismet_dispatched_event_names.contains(&alt_lower);
                let newly_marked = self
                    .early_campaign
                    .as_mut()
                    .map_or(true, |ec| ec.mark_live_kismet_vo_fired(trimmed));
                if already_dispatched || !newly_marked {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
                if !self.kismet_dispatched_event_names.contains(&lower) {
                    if self.kismet_dispatched_event_names_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                        && let Some(evicted) = self.kismet_dispatched_event_names_ring.pop_front()
                    {
                        self.kismet_dispatched_event_names.remove(&evicted);
                    }
                    self.kismet_dispatched_event_names.insert(lower.clone());
                    self.kismet_dispatched_event_names_ring.push_back(lower.clone());
                }
                let is_echo = lower.contains("_echo");
                let speaker = resolve_dialog_speaker_from_event_name(trimmed, is_echo);
                let subtitle = self
                    .text_catalog
                    .as_ref()
                    .and_then(|cat| cat.subtitle_for_event(trimmed))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_string();
                let duration_sec = if !subtitle.is_empty() {
                    Self::dialog_subtitle_duration_sec(&subtitle, None).clamp(1.2, 22.0)
                } else {
                    crate::audio::DEFAULT_DIALOG_FALLBACK_SEC
                };
                let line_id = self.next_kismet_dialog_line_id;
                self.next_kismet_dialog_line_id = self.next_kismet_dialog_line_id.saturating_add(1);
                frame_story_dialogs.push(DialogLineRequest {
                    line_id,
                    speaker: speaker.clone(),
                    subtitle_text: subtitle.clone(),
                    portrait_hint: (!speaker.is_empty()).then(|| speaker.clone()),
                    wem_source_id: None,
                    ak_event_id: None,
                    event_name: Some(trimmed.to_string()),
                    is_echo,
                    priority: 96,
                    fallback_duration_sec: duration_sec,
                });
                if !subtitle.is_empty() {
                    self.enqueue_dialog_subtitle(&speaker, &subtitle, duration_sec);
                }
                self.kismet_live_telemetry.dialogs_dispatched = self
                    .kismet_live_telemetry
                    .dialogs_dispatched
                    .saturating_add(1);
                continue;
            }
            self.kismet_live_telemetry.matinee_ak_events_dispatched = self
                .kismet_live_telemetry
                .matinee_ak_events_dispatched
                .saturating_add(1);
            let cooked_eye_rip_auth = self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::has_cooked_eye_rip_audio_authority)
                || self.cooked_eye_rip_matinee.as_ref().is_some_and(|m| {
                    !m.bullymong.ak_events.is_empty() || !m.claptrap.ak_events.is_empty()
                });
            if !cooked_eye_rip_auth
                && let Some(cue) = crate::audio::cues::eye_rip_cue_for_token(trimmed)
                && !self.pending_extra_audio_cues.contains(&cue)
            {
                self.push_audio_cue(cue);
            }
            if matinee_ak_names.len() < MAX_KISMET_MATINEE_ITEMS {
                matinee_ak_names.push(ev.event_name.clone());
            }
        }
        // 3b. Live dynamic actor visibility overrides (`SeqAct_ToggleHidden` / `InterpTrackVisibility`),
        //     `Behavior_ChangeInstanceDataSwitch` (`ShovelSwitch`), `SeqAct_AttachToActor`, and
        //     cinematic/input lock states (Wave A2-1; **UNVERIFIED**).
        let past_glacial_shovel_detach = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
        let mut bridged_visibility_overrides: Vec<(String, bool)> = Vec::new();
        let mut interp_actor_30_unhidden_this_tick = false;
        let mut interp_actor_30_hidden_this_tick = false;
        for (actor_path, visible) in &reply.visibility_overrides {
            let trimmed = actor_path.trim();
            if trimmed.is_empty() {
                continue;
            }
            let leaf = trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed);
            if leaf.eq_ignore_ascii_case("InterpActor_30") && !*visible && past_glacial_shovel_detach {
                // Late-attaching Kismet must never re-hide `InterpActor_30` once the animation
                // clock has already passed the `22.75 s` shovel-planting handoff (`UNVERIFIED`).
                continue;
            }
            self.push_pending_visibility_override(trimmed.to_string(), *visible);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((trimmed.to_string(), *visible));
            }
            if leaf.eq_ignore_ascii_case("InterpActor_30") {
                self.live_planted_shovel_visible = *visible;
                if *visible {
                    interp_actor_30_unhidden_this_tick = true;
                } else {
                    interp_actor_30_hidden_this_tick = true;
                }
            }
        }

        let mut shovel_switch_detached_this_tick = false;
        let mut shovel_switch_attached_this_tick = false;
        for cmd in &reply.switch_commands {
            if self.recent_kismet_switch_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_switch_cmds.pop_front();
            }
            self.recent_kismet_switch_cmds.push_back(cmd.clone());
            if cmd.switch_name.eq_ignore_ascii_case("ShovelSwitch") {
                if cmd.new_value != 0 && past_glacial_shovel_detach {
                    // Late-attaching `ow-world-bringup` firing `SeqAct_ApplyBehavior_3`
                    // (`ShovelSwitch = 1`) after `22.75 s` must NEVER re-attach the shovel to
                    // Claptrap's hand or re-hide `InterpActor_30` (`UNVERIFIED`).
                    continue;
                }
                self.live_claptrap_shovel_switch = Some(cmd.new_value);
                if cmd.new_value == 0 {
                    shovel_switch_detached_this_tick = true;
                } else {
                    shovel_switch_attached_this_tick = true;
                }
            }
        }

        // ShovelSwitch <-> InterpActor_30 lockstep: Claptrap's held hand-shovel (`Bone_FingerR_A`)
        // never disappears before the planted snow shovel (`InterpActor_30`) becomes visible, and
        // both shovels never appear simultaneously (Wave A2-1; **UNVERIFIED**).
        if interp_actor_30_unhidden_this_tick {
            self.live_claptrap_shovel_switch = Some(0);
        } else if shovel_switch_detached_this_tick && !self.live_planted_shovel_visible {
            let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
            self.push_pending_visibility_override(planted_path.clone(), true);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((planted_path, true));
            }
            self.live_planted_shovel_visible = true;
        } else if shovel_switch_attached_this_tick
            && !interp_actor_30_hidden_this_tick
            && self.live_planted_shovel_visible
        {
            let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
            self.push_pending_visibility_override(planted_path.clone(), false);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((planted_path, false));
            }
            self.live_planted_shovel_visible = false;
        }

        for cmd in &reply.attachment_commands {
            if self.recent_kismet_attachment_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_attachment_cmds.pop_front();
            }
            self.recent_kismet_attachment_cmds.push_back(cmd.clone());
        }
        if reply.cinematic_mode.is_some() {
            self.live_kismet_cinematic_mode = reply.cinematic_mode;
        }
        if reply.input_locked.is_some() {
            self.live_kismet_input_locked = reply.input_locked;
        }

        self.live_matinee_director_camera = clean_matinee.director_camera.clone();
        let suppress_fade = self.script.is_some() || self.fly.is_some();
        let bridge_update = KismetPresentationBridgeUpdate {
            camera_fade: if suppress_fade {
                None
            } else {
                self.live_kismet_camera_fade.clone()
            },
            matinee_fade_alpha: if suppress_fade {
                None
            } else {
                clean_matinee.fade_alpha
            },
            matinee_color_scale: clean_matinee.color_scale,
            matinee_slomo_scale: clean_matinee.slomo_scale,
            matinee_ak_events: matinee_ak_names,
            visibility_overrides: bridged_visibility_overrides,
            reset_actor_visibility: false,
        };
        self.live_matinee_presentation = clean_matinee;
        if let Some(bridge) = self.action_bridge.as_ref() {
            publish_kismet_presentation(bridge, bridge_update);
            self.kismet_bridge_needs_clear = true;
        }

        // 4. Live `KismetPopulationCommand`s -> `WorldEncounterDirector`.
        self.apply_kismet_population_commands(&reply.kismet_population_cmds);

        // 5. Live `KismetDoorCommand`s -> `DoorsState` (animates & toggles collision on the same tick).
        self.apply_kismet_door_commands(&reply.kismet_door_cmds, frame_door_audio_cues);

        // 5b. Live `KismetCollisionToggleCommand`s -> `LevelCollision` (`DynamicBlockingVolume`).
        if !reply.kismet_collision_toggles.is_empty() {
            let _ = self.apply_kismet_collision_toggles(&reply.kismet_collision_toggles);
        }

        // 6. Live `KismetAiCommand`s -> bounded runtime log + telemetry.
        for cmd in &reply.kismet_ai_cmds {
            self.kismet_live_telemetry.ai_cmds_received = self
                .kismet_live_telemetry
                .ai_cmds_received
                .saturating_add(1);
            if self.recent_kismet_ai_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_ai_cmds.pop_front();
            }
            self.recent_kismet_ai_cmds.push_back(cmd.clone());
        }

        // 7. Live `KismetMissionCommand`s -> dispatch (`Ep1_Clap_KillYou`, mission start/complete)
        //    + bounded runtime log & telemetry.
        for cmd in &reply.kismet_mission_cmds {
            self.kismet_live_telemetry.mission_cmds_received = self
                .kismet_live_telemetry
                .mission_cmds_received
                .saturating_add(1);
            if self.recent_kismet_mission_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_mission_cmds.pop_front();
            }
            self.recent_kismet_mission_cmds.push_back(cmd.clone());
            if let Some(ec) = self.early_campaign.as_mut() {
                let _ = ec.apply_kismet_mission_command(
                    &cmd.action,
                    cmd.mission_path.as_deref(),
                    cmd.objective_name.as_deref(),
                    cmd.event_name.as_deref(),
                    &mut self.doors,
                );
            }
        }
    }

    fn apply_kismet_door_commands(
        &mut self,
        cmds: &[ow_mission::kismet::KismetDoorCommand],
        frame_door_audio_cues: &mut Vec<DoorAudioCue>,
    ) {
        if cmds.is_empty() {
            return;
        }
        for cmd in cmds {
            self.kismet_live_telemetry.door_cmds_received = self
                .kismet_live_telemetry
                .door_cmds_received
                .saturating_add(1);
            if self.doors.is_empty() || cmd.targets.is_empty() {
                continue;
            }
            let Some(op) = parse_kismet_door_action(cmd) else {
                continue;
            };
            let mut matched_indices: Vec<usize> = Vec::new();
            for (idx, door) in self.doors.doors().iter().enumerate() {
                if cmd
                    .targets
                    .iter()
                    .any(|target| kismet_door_matches_target(door, target))
                {
                    matched_indices.push(idx);
                }
            }
            if matched_indices.is_empty() {
                continue;
            }
            let mut applied_any = false;
            for idx in matched_indices {
                match op {
                    KismetDoorOp::Open => {
                        if let Some(cue) = self.doors.set_open_index(idx, true) {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Close => {
                        if let Some(cue) = self.doors.set_open_index(idx, false) {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Toggle => {
                        if let Some(cue) = self.doors.toggle_index(idx) {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Unlock => {
                        if let Some(door) = self.doors.doors_mut().get_mut(idx) {
                            let was_locked = door.is_locked();
                            door.lock_state = crate::doors::DoorLockState::Unlocked;
                            if was_locked {
                                applied_any = true;
                            }
                        }
                    }
                    KismetDoorOp::Lock => {
                        if let Some(door) = self.doors.doors_mut().get_mut(idx) {
                            let was_unlocked = !door.is_locked();
                            door.lock_state = crate::doors::DoorLockState::LockedByStory {
                                reason: "Locked".to_string(),
                            };
                            if was_unlocked {
                                applied_any = true;
                            }
                        }
                    }
                }
            }
            if applied_any {
                self.kismet_live_telemetry.door_cmds_applied = self
                    .kismet_live_telemetry
                    .door_cmds_applied
                    .saturating_add(1);
            }
        }
    }

    fn poll_pending_gameplay_world(&mut self) {
        let outcome = match self.pending_gameplay_world.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(res) => Some(Ok(res)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => return,
        };
        let Some(outcome) = outcome else {
            return;
        };
        self.pending_gameplay_world = None;
        match outcome {
            Ok(Ok((link, summary))) => {
                print!("{}", summary.text());
                self.attach_gameplay_world(Box::new(link) as Box<dyn GameplayStep>);
            }
            Ok(Err(e)) => {
                eprintln!(
                    "world: async bring-up stopped ({e}); continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
            }
            Err(()) => {
                eprintln!(
                    "world: async bring-up thread exited; continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
            }
        }
    }

    /// Attaches a standalone headless Ruffle UI host (used when running without a `GameplayWorld`, e.g.
    /// `--no-world --ui-swf`).
    pub fn with_headless_ui(mut self, mut ui: HeadlessUiHost) -> PlayWorld {
        let snap = ui.snapshot();
        self.last_ui = Some(snap.clone());
        self.stats.borrow_mut().ui = Some(snap);
        self.headless_ui = Some(ui);
        self
    }

    /// The same world with `gun` held, `labels` naming each brush's placement (by `Brush::source`) in the shot log,
    /// and each shot printed as it fires when `echo` is set.
    pub fn with_gun(mut self, gun: Gun, labels: Vec<String>, echo: bool) -> PlayWorld {
        self.gun = gun;
        self.labels = labels;
        self.echo = echo;
        self
    }

    /// Attaches Maya's 4-slot rolled loadout (`PlayLoadout`) together with live `WeaponFeel` and
    /// `PhaselockPlayState` (lane G4; **UNVERIFIED** host gameplay).
    pub fn with_loadout(mut self, loadout: PlayLoadout) -> PlayWorld {
        if let Some(slot) = loadout.active_slot() {
            self.gun = slot.gun.clone();
            self.pending_gun_swap = Some(slot.gun.clone());
        }
        self.loadout = Some(loadout);
        self.sync_ads_weapon_optic();
        self.sync_active_weapon_skill_modifiers();
        self
    }

    fn active_weapon_family(&self) -> WeaponFamily {
        self.loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.weapon_type)
            .unwrap_or(WeaponFamily::Pistol)
    }

    /// Infers the active weapon slot's [`WeaponOpticKind`] (`IronSights`, `ReflexSight`, or
    /// `MagnifyingScope`) directly from `PlayLoadout`'s active [`LoadoutSlot`] (weapon family,
    /// Gestalt / non-Gestalt sight part hints, or title fallback; lane WE-INT / WE1; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
    pub fn active_weapon_optic_kind(&self) -> WeaponOpticKind {
        let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) else {
            return infer_weapon_optic_kind(self.active_weapon_family(), None);
        };
        if matches!(slot.weapon_type, WeaponFamily::SniperRifle) {
            let has_unscoped_sniper_sight = slot
                .gestalt_fragments
                .iter()
                .chain(slot.nongestalt_meshes.iter())
                .any(|p| infer_weapon_optic_kind(WeaponFamily::SniperRifle, Some(p)) == WeaponOpticKind::IronSights);
            return if has_unscoped_sniper_sight {
                WeaponOpticKind::IronSights
            } else {
                WeaponOpticKind::MagnifyingScope
            };
        }
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
        };
        let mut saw_sight_part = false;
        let mut best = WeaponOpticKind::IronSights;
        for part in slot
            .gestalt_fragments
            .iter()
            .chain(slot.nongestalt_meshes.iter())
        {
            if !is_sight_hint(part) {
                continue;
            }
            saw_sight_part = true;
            // Use the live-confirmed 40/40 Gestalt `bScoped` optic classifier first so reflex
            // optics (`Pistol_Scope_Dahl`, `SG_Scope_Torgue`, etc.) stay `ReflexSight` instead of
            // triggering a magnifying sniper scope overlay (Wave 5A P5-03 / P5-19).
            let kind = crate::viewmodel::gestalt_sight_fragment_optic_kind(slot.weapon_type, part);
            match kind {
                WeaponOpticKind::MagnifyingScope => return WeaponOpticKind::MagnifyingScope,
                WeaponOpticKind::ReflexSight => best = WeaponOpticKind::ReflexSight,
                WeaponOpticKind::IronSights => {}
            }
        }
        if saw_sight_part {
            return best;
        }
        infer_weapon_optic_kind(slot.weapon_type, Some(&slot.display_name))
    }

    /// Returns the best sight-part definition, balance/type path, or Gestalt/non-Gestalt fragment
    /// name on the active loadout slot, if any (lane W5-INT / W5-1).
    fn active_weapon_sight_part(&self) -> Option<&str> {
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
                || lower.contains("iron")
        };
        if let Some(bal) = slot.balance_path.as_deref()
            && is_sight_hint(bal)
        {
            return Some(bal);
        }
        if let Some(wt) = slot.weapon_type_path.as_deref()
            && is_sight_hint(wt)
        {
            return Some(wt);
        }
        slot.nongestalt_meshes
            .iter()
            .chain(slot.gestalt_fragments.iter())
            .find(|name| is_sight_hint(name))
            .map(String::as_str)
    }

    fn sync_ads_weapon_optic(&mut self) {
        let family = self.active_weapon_family();
        let optic = self.active_weapon_optic_kind();
        let manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .filter(|m| !m.trim().is_empty());
        let mfr_ref = manufacturer.as_deref();
        self.ads_state.set_weapon_family_and_optic(family, optic);
        self.ads_state.set_manufacturer_recoil_scale(mfr_ref);
        self.weapon_feel.set_manufacturer(mfr_ref);
        let sight = self.active_weapon_sight_part();
        let exact_fov = zoom_fov_for_sight_and_manufacturer(family, mfr_ref, sight);
        self.ads_state.set_zoom_fov_deg(exact_fov);
        self.sync_active_weapon_manufacturer_feel();
        self.last_ads_weapon_key = self
            .loadout
            .as_ref()
            .map(|lo| (self.loadout_revision, lo.active_index()));
    }

    fn sync_active_slot_ammo(&mut self, in_clip: Option<i32>, total_ammo: Option<i32>) {
        if let (Some(loadout), Some(cur)) = (self.loadout.as_mut(), in_clip)
            && let Some(slot) = loadout.active_slot_mut()
        {
            slot.gun.sync_ammo(cur, total_ammo);
            if let Some(total) = total_ammo {
                let fi = family_index(slot.weapon_type);
                let reserve = total.saturating_sub(cur).clamp(0, self.ammo_caps[fi]);
                self.ammo_reserves[fi] = reserve;
            }
        }
    }

    /// Synchronizes all loadout slots (and active `self.gun` / `pending_gun_swap`) matching `family` with the
    /// updated host reserve ammo pool in `self.ammo_reserves`.
    fn apply_ammo_reserve_to_loadout(&mut self, family: WeaponFamily) {
        let reserve = self.ammo_reserves[family_index(family)].max(0);
        let mut active_updated = None;
        if let Some(loadout) = self.loadout.as_mut() {
            let active_idx = loadout.active_index();
            for (idx, slot) in loadout.slots.iter_mut().enumerate() {
                if slot.weapon_type != family {
                    continue;
                }
                let in_clip = slot.gun.ammo().map(|a| a.in_clip).unwrap_or(0);
                let total = in_clip.saturating_add(reserve);
                slot.gun.sync_ammo(in_clip, Some(total));
                if idx == active_idx {
                    active_updated = Some((in_clip, total, slot.gun.clone()));
                }
            }
        }
        if let Some((in_clip, total, gun_clone)) = active_updated {
            self.gun.sync_ammo(in_clip, Some(total));
            self.pending_gun_swap = Some(gun_clone);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.ammo_total = Some(total);
            }
        }
    }

    /// Activates the currently selected weapon slot after a chest weapon pickup, vendor purchase, or weapon sale.
    fn sync_loadout_mutation(&mut self, frame_arms_action: &mut Option<ArmsAction>) {
        self.loadout_revision = self.loadout_revision.saturating_add(1);
        self.weapon_feel.kick_equip();
        self.viewmodel_sway.reset();
        self.crosshair_bloom = 0.0;
        if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
            let fam = slot.weapon_type;
            let reserve = self.ammo_reserves[family_index(fam)].max(0);
            let mut updated_gun = slot.gun.clone();
            if let Some(ammo) = updated_gun.ammo() {
                let total = ammo.in_clip.saturating_add(reserve);
                updated_gun.sync_ammo(ammo.in_clip, Some(total));
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.ammo_in_clip = Some(ammo.in_clip);
                    hud.ammo_clip_size = Some(ammo.clip_size);
                    hud.ammo_total = Some(total);
                }
            }
            self.gun = updated_gun.clone();
            self.pending_gun_swap = Some(updated_gun);
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            self.recompute_equipped_gear_stats(true);
            self.projectile_pattern_index = 0;
            *frame_arms_action = Some(ArmsAction::Equip);
        }
    }

    /// Applies a collected 3D ground loot pickup onto player wallet, reserve ammo, HP, or Maya's 4-slot loadout.
    fn apply_collected_pickup(
        &mut self,
        collected: crate::loot::CollectedPickup,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        match collected.kind {
            LootPickupKind::Eridium { amount } => {
                self.player_eridium = self
                    .player_eridium
                    .saturating_add(amount)
                    .min(crate::loot::MAX_PLAYER_ERIDIUM);
                if self.echo {
                    println!("loot: picked up {amount} Eridium (wallet: {})", self.player_eridium);
                }
            }
            LootPickupKind::Grenade { amount } => {
                self.grenade_count = self
                    .grenade_count
                    .saturating_add(amount.max(1))
                    .min(self.grenade_max);
                if self.echo {
                    println!(
                        "loot: picked up {amount} Grenade(s) ({}/{})",
                        self.grenade_count, self.grenade_max
                    );
                }
            }
            LootPickupKind::Cash { amount } => {
                if matches!(
                    collected.flavor,
                    Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
                ) {
                    self.player_eridium = self
                        .player_eridium
                        .saturating_add(amount)
                        .min(crate::loot::MAX_PLAYER_ERIDIUM);
                } else {
                    let next = ow_mission::vendors::capped_currency_amount(
                        0,
                        (self.player_money as i32).saturating_add(amount as i32),
                    );
                    self.player_money = u32::try_from(next.max(0)).unwrap_or(self.player_money);
                    if self.echo {
                        println!("loot: picked up ${amount} Cash (wallet: ${})", self.player_money);
                    }
                }
            }
            LootPickupKind::Ammo { family, amount } => {
                if collected.flavor == Some(StaticPickupFlavor::GrenadePickup) {
                    self.grenade_count = self
                        .grenade_count
                        .saturating_add(u32::try_from(amount.max(1)).unwrap_or(1))
                        .min(self.grenade_max);
                } else {
                    let fi = family_index(family);
                    self.ammo_reserves[fi] = self.ammo_reserves[fi].saturating_add(amount).min(self.ammo_caps[fi]);
                    self.apply_ammo_reserve_to_loadout(family);
                    if self.echo {
                        println!(
                            "loot: picked up {amount} {} Ammo (reserve: {}/{})",
                            family.label(),
                            self.ammo_reserves[fi],
                            self.ammo_caps[fi]
                        );
                    }
                }
            }
            LootPickupKind::Health { amount } => {
                if amount.is_finite() && amount > 0.0 {
                    let before = self.host_health;
                    self.host_health = (self.host_health + amount).min(self.host_max_health);
                    let gained = (self.host_health - before).max(0.0);
                    self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.health = Some(self.host_health);
                        hud.max_health = Some(self.host_max_health);
                    }
                    if self.echo {
                        println!(
                            "loot: picked up Health Vial (+{} HP -> {}/{})",
                            amount.round() as i32,
                            self.host_health.round() as i32,
                            self.host_max_health.round() as i32
                        );
                    }
                }
            }
            LootPickupKind::Weapon { slot } => {
                let title = slot.formatted_title();
                let rarity = slot.rarity_name.clone();
                match self.inventory.add_weapon(*slot, &mut self.loadout) {
                    Ok(InventoryAddResult::Equipped { .. }) => {
                        self.sync_loadout_mutation(frame_arms_action);
                        if self.echo {
                            println!("loot: equipped [{rarity}] {title}");
                        }
                    }
                    Ok(InventoryAddResult::Backpack { .. }) => {
                        self.inventory.set_toast(format!("ADDED TO BACKPACK: {title}"), false);
                        if self.echo {
                            println!(
                                "loot: added [{rarity}] {title} to backpack ({}/{})",
                                self.inventory.used(),
                                self.inventory.capacity()
                            );
                        }
                    }
                    Err(slot) => {
                        // Defensive fallback if backpack became full before collection completed.
                        let [fwd, _, _] = rotator_axes(self.mover.view);
                        self.loot
                            .spawn_dropped_weapon(slot, self.mover.eye(), fwd, &self.world);
                        if self.echo {
                            println!("loot: backpack full, could not pick up [{rarity}] {title}");
                        }
                    }
                }
            }
            LootPickupKind::Gear { item } => {
                let title = item.title.clone();
                let rarity = item.rarity_name.clone();
                match self.inventory.add_gear_to_backpack(*item) {
                    Ok(_) => {
                        self.inventory.set_toast(format!("ADDED TO BACKPACK: {title}"), false);
                        if self.echo {
                            println!(
                                "loot: added [{rarity}] {title} to backpack ({}/{})",
                                self.inventory.used(),
                                self.inventory.capacity()
                            );
                        }
                    }
                    Err(item) => {
                        let [fwd, _, _] = rotator_axes(self.mover.view);
                        self.loot
                            .spawn_dropped_gear(item, self.mover.eye(), fwd, &self.world);
                        if self.echo {
                            println!("loot: backpack full, could not pick up [{rarity}] {title}");
                        }
                    }
                }
            }
        }
    }

    /// Effective ADS spread multiplier combining [`AdsState::spread_multiplier`] with the active
    /// sight part's live-confirmed [`ads_spread_modifier`] (lane WFG-INT / WF1; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host blend curve).
    pub fn effective_ads_spread_multiplier(&self) -> f32 {
        let base = self.ads_state.spread_multiplier();
        let sight_mod = ads_spread_modifier(self.active_weapon_sight_part());
        let blend = self.ads_state.smooth_blend();
        let sight_scale = if sight_mod.is_finite() {
            (1.0 + sight_mod * blend).clamp(0.25, 1.0)
        } else {
            1.0
        };
        (base * sight_scale).clamp(0.10, 1.0)
    }

    /// Effective weapon spread in degrees after Hyperion reverse recoil and sight-part ADS spread
    /// reduction (lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn effective_weapon_spread_degrees(&self) -> f64 {
        self.gun.effective_spread_degrees() * f64::from(self.effective_ads_spread_multiplier())
    }

    /// First-person foreground weapon/arms FOV in degrees for the currently equipped weapon family
    /// (`foreground_fov_deg_for_family`; lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn active_viewmodel_fov_deg(&self) -> f32 {
        foreground_fov_deg_for_family(self.active_weapon_family())
    }

    /// Computes the active Wwise zone music track (`Menumap`, `Combat`, or `Sanctuary`; lane WFG-INT / WF3;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fn compute_zone_music_track(&self) -> ZoneMusicTrack {
        if is_front_end_menu_map(&self.map_label) || self.front_end_menu.open {
            ZoneMusicTrack::Menumap
        } else if self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.alive && c.hostile)
            || self
                .early_campaign
                .as_ref()
                .is_some_and(|ec| ec.has_live_hostile_within(self.mover.location, 2_200.0))
        {
            ZoneMusicTrack::Combat
        } else {
            let track = crate::audio::zone_music_track_for_map(&self.map_label);
            if track == ZoneMusicTrack::None {
                ZoneMusicTrack::Sanctuary
            } else {
                track
            }
        }
    }

    /// Builds a native `UI_HUD.HUD` ground-loot comparison card (`p1.outerequip.equipcard`) for an
    /// aimed ground pickup, comparing its stats against the active equipped weapon or matching gear
    /// slot (lane WFG-INT / WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fn build_ground_loot_card(&self, pickup: &crate::loot::LootPickup) -> Option<HudGroundLootCardView> {
        let cmp_higher = |cand: f64, eq: Option<f64>| -> HudLootCompareArrow {
            let Some(eq_v) = eq.filter(|v| v.is_finite()) else {
                return HudLootCompareArrow::None;
            };
            if !cand.is_finite() {
                return HudLootCompareArrow::None;
            }
            if (cand - eq_v).abs() <= 1e-3 {
                HudLootCompareArrow::Equal
            } else if cand > eq_v {
                HudLootCompareArrow::Better
            } else {
                HudLootCompareArrow::Worse
            }
        };
        let cmp_lower = |cand: f64, eq: Option<f64>| -> HudLootCompareArrow {
            let Some(eq_v) = eq.filter(|v| v.is_finite()) else {
                return HudLootCompareArrow::None;
            };
            if !cand.is_finite() {
                return HudLootCompareArrow::None;
            }
            if (cand - eq_v).abs() <= 1e-3 {
                HudLootCompareArrow::Equal
            } else if cand < eq_v {
                HudLootCompareArrow::Better
            } else {
                HudLootCompareArrow::Worse
            }
        };

        match &pickup.kind {
            LootPickupKind::Weapon { slot } => {
                let eq_stats = self
                    .loadout
                    .as_ref()
                    .and_then(PlayLoadout::active_slot)
                    .map(|s| &s.stats);
                let s = &slot.stats;
                let safe_pellets = s
                    .projectiles
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(1.0)
                    .round()
                    .clamp(1.0, 999.0);
                let pellets = safe_pellets as u32;
                let safe_dmg = if s.damage.is_finite() && s.damage >= 0.0 {
                    s.damage.min(1.0e9)
                } else {
                    0.0
                };
                let total_dmg = safe_dmg * f64::from(pellets);
                let eq_total_dmg = eq_stats.and_then(|e| {
                    if !e.damage.is_finite() || e.damage < 0.0 {
                        return None;
                    }
                    let ep = e
                        .projectiles
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(1.0)
                        .round()
                        .clamp(1.0, 999.0);
                    let prod = e.damage * ep;
                    prod.is_finite().then_some(prod)
                });
                let dmg_str = if pellets > 1 {
                    format!("{}x{}", safe_dmg.round() as u32, pellets)
                } else {
                    format!("{}", safe_dmg.round() as u32)
                };
                let accuracy = if s.spread_degrees.is_finite() {
                    (100.0 - s.spread_degrees * 8.0).clamp(10.0, 99.9)
                } else {
                    10.0
                };
                let eq_accuracy = eq_stats
                    .filter(|e| e.spread_degrees.is_finite())
                    .map(|e| (100.0 - e.spread_degrees * 8.0).clamp(10.0, 99.9));
                let fire_rate = if s.fire_interval.is_finite() && s.fire_interval > 1e-4 {
                    1.0 / s.fire_interval
                } else {
                    0.0
                };
                let eq_fire_rate = eq_stats
                    .filter(|e| e.fire_interval.is_finite() && e.fire_interval > 1e-4)
                    .map(|e| 1.0 / e.fire_interval);
                let reload_s = s
                    .reload_time
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(2.0);
                let eq_reload_s = eq_stats
                    .and_then(|e| e.reload_time)
                    .filter(|v| v.is_finite() && *v >= 0.0);
                let mag = s.clip_size.unwrap_or(0).max(0) as f64;
                let eq_mag = eq_stats.and_then(|e| e.clip_size).map(|m| m.max(0) as f64);

                let stat_rows = vec![
                    HudGroundLootStatRow::new("Damage", dmg_str, cmp_higher(total_dmg, eq_total_dmg)),
                    HudGroundLootStatRow::new(
                        "Accuracy",
                        ow_core::fmt::fmt_f(accuracy, 1),
                        cmp_higher(accuracy, eq_accuracy),
                    ),
                    HudGroundLootStatRow::new(
                        "Fire Rate",
                        ow_core::fmt::fmt_f(fire_rate, 1),
                        cmp_higher(fire_rate, eq_fire_rate),
                    ),
                    HudGroundLootStatRow::new(
                        "Reload Speed",
                        ow_core::fmt::fmt_f(reload_s, 1),
                        cmp_lower(reload_s, eq_reload_s),
                    ),
                    HudGroundLootStatRow::new(
                        "Magazine Size",
                        format!("{}", mag as u32),
                        cmp_higher(mag, eq_mag),
                    ),
                ];
                let element_label = match s.firing_profile.element {
                    DamageElement::Normal => None,
                    other => Some(other.label().to_string()),
                };
                let value_credits = slot
                    .level
                    .max(1)
                    .saturating_mul(45)
                    .saturating_add((total_dmg.round().clamp(0.0, f64::from(u32::MAX)) as u32).saturating_mul(2));
                Some(HudGroundLootCardView {
                    title: slot.formatted_title(),
                    rarity_name: slot.rarity_name.clone(),
                    rarity_color_rgb: slot.rarity_color,
                    manufacturer: slot.manufacturer.clone(),
                    item_kind_label: slot.weapon_type.label().to_string(),
                    level_req: slot.level,
                    value_credits,
                    stat_rows,
                    element_label,
                    action_prompt: Some("[E] Pick Up".to_string()),
                })
            }
            LootPickupKind::Gear { item } => {
                let eq_gear = self.inventory.equipped_gear[item.slot.index()].as_ref();
                let stat_rows: Vec<HudGroundLootStatRow> = item
                    .stats
                    .iter()
                    .take(crate::hud_movie::MAX_GROUND_LOOT_STAT_ROWS)
                    .map(|row| {
                        let eq_val = eq_gear.and_then(|eq| {
                            eq.stats
                                .iter()
                                .find(|er| er.key == row.key || er.label.eq_ignore_ascii_case(&row.label))
                                .map(|er| f64::from(er.value))
                        });
                        let arrow = match row.higher_is_better {
                            Some(true) => cmp_higher(f64::from(row.value), eq_val),
                            Some(false) => cmp_lower(f64::from(row.value), eq_val),
                            None => HudLootCompareArrow::None,
                        };
                        HudGroundLootStatRow::new(row.label.clone(), row.display.clone(), arrow)
                    })
                    .collect();
                Some(HudGroundLootCardView {
                    title: item.title.clone(),
                    rarity_name: item.rarity_name.clone(),
                    rarity_color_rgb: item.rarity_color,
                    manufacturer: item.manufacturer.clone(),
                    item_kind_label: item.slot.label().to_string(),
                    level_req: item.level,
                    value_credits: item.monetary_value.max(0) as u32,
                    stat_rows,
                    element_label: item.element.clone(),
                    action_prompt: Some("[E] Pick Up".to_string()),
                })
            }
            LootPickupKind::Cash { .. }
            | LootPickupKind::Ammo { .. }
            | LootPickupKind::Health { .. }
            | LootPickupKind::Grenade { .. }
            | LootPickupKind::Eridium { .. } => None,
        }
    }

    /// Triggers hit-stagger animation clips on live `SanctuaryRangeCombatState` enemies for any new
    /// direct projectile/weapon hits recorded since `prev_log_len` (lane WFG-INT / WF6; **UNVERIFIED**).
    fn stagger_range_combatants_from_damage_log(&mut self, prev_log_len: usize) {
        if self.projectile_damage_log.len() <= prev_log_len
            || self.sanctuary_range.combatants().is_empty()
        {
            return;
        }
        let staggers: Vec<(String, f32)> = self.projectile_damage_log[prev_log_len..]
            .iter()
            .filter(|ev| !ev.killed && ev.kind == ProjectileDamageKind::Direct)
            .map(|ev| (ev.target_name.clone(), if ev.is_crit { 0.45 } else { 0.25 }))
            .collect();
        for (target_name, dur) in staggers {
            let _ = self.sanctuary_range.notify_enemy_hit_stagger(&target_name, dur);
        }
    }

    fn kick_crosshair_bloom(&mut self, family: WeaponFamily) {
        let base_kick = match family {
            WeaponFamily::Shotgun | WeaponFamily::Launcher => 0.85,
            WeaponFamily::SniperRifle => 0.70,
            WeaponFamily::Pistol | WeaponFamily::AssaultRifle => 0.45,
            WeaponFamily::Smg => 0.30,
        };
        let kick = base_kick
            * self.ads_state.recoil_multiplier()
            * self.effective_ads_spread_multiplier();
        self.crosshair_bloom = (self.crosshair_bloom + kick).clamp(0.0, 1.0);
    }

    fn build_loadout_hud(&self) -> Option<LoadoutHudView> {
        let loadout = self.loadout.as_ref()?;
        let slot = loadout.active_slot()?;
        let (ammo_in_clip, ammo_clip_size, ammo_total, reloading) = if let Some(hud) = self.last_hud.as_ref()
            && (hud.ammo_in_clip.is_some() || hud.ammo_clip_size.is_some())
        {
            (hud.ammo_in_clip, hud.ammo_clip_size, hud.ammo_total, hud.reloading)
        } else {
            let ammo = self.gun.ammo().or_else(|| slot.gun.ammo());
            (
                ammo.map(|a| a.in_clip),
                ammo.map(|a| a.clip_size),
                ammo.and_then(|a| a.total_ammo),
                self.gun.is_reloading() || slot.gun.is_reloading(),
            )
        };
        let ammo_reserve = ammo_total
            .map(|total| (total - ammo_in_clip.unwrap_or(0)).max(0))
            .or_else(|| {
                if !self.loot.is_empty() || !self.vendors.is_empty() {
                    Some(self.ammo_reserves[family_index(slot.weapon_type)])
                } else {
                    None
                }
            });
        let (phaselock_label, phaselock) =
            if self.front_end_menu.selected_class == VaultHunterClass::Siren {
                (self.phaselock_play.hud_label(), self.phaselock_play.to_hud_state())
            } else {
                let skill_name = self
                    .front_end_menu
                    .selected_class
                    .action_skill_name()
                    .to_ascii_uppercase();
                let mut hud = crate::sim::PhaselockHudState::default();
                let cd_max = self.skill_runtime.profile().base_action_cooldown_sec;
                hud.cooldown_max = Some(cd_max);
                let label = match self.skill_runtime.phase() {
                    SkillEffectsActionSkillPhase::Active => {
                        hud.state_name = Some("Active".to_string());
                        hud.duration_seconds = Some(self.skill_runtime.active_remaining_sec());
                        format!("{skill_name} ACTIVE")
                    }
                    SkillEffectsActionSkillPhase::Cooldown => {
                        let rem = self.skill_runtime.cooldown_remaining_sec();
                        hud.state_name = Some("Cooldown".to_string());
                        hud.on_cooldown = true;
                        hud.cooldown_remaining = Some(rem);
                        let rem_secs = (rem + 0.99).max(1.0) as u32;
                        format!("{skill_name} ({rem_secs}S)")
                    }
                    _ => {
                        hud.state_name = Some("Ready".to_string());
                        hud.cooldown_remaining = Some(0.0);
                        format!("{skill_name} READY")
                    }
                };
                (label, hud)
            };
        Some(LoadoutHudView {
            slot_index: loadout.active_index(),
            slot_count: loadout.len(),
            title: slot.formatted_title(),
            manufacturer: slot.manufacturer.clone(),
            weapon_type: slot.weapon_type.label().to_string(),
            weapon_family: slot.weapon_type,
            rarity_name: slot.rarity_name.clone(),
            rarity_color: slot.rarity_color,
            ammo_in_clip,
            ammo_clip_size,
            ammo_reserve,
            reloading,
            crosshair_bloom: self.crosshair_bloom,
            phaselock_label,
            phaselock,
        })
    }

    fn current_phaselock_orb(&self) -> Option<PhaselockOrb> {
        if self.loadout.is_none() || !self.phaselock_play.is_active() {
            return None;
        }
        let pos = self.phaselock_play.orb_position?;
        let mut orb = PhaselockOrb::new(pos, 34.0, self.phaselock_play.duration)?;
        orb.remaining = self.phaselock_play.active_remaining;
        Some(orb)
    }

    fn trigger_host_phaselock(&mut self, step: u64) -> PhaselockCastResult {
        let eye = self.mover.eye();
        let axes = rotator_axes(self.mover.view);
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };
        let mut candidate_snap_indices: Vec<usize> = Vec::new();
        let mut candidates: Vec<PhaselockTargetCandidate> = Vec::new();
        if let Some(snaps) = self.last_pawn_snapshots.as_ref() {
            for (snap_idx, s) in snaps.iter().enumerate() {
                // Strictly hostile enemy pawns ONLY: alive (including EnemyClip live clips), visible,
                // never dead/downed, friendly NPCs, or loot markers.
                if s.role != PawnRole::Enemy
                    || s.pose_state.is_dead()
                    || matches!(s.pose_state, PawnPoseState::Downed)
                    || !s.visible.unwrap_or(true)
                    || world_sync::is_friendly_npc_hint(&s.actor.path, s.actor.archetype.as_deref())
                {
                    continue;
                }
                let loc = s.actor.location;
                if !loc.iter().all(|c| c.is_finite()) {
                    continue;
                }
                // Host stand-in chest aim point (+32 uu above pawn centre; NATIVE_PHASELOCK_TARGETING.md §3, UNVERIFIED).
                let chest_off = crate::loadout::PHASELOCK_CHEST_AIM_Z_OFFSET_UU;
                let target_pt = [
                    f64::from(loc[0]),
                    f64::from(loc[1]),
                    f64::from(loc[2]) + f64::from(chest_off),
                ];
                let trace = self.world.trace(&RAY_SHAPE, eye, target_pt);
                let los = !trace.blocked() && !trace.start_solid;
                candidates.push(
                    PhaselockTargetCandidate::enemy(loc, 42.0, true, los).with_aim_z_offset(chest_off),
                );
                candidate_snap_indices.push(snap_idx);
            }
        }
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let vfov = vertical_fov_deg_for(self.fov_deg);
        let result = self
            .phaselock_play
            .try_cast_with_view(eye_f, axes, vfov, None, &candidates);
        let mut locked_path: Option<(String, [f32; 3])> = None;
        if let PhaselockCastResult::LockedEnemy { target_index, orb_position } = result
            && let Some(&snap_idx) = candidate_snap_indices.get(target_index)
            && let Some(snaps) = self.last_pawn_snapshots.as_mut()
            && let Some(snap) = snaps.get_mut(snap_idx)
        {
            self.locked_phaselock_enemy = Some((snap.actor.path.clone(), snap.actor.location[2]));
            let world_id = parse_world_enemy_target_id(&snap.actor.path)
                .map(|id| (id as u32) & !SKILL_RANGE_TARGET_ID_BIT)
                .unwrap_or(0);
            let initial_elapsed = 0.0_f32;
            self.phaselock_lift_anchor = Some((
                world_id,
                snap.actor.location,
                initial_elapsed,
                self.phaselock_play.duration.max(0.5),
            ));
            self.sweet_release_triggered = false;
            locked_path = Some((snap.actor.path.clone(), orb_position));
            if self.gameplay.is_none() {
                snap.actor.location[2] = orb_position[2];
            }
        }
        if let Some((path, orb_position)) = locked_path {
            self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                center: orb_position,
                radius_uu: 38.0,
            });
            if self.live_skill_mods.converge_rank > 0 {
                let pull_radius = crate::skill_effects::CONVERGE_DATA_PULL_RADIUS_UU.min(720.0);
                let pulled: Vec<[f32; 3]> = self
                    .last_pawn_snapshots
                    .as_ref()
                    .map(|snaps| {
                        snaps
                            .iter()
                            .filter(|s| {
                                s.role == PawnRole::Enemy
                                    && !s.pose_state.is_dead()
                                    && s.actor.path != path
                                    && s.actor.location.iter().all(|c| c.is_finite())
                            })
                            .map(|s| s.actor.location)
                            .filter(|loc| {
                                let dx = loc[0] - orb_position[0];
                                let dy = loc[1] - orb_position[1];
                                let dz = loc[2] - orb_position[2];
                                (dx * dx + dy * dy + dz * dz) <= pull_radius * pull_radius
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                    center: orb_position,
                    pull_radius_uu: pull_radius,
                    pulled_positions: pulled,
                });
            }
            self.sync_active_weapon_skill_modifiers();
            self.trigger_phaselock_elemental_burst(step, &path, orb_position);
        } else if matches!(result, PhaselockCastResult::NoTarget) {
            let fwd = [axes[0][0] as f32, axes[0][1] as f32, axes[0][2] as f32];
            let fizzle_pos = [
                eye_f[0] + fwd[0] * 56.0,
                eye_f[1] + fwd[1] * 56.0,
                eye_f[2] + fwd[2] * 56.0 - 8.0,
            ];
            self.pending_maya_vfx.push(MayaVfxEvent::PhaselockMiss {
                position: fizzle_pos,
                forward: fwd,
            });
        }
        result
    }

    /// Drains Wave 2 [`MayaCombatEvent`]s from `self.skill_runtime.drain_maya_events()` (plus newly
    /// spawned Cloud Kill zones) and dispatches Maya's 3-tree capstone 3D VFX (`spawn_phaselock_cast_fx`,
    /// `spawn_converge_pull`, `spawn_helios_flare`, `spawn_cloud_kill`, `spawn_ruin_burst`,
    /// `spawn_sweet_release_orbs`) and sustain effects into live combat (lane W3-INTEGRATION-HOST;
    /// **UNVERIFIED** host stand-in).
    fn drain_and_apply_maya_combat_events(
        &mut self,
        skill_enemies: &[(u32, [f32; 3], bool)],
    ) {
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32 + 40.0,
        ];
        let resolve_target_pos = |target_id: u32, fallback_orb: Option<[f32; 3]>| -> [f32; 3] {
            skill_enemies
                .iter()
                .find(|&&(id, _, _)| id == target_id)
                .map(|&(_, pos, _)| pos)
                .or(fallback_orb)
                .unwrap_or(player_pos)
        };
        let fallback_orb = self.phaselock_play.orb_position;
        for ev in self.skill_runtime.drain_maya_events() {
            match ev {
                MayaCombatEvent::SubSequenceRelock { new_target_id, .. } => {
                    let center = resolve_target_pos(new_target_id, fallback_orb);
                    self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                        center,
                        radius_uu: 38.0,
                    });
                }
                MayaCombatEvent::ConvergeSingularity { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(60.0, 900.0);
                    let pulled: Vec<[f32; 3]> = skill_enemies
                        .iter()
                        .filter(|&&(id, _, alive)| id != target_id && alive)
                        .map(|&(_, pos, _)| pos)
                        .filter(|p| {
                            let dx = p[0] - center[0];
                            let dy = p[1] - center[1];
                            let dz = p[2] - center[2];
                            (dx * dx + dy * dy + dz * dz) <= r * r
                        })
                        .collect();
                    self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                        center,
                        pull_radius_uu: r,
                        pulled_positions: pulled,
                    });
                }
                MayaCombatEvent::HeliosFireNova { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(48.0, 900.0);
                    self.pending_elemental_bursts
                        .push((center, VfxElement::Fire, r.min(260.0)));
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center,
                        radius_uu: r,
                    });
                }
                MayaCombatEvent::RuinElementalCombo { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(48.0, 900.0);
                    self.pending_elemental_bursts
                        .push((center, VfxElement::Slag, r.min(260.0)));
                    self.pending_maya_vfx.push(MayaVfxEvent::RuinBurst {
                        center,
                        radius_uu: r,
                    });
                }
                MayaCombatEvent::SweetReleaseOrbs { payload } => {
                    let origin = fallback_orb.unwrap_or([
                        player_pos[0] + 120.0,
                        player_pos[1],
                        player_pos[2] + 32.0,
                    ]);
                    self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                        origin,
                        target: player_pos,
                        orb_count: usize::from(payload.orb_count.max(1)),
                    });
                }
                MayaCombatEvent::ScornOrbLaunched { origin, forward, .. } => {
                    self.pending_maya_vfx
                        .push(MayaVfxEvent::PhaselockMiss { position: origin, forward });
                }
                MayaCombatEvent::BackdraftShieldNova { origin, payload } => {
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center: origin,
                        radius_uu: payload.radius_uu.clamp(48.0, 600.0),
                    });
                }
                MayaCombatEvent::BlightPhoenixAoE { origin, payload } => {
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center: origin,
                        radius_uu: payload.radius_uu.clamp(48.0, 400.0),
                    });
                }
                MayaCombatEvent::LifeTapHeal { amount } => {
                    if amount.is_finite() && amount > 0.0 {
                        self.heal_host_player(amount);
                    }
                }
                MayaCombatEvent::InertiaShieldRegen { amount } => {
                    if amount.is_finite() && amount > 0.0 && self.host_max_shield > 0.0 {
                        self.host_shield = (self.host_shield + amount).min(self.host_max_shield);
                    }
                }
                _ => {}
            }
        }
        if let Some(zone) = self.skill_runtime.active_cloud_kill_zone() {
            let is_new = self.last_cloud_kill_center.is_none_or(|prev| {
                (prev[0] - zone.origin[0]).abs() > 1.0
                    || (prev[1] - zone.origin[1]).abs() > 1.0
                    || (prev[2] - zone.origin[2]).abs() > 1.0
            });
            if is_new {
                self.last_cloud_kill_center = Some(zone.origin);
                self.pending_maya_vfx.push(MayaVfxEvent::CloudKill {
                    center: zone.origin,
                    radius_uu: zone.radius_uu,
                    duration_sec: zone.remaining_sec.max(0.5),
                });
            }
        } else {
            self.last_cloud_kill_center = None;
        }
    }

    /// Keeps a host-lifted enemy suspended at `orb_position[2]` while `phaselock_play` is active, and restores its
    /// ground height when Phaselock finishes (only when `GameplayWorld` did not already lift the pawn itself).
    fn sync_host_phaselock_lift(&mut self, vm_lifted: bool) {
        if self.phaselock_play.is_active() {
            if let Some((locked_path, _)) = self.locked_phaselock_enemy.as_ref() {
                self.sanctuary_range.set_phaselocked(locked_path, true);
            }
            if !vm_lifted
                && let (Some((locked_path, _)), Some(orb_pos)) =
                    (&self.locked_phaselock_enemy, self.phaselock_play.orb_position)
                && let Some(snaps) = self.last_pawn_snapshots.as_mut()
                && let Some(snap) = snaps.iter_mut().find(|s| s.actor.path == *locked_path)
            {
                snap.actor.location[2] = orb_pos[2];
            }
        } else {
            self.sweet_release_triggered = false;
            if let Some((locked_path, orig_z)) = self.locked_phaselock_enemy.take() {
                self.sanctuary_range.set_phaselocked(&locked_path, false);
                if self.gameplay.is_none()
                    && let Some(snaps) = self.last_pawn_snapshots.as_mut()
                    && let Some(snap) = snaps.iter_mut().find(|s| s.actor.path == locked_path)
                {
                    snap.actor.location[2] = orig_z;
                }
            }
        }
    }

    /// Current down-state constraints active on this play simulation.
    pub fn down_constraints(&self) -> DownConstraints {
        self.down_constraints
    }

    /// One step's trigger: the script segment's, else the player's, held or latched since the last step (never while
    /// the fly camera is on). The latch is used up by the step either way.
    fn trigger(&mut self, segment: Option<usize>) -> bool {
        let latched = std::mem::take(&mut self.fire_latched);
        match (&self.script, segment) {
            (Some(cursor), Some(s)) => cursor.script().get(s).is_some_and(|s| s.fire),
            (Some(_), None) => false,
            (None, _) => (self.fire || latched) && self.fly.is_none(),
        }
    }

    /// One step's one-shot gameplay actions (`interact`, `reload`, `phaselock`, `slot_select`): the script segment's
    /// first tick, else the player's latched presses (never while the fly camera is on).
    fn step_actions(&mut self, segment: Option<usize>) -> (SegmentActions, i32) {
        let player = SegmentActions {
            interact: std::mem::take(&mut self.interact_latched),
            reload: std::mem::take(&mut self.reload_latched),
            phaselock: std::mem::take(&mut self.phaselock_latched),
            slot_select: self.slot_select_latched.take(),
            ..SegmentActions::none()
        };
        let cycle = std::mem::take(&mut self.slot_cycle_latched);
        if self.fly.is_some() {
            return (SegmentActions::none(), 0);
        }
        match (&self.script, segment) {
            (Some(_), Some(seg)) => {
                if self.segment_action_fired != Some(seg) {
                    self.segment_action_fired = Some(seg);
                    (self.script_actions.get(seg).copied().unwrap_or_default(), 0)
                } else {
                    (SegmentActions::none(), 0)
                }
            }
            (Some(_), None) => (SegmentActions::none(), 0),
            (None, _) => (player, cycle),
        }
    }

    /// The label of brush `brush`'s placement.
    fn label(&self, brush: u32) -> String {
        self.world
            .brushes()
            .get(brush as usize)
            .and_then(|b| self.labels.get(b.source as usize))
            .cloned()
            .unwrap_or_else(|| format!("brush {brush}"))
    }

    /// Reports every script segment before `limit` not reported yet, at the steps and digest so far.
    fn report_segments_before(&mut self, limit: usize) {
        let Some(cursor) = &self.script else { return };
        let mut stats = self.stats.borrow_mut();
        while self.reported < limit {
            let Some(s) = cursor.script().get(self.reported) else { break };
            let (steps, digest) = (stats.steps, stats.digest);
            stats.segments.push((self.reported, s.name.to_string(), steps, digest));
            self.reported = self.reported.saturating_add(1);
        }
    }

    pub fn mover(&self) -> &Mover {
        &self.mover
    }

    /// The next step's input and, for a script, the segment it comes from: the script's, or the player's (nothing
    /// while the fly camera is on). `None`: the script is done.
    fn next_input(&mut self) -> Option<(Option<usize>, MoveInput)> {
        if let Some(cursor) = self.script.as_mut() {
            return cursor.next_input().map(|(segment, input)| (Some(segment), input));
        }
        if self.fly.is_some() {
            return Some((None, MoveInput::default()));
        }
        let (opening_move_locked, opening_look_locked) =
            self.early_campaign.as_ref().map_or((false, false), |ec| {
                (ec.is_opening_movement_locked(), ec.is_opening_look_locked())
            });
        let axis = |plus: bool, minus: bool| f64::from(u8::from(plus)) - f64::from(u8::from(minus));
        let (mut yaw, mut pitch) = std::mem::take(&mut self.turn);
        let mut jump = std::mem::take(&mut self.jump);
        let (forward, right) = if opening_move_locked {
            jump = false;
            (0.0, 0.0)
        } else {
            (
                axis(self.held.forward, self.held.back),
                axis(self.held.right, self.held.left),
            )
        };
        if opening_look_locked {
            yaw = 0;
            pitch = 0;
            self.ads_turn_rem = (0.0, 0.0);
        }
        Some((None, MoveInput::new(forward, right, jump, yaw, pitch)))
    }

    fn hear(&mut self, input: &PlayInput) {
        if input.toggle_fly {
            self.stats.borrow_mut().fly_toggles += 1;
            self.fly = match self.fly {
                Some(_) => None,
                None => Some(FlyCamera::at(self.view(1.0).eye, self.view(1.0).rotation)),
            };
        }
        // Gate pawn inputs through active DownConstraints, Respawn cinematic, or open modal overlays (debug FlyCamera bypasses).
        let modal_open = (self.front_end_menu.open
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.is_in_respawn_cinematic())
            && self.fly.is_none();
        self.interact_held = input.up && !modal_open && self.fly.is_none();
        let mut effective = if modal_open {
            PlayInput::default()
        } else if self.down_constraints_active && self.fly.is_none() {
            self.down_constraints.gate_play_input(*input)
        } else {
            *input
        };
        if self.fly.is_none()
            && self.script.is_none()
            && let Some(ec) = self.early_campaign.as_ref()
        {
            if ec.is_opening_movement_locked() {
                effective.forward = false;
                effective.back = false;
                effective.left = false;
                effective.right = false;
                effective.jump = false;
                effective.fast = false;
            }
            if ec.is_opening_look_locked() {
                effective.yaw = 0;
                effective.pitch = 0;
                self.ads_turn_rem = (0.0, 0.0);
            }
        }
        if effective.fast && !self.prev_heard_fast && !modal_open && self.fly.is_none() {
            self.sprint_press_latched = true;
        }
        self.prev_heard_fast = effective.fast;
        self.held = effective;
        self.fire = effective.fire;
        self.fire_latched |= effective.fire;
        if modal_open {
            self.ads_held = false;
            self.sprint_press_latched = false;
        }
        if modal_open {
            self.fire = false;
            self.fire_latched = false;
            self.jump = false;
            self.turn = (0, 0);
            self.ads_turn_rem = (0.0, 0.0);
        }
        match self.fly.as_mut() {
            Some(fly) => {
                fly.yaw = (f64::from(fly.yaw) + f64::from(input.yaw)).rem_euclid(65536.0) as f32;
                fly.pitch = (fly.pitch + input.pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT);
            }
            None if self.script.is_none() => {
                self.jump |= effective.jump;
                let base_fov = if self.fov_deg.is_finite() {
                    self.fov_deg
                } else {
                    PLAY_DEFAULT_FOV_DEG
                };
                let sens = self.ads_state.fov_sensitivity_scale(base_fov);
                let (scaled_yaw, scaled_pitch) = if (sens - 1.0).abs() > 1e-6 {
                    let raw_yaw = self.ads_turn_rem.0 + f64::from(effective.yaw) * sens;
                    let raw_pitch = self.ads_turn_rem.1 + f64::from(effective.pitch) * sens;
                    let int_yaw = raw_yaw.trunc();
                    let int_pitch = raw_pitch.trunc();
                    self.ads_turn_rem = (raw_yaw - int_yaw, raw_pitch - int_pitch);
                    (trunc_i32_f64(int_yaw), trunc_i32_f64(int_pitch))
                } else {
                    self.ads_turn_rem = (0.0, 0.0);
                    (effective.yaw, effective.pitch)
                };
                self.turn = (
                    self.turn.0.saturating_add(scaled_yaw),
                    self.turn.1.saturating_add(scaled_pitch),
                );
            }
            None => {}
        }
    }

    /// Queues one typed Inventory mouse command directly (for host tests without a window).
    pub fn push_inventory_mouse(&mut self, cmd: InventoryMouseCommand) {
        self.pending_inv_mouse.push(cmd);
    }

    /// Applies an [`InventoryActionOutcome`] onto loadout, arms feel, audio cues, and echo log.
    fn apply_inventory_outcome(
        &mut self,
        outcome: InventoryActionOutcome,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        if let Some(cue) = outcome.audio_cue {
            frame_world_audio_cues.push(cue);
        }
        if outcome.loadout_changed {
            self.sync_loadout_mutation(frame_arms_action);
        } else if outcome.active_slot_changed {
            self.weapon_feel.kick_equip();
            self.viewmodel_sway.reset();
            self.crosshair_bloom = 0.0;
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                self.gun = slot.gun.clone();
                self.pending_gun_swap = Some(slot.gun.clone());
                self.sync_active_weapon_skill_modifiers();
                self.projectile_pattern_index = 0;
            }
            *frame_arms_action = Some(ArmsAction::Equip);
        }
        self.sync_equipped_shield_base_stats(true);
        self.recompute_equipped_gear_stats(true);
        if self.echo
            && let Some(toast) = outcome.toast
        {
            println!("inventory: {toast}");
        }
    }

    fn hear_actions(&mut self, mut actions: PlayActions) {
        if self.fly.is_some() || self.script.is_some() {
            return;
        }
        if self.down_constraints_active {
            if !self.down_constraints.allow_fire {
                actions.reload = false;
            }
            if self.down_constraints.phase != DownPhase::Alive {
                actions.interact = false;
                actions.phaselock = false;
            }
        }
        self.interact_latched |= actions.interact;
        self.reload_latched |= actions.reload;
        self.phaselock_latched |= actions.phaselock;
        if let Some(slot) = actions.slot_select {
            self.slot_select_latched = Some(slot);
            self.slot_cycle_latched = 0;
        }
        if actions.slot_cycle != 0 {
            self.slot_cycle_latched = self.slot_cycle_latched.saturating_add(actions.slot_cycle);
        }
        if actions.ui_nav != 0 {
            self.ui_nav_latched = self.ui_nav_latched.saturating_add(actions.ui_nav);
        }
        if actions.ui_nav_x != 0 {
            self.ui_nav_x_latched = self.ui_nav_x_latched.saturating_add(actions.ui_nav_x);
        }
        self.ui_tab_toggle_latched |= actions.ui_tab_toggle;
        self.ui_confirm_latched |= actions.ui_confirm;
        self.ui_cancel_latched |= actions.ui_cancel;
        self.ui_inventory_toggle_latched |= actions.ui_inventory_toggle;
        self.ui_panel_switch_latched |= actions.ui_panel_switch;
        self.ui_compare_latched |= actions.ui_compare;
        if actions.ui_sort != 0 {
            self.ui_sort_latched = self.ui_sort_latched.saturating_add(actions.ui_sort);
        }
        self.ui_drop_latched |= actions.ui_drop;
        self.ui_unequip_latched |= actions.ui_unequip;
        self.ui_inspect_latched |= actions.ui_inspect;
        if actions.ui_zoom != 0 {
            self.ui_zoom_latched = self.ui_zoom_latched.saturating_add(actions.ui_zoom);
        }
        self.ui_mark_fav_latched |= actions.ui_mark_fav;
        self.ui_mark_junk_latched |= actions.ui_mark_junk;
        if let Some(tab) = actions.ui_status_tab_hotkey {
            self.ui_status_tab_hotkey_latched = Some(tab);
        }
        if actions.ui_status_tab_cycle != 0 {
            self.ui_status_tab_cycle_latched = self
                .ui_status_tab_cycle_latched
                .saturating_add(actions.ui_status_tab_cycle);
        }
        self.ui_skill_confirm_latched |= actions.ui_skill_confirm;
        self.ui_skill_overview_latched |= actions.ui_skill_overview;
        let standing_alive = self.host_down.phase() == DownPhase::Alive
            && (!self.down_constraints_active || self.down_constraints.phase == DownPhase::Alive);
        if standing_alive {
            self.grenade_throw_latched |= actions.grenade_throw;
            self.melee_latched |= actions.melee;
        }
        if let Some(ads) = actions.ads_held
            && self.script_ads_override.is_none()
        {
            let can_ads = !self.is_unarmed()
                && (!self.down_constraints_active || self.down_constraints.allow_fire);
            self.ads_held = can_ads && ads;
        }
    }

    /// The view at `alpha` (0: the step before the last, 1: the last) of the way between the last two steps.
    fn view(&self, alpha: f64) -> ViewPose {
        if let Some(fly) = &self.fly {
            return ViewPose { eye: fly.position, rotation: fly.rotation(), fly: true };
        }
        let eye = self.mover.eye();
        let a = alpha.clamp(0.0, 1.0);
        let lerp_eye = |i: usize| (self.prev_eye[i] + (eye[i] - self.prev_eye[i]) * a) as f32;
        let lerp_loc = |i: usize| self.prev_location[i] + (self.mover.location[i] - self.prev_location[i]) * a;
        let (min_pitch, max_pitch) = if self.down_constraints_active {
            (
                self.down_constraints.pitch_min.max(self.mover.params.view_pitch_min),
                self.down_constraints.pitch_max.min(self.mover.params.view_pitch_max),
            )
        } else {
            (self.mover.params.view_pitch_min, self.mover.params.view_pitch_max)
        };
        let (turn_yaw, turn_pitch) = if self.down_constraints_active && !self.down_constraints.allow_look {
            (0, 0)
        } else {
            self.turn
        };
        // Apply BL2 `ow_combat::firing::Kick` (`WeaponFeel.view_kick`) purely as a view offset so
        // `mover.view` never permanently shifts and returns cleanly to original aim
        // (`WEAPON_PROJECTILES.md` section 10, confirmed live).
        let view_kick = self.weapon_feel.view_kick();
        let kick_pitch_ru = if view_kick.current_pitch.is_finite() {
            trunc_i32_f64(view_kick.current_pitch.clamp(-16_384.0, 16_384.0).round())
        } else {
            0
        };
        let kick_yaw_ru = if view_kick.current_yaw.is_finite() {
            trunc_i32_f64(view_kick.current_yaw.clamp(-16_384.0, 16_384.0).round())
        } else {
            0
        };
        let pitch = self
            .mover
            .view
            .pitch
            .saturating_add(turn_pitch)
            .saturating_add(kick_pitch_ru)
            .clamp(min_pitch, max_pitch);
        let yaw = frame::normalize_axis(
            self.mover
                .view
                .yaw
                .wrapping_add(turn_yaw)
                .wrapping_add(kick_yaw_ru),
        );

        // Apply progressive FFYL knock-down eye drop + Dutch roll and 3rd-person Bleed-Out death
        // camera pull-back/orbit (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
        let down_camera = self.host_down.camera_overlay(self.sim_time_sec);
        let roll = (f64::from(down_camera.roll_radians) * (65536.0 / std::f64::consts::TAU))
            .round() as i32;
        match self.host_down.phase() {
            DownPhase::Downed => {
                // Compute eye Z from `mover.location[2] + down_camera.eye_height_uu` so the knock-down
                // eye drop eases smoothly from 70 -> 28 uu over 0.35 s with zero single-frame snap.
                let loc = [lerp_loc(0), lerp_loc(1), lerp_loc(2)];
                let eye_z = loc[2] + down_camera.eye_height_uu;
                ViewPose {
                    eye: [loc[0] as f32, loc[1] as f32, eye_z as f32],
                    rotation: Rotator::new(pitch, yaw, roll),
                    fly: false,
                }
            }
            DownPhase::BleedingOut => {
                // Smooth 3rd-person pull-back along -forward, +Z lift, and slow yaw orbit looking
                // back toward Maya's downed body (clamped to collision walls to prevent clipping).
                let loc = [lerp_loc(0), lerp_loc(1), lerp_loc(2)];
                let target = [loc[0], loc[1], loc[2] + down_camera.eye_height_uu];
                let orbit_units =
                    (f64::from(down_camera.orbit_yaw_radians) * (65536.0 / std::f64::consts::TAU))
                        .round() as i32;
                let orbited_yaw = frame::normalize_axis(yaw.wrapping_add(orbit_units));
                let [fwd, _, _] = rotator_axes(Rotator::new(0, orbited_yaw, 0));
                let raw_cam = [
                    target[0] - fwd[0] * down_camera.pull_back_uu,
                    target[1] - fwd[1] * down_camera.pull_back_uu,
                    target[2] + down_camera.pull_up_uu,
                ];
                let hit = self.world.trace(
                    &Shape::Cylinder { radius: 8.0, half_height: 8.0 },
                    target,
                    raw_cam,
                );
                let frac = if hit.fraction.is_finite() && hit.fraction < 1.0 {
                    (hit.fraction * 0.9).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let cam_eye = [
                    target[0] + (raw_cam[0] - target[0]) * frac,
                    target[1] + (raw_cam[1] - target[1]) * frac,
                    target[2] + (raw_cam[2] - target[2]) * frac,
                ];
                let to_target = [
                    target[0] - cam_eye[0],
                    target[1] - cam_eye[1],
                    target[2] - cam_eye[2],
                ];
                let dist = sqrt_f64(
                    to_target[0] * to_target[0]
                        + to_target[1] * to_target[1]
                        + to_target[2] * to_target[2],
                );
                let (out_pitch, out_yaw) = if dist.is_finite() && dist > 1e-3 {
                    let look = frame::direction_to_rotator([
                        to_target[0] as f32,
                        to_target[1] as f32,
                        to_target[2] as f32,
                    ]);
                    let blend = (dist / 40.0).clamp(0.0, 1.0);
                    let blended_pitch =
                        (f64::from(pitch) + f64::from(look.pitch - pitch) * blend).round() as i32;
                    (blended_pitch, look.yaw)
                } else {
                    (pitch, orbited_yaw)
                };
                ViewPose {
                    eye: [cam_eye[0] as f32, cam_eye[1] as f32, cam_eye[2] as f32],
                    rotation: Rotator::new(out_pitch, out_yaw, roll),
                    fly: false,
                }
            }
            DownPhase::Alive | DownPhase::Respawning => {
                let eye_loc = [lerp_eye(0), lerp_eye(1), lerp_eye(2)];
                if matches!(self.host_down.respawn_stage(), RespawnStage::ReMaterializing { .. })
                    && let Some((cam_loc, cam_yaw, cam_pitch)) = self.host_down.rerez_camera_pose(
                        self.rerez_station_loc,
                        self.rerez_exit_loc,
                        self.rerez_exit_yaw_rad,
                        eye_loc,
                    )
                {
                    let yaw_ru = frame::normalize_axis(
                        (f64::from(cam_yaw) * (65536.0 / std::f64::consts::TAU)).round() as i32,
                    );
                    let pitch_ru =
                        (f64::from(cam_pitch) * (65536.0 / std::f64::consts::TAU)).round() as i32;
                    return ViewPose {
                        eye: cam_loc,
                        rotation: Rotator::new(pitch_ru, yaw_ru, 0),
                        fly: false,
                    };
                }
                ViewPose {
                    eye: eye_loc,
                    rotation: Rotator::new(pitch, yaw, self.mover.view.roll),
                    fly: false,
                }
            }
        }
    }

    fn finished(&self) -> bool {
        self.quit_requested || self.script.as_ref().is_some_and(ScriptCursor::done)
    }


}

impl Simulation for PlayWorld {
    fn step(&mut self, commands: &[HostCommand], real_dt: Duration) -> Result<Snapshot, SimError> {
        let mut saw_play_input = false;
        let mut saw_action_ads = false;
        for command in commands {
            match command {
                HostCommand::Resized { width, height } => self.viewport = (*width, *height),
                HostCommand::CloseRequested => {
                    if self.entered_live_play
                        && !is_front_end_menu_map(&self.map_label)
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let save =
                            self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                        bridge.set_session_save(save);
                    }
                }
                HostCommand::Play(input) => {
                    saw_play_input = true;
                    self.hear(input);
                }
                HostCommand::PlayActions(actions) => {
                    if actions.ads_held.is_some() {
                        saw_action_ads = true;
                    }
                    self.hear_actions(*actions);
                }
            }
        }
        if let Some(teleport_pose) = self
            .action_bridge
            .as_ref()
            .and_then(take_live_tune_camera_teleport)
        {
            let _ = self.apply_camera_pose_deg(teleport_pose);
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            let bridged = bridge.take();
            let mouse_cmds = bridge.take_inventory_mouse();
            let vendor_clicks = bridge.take_vendor_clicks();
            let pause_clicks = bridge.take_pause_clicks();
            let fe_actions = bridge.take_front_end_actions();
            let fe_hover = bridge.take_front_end_hover();
            let ft_actions = bridge.take_fast_travel_actions();
            let ft_hover = bridge.take_fast_travel_hover();
            let skill_mods = bridge.take_skill_modifiers();
            if let Some((unspent, allocs)) = bridge.take_skill_allocations_from_ui() {
                self.saved_skill_points_unspent = unspent;
                self.saved_skill_allocations = allocs;
            }
            if self.fly.is_none() && self.script.is_none() {
                let modal_open = self.front_end_menu.open
                    || self.vendors.is_open()
                    || self.inventory.is_open()
                    || self.pause_menu.open
                    || self.fast_travel_menu.open
                    || self.is_in_respawn_cinematic();
                if self.script_ads_override.is_none() {
                    if modal_open {
                        self.ads_held = false;
                    } else if !saw_action_ads {
                        self.ads_held = bridge.is_ads_held();
                    }
                }
                if modal_open {
                    self.interact_held = false;
                } else if !saw_play_input {
                    self.interact_held = bridge.is_interact_held();
                } else {
                    self.interact_held = self.interact_held || bridge.is_interact_held();
                }
            }
            if bridged.any() {
                self.hear_actions(bridged);
            }
            if !mouse_cmds.is_empty() && self.fly.is_none() && self.script.is_none() {
                self.pending_inv_mouse.extend(mouse_cmds);
            }
            if !vendor_clicks.is_empty() && self.fly.is_none() {
                self.pending_vendor_clicks.extend(vendor_clicks);
            }
            if !pause_clicks.is_empty() && self.fly.is_none() {
                self.pending_pause_clicks.extend(pause_clicks);
            }
            if !fe_actions.is_empty() && self.fly.is_none() {
                self.pending_front_end_actions.extend(fe_actions);
            }
            if let Some(hover_idx) = fe_hover
                && self.front_end_menu.open
                && self.fly.is_none()
            {
                if self.front_end_menu.page == FrontEndPage::Options {
                    if hover_idx < self.pause_options_menu.row_count() {
                        self.pause_options_menu.selected = hover_idx;
                    }
                } else if hover_idx < self.front_end_menu.entry_count()
                    && !self.front_end_menu.is_entry_disabled(hover_idx)
                {
                    self.front_end_menu.selected_index = hover_idx;
                }
            }
            if !ft_actions.is_empty() && self.fly.is_none() {
                self.pending_fast_travel_actions.extend(ft_actions);
            }
            if let Some(hover_idx) = ft_hover
                && self.fast_travel_menu.open
                && self.fly.is_none()
            {
                let vis_len = self.fast_travel_menu.locations.len();
                if hover_idx < vis_len {
                    self.fast_travel_menu.selected = hover_idx;
                }
            }
            if let Some(mods) = skill_mods {
                self.apply_skill_modifiers(mods);
            }
        }
        self.poll_pending_gameplay_world();
        let dt = step_seconds();
        self.sim_time = self.sim_time.saturating_add(real_dt);
        self.accumulator += real_dt.as_secs_f64();
        let mut taken = 0u32;
        let shots_before = self.stats.borrow().shots.len();
        let mut frame_arms_action: Option<ArmsAction> = None;
        let mut starter_pistol_granted_this_step = false;
        let mut frame_diagnostics: Vec<GameplayStop> = Vec::new();
        let mut frame_shot_vfx: Vec<ShotVfxEvent> = Vec::new();
        let mut frame_projectile_visuals = ProjectileVisualFrame::default();
        let mut frame_door_updates: Vec<DoorTransformUpdate> = Vec::new();
        let mut frame_door_audio_cues: Vec<DoorAudioCue> = Vec::new();
        let mut frame_world_audio_cues: Vec<WorldAudioCue> = Vec::new();
        let mut frame_loot_updates: Vec<LootTransformUpdate> = Vec::new();
        let mut frame_status_menu_actions: Vec<StatusMenuAction> = Vec::new();
        let mut ec_accum = EarlyCampaignFrameAccum::default();
        let mut early_campaign_dirty_after_step = false;
        while self.accumulator >= dt && taken < MAX_STEPS_PER_FRAME && !self.finished() {
            let Some((segment, mut input)) = self.next_input() else { break };
            // Segments the cursor passed without a tick end where the previous one did.
            if let Some(segment) = segment {
                self.report_segments_before(segment);
            }
            let (mut actions, mut slot_cycle) = self.step_actions(segment);
            let mut held = self.trigger(segment);
            let ui_nav = std::mem::take(&mut self.ui_nav_latched).saturating_add(actions.inv_nav);
            let ui_nav_x = std::mem::take(&mut self.ui_nav_x_latched);
            let ui_tab_toggle = std::mem::take(&mut self.ui_tab_toggle_latched);
            let ui_confirm = std::mem::take(&mut self.ui_confirm_latched) || actions.inv_equip;
            let ui_cancel = std::mem::take(&mut self.ui_cancel_latched);
            let ui_inventory_toggle =
                std::mem::take(&mut self.ui_inventory_toggle_latched) || actions.inventory_toggle;
            let ui_panel_switch = std::mem::take(&mut self.ui_panel_switch_latched);
            let ui_panel_dir = actions.inv_panel_dir;
            let ui_compare = std::mem::take(&mut self.ui_compare_latched) || actions.inv_compare;
            let ui_sort = std::mem::take(&mut self.ui_sort_latched).saturating_add(actions.inv_sort);
            let ui_drop = std::mem::take(&mut self.ui_drop_latched);
            let ui_unequip = std::mem::take(&mut self.ui_unequip_latched) || actions.inv_unequip;
            let ui_inspect = std::mem::take(&mut self.ui_inspect_latched) || actions.inv_inspect;
            let ui_zoom = std::mem::take(&mut self.ui_zoom_latched);
            let ui_mark_fav = std::mem::take(&mut self.ui_mark_fav_latched);
            let ui_mark_junk = std::mem::take(&mut self.ui_mark_junk_latched);
            let ui_status_tab_hotkey = self.ui_status_tab_hotkey_latched.take();
            let ui_status_tab_cycle = std::mem::take(&mut self.ui_status_tab_cycle_latched);
            let ui_skill_confirm = std::mem::take(&mut self.ui_skill_confirm_latched);
            let ui_skill_overview = std::mem::take(&mut self.ui_skill_overview_latched);
            let script_status_tab = actions.status_tab;
            let script_skill_spend = actions.skill_spend;
            let script_skill_respec = actions.skill_respec;
            let script_skill_overview = actions.skill_overview;
            let script_skill_tree = actions.skill_tree;
            let script_skill_cursor = actions.skill_cursor;
            let inv_mouse_cmds = std::mem::take(&mut self.pending_inv_mouse);
            let vendor_clicks = std::mem::take(&mut self.pending_vendor_clicks);
            let pause_clicks = std::mem::take(&mut self.pending_pause_clicks);
            let fe_actions = std::mem::take(&mut self.pending_front_end_actions);
            let ft_actions = std::mem::take(&mut self.pending_fast_travel_actions);

            if actions.front_end_open && self.fly.is_none() {
                self.pause_menu.open = false;
                self.fast_travel_menu.open = false;
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                self.front_end_menu.open = true;
                self.front_end_menu.page = FrontEndPage::Main;
                self.front_end_menu.move_selection(0);
            }

            // Interaction priority #-1: Front-End Main Menu / Character Select (`TitleMenusClik.swf`)
            // pauses live play cleanly and routes Up/Down/W/S/Enter/Escape + mouse clicks (lane WAB-INT; UNVERIFIED).
            if self.front_end_menu.open && self.fly.is_none() {
                self.cancel_sprint_immediately();
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                if let Some(class) = actions.select_class {
                    self.select_vault_hunter(class);
                }
                for fe_act in fe_actions {
                    if !self.front_end_menu.open {
                        break;
                    }
                    self.execute_front_end_action(fe_act);
                }
                if self.front_end_menu.open {
                    let mut loaded_character_this_tick = false;
                    if let Some(loaded_entry) = self
                        .action_bridge
                        .as_ref()
                        .and_then(take_loaded_character_selection)
                    {
                        self.apply_loaded_character_entry(loaded_entry);
                        loaded_character_this_tick = true;
                    }
                    let load_char_owns_input = self.front_end_menu.page
                        == FrontEndPage::SelectCharacter
                        && self
                            .action_bridge
                            .as_ref()
                            .is_some_and(is_load_character_active);
                    // Always drain queued Options actions so stale clicks cannot leak into a
                    // future Options open, and only apply them while `FrontEndPage::Options` is
                    // active.
                    let pending_opts_actions = self
                        .action_bridge
                        .as_ref()
                        .map(take_front_end_options_actions)
                        .unwrap_or_default();
                    let mut exited_options_this_tick = false;
                    if self.front_end_menu.page == FrontEndPage::Options {
                        for opt_act in pending_opts_actions {
                            match opt_act {
                                OptionsMenuAction::OptionsChanged(opts) => {
                                    self.apply_user_options(opts);
                                }
                                OptionsMenuAction::SwitchedCategory(cat) => {
                                    self.pause_options_menu.set_category(cat);
                                }
                                OptionsMenuAction::Back => {
                                    if let Some(act) = self.front_end_menu.back() {
                                        self.execute_front_end_action(act);
                                        exited_options_this_tick = true;
                                        break;
                                    }
                                }
                            }
                        }
                    }

                    if exited_options_this_tick || loaded_character_this_tick || load_char_owns_input
                    {
                        // Do not fall through into Main Menu / TitleMenusClik keyboard navigation
                        // on the tick Options or LoadCharacter closed, or while Track 1's
                        // `LoadCharacterMovieStage` owns keyboard/mouse input.
                    } else if self.front_end_menu.page == FrontEndPage::Options {
                        if ui_cancel {
                            if let Some(act) = self.front_end_menu.back() {
                                self.execute_front_end_action(act);
                            }
                        } else {
                            if ui_tab_toggle || ui_sort != 0 {
                                let delta = if ui_sort != 0 { ui_sort } else { 1 };
                                let _ = self.pause_options_menu.cycle_category(delta);
                            }
                            if ui_nav < 0 {
                                let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Up);
                            } else if ui_nav > 0 {
                                let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Down);
                            }
                            if ui_nav_x < 0 {
                                let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Left);
                            } else if ui_nav_x > 0 {
                                let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Right);
                            }
                            if (ui_confirm || ui_skill_confirm)
                                && matches!(
                                    self.pause_options_menu.handle_key_input(PauseMenuKey::Enter),
                                    Some(OptionsMenuAction::Back)
                                )
                                && let Some(act) = self.front_end_menu.back()
                            {
                                self.execute_front_end_action(act);
                            }
                            if let Some(changed) = self.pause_options_menu.take_options_changed() {
                                self.apply_user_options(changed);
                            }
                            if self.front_end_menu.page == FrontEndPage::Options {
                                self.front_end_menu.selected_index =
                                    self.pause_options_menu.selected;
                            }
                        }
                    } else if ui_cancel {
                        if let Some(act) = self.front_end_menu.back() {
                            self.execute_front_end_action(act);
                        }
                    } else if self.front_end_menu.page == FrontEndPage::Main && ui_compare {
                        self.execute_front_end_action(FrontEndMenuAction::OpenSelectCharacter);
                    } else {
                        if ui_nav != 0 {
                            self.front_end_menu.move_selection(ui_nav);
                        }
                        if (ui_confirm || ui_skill_confirm)
                            && let Some(act) = self.front_end_menu.activate_selected()
                        {
                            self.execute_front_end_action(act);
                        }
                    }
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        let published_opts = if self.front_end_menu.open
                            && self.front_end_menu.page == FrontEndPage::Options
                        {
                            Some(self.pause_options_menu.clone())
                        } else {
                            None
                        };
                        publish_front_end_options_menu(bridge, published_opts);
                    }
                    let (orbit_dyaw, orbit_dpitch) = self
                        .action_bridge
                        .as_ref()
                        .map(take_menumap_orbit_delta)
                        .unwrap_or((0.0, 0.0));
                    if let Some(rig) = self.menumap_camera_rig.as_mut() {
                        if orbit_dyaw.abs() > 1e-4 || orbit_dpitch.abs() > 1e-4 {
                            rig.apply_manual_orbit(orbit_dyaw, orbit_dpitch);
                        }
                        let target_view = match self.front_end_menu.page {
                            FrontEndPage::Main
                            | FrontEndPage::NetworkOptions
                            | FrontEndPage::Extras
                            | FrontEndPage::Mods => rerez_maya::MenumapCameraView::TitleMain,
                            FrontEndPage::SelectCharacter => {
                                rerez_maya::MenumapCameraView::CharacterSelect
                            }
                            FrontEndPage::Options => rerez_maya::MenumapCameraView::Options,
                        };
                        rig.set_view(target_view);
                        let _ = rig.advance(DEFAULT_STEP_SECONDS);
                    }
                }
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            // Drain any pending Pause -> Options edits made directly via `pause_options_menu_mut`
            // so FOV, 4-bus audio, and input sensitivity/invert-Y/toggles stay live.
            if let Some(changed) = self.pause_options_menu.take_options_changed() {
                self.apply_user_options(changed);
            }

            // Interaction priority #0: Pause Menu pauses combat, movement, and FFYL stepping cleanly
            // while still consuming Escape/W/S/Up/Down/Enter/Space/clicks and scripted `pause` toggles.
            if self.pause_menu.open && self.fly.is_none() {
                self.cancel_sprint_immediately();
                self.held = PlayInput::default();
                self.jump = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                if self.pause_options_open {
                    if let Some(hover_idx) =
                        self.action_bridge.as_ref().and_then(ActionBridge::take_front_end_hover)
                        && hover_idx < self.pause_options_menu.row_count()
                    {
                        self.pause_options_menu.selected = hover_idx;
                    }
                    let mouse_opts_actions = self
                        .action_bridge
                        .as_ref()
                        .map(take_front_end_options_actions)
                        .unwrap_or_default();
                    let mut closed_by_click = false;
                    for act in mouse_opts_actions {
                        match act {
                            OptionsMenuAction::SwitchedCategory(cat) => {
                                self.pause_options_menu.set_category(cat);
                            }
                            OptionsMenuAction::OptionsChanged(changed) => {
                                self.apply_user_options(changed);
                            }
                            OptionsMenuAction::Back => {
                                self.close_pause_options();
                                closed_by_click = true;
                            }
                        }
                    }
                    if closed_by_click {
                        // Already closed via mouse click on BACK.
                    } else if ui_cancel || actions.pause_toggle {
                        self.close_pause_options();
                    } else {
                        if ui_tab_toggle || ui_sort != 0 {
                            let delta = if ui_sort != 0 { ui_sort } else { 1 };
                            let _ = self.pause_options_menu.cycle_category(delta);
                        }
                        if ui_nav < 0 {
                            let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Up);
                        } else if ui_nav > 0 {
                            let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Down);
                        }
                        if ui_nav_x < 0 {
                            let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Left);
                        } else if ui_nav_x > 0 {
                            let _ = self.pause_options_menu.handle_key_input(PauseMenuKey::Right);
                        }
                        if (ui_confirm || ui_skill_confirm)
                            && matches!(
                                self.pause_options_menu.handle_key_input(PauseMenuKey::Enter),
                                Some(OptionsMenuAction::Back)
                            )
                        {
                            self.close_pause_options();
                        }
                        if let Some(changed) = self.pause_options_menu.take_options_changed() {
                            self.apply_user_options(changed);
                        }
                        if self.pause_options_open {
                            self.refresh_pause_options_status_note();
                        }
                    }
                } else if ui_cancel || actions.pause_toggle {
                    self.handle_pause_action(PauseMenuAction::Resume);
                } else {
                    if ui_nav != 0 {
                        self.pause_menu.move_selection(ui_nav);
                    }
                    let mut clicked_action = None;
                    for idx in pause_clicks {
                        if idx < self.pause_menu.entries.len() {
                            self.pause_menu.selected = idx;
                            clicked_action = self.pause_menu.activate_selected();
                        }
                    }
                    if let Some(act) = clicked_action {
                        self.handle_pause_action(act);
                    } else if (ui_confirm || ui_skill_confirm)
                        && let Some(act) = self.pause_menu.activate_selected()
                    {
                        self.handle_pause_action(act);
                    }
                }
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            if actions.vendor_open_health && self.fly.is_none() {
                self.open_nearest_vendor_of_kind(
                    ow_mission::vendors::ShopKind::Health,
                    &mut frame_world_audio_cues,
                );
            } else if actions.vendor_open_weapons && self.fly.is_none() {
                self.open_nearest_vendor_of_kind(
                    ow_mission::vendors::ShopKind::Weapons,
                    &mut frame_world_audio_cues,
                );
            } else if actions.vendor_open && self.fly.is_none() {
                self.open_nearest_vendor(&mut frame_world_audio_cues);
            }
            if let Some(vtab) = actions.vendor_tab
                && self.vendors.is_open()
            {
                let target = match vtab {
                    VendorMovieTab::Buy => VendorPage::Buy,
                    VendorMovieTab::BuyBack => VendorPage::BuyBack,
                    VendorMovieTab::Sell => VendorPage::Sell,
                };
                self.vendors.set_page(target);
            }

            if let Some((_, rem)) = self.status_toast.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.status_toast = None;
                }
            }
            if let Some(sub) = self.dialog_subtitle.as_mut() {
                sub.remaining_sec -= DEFAULT_STEP_SECONDS;
                if !sub.remaining_sec.is_finite() || sub.remaining_sec <= 0.0 {
                    self.dialog_subtitle = self
                        .dialog_subtitle_queue
                        .pop_front()
                        .map(|(sp, ln, dur)| DialogSubtitleView::new(sp, ln, dur));
                }
            } else if let Some((sp, ln, dur)) = self.dialog_subtitle_queue.pop_front() {
                self.dialog_subtitle = Some(DialogSubtitleView::new(sp, ln, dur));
            }

            self.inventory.step(DEFAULT_STEP_SECONDS);
            if let Some((_, rem)) = self.turn_in_hud_bootup_override.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.turn_in_hud_bootup_override = None;
                }
            }

            // Interaction priority #1a0: Real BL2 Mission Turn-In / Accept modal (`UI_Mission.MissionInterface`,
            // Wave 6 W6-11 / W6-9).
            let mission_turn_in_was_open =
                self.mission_turn_in.borrow().is_open() && self.fly.is_none();
            if mission_turn_in_was_open {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                actions.reload = false;
                actions.slot_select = None;
                slot_cycle = 0;

                if ui_nav != 0 {
                    let delta = ui_nav.saturating_mul(crate::missions_movie::MISSION_DESC_SCROLL_STEP);
                    let _ = self.mission_turn_in.borrow_mut().on_scroll(delta);
                }
                if ui_sort != 0 {
                    let delta = ui_sort.saturating_mul(crate::missions_movie::MISSION_DESC_SCROLL_STEP);
                    let _ = self.mission_turn_in.borrow_mut().on_scroll(delta);
                }
                if ui_inspect || actions.phaselock {
                    let _ = self.mission_turn_in.borrow_mut().on_inspect();
                }
                let modal_action = if ui_confirm || ui_skill_confirm {
                    self.mission_turn_in.borrow_mut().on_confirm()
                } else if ui_cancel {
                    // Escape cancels Page 1 (`ReviewTurnIn`), and is strictly a no-op on Page 2
                    // (`RewardsConfirm`) per `ORACLE-LIVE-2` `mission_turnin_truth.json`.
                    self.mission_turn_in.borrow_mut().on_cancel()
                } else {
                    crate::missions_movie::MissionTurnInAction::None
                };
                match modal_action {
                    crate::missions_movie::MissionTurnInAction::AdvanceToRewards => {
                        self.push_audio_cue(PlayAudioCue::MissionComplete);
                    }
                    crate::missions_movie::MissionTurnInAction::AcceptAndComplete => {
                        if let Some(pending) = self.pending_mission_turn_in.take() {
                            self.commit_pending_mission_turn_in(
                                pending,
                                &mut frame_arms_action,
                                &mut starter_pistol_granted_this_step,
                                &mut early_campaign_dirty_after_step,
                            );
                        }
                    }
                    crate::missions_movie::MissionTurnInAction::Cancel => {
                        self.pending_mission_turn_in = None;
                    }
                    crate::missions_movie::MissionTurnInAction::InspectReward
                    | crate::missions_movie::MissionTurnInAction::None => {}
                }
                actions.interact = false;
                actions.phaselock = false;
            }

            // Interaction priority #1a: Fast Travel Station modal (`UI_FastTravelStation`).
            let fast_travel_was_open =
                !mission_turn_in_was_open && self.fast_travel_menu.open && self.fly.is_none();
            if fast_travel_was_open {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                actions.reload = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;

                for ft_act in ft_actions {
                    if !self.fast_travel_menu.open {
                        break;
                    }
                    self.execute_fast_travel_action(ft_act);
                }
                if self.fast_travel_menu.open {
                    if ui_cancel || ui_inventory_toggle {
                        self.execute_fast_travel_action(FastTravelAction::Close);
                    } else {
                        if ui_nav != 0 {
                            self.fast_travel_menu.move_selection(ui_nav);
                        }
                        if ui_skill_overview || ui_drop || ui_sort != 0 {
                            let _ = self.fast_travel_menu.cycle_sort_mode();
                        }
                        if (ui_confirm || actions.interact)
                            && let Some(act) = self.fast_travel_menu.activate_selected()
                        {
                            self.execute_fast_travel_action(act);
                        }
                    }
                }
                actions.interact = false;
            }

            // Interaction priority #1: when the interactive vendor menu is open, pause movement/mouselook/firing
            // and consume W/S/Up/Down, Tab/A/D/Left/Right, Enter/E, mouse clicks, and Esc exclusively for the shop!
            let vendor_was_open = !mission_turn_in_was_open
                && !fast_travel_was_open
                && self.vendors.is_open()
                && self.fly.is_none();
            if vendor_was_open {
                let vendor_refill_all_pressed = actions.reload;
                input = MoveInput::default();
                held = false;
                actions.reload = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;

                if ui_cancel {
                    if let Some(cue) = self.vendors.close() {
                        frame_world_audio_cues.push(cue);
                    }
                    self.black_market_toast = None;
                } else {
                    let is_black_market = self.is_open_vendor_black_market();
                    let bm_len = self.black_market.rows.len();
                    let sell_len = self.loadout.as_ref().map_or(0, PlayLoadout::len) + self.inventory.used();
                    for click in vendor_clicks {
                        if !self.vendors.is_open() {
                            break;
                        }
                        match click {
                            VendorClickAction::Close => {
                                if let Some(cue) = self.vendors.close() {
                                    frame_world_audio_cues.push(cue);
                                }
                                self.black_market_toast = None;
                            }
                            VendorClickAction::SelectTab(tab) => {
                                if !is_black_market {
                                    let target = match tab {
                                        VendorMovieTab::Buy => VendorPage::Buy,
                                        VendorMovieTab::BuyBack => VendorPage::BuyBack,
                                        VendorMovieTab::Sell => VendorPage::Sell,
                                    };
                                    self.vendors.set_page(target);
                                }
                            }
                            VendorClickAction::SelectRow(row_idx) => {
                                if is_black_market {
                                    let clamped = row_idx.min(bm_len.saturating_sub(1));
                                    if self.black_market_selected_index == clamped {
                                        self.confirm_open_vendor(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    } else {
                                        self.black_market_selected_index = clamped;
                                        self.black_market_toast = None;
                                    }
                                } else if self.vendors.selected_index() == row_idx {
                                    self.confirm_open_vendor(
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                } else {
                                    let delta = (row_idx as i32)
                                        .saturating_sub(self.vendors.selected_index() as i32);
                                    self.vendors.move_selection(delta, sell_len);
                                }
                            }
                            VendorClickAction::SelectFeatured => {
                                if !is_black_market
                                    && self.vendors.page() == VendorPage::Buy
                                    && let Some(feat_idx) = self
                                        .vendors
                                        .open_machine_index()
                                        .and_then(|mi| self.vendors.machines().get(mi))
                                        .and_then(|m| m.stock.iter().position(|it| it.featured))
                                {
                                    if self.vendors.selected_index() == feat_idx {
                                        self.confirm_open_vendor(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    } else {
                                        let delta = (feat_idx as i32)
                                            .saturating_sub(self.vendors.selected_index() as i32);
                                        self.vendors.move_selection(delta, sell_len);
                                    }
                                }
                            }
                        }
                    }
                    if self.vendors.is_open() {
                        if ui_tab_toggle && !is_black_market {
                            let delta = if ui_nav_x < 0 { -1 } else { 1 };
                            self.vendors.cycle_tab(delta);
                        }
                        if ui_nav != 0 {
                            if is_black_market && bm_len > 0 {
                                let next = (self.black_market_selected_index as i32 + ui_nav)
                                    .rem_euclid(bm_len as i32)
                                    as usize;
                                self.black_market_selected_index = next;
                                self.black_market_toast = None;
                            } else {
                                self.vendors.move_selection(ui_nav, sell_len);
                            }
                        }
                        if ui_confirm || actions.interact {
                            self.confirm_open_vendor(
                                &mut frame_world_audio_cues,
                                &mut frame_arms_action,
                            );
                        } else if vendor_refill_all_pressed
                            && !is_black_market
                            && self.vendors.page() == crate::vendors::VendorPage::Buy
                        {
                            let _ = self.refill_all_open_vendor_ammo(&mut frame_world_audio_cues);
                        }
                    }
                }
                actions.interact = false;
            }

            // Ensure early_campaign is initialized BEFORE the pre-ECHO menu gate so Frame 1
            // on fresh Glacial_P always blocks ECHO hotkeys (`Tab`/`I`/`K`/`M`/`L`/`B`) until `hud_booted`.
            self.ensure_early_campaign_initialized();
            // Interaction priority #1b: StatusMenu multi-tab & Inventory ECHO menu (mutually exclusive with Vendor, Fast Travel & Respawn cinematics).
            // Pre-ECHO menu gate: block Echo menu hotkeys (`Tab`/`I`/`K`/`M`/`L`/`B`) until `hud_booted`!
            let echo_hud_booted = self
                .early_campaign
                .as_ref()
                .map_or(true, |ec| ec.is_hud_booted());
            let mut inventory_was_open = false;
            if !fast_travel_was_open
                && !vendor_was_open
                && self.fly.is_none()
                && !self.is_in_respawn_cinematic()
            {
                let mut toggled_this_step = false;
                if let Some(target_tab) = script_status_tab {
                    if !self.inventory.is_open() {
                        toggled_this_step = true;
                        let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                        if let Some(cue) = self.inventory.open(active_slot) {
                            frame_world_audio_cues.push(cue);
                        }
                        self.fire = false;
                        self.fire_latched = false;
                        self.turn = (0, 0);
                    }
                    if !target_tab.is_inventory() {
                        self.inventory.close_inspect();
                    }
                    self.active_status_tab = target_tab;
                    frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                } else if ui_inventory_toggle && (echo_hud_booted || self.inventory.is_open()) {
                    toggled_this_step = true;
                    let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                    let was_open = self.inventory.is_open();
                    let cue = self.inventory.toggle(active_slot);
                    if let Some(cue) = cue {
                        frame_world_audio_cues.push(cue);
                    }
                    if !was_open && self.inventory.is_open() {
                        // Opening from closed via Tab/I always resets active tab to Inventory.
                        self.active_status_tab = StatusMenuTab::Inventory;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(StatusMenuTab::Inventory));
                    }
                    self.fire = false;
                    self.fire_latched = false;
                    self.turn = (0, 0);
                } else if let Some(target_tab) = ui_status_tab_hotkey
                    && (echo_hud_booted || self.inventory.is_open())
                {
                    toggled_this_step = true;
                    let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                    if !self.inventory.is_open() {
                        if let Some(cue) = self.inventory.open(active_slot) {
                            frame_world_audio_cues.push(cue);
                        }
                        if !target_tab.is_inventory() {
                            self.inventory.close_inspect();
                        }
                        self.active_status_tab = target_tab;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                    } else if self.active_status_tab == target_tab {
                        if let Some(cue) = self.inventory.close() {
                            frame_world_audio_cues.push(cue);
                        }
                    } else {
                        if !target_tab.is_inventory() {
                            self.inventory.close_inspect();
                        }
                        self.active_status_tab = target_tab;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                    }
                    self.fire = false;
                    self.fire_latched = false;
                    self.turn = (0, 0);
                }

                if self.inventory.is_open() {
                    inventory_was_open = true;
                    input = MoveInput::default();
                    held = false;
                    self.fire = false;
                    self.fire_latched = false;
                    let reload_pressed = actions.reload;
                    actions.reload = false;
                    let inspect_pressed = ui_inspect || actions.phaselock;
                    actions.phaselock = false;
                    actions.slot_select = None;
                    slot_cycle = 0;

                    if !toggled_this_step {
                        // Process typed mouse interaction commands first (top-bar tab clicks & close work on any tab;
                        // Inventory cell hover/click/drag-drop/scroll/inspect run ONLY while on StatusMenuTab::Inventory).
                        for cmd in inv_mouse_cmds {
                            if !self.inventory.is_open() {
                                break;
                            }
                            match cmd {
                                InventoryMouseCommand::SelectStatusTab(tab) => {
                                    if !tab.is_inventory() {
                                        self.inventory.close_inspect();
                                    }
                                    self.active_status_tab = tab;
                                    frame_status_menu_actions.push(StatusMenuAction::SetTab(tab));
                                }
                                InventoryMouseCommand::Close => {
                                    if let Some(cue) = self.inventory.close() {
                                        frame_world_audio_cues.push(cue);
                                    }
                                }
                                _ if !self.active_status_tab.is_inventory() => {}
                                InventoryMouseCommand::HoverEquipped(slot) => {
                                    self.inventory.hover_equipped(slot);
                                }
                                InventoryMouseCommand::HoverBackpackRow(row) => {
                                    self.inventory.hover_backpack_row(row);
                                }
                                InventoryMouseCommand::ClickEquipped { slot, double_click } => {
                                    let outcome = self.inventory.click_equipped(
                                        slot,
                                        double_click,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ClickBackpackRow { row_idx, double_click } => {
                                    let outcome = self.inventory.click_backpack_row(
                                        row_idx,
                                        double_click,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ToggleFavorite(item_id) => {
                                    self.inventory.toggle_mark_by_id(
                                        item_id,
                                        true,
                                        self.loadout.as_ref(),
                                    );
                                }
                                InventoryMouseCommand::ToggleJunk(item_id) => {
                                    self.inventory.toggle_mark_by_id(
                                        item_id,
                                        false,
                                        self.loadout.as_ref(),
                                    );
                                }
                                InventoryMouseCommand::DragDrop { source, dest } => {
                                    let outcome = self.inventory.drag_drop_transfer(
                                        source,
                                        dest,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ScrollBackpack(delta) => {
                                    self.inventory.scroll_backpack(delta);
                                }
                                InventoryMouseCommand::SortCycle(delta) => {
                                    self.inventory.cycle_sort(delta);
                                }
                                InventoryMouseCommand::RightClick => {
                                    if self.inventory.is_transfer_active() {
                                        if let Some(cue) = self.inventory.cancel_or_close() {
                                            frame_world_audio_cues.push(cue);
                                        }
                                    } else {
                                        self.inventory.toggle_compare();
                                    }
                                }
                                InventoryMouseCommand::InspectOrbit {
                                    dyaw_tenths,
                                    dpitch_tenths,
                                } => {
                                    self.inventory.orbit_inspect(
                                        dyaw_tenths as f32 * 0.1,
                                        dpitch_tenths as f32 * 0.1,
                                    );
                                }
                                InventoryMouseCommand::InspectZoom { delta_thousandths } => {
                                    self.inventory
                                        .zoom_inspect(delta_thousandths as f32 * 0.001);
                                }
                            }
                        }

                        if self.inventory.is_open() && ui_status_tab_cycle != 0 {
                            let next_tab = self.active_status_tab.cycle(ui_status_tab_cycle as isize);
                            if next_tab != self.active_status_tab {
                                if !next_tab.is_inventory() {
                                    self.inventory.close_inspect();
                                }
                                self.active_status_tab = next_tab;
                                frame_status_menu_actions.push(StatusMenuAction::SetTab(next_tab));
                            }
                        }

                        if self.inventory.is_open() {
                            if ui_cancel {
                                let cue = if self.active_status_tab.is_inventory() {
                                    self.inventory.cancel_or_close()
                                } else {
                                    self.inventory.close()
                                };
                                if let Some(cue) = cue {
                                    frame_world_audio_cues.push(cue);
                                }
                            } else if self.active_status_tab.is_inventory() {
                                let lo_len = self.loadout.as_ref().map_or(0, PlayLoadout::len);
                                let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                                if inspect_pressed {
                                    self.inventory.toggle_inspect(self.loadout.as_ref());
                                } else if self.inventory.inspect_open {
                                    // Interactive 3D Inspect mode keyboard orbit (WASD / Arrows) + zoom (+/-) + scripted orbit.
                                    let script_yaw = actions.inv_orbit_yaw_deg as f32;
                                    let script_pitch = actions.inv_orbit_pitch_deg as f32;
                                    let key_yaw = ui_nav_x as f32 * 12.0;
                                    let key_pitch = ui_nav as f32 * 10.0;
                                    if (script_yaw + key_yaw).abs() > 1e-4
                                        || (script_pitch + key_pitch).abs() > 1e-4
                                    {
                                        self.inventory
                                            .orbit_inspect(script_yaw + key_yaw, script_pitch + key_pitch);
                                    }
                                    if ui_zoom != 0 {
                                        self.inventory.zoom_inspect(ui_zoom as f32 * 0.15);
                                    }
                                } else {
                                    let horiz = if ui_panel_dir != 0 { ui_panel_dir } else { ui_nav_x };
                                    if horiz < 0 {
                                        for _ in 0..horiz.unsigned_abs() {
                                            self.inventory.navigate(InventoryNavDir::Left, active_slot);
                                        }
                                    } else if horiz > 0 {
                                        for _ in 0..horiz.unsigned_abs() {
                                            self.inventory.navigate(InventoryNavDir::Right, active_slot);
                                        }
                                    } else if ui_panel_switch {
                                        self.inventory.switch_panel();
                                    }
                                    if ui_nav != 0 {
                                        let dir = if ui_nav < 0 {
                                            InventoryNavDir::Up
                                        } else {
                                            InventoryNavDir::Down
                                        };
                                        for _ in 0..ui_nav.unsigned_abs() {
                                            self.inventory.navigate(dir, active_slot);
                                        }
                                    }
                                    if ui_sort != 0 {
                                        self.inventory.cycle_sort(ui_sort);
                                    }
                                    if ui_compare {
                                        if self.inventory.is_transfer_active() {
                                            if let Some(cue) = self.inventory.cancel_or_close() {
                                                frame_world_audio_cues.push(cue);
                                            }
                                        } else {
                                            self.inventory.toggle_compare();
                                        }
                                    }
                                    if ui_mark_fav {
                                        self.inventory.cycle_mark(true, lo_len);
                                    }
                                    if ui_mark_junk {
                                        self.inventory.cycle_mark(false, lo_len);
                                    }
                                    if ui_unequip {
                                        let outcome = self.inventory.unequip_selected(&mut self.loadout);
                                        self.apply_inventory_outcome(
                                            outcome,
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                    if ui_drop {
                                        let _ = self.drop_selected_inventory_item_guarded(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                    if ui_confirm || actions.interact {
                                        let outcome = self.inventory.confirm_action(&mut self.loadout);
                                        self.apply_inventory_outcome(
                                            outcome,
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                }
                            } else if self.active_status_tab == StatusMenuTab::Skills {
                                // Maya Skills Tree keyboard navigation, allocation, and respec (never touches Inventory!).
                                if ui_nav_x != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillCycleTree(
                                        ui_nav_x.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillMoveCursor(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_confirm || ui_skill_confirm {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillSpend);
                                    self.push_audio_cue(PlayAudioCue::SkillSpend);
                                }
                                if reload_pressed {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillRespec);
                                }
                                if ui_skill_overview {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillToggleOverview);
                                }
                            } else if self.active_status_tab == StatusMenuTab::Map {
                                // Tactical Map keyboard pan, zoom (`+/-`/`PageUp`/`PageDown`), and `[Q]` legend toggle
                                // (completely isolated from Inventory & Skills).
                                if ui_nav_x != 0 || ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MapPan {
                                        dx: ui_nav_x.clamp(-127, 127) as i8,
                                        dy: ui_nav.clamp(-127, 127) as i8,
                                    });
                                }
                                // `+/-` (`ui_zoom`) and `PageDown`/`PageUp` (`ui_sort`) zoom Map (`map.js:124-125`).
                                let zoom_steps = ui_zoom.saturating_add(ui_sort);
                                if zoom_steps != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MapZoom(
                                        zoom_steps.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_skill_overview {
                                    frame_status_menu_actions.push(StatusMenuAction::MapToggleLegend);
                                }
                            } else if self.active_status_tab == StatusMenuTab::MissionLog {
                                // Mission Log Up/Down selection, Enter tracking, and PageUp/PageDown description scroll.
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MissionMoveSelection(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_confirm {
                                    frame_status_menu_actions.push(StatusMenuAction::MissionTrackSelected);
                                }
                                if ui_sort != 0 {
                                    let lines = ui_sort.saturating_mul(
                                        crate::missions_movie::MISSION_DESC_SCROLL_STEP,
                                    );
                                    frame_status_menu_actions.push(
                                        StatusMenuAction::MissionScrollDescription(
                                            lines.clamp(-127, 127) as i8,
                                        ),
                                    );
                                }
                            } else if self.active_status_tab == StatusMenuTab::BadassRank {
                                // Badass Rank `[Q]` bonus-stats toggle, Left/Right sub-panel focus toggle,
                                // and Up/Down/PageUp/PageDown Challenges list selection (Wave 2).
                                if ui_skill_overview {
                                    self.badass_rank.enabled = !self.badass_rank.enabled;
                                    self.recompute_equipped_gear_stats(true);
                                    frame_status_menu_actions.push(StatusMenuAction::BadassToggleBonusStats);
                                }
                                if ui_nav_x != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesTogglePanel);
                                }
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesMoveSelection(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_sort != 0 {
                                    let page_delta = ui_sort.saturating_mul(8).clamp(-127, 127) as i8;
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesMoveSelection(
                                        page_delta,
                                    ));
                                }
                            }
                        }
                    }
                    actions.interact = false;
                }

                // Explicit `--play-script` Skills Tree directives (`skill_tree`, `skill_cursor`, `skill_spend`, `skill_respec`, `skill_overview`).
                if let Some(tree_idx) = script_skill_tree {
                    frame_status_menu_actions.push(StatusMenuAction::SkillSelectTree(tree_idx));
                }
                if script_skill_cursor != 0 {
                    frame_status_menu_actions.push(StatusMenuAction::SkillMoveCursor(
                        script_skill_cursor.clamp(-127, 127) as i8,
                    ));
                }
                if script_skill_spend {
                    frame_status_menu_actions.push(StatusMenuAction::SkillSpend);
                    self.push_audio_cue(PlayAudioCue::SkillSpend);
                }
                if script_skill_respec {
                    frame_status_menu_actions.push(StatusMenuAction::SkillRespec);
                }
                if script_skill_overview {
                    frame_status_menu_actions.push(StatusMenuAction::SkillToggleOverview);
                }
            }

            // Interaction priority #1c: Escape (when neither Mission Turn-In, Fast Travel, Vendor nor Inventory/StatusMenu is open)
            // or scripted `pause` opens the Pause Menu cleanly and pauses this step!
            if !mission_turn_in_was_open
                && !fast_travel_was_open
                && !vendor_was_open
                && !inventory_was_open
                && self.fly.is_none()
                && (ui_cancel || actions.pause_toggle)
            {
                self.pause_menu.open = true;
                self.pause_menu.selected = 0;
                self.pause_menu.status_note = None;
                self.cancel_sprint_immediately();
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            // Seed outdoor map encounters once at live play start on non-Sanctuary maps (lane WD-INT / WD5; UNVERIFIED).
            self.maybe_seed_outdoor_encounters();

            // Deterministic `--play-script` directives for Sanctuary Fire Mission, range targets, and HostPlayDownRuntime.
            self.apply_sanctuary_slice_script_directives(&actions);
            self.sync_host_down_constraints();

            // Advance cross-map Fast Travel blue warp tunnel (`FastTravelWarpState`, WG1) and emit
            // cross-map `MapTransitionRequest` handoff ONLY once the warp tunnel completes ramping.
            if self.fast_travel_warp.is_active() {
                self.fast_travel_warp.advance(DEFAULT_STEP_SECONDS);
                if let Some(req) = self.fast_travel_warp.take_ready_request() {
                    if !self
                        .visited_teleporters
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&req.target_station_id))
                    {
                        self.visited_teleporters.push(req.target_station_id.clone());
                    }
                    self.last_travel_station = req.target_station_id.clone();
                    let carryover = self.export_host_save(
                        self.save_slot_id.unwrap_or(0),
                        &req.target_map_name,
                    );
                    self.pending_map_transition = Some(req.clone());
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        queue_bridge_map_audio_switch(bridge, req.target_map_name.clone());
                        bridge.set_session_save(carryover);
                        bridge.set_map_transition(req);
                    }
                    self.quit_requested = true;
                }
            }

            // Advance same-map voluntary Fast Travel blue wormhole tunnel (`0.55 s` FastWarp or
            // `1.8 s` ClassicBl2 -> 3rd-person `ReMaterializing` at station; Wave 2 Q4 / WAB-INT, UNVERIFIED).
            if let Some(elapsed) = self.fast_travel_tunnel_sec.as_mut() {
                *elapsed += DEFAULT_STEP_SECONDS;
                let ft_dur = self.host_down.speed_mode().travel_tunnel_duration_sec();
                if *elapsed >= ft_dur {
                    self.fast_travel_tunnel_sec = None;
                    if let Some(req) = self.pending_map_transition.clone() {
                        if !self
                            .visited_teleporters
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(&req.target_station_id))
                        {
                            self.visited_teleporters.push(req.target_station_id.clone());
                        }
                        self.last_travel_station = req.target_station_id.clone();
                        let carryover = self.export_host_save(
                            self.save_slot_id.unwrap_or(0),
                            &req.target_map_name,
                        );
                        if let Some(bridge) = self.action_bridge.as_ref() {
                            queue_bridge_map_audio_switch(bridge, req.target_map_name.clone());
                            bridge.set_session_save(carryover);
                            bridge.set_map_transition(req);
                        }
                        self.quit_requested = true;
                    } else {
                        let (station_loc, exit_loc, exit_rot) = self.select_respawn_exit_pose(
                            [
                                self.spawn_location[0] as f32,
                                self.spawn_location[1] as f32,
                                self.spawn_location[2] as f32,
                            ],
                            self.spawn_rotation,
                        );
                        self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
                        self.host_down.force_rerez_stage();
                    }
                }
            }
            if self.is_in_respawn_cinematic() && self.fly.is_none() {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                actions.reload = false;
                actions.interact = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;
            }

            if self.down_constraints_active {
                self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
                input = self
                    .down_constraints
                    .gate_move_input(input)
                    .map_err(|e| SimError { message: e.to_string() })?;
                if !self.down_constraints.allow_fire {
                    held = false;
                    actions.reload = false;
                }
                if self.down_constraints.phase != DownPhase::Alive {
                    actions.interact = false;
                    actions.phaselock = false;
                }
            }
            self.step_sprint_state(input, held, DEFAULT_STEP_SECONDS);
            self.sync_fleet_move_speed();
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            self.vehicle_ram_cooldown_sec =
                (self.vehicle_ram_cooldown_sec - DEFAULT_STEP_SECONDS).max(0.0);
            if !self.early_campaign_hit_flash_timers.is_empty() {
                self.early_campaign_hit_flash_timers.retain(|_, rem| {
                    *rem = (*rem - DEFAULT_STEP_SECONDS).max(0.0);
                    *rem > 0.0
                });
            }
            if self.last_damaged_early_actor_linger_sec > 0.0 {
                self.last_damaged_early_actor_linger_sec =
                    (self.last_damaged_early_actor_linger_sec - DEFAULT_STEP_SECONDS).max(0.0);
                if self.last_damaged_early_actor_linger_sec <= 0.0 {
                    self.last_damaged_early_actor_id = None;
                }
            }
            if self.last_damaged_early_boss_linger_sec > 0.0 {
                self.last_damaged_early_boss_linger_sec =
                    (self.last_damaged_early_boss_linger_sec - DEFAULT_STEP_SECONDS).max(0.0);
                if self.last_damaged_early_boss_linger_sec <= 0.0 {
                    self.last_damaged_early_boss_id = None;
                }
            }
            if !self.early_campaign_floating_damage.is_empty() {
                self.early_campaign_floating_damage.retain_mut(|ev| {
                    ev.age_sec += DEFAULT_STEP_SECONDS;
                    ev.age_sec < 0.90
                });
            }
            let shot_vfx_before_tick = frame_shot_vfx.len();
            let impacts_before_tick = frame_projectile_visuals.impacts.len();
            let explosions_before_tick = frame_projectile_visuals.explosions.len();
            let non_proj_shot_vfx_end;
            let non_proj_impacts_end;
            let non_proj_explosions_end;
            let driving_active = self.vehicles.is_driving()
                && self.fly.is_none()
                && !self.is_in_respawn_cinematic()
                && self.host_down.phase() == DownPhase::Alive;
            if driving_active {
                // Seat swap (`C` key while driving: Runner `Driver <-> Gunner`, Bandit Technical
                // 4-seat cycle; Wave 5B P5-18 / P5-19, `UNVERIFIED` live).
                if ui_compare
                    && !fast_travel_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && let Some(new_seat) = self.vehicles.swap_active_vehicle_seat()
                {
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.clear_crouch_toggle();
                    }
                    let seat_label = match new_seat {
                        VehicleSeatRole::Driver => "Driver Seat",
                        VehicleSeatRole::Gunner => "Turret Gunner Seat",
                        VehicleSeatRole::RearPassengerLeft => "Rear Left Seat",
                        VehicleSeatRole::RearPassengerRight => "Rear Right Seat",
                    };
                    self.set_status_toast(format!("Switched to {seat_label}"));
                }
                // Apply pending mouse turn to turret/chase camera aim while driving.
                if input.yaw != 0 || input.pitch != 0 {
                    self.mover.view.yaw = frame::normalize_axis(self.mover.view.yaw.wrapping_add(input.yaw));
                    let next_pitch = self.mover.view.pitch.wrapping_add(input.pitch);
                    self.mover.view.pitch = next_pitch.clamp(-14000, 14000);
                }
                let throttle = (if self.held.forward { 1.0 } else { 0.0 })
                    - (if self.held.back { 1.0 } else { 0.0 });
                let steer = (if self.held.right { 1.0 } else { 0.0 })
                    - (if self.held.left { 1.0 } else { 0.0 });
                let turret_yaw_rad =
                    (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                let turret_pitch_rad =
                    (f64::from(self.mover.view.pitch) * std::f64::consts::TAU / 65536.0) as f32;
                let veh_input = VehicleControlInput {
                    throttle,
                    steer,
                    handbrake: input.jump || self.held.jump,
                    boost: self.held.fast,
                    fire_turret: held,
                    turret_yaw_rad,
                    turret_pitch_rad,
                };
                // Query live collision ground Z & normal beneath the active vehicle (UNVERIFIED).
                let (ground_z, ground_normal) = if let Some(v) = self.vehicles.active_vehicle()
                    && !self.world.brushes().is_empty()
                {
                    const GROUND_PROBE: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };
                    let start = [v.position[0], v.position[1], v.position[2] + 80.0];
                    let end = [v.position[0], v.position[1], v.position[2] - 600.0];
                    let tr = self.world.trace(&GROUND_PROBE, start, end);
                    if tr.fraction < 1.0 && !tr.start_solid && tr.end[2].is_finite() {
                        (Some(tr.end[2]), Some(tr.normal))
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                };
                let veh_report = self.vehicles.step_all_with_collision(
                    veh_input,
                    ground_z,
                    ground_normal,
                    DEFAULT_STEP_SECONDS,
                    Some(&self.world),
                );
                if let Some(v) = self.vehicles.active_vehicle() {
                    self.mover.location = v.position;
                    self.mover.velocity = v.velocity;
                }
                if let Some(ref rep) = veh_report {
                    self.apply_vehicle_combat_step(rep, &mut frame_projectile_visuals);
                }
                // Suppress on-foot weapon trigger while LMB fires the vehicle mounted turret.
                held = false;
            } else {
                if !self.vehicles.vehicles.is_empty() {
                    let _ = self.vehicles.step_all_with_collision(
                        VehicleControlInput::default(),
                        None,
                        None,
                        DEFAULT_STEP_SECONDS,
                        Some(&self.world),
                    );
                }
                // Consume buffered Jump press from `InputBuffer` on the first grounded tick
                // (`play/input.rs` P5-04 / P5-19; interactive mode only).
                if self.script.is_none()
                    && self.fly.is_none()
                    && !mission_turn_in_was_open
                    && !fast_travel_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && self.mover.physics == Physics::Walking
                    && let Some(bridge) = self.action_bridge.as_ref()
                {
                    if input.jump {
                        let _ = bridge.consume_buffered_jump();
                    } else if bridge.consume_buffered_jump() {
                        input.jump = true;
                    }
                }
                self.mover.tick(&self.world, &input, dt);
            }
            self.update_active_new_u_checkpoint();
            self.last_weather_exposure = self.compute_weather_exposure();
            self.last_footstep_surface = self.compute_footstep_surface();
            self.sim_time_sec += DEFAULT_STEP_SECONDS;
            self.accumulator -= dt;
            taken += 1;
            let mut stats = self.stats.borrow_mut();
            stats.steps = stats.steps.saturating_add(1);
            stats.digest.push(self.mover.location);
            stats.end = self.mover.location;
            if stats.steps.is_multiple_of(TRACE_EVERY) {
                let step = stats.steps;
                stats.trace.push((step, self.mover.location));
            }
            let step = stats.steps;
            drop(stats);

            // Handle weapon slot switching (1-4 keys, mouse wheel, or scripted `slot <1-4>`) before firing.
            if self.loadout.is_some() && (actions.slot_select.is_some() || slot_cycle != 0) {
                let cur_in_clip = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.ammo_in_clip)
                    .or_else(|| self.gun.ammo().map(|a| a.in_clip));
                let cur_total_ammo = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.ammo_total)
                    .or_else(|| self.gun.ammo().and_then(|a| a.total_ammo));
                self.sync_active_slot_ammo(cur_in_clip, cur_total_ammo);
                let switched = if let Some(loadout) = self.loadout.as_mut() {
                    if let Some(k) = actions.slot_select {
                        loadout.select_key(k)
                    } else {
                        loadout.cycle(slot_cycle)
                    }
                } else {
                    false
                };
                if switched {
                    self.weapon_feel.kick_equip();
                    self.viewmodel_sway.reset();
                    self.crosshair_bloom = 0.0;
                    self.projectile_pattern_index = 0;
                    if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                        self.gun = slot.gun.clone();
                        self.pending_gun_swap = Some(slot.gun.clone());
                        if self.echo {
                            println!(
                                "equip [{}]: {} ({} {})",
                                self.loadout.as_ref().map_or(1, |l| l.active_index() + 1),
                                slot.formatted_title(),
                                slot.manufacturer,
                                slot.weapon_type.label()
                            );
                        }
                        self.sync_ads_weapon_optic();
                        self.sync_active_weapon_skill_modifiers();
                    }
                    frame_arms_action = Some(ArmsAction::Equip);
                }
            }

            let unarmed_start_of_step = self.is_unarmed();
            let step_modal_open =
                mission_turn_in_was_open || vendor_was_open || inventory_was_open;
            if let Some(script_ads) = self.script_ads_override {
                self.ads_held = script_ads;
            }
            if unarmed_start_of_step
                || step_modal_open
                || fast_travel_was_open
                || self.is_in_respawn_cinematic()
                || self.fly.is_some()
                || self.gun.is_reloading()
                || (self.down_constraints_active && !self.down_constraints.allow_fire)
            {
                self.ads_held = false;
            }
            let current_ads_key = self
                .loadout
                .as_ref()
                .map(|lo| (self.loadout_revision, lo.active_index()));
            if current_ads_key != self.last_ads_weapon_key {
                self.sync_ads_weapon_optic();
            } else {
                self.ads_state.set_weapon_family(self.active_weapon_family());
            }
            self.ads_state.set_aiming(self.ads_held);
            self.ads_state.step(DEFAULT_STEP_SECONDS);
            let bl2_fov_deg = self.ads_state.bl2_fov_angle_deg();
            let bl2_default_fov_deg = f64::from(crate::weapon::BL2_GLOBAL_DEFAULT_FOV_DEG);
            let ads_zoom_effect = f64::from(self.ads_state.zoom_effect());
            self.weapon_feel.set_fov_deg(bl2_fov_deg, bl2_default_fov_deg);
            self.weapon_feel.set_zoom_effect(ads_zoom_effect);
            self.gun.set_fov_deg(bl2_fov_deg, bl2_default_fov_deg);
            self.gun.set_zoom_effect(ads_zoom_effect);
            self.sync_fleet_move_speed();

            let grenade_pressed =
                std::mem::take(&mut self.grenade_throw_latched) || actions.grenade;
            let melee_pressed = std::mem::take(&mut self.melee_latched) || actions.melee;
            let combat_actions_allowed = !step_modal_open
                && !fast_travel_was_open
                && self.fly.is_none()
                && self.host_down.phase() == DownPhase::Alive
                && (!self.down_constraints_active || self.down_constraints.phase == DownPhase::Alive)
                && !self.is_in_respawn_cinematic();
            if combat_actions_allowed {
                if grenade_pressed {
                    let _ = self.throw_active_grenade();
                }
                if melee_pressed && self.trigger_melee_strike() {
                    frame_arms_action = Some(ArmsAction::Melee);
                }
                if actions.open_chest {
                    let _ = self.open_nearest_or_fallback_chest(&mut frame_world_audio_cues);
                }
            }
            self.step_grenades(DEFAULT_STEP_SECONDS);
            self.step_melee(DEFAULT_STEP_SECONDS);
            if !self.loot_containers.is_empty() {
                self.loot_containers.step(DEFAULT_STEP_SECONDS);
                let now_s = f64::from(self.sim_time_sec);
                let _ = self.loot_containers.step_at(now_s);
                self.sync_perched_container_pickups_at(now_s);
            }

            let boss_card_blocking_fire = self.last_boss_intro_card_id.is_some();
            let mut effective_fire_held =
                held && !unarmed_start_of_step && !boss_card_blocking_fire;
            let mut effective_reload =
                actions.reload && !unarmed_start_of_step && !boss_card_blocking_fire;
            // Consume buffered Fire & Reload presses from `InputBuffer` cleanly once ready,
            // including during FFYL (`DownPhase::Downed`) so the player can shoot & reload for
            // Second Wind (never while a modal is open, respawning, or driving; Wave 5 / G2-1).
            let fire_reload_buffer_allowed = !step_modal_open
                && !fast_travel_was_open
                && self.fly.is_none()
                && matches!(self.host_down.phase(), DownPhase::Alive | DownPhase::Downed)
                && (!self.down_constraints_active || self.down_constraints.allow_fire)
                && !self.is_in_respawn_cinematic();
            if self.script.is_none()
                && self.fly.is_none()
                && fire_reload_buffer_allowed
                && !driving_active
                && !unarmed_start_of_step
                && !boss_card_blocking_fire
                && let Some(bridge) = self.action_bridge.as_ref()
            {
                let can_fire_now = !self.gun.is_reloading()
                    && self.gun.ammo().is_none_or(|a| a.in_clip > 0);
                if can_fire_now {
                    if effective_fire_held {
                        let _ = bridge.consume_buffered_fire();
                    } else if bridge.consume_buffered_fire() {
                        effective_fire_held = true;
                    }
                }
                let can_reload_now = !self.gun.is_reloading()
                    && self
                        .gun
                        .ammo()
                        .is_some_and(|a| a.in_clip < a.clip_size && a.total_ammo.is_none_or(|t| t > 0));
                if can_reload_now {
                    if effective_reload {
                        let _ = bridge.consume_buffered_reload();
                    } else if bridge.consume_buffered_reload() {
                        effective_reload = true;
                    }
                }
            }
            let handle_gun_locally = self.gameplay.is_none()
                || gun_uses_projectile_pipeline(&self.gun)
                || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok());
            let mut gameplay_interact_used = false;
            // Ensure story-map stand-in state is initialized BEFORE tick 1 consumes live Kismet
            // replies so lazy initialization never clears tick 1's live dialog subtitle / dedup.
            self.ensure_early_campaign_initialized();
            let action_skill_unlocked = self.is_action_skill_unlocked();
            if actions.phaselock && !action_skill_unlocked && self.fly.is_none() {
                self.set_status_toast("Action Skill unlocks at Level 5");
            }
            let effective_phaselock_pressed = actions.phaselock && action_skill_unlocked;
            if let Some(mut gameplay) = self.gameplay.take() {
                if !self.opening_white_fade_seeded
                    && crate::ai::is_glacial_story_map(&self.map_label)
                    && self
                        .early_campaign
                        .as_ref()
                        .is_some_and(|ec| !ec.is_hud_booted())
                {
                    self.opening_white_fade_seeded = true;
                    let remaining_alpha = self
                        .early_campaign
                        .as_ref()
                        .map_or(0.0, EarlyCampaignController::opening_white_fade_alpha_raw);
                    if remaining_alpha > 0.0 {
                        gameplay.seed_white_camera_fade(remaining_alpha);
                    }
                }
                let req = GameplayStepRequest {
                    step,
                    dt: DEFAULT_STEP_SECONDS,
                    mover_location: self.mover.location,
                    mover_rotation: self.mover.view,
                    mover_velocity: self.mover.velocity,
                    eye: self.mover.eye(),
                    fire_held: if handle_gun_locally { false } else { effective_fire_held },
                    reload_pressed: if handle_gun_locally { false } else { effective_reload },
                    interact_pressed: actions.interact,
                    phaselock_pressed: effective_phaselock_pressed,
                    fly_active: self.fly.is_some(),
                    swap_gun: self.pending_gun_swap.take(),
                    collision_toggles: std::mem::take(&mut self.pending_collision_toggles),
                    host_projectile_hits: std::mem::take(&mut self.pending_vm_projectile_hits),
                };
                let reply = gameplay.step_gameplay(&req);
                gameplay_interact_used = reply.interact_used;
                self.gameplay = Some(gameplay);

                // Phase 4A: consume all 7 live VM-native Kismet + Matinee channels BEFORE stand-in
                // controllers, doors, and encounters run on this tick (UNVERIFIED in game).
                self.consume_live_kismet_reply(
                    &reply,
                    &mut ec_accum.story_dialog_requests,
                    &mut frame_door_audio_cues,
                );

                if self.host_down.phase() == DownPhase::Alive {
                    self.down_constraints = reply.down_constraints;
                    self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
                }
                if let Some(handoff) = reply.respawn_handoff {
                    handoff
                        .apply_to_mover(&mut self.mover, self.standing_params)
                        .map_err(|e| SimError { message: e.to_string() })?;
                    self.mover.lift_out_of_solid(&self.world);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    let mut stats = self.stats.borrow_mut();
                    stats.respawns = stats.respawns.saturating_add(1);
                    stats.end = self.mover.location;
                } else if let Some((loc, rot)) = reply.authoritative_teleport
                    && loc.iter().all(|c| c.is_finite())
                {
                    let prev = self.mover.location;
                    let next = [f64::from(loc[0]), f64::from(loc[1]), f64::from(loc[2])];
                    let jump_dist = (next[0] - prev[0])
                        .abs()
                        .max((next[1] - prev[1]).abs())
                        .max((next[2] - prev[2]).abs());
                    self.mover.location = next;
                    self.mover.lift_out_of_solid(&self.world);
                    if jump_dist > 32.0 {
                        self.mover.velocity = ZERO;
                    }
                    let pitch = frame::normalize_axis(rot.pitch)
                        .clamp(self.mover.params.view_pitch_min, self.mover.params.view_pitch_max);
                    let yaw = frame::normalize_axis(rot.yaw);
                    self.mover.view = Rotator::new(pitch, yaw, 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }

                if let Some(shot) = reply.shot {
                    let family = self.active_weapon_family();
                    if self.loadout.is_some() {
                        self.weapon_feel.kick_fire(family);
                        self.kick_crosshair_bloom(family);
                    }
                    if !reply.pellet_impacts.is_empty() {
                        for (idx, (end_point, hit_normal)) in reply.pellet_impacts.iter().enumerate() {
                            frame_shot_vfx.push(ShotVfxEvent {
                                end_point: *end_point,
                                hit_normal: *hit_normal,
                                weapon_family: family,
                                primary_pellet: idx == 0,
                            });
                        }
                    } else {
                        let end = shot
                            .hit
                            .map_or_else(|| add_v(shot.origin, shot.direction, shot.range), |h| h.point);
                        frame_shot_vfx.push(ShotVfxEvent {
                            end_point: [end[0] as f32, end[1] as f32, end[2] as f32],
                            hit_normal: shot.hit.map(|h| [h.normal[0] as f32, h.normal[1] as f32, h.normal[2] as f32]),
                            weapon_family: family,
                            primary_pellet: true,
                        });
                    }
                    self.record_shot(shot, reply.shot_label);
                }
                if let Some(trigger) = reply.arms_trigger {
                    frame_arms_action = Some(trigger);
                }
                if !reply.diagnostics.is_empty() {
                    frame_diagnostics.extend(reply.diagnostics.iter().cloned());
                    self.stats.borrow_mut().gameplay_stops.extend(reply.diagnostics);
                }
                let mut hud = reply.hud;
                if self.campaign_start_profile.is_some() {
                    if self.host_down.phase() != DownPhase::Alive {
                        self.host_health = 0.0;
                        hud.down_phase = self.host_down.phase();
                    } else {
                        self.host_health = self.host_health.clamp(0.0, self.host_max_health.max(1.0));
                    }
                    self.apply_campaign_vitals_to_hud(&mut hud);
                } else if let (Some(vm_hp), Some(vm_max)) = (hud.health, hud.max_health)
                    && vm_hp.is_finite()
                    && vm_max.is_finite()
                    && vm_max > 0.0
                {
                    self.host_max_health = vm_max;
                    if self.host_down.phase() != DownPhase::Alive {
                        self.host_health = 0.0;
                        hud.health = Some(0.0);
                        hud.down_phase = self.host_down.phase();
                    } else if self.host_down_health_override {
                        self.host_health = self.host_health.clamp(0.0, vm_max);
                        hud.health = Some(self.host_health);
                        if self.host_health >= vm_max {
                            self.host_down_health_override = false;
                        }
                    } else {
                        let effective_hp = (vm_hp + self.host_heal_bonus).min(vm_max).max(0.0);
                        self.host_health = effective_hp;
                        hud.health = Some(effective_hp);
                    }
                }
                self.last_pawn_snapshots = Some(reply.pawn_snapshots);
                self.sync_sanctuary_range_snapshots();
                if let Some(snaps) = self.last_pawn_snapshots.as_deref() {
                    let mut merged_health = reply.pawn_health;
                    merged_health.extend(self.sanctuary_range.pawn_health_table());
                    self.target_registry.sync_from_vm_snapshots(
                        snaps,
                        &merged_health,
                        &mut self.status_tracker,
                    );
                }
                self.sync_sanctuary_range_targets_into_registry();
                self.sync_early_campaign_targets_into_registry();
                let pawn_targets = self.target_registry.collect_pawn_targets();
                non_proj_shot_vfx_end = frame_shot_vfx.len();
                non_proj_impacts_end = frame_projectile_visuals.impacts.len();
                non_proj_explosions_end = frame_projectile_visuals.explosions.len();
                let dmg_log_before = self.projectile_damage_log.len();
                if handle_gun_locally {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        effective_fire_held,
                        effective_reload,
                        &pawn_targets,
                        &mut frame_arms_action,
                        &mut frame_shot_vfx,
                        &mut frame_projectile_visuals,
                    );
                    if let Some(ammo) = self.gun.ammo() {
                        hud.ammo_in_clip = Some(ammo.in_clip);
                        hud.ammo_clip_size = Some(ammo.clip_size);
                        hud.ammo_total = ammo.total_ammo;
                    }
                    hud.reloading = self.gun.is_reloading();
                    if self.gun.is_reloading() {
                        self.ads_held = false;
                        self.ads_state.set_aiming(false);
                    }
                } else {
                    self.sync_active_slot_ammo(hud.ammo_in_clip, hud.ammo_total);
                }
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
                self.stagger_range_combatants_from_damage_log(dmg_log_before);
                let vm_lifted = hud.phaselock.as_ref().is_some_and(|p| p.lifted);
                let vm_busy = vm_lifted
                    || hud.phaselock.as_ref().is_some_and(|p| {
                        p.on_cooldown && p.state_name.as_deref() != Some("Fizzled")
                    });
                if self.loadout.is_some() {
                    let rel_progress = if handle_gun_locally {
                        self.gun.reload_state().map(|r| {
                            if r.duration > 0.0 && r.elapsed.is_finite() {
                                (r.elapsed / r.duration).clamp(0.0, 1.0) as f32
                            } else {
                                0.0
                            }
                        })
                    } else {
                        reply.reload_progress
                    };
                    self.weapon_feel.set_reload_progress(rel_progress);
                    self.phaselock_play.step(DEFAULT_STEP_SECONDS);
                    let mut host_pl_cast = false;
                    if effective_phaselock_pressed
                        && self.fly.is_none()
                        && !vm_busy
                        && self.front_end_menu.selected_class == VaultHunterClass::Siren
                    {
                        match self.trigger_host_phaselock(step) {
                            PhaselockCastResult::LockedEnemy { .. } => {
                                host_pl_cast = true;
                                frame_arms_action = Some(ArmsAction::PhaselockCast);
                                if self.echo {
                                    println!("phaselock: {}", self.phaselock_play.hud_label());
                                }
                            }
                            PhaselockCastResult::NoTarget => {
                                frame_arms_action = Some(ArmsAction::PhaselockMiss);
                                frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                                if self.echo {
                                    println!("phaselock: fizzled (no hostile target)");
                                }
                            }
                            PhaselockCastResult::Fizzling { .. }
                            | PhaselockCastResult::AlreadyActive
                            | PhaselockCastResult::OnCooldown { .. }
                            | PhaselockCastResult::InvalidInput => {}
                        }
                    }
                    self.sync_host_phaselock_lift(vm_lifted);
                    if !vm_busy
                        && (hud.phaselock.is_none()
                            || self.phaselock_play.is_active()
                            || self.phaselock_play.is_on_cooldown())
                    {
                        hud.phaselock = Some(self.phaselock_play.to_hud_state());
                    }
                    if host_pl_cast && !reply.phaselock_cast {
                        let mut stats = self.stats.borrow_mut();
                        stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                    }
                }
                {
                    let mut stats = self.stats.borrow_mut();
                    if let Some(w) = stats.world.as_mut() {
                        w.record(step, reply.world_frame);
                    }
                    stats.combat_hits = stats.combat_hits.saturating_add(reply.combat_hits);
                    stats.combat_kills = stats.combat_kills.saturating_add(reply.combat_kills);
                    stats.interact_uses = stats.interact_uses.saturating_add(u64::from(reply.interact_used));
                    stats.phaselock_casts = stats.phaselock_casts.saturating_add(u64::from(reply.phaselock_cast));
                    stats.hud = Some(hud.clone());
                    if let Some(ref ui) = reply.ui {
                        stats.ui = Some(ui.clone());
                    }
                }
                if reply.combat_kills > 0 {
                    self.maybe_trigger_host_second_wind();
                }
                self.last_hud = Some(hud);
                if reply.ui.is_some() {
                    self.last_ui = reply.ui;
                }
            } else {
                if self.kismet_bridge_needs_clear {
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        clear_kismet_presentation(bridge);
                    }
                    self.kismet_bridge_needs_clear = false;
                }
                if let Some(world) = self.loaded.as_mut() {
                    let frame = world.tick(DEFAULT_STEP_SECONDS);
                    if let Some(w) = self.stats.borrow_mut().world.as_mut() {
                        w.record(step, frame);
                    }
                }
                self.sync_sanctuary_range_snapshots();
                let range_health = if !self.sanctuary_range.combatants().is_empty() {
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    Some(tbl)
                } else {
                    None
                };
                if let Some(snaps) = self.last_pawn_snapshots.as_deref_mut() {
                    self.target_registry.sync_from_pawn_snapshots(snaps);
                }
                if let Some(tbl) = range_health.as_deref() {
                    self.target_registry.sync_range_health(tbl);
                }
                self.sync_sanctuary_range_targets_into_registry();
                self.sync_world_encounters_snapshots_and_registry();
                self.sync_early_campaign_targets_into_registry();
                let pawn_targets = self.target_registry.collect_pawn_targets();
                non_proj_shot_vfx_end = frame_shot_vfx.len();
                non_proj_impacts_end = frame_projectile_visuals.impacts.len();
                non_proj_explosions_end = frame_projectile_visuals.explosions.len();
                let dmg_log_before = self.projectile_damage_log.len();
                if self.loadout.is_some()
                    || gun_uses_projectile_pipeline(&self.gun)
                    || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok())
                    || (self.early_campaign.is_some() && self.gun.stats().is_ok())
                    || (self
                        .world_encounters
                        .as_ref()
                        .is_some_and(|w| w.active_enemy_count() > 0)
                        && self.gun.stats().is_ok())
                {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        effective_fire_held,
                        effective_reload,
                        &pawn_targets,
                        &mut frame_arms_action,
                        &mut frame_shot_vfx,
                        &mut frame_projectile_visuals,
                    );
                } else {
                    if effective_reload && self.gun.begin_reload() {
                        frame_arms_action = Some(ArmsAction::Reload);
                    }
                    let was_reloading = self.gun.is_reloading();
                    if let Some(shot) = self.gun.step(&self.world, effective_fire_held, self.mover.eye(), self.mover.view, dt, step) {
                        frame_arms_action = Some(ArmsAction::Fire);
                        self.record_shot(shot, None);
                    }
                    if !was_reloading && self.gun.is_reloading() {
                        frame_arms_action.get_or_insert(ArmsAction::Reload);
                    }
                    self.sync_active_slot_ammo(
                        self.gun.ammo().map(|a| a.in_clip),
                        self.gun.ammo().and_then(|a| a.total_ammo),
                    );
                }
                if self.gun.is_reloading() {
                    self.ads_held = false;
                    self.ads_state.set_aiming(false);
                }
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
                self.stagger_range_combatants_from_damage_log(dmg_log_before);
                if self.loadout.is_some() {
                    let rel = self.gun.reload_state().map(|r| {
                        if r.duration > 0.0 && r.elapsed.is_finite() {
                            (r.elapsed / r.duration).clamp(0.0, 1.0) as f32
                        } else {
                            0.0
                        }
                    });
                    self.weapon_feel.set_reload_progress(rel);
                    self.phaselock_play.step(DEFAULT_STEP_SECONDS);
                    if effective_phaselock_pressed
                        && self.fly.is_none()
                        && self.front_end_menu.selected_class == VaultHunterClass::Siren
                    {
                        match self.trigger_host_phaselock(step) {
                            PhaselockCastResult::LockedEnemy { .. } => {
                                frame_arms_action = Some(ArmsAction::PhaselockCast);
                                let mut stats = self.stats.borrow_mut();
                                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                                if self.echo {
                                    println!("phaselock: {}", self.phaselock_play.hud_label());
                                }
                            }
                            PhaselockCastResult::NoTarget => {
                                frame_arms_action = Some(ArmsAction::PhaselockMiss);
                                frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                                if self.echo {
                                    println!("phaselock: fizzled (no hostile target)");
                                }
                            }
                            PhaselockCastResult::Fizzling { .. }
                            | PhaselockCastResult::AlreadyActive
                            | PhaselockCastResult::OnCooldown { .. }
                            | PhaselockCastResult::InvalidInput => {}
                        }
                    }
                    self.sync_host_phaselock_lift(false);
                }
                if let Some(ui) = self.headless_ui.as_mut() {
                    let ui_snap = ui.step(DEFAULT_STEP_SECONDS, self.last_hud.as_ref());
                    self.stats.borrow_mut().ui = Some(ui_snap.clone());
                    self.last_ui = Some(ui_snap);
                }
            }
            if self.phaselock_play.is_active() != self.last_phaselock_active_for_skills {
                self.sync_active_weapon_skill_modifiers();
            }
            // Map-independent gunfire pile smashing along shot rays `[eye, end_point]` and live
            // `LightBullet` / `RocketProjectile` flight segments `[prev_pos, pos]` so shooting a
            // dynamic skeletal Bullymong pile pops it open cleanly.
            if !self.loot_containers.is_empty() {
                if frame_shot_vfx.len() > shot_vfx_before_tick {
                    let eye = self.mover.eye();
                    let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
                    for shot in &frame_shot_vfx[shot_vfx_before_tick..] {
                        if let Some(cid) = self.loot_containers.nearest_closed_smashable_on_segment(
                            eye_f,
                            shot.end_point,
                            55.0,
                        ) {
                            let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                        }
                    }
                }
                for sample in &frame_projectile_visuals.samples {
                    let p0 = [sample.prev_pos[0] as f32, sample.prev_pos[1] as f32, sample.prev_pos[2] as f32];
                    let p1 = [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32];
                    if let Some(cid) = self
                        .loot_containers
                        .nearest_closed_smashable_on_segment(p0, p1, 55.0)
                    {
                        let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                    }
                }
                for &(pos, _, _) in &frame_projectile_visuals.impacts[impacts_before_tick..] {
                    if let Some(cid) = self
                        .loot_containers
                        .nearest_closed_smashable_on_segment(pos, pos, 64.0)
                    {
                        let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                    }
                }
            }
            let has_non_proj_shots = non_proj_shot_vfx_end > shot_vfx_before_tick;
            let has_non_proj_impacts = non_proj_impacts_end > impacts_before_tick;
            let has_non_proj_explosions = non_proj_explosions_end > explosions_before_tick;
            if self.early_campaign.is_some()
                && (has_non_proj_shots || has_non_proj_impacts || has_non_proj_explosions)
            {
                let eye = self.mover.eye();
                self.apply_early_campaign_weapon_hits(
                    eye,
                    &frame_shot_vfx[shot_vfx_before_tick..non_proj_shot_vfx_end],
                    &frame_projectile_visuals.impacts[impacts_before_tick..non_proj_impacts_end],
                    &frame_projectile_visuals.explosions[explosions_before_tick..non_proj_explosions_end],
                );
            }

            // Unified 6-Vault-Hunter `skill_effects::ActionSkillRuntime` activation & ticking for ALL 6 classes
            // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
            let active_class = self.front_end_menu.selected_class;
            self.sync_skill_runtime_profile();
            let player_pos_f32 = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let [fwd_d, _, _] = rotator_axes(self.mover.view);
            let player_fwd_f32 = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
            let skill_enemies = self.collect_skill_runtime_enemies();
            let prev_rt_phase = self.skill_runtime.phase();
            // When Maya has an active live loadout or VM `GameplayWorld`, those systems are the
            // authoritative Phaselock owners (`self.phaselock_play` / VM `ActionSkillCooldownPool`);
            // keep `skill_runtime` out of Siren activation so Phaselock effects never double-fire
            // or clobber VM cooldown HUD state on empty-air presses.
            let siren_owned_by_phaselock_play =
                active_class == VaultHunterClass::Siren
                    && (self.loadout.is_some() || self.gameplay.is_some());
            if effective_phaselock_pressed && combat_actions_allowed && !siren_owned_by_phaselock_play {
                let use_siren_augment_runtime = active_class == VaultHunterClass::Siren
                    && self.live_skill_mods.phaselock_unlocked
                    && (self.live_skill_mods.helios_rank > 0
                        || self.live_skill_mods.ruin_rank > 0
                        || self.live_skill_mods.converge_rank > 0);
                if active_class == VaultHunterClass::Siren && !use_siren_augment_runtime {
                    let outcome = self.activate_maya_phaselock_detailed();
                    if matches!(
                        outcome,
                        crate::skill_effects::PhaselockActivationOutcome::Whiffed { .. }
                    ) {
                        frame_arms_action = Some(ArmsAction::PhaselockMiss);
                        frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                    } else if matches!(
                        outcome,
                        crate::skill_effects::PhaselockActivationOutcome::Lifted(_)
                            | crate::skill_effects::PhaselockActivationOutcome::BossInstantBlast(_)
                    ) {
                        frame_arms_action = Some(ArmsAction::PhaselockCast);
                    }
                    self.drain_and_apply_maya_combat_events(&skill_enemies);
                } else {
                    let act_events = self.skill_runtime.activate(
                        player_pos_f32,
                        player_fwd_f32,
                        &skill_enemies,
                        None,
                    );
                    self.process_skill_runtime_events(act_events, &mut frame_projectile_visuals);
                    self.drain_and_apply_maya_combat_events(&skill_enemies);
                    let player_yaw_rad =
                        (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                    let kind = vault_hunter_to_action_skill(active_class);
                    let cd_mult = (1.0 / (1.0 + self.equipped_gear_stats.cooldown_rate_bonus).max(0.25))
                        .clamp(0.25, 2.0);
                    let _ = self.action_skill.activate(
                        kind,
                        player_pos_f32,
                        player_yaw_rad,
                        cd_mult,
                        0.0,
                    );
                }
            }
            {
                if active_class == VaultHunterClass::Assassin
                    && self.skill_runtime.is_cloaked()
                    && !self.action_skill.stealth_active()
                {
                    let break_evs = self.skill_runtime.on_player_attack();
                    self.process_skill_runtime_events(break_evs, &mut frame_projectile_visuals);
                }
                let maya_mods_opt = (active_class == VaultHunterClass::Siren)
                    .then_some(&self.live_skill_mods);
                let tick_events = self.skill_runtime.tick(
                    DEFAULT_STEP_SECONDS,
                    player_pos_f32,
                    &skill_enemies,
                    maya_mods_opt,
                );
                self.process_skill_runtime_events(tick_events, &mut frame_projectile_visuals);
                self.drain_and_apply_maya_combat_events(&skill_enemies);
            }
            if active_class != VaultHunterClass::Siren {
                // Keep legacy `action_skill` timers mirrored without double-dealing damage or double-healing.
                let mut empty_range = SanctuaryRangeCombatState::empty();
                let _ = self.action_skill.step(
                    DEFAULT_STEP_SECONDS,
                    player_pos_f32,
                    &mut empty_range,
                );
            }
            if self.skill_runtime.phase() != prev_rt_phase {
                self.sync_active_weapon_skill_modifiers();
            }
            self.sync_fleet_move_speed();

            // Step opening-campaign story state machine BEFORE generic world/range combat on each
            // fixed tick so boss-intro cinematic freeze-frames (`boss_intro_card.is_some()` or
            // `freeze_frame_alpha > 0.5`) gate ALL hostiles and incoming projectiles starting on
            // the exact trigger tick (lanes STORY-C3 / L5-G1; UNVERIFIED host stand-in).
            self.step_early_campaign_slice(
                DEFAULT_STEP_SECONDS,
                &mut ec_accum,
                &mut frame_arms_action,
                &mut starter_pistol_granted_this_step,
            );
            self.sync_story_encounters_to_world_director();
            self.sync_early_campaign_targets_into_registry();
            self.sync_and_tick_angel_vog(ec_accum.echo_caller.as_ref(), DEFAULT_STEP_SECONDS);
            early_campaign_dirty_after_step = false;

            // Step open-world `WorldEncounterDirector` enemies & incoming melee/projectile combat
            // (lane PHASE-BC-LIVE-WIRE / L5-G1 / Phase 3 unified AI; UNVERIFIED).
            if self.world_encounters.is_some() {
                if !self.is_boss_intro_freeze_active() {
                    self.step_world_encounters_and_enemy_projectiles(
                        DEFAULT_STEP_SECONDS,
                        &mut frame_projectile_visuals,
                    );
                }
                self.sync_world_encounters_snapshots_and_registry();
            }

            // Step hostile Sanctuary range combatants and route attacks into HostPlayDownRuntime (lane SL3 / L5-G1; UNVERIFIED).
            if !self.sanctuary_range.combatants().is_empty() && !self.is_boss_intro_freeze_active() {
                let player_alive_for_range = self.host_down.phase() == DownPhase::Alive
                    && !self.is_player_downed_by_vm()
                    && !self.is_in_respawn_cinematic()
                    && !self.is_player_cloaked()
                    && !self.is_boss_intro_freeze_active();
                let attacks = self.sanctuary_range.step(
                    DEFAULT_STEP_SECONDS,
                    self.mover.location,
                    player_alive_for_range,
                );
                let dot_kills = self.sanctuary_range.drain_kill_events();
                if !dot_kills.is_empty() {
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.combat_kills =
                            stats.combat_kills.saturating_add(dot_kills.len() as u64);
                    }
                    for kill_ev in dot_kills {
                        self.handle_range_kill_event(kill_ev);
                    }
                }
                for atk in attacks {
                    if self.is_boss_intro_freeze_active() {
                        break;
                    }
                    let prev_shield = self.host_shield;
                    let hp_before = self.host_health;
                    let attacker_pos = self
                        .sanctuary_range
                        .combatants()
                        .iter()
                        .find(|c| c.id == atk.source_id)
                        .map(|c| c.location);
                    let ev = self.host_down.apply_incoming_damage(
                        atk.damage,
                        &mut self.host_shield,
                        &mut self.host_health,
                        self.host_max_health,
                    );
                    combat::trace_incoming_combat_damage(
                        f64::from(self.sim_time_sec),
                        "sanctuary_range",
                        &atk.source_id,
                        atk.damage,
                        self.host_health,
                        self.host_max_health,
                        self.host_shield,
                        ev.entered_ffyl,
                    );
                    self.host_shield_delay_timer = self.host_shield_recharge_delay;
                    self.on_player_shield_damaged(prev_shield);
                    let _ = self.action_skill.on_player_damaged(atk.damage);
                    if let Some(pos) = attacker_pos {
                        let is_shield_hit = prev_shield > 0.0 && self.host_health >= hp_before;
                        self.push_directional_damage_arc(pos, is_shield_hit);
                    }
                    if self.host_health < hp_before {
                        self.host_down_health_override = true;
                    }
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.health = Some(self.host_health);
                        hud.max_health = Some(self.host_max_health);
                        hud.shield = Some(self.host_shield);
                        hud.max_shield = Some(self.host_max_shield);
                    }
                    if ev.entered_ffyl {
                        self.host_down_health_override = true;
                        if let Some(hud) = self.last_hud.as_mut() {
                            hud.down_phase = DownPhase::Downed;
                        }
                        self.set_status_toast("FIGHT FOR YOUR LIFE!");
                    }
                }
            }

            // Decay WD3 hitmarker, directional damage arcs, +XP popups, LEVEL UP! banner, and enemy bar linger timers.
            self.tick_target_enemy_linger(DEFAULT_STEP_SECONDS);
            if let Some((_, rem)) = self.hitmarker.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.hitmarker = None;
                }
            }
            self.directional_damage_arcs.retain_mut(|(_, rem)| {
                *rem -= DEFAULT_STEP_SECONDS;
                rem.is_finite() && *rem > 0.0
            });
            self.xp_popups.retain_mut(|p| {
                p.age_s += DEFAULT_STEP_SECONDS;
                p.age_s.is_finite() && p.age_s < p.max_age_s
            });
            if let Some((_, rem)) = self.level_up_banner.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.level_up_banner = None;
                }
            }

            // Step standalone interactive FFYL Give Up (`[E]` hold) and FFYL / Second Wind / New-U timers.
            // While `Downed` under a non-pausing modal or fly cam, pass `holding = false` so partial
            // Give Up progress decays cleanly instead of freezing mid-bar.
            if self.host_down.phase() == DownPhase::Downed {
                let holding_give_up = self.interact_held
                    && !mission_turn_in_was_open
                    && !fast_travel_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && self.fly.is_none();
                let give_up_ev = self.host_down.update_give_up(holding_give_up, DEFAULT_STEP_SECONDS);
                if give_up_ev.bled_out {
                    self.status_toast = None;
                }
            } else {
                self.interact_held = false;
            }
            if self.host_down.respawn_stage() != RespawnStage::PostArrivalCostNotice {
                self.host_down.set_respawn_cash_before_fee(self.player_money);
            }
            let down_ev = self.host_down.step(DEFAULT_STEP_SECONDS);
            let hp_frac = if self.host_max_health > 0.0 {
                (self.host_health / self.host_max_health).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let shield_frac = if self.host_max_shield > 0.0 {
                (self.host_shield / self.host_max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let _ = self
                .host_down
                .step_combat_feedback(DEFAULT_STEP_SECONDS, hp_frac, shield_frac);
            if self.is_in_respawn_cinematic() {
                if self.mission_turn_in.borrow().is_open() {
                    self.mission_turn_in.borrow_mut().close();
                    self.pending_mission_turn_in = None;
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                self.fast_travel_menu.open = false;
            }
            if down_ev.bled_out {
                self.status_toast = None;
            }
            if self.host_down.phase() != DownPhase::Downed {
                self.interact_held = false;
            }
            if let Some(handoff) = down_ev.respawn_handoff {
                let (station_loc, exit_loc, exit_rot) =
                    self.select_active_new_u_respawn_pose(handoff.location, handoff.rotation);
                self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.respawns = stats.respawns.saturating_add(1);
                    stats.end = self.mover.location;
                }
                let (hf, sf) = down_ev.respawn_restore_fractions.unwrap_or((1.0, 1.0));
                let max_hp = self.host_max_health.max(1.0);
                let max_sh = self.host_max_shield.max(0.0);
                self.host_health = (max_hp * hf).clamp(1.0, max_hp);
                self.host_shield = (max_sh * sf).clamp(0.0, max_sh);
                self.host_shield_delay_timer = 0.0;
                self.host_down_health_override = self.host_health < max_hp;
                self.refill_respawn_ammo();
                self.fast_travel_arrival_no_fee = false;
                self.status_toast = None;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(self.host_health);
                    hud.max_health = Some(max_hp);
                    hud.shield = Some(self.host_shield);
                    hud.max_shield = Some(max_sh);
                    hud.down_phase = DownPhase::Alive;
                    hud.bleedout_remaining = 0.0;
                }
            }
            if let Some(notice) = self.host_down.take_respawn_cost_notice() {
                if self.fast_travel_arrival_no_fee {
                    self.fast_travel_arrival_no_fee = false;
                } else {
                    // Live-confirmed 7% New-U cash reconstruction fee (`COMBAT_DOWN_RESPAWN.md`, `down.fee.k`).
                    self.player_money = self.player_money.saturating_sub(notice.fee);
                    self.last_respawn_cost_notice = Some(notice.clone());
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.push_respawn_cost_notice(notice);
                    }
                }
            }
            self.sync_host_down_constraints();

            self.step_host_shield_and_skill_regen(DEFAULT_STEP_SECONDS);
            let _ = self.step_phaselock_orb_motion(DEFAULT_STEP_SECONDS);
            if self.loadout.is_some() {
                let vx = self.mover.velocity[0];
                let vy = self.mover.velocity[1];
                let speed = sqrt_f64(vx * vx + vy * vy) as f32;
                let grounded = self.mover.physics == Physics::Walking;
                self.weapon_feel.step(DEFAULT_STEP_SECONDS, speed, grounded, self.ads_held);
                self.step_live_gun_feel_and_viewmodel(DEFAULT_STEP_SECONDS);
                let (dyaw_rad, dpitch_rad) = match self.prev_sway_view {
                    Some(prev) => {
                        let ru_to_rad = std::f64::consts::TAU / 65536.0;
                        let dy = f64::from(frame::normalize_axis(
                            self.mover.view.yaw.wrapping_sub(prev.yaw),
                        )) * ru_to_rad;
                        let dp = f64::from(frame::normalize_axis(
                            self.mover.view.pitch.wrapping_sub(prev.pitch),
                        )) * ru_to_rad;
                        (dy as f32, dp as f32)
                    }
                    None => (0.0, 0.0),
                };
                self.prev_sway_view = Some(self.mover.view);
                self.viewmodel_sway.step(
                    DEFAULT_STEP_SECONDS,
                    dyaw_rad,
                    dpitch_rad,
                    self.ads_state.zoom_effect(),
                );
                self.crosshair_bloom = (self.crosshair_bloom - 2.8 * DEFAULT_STEP_SECONDS).max(0.0);
            } else {
                self.prev_sway_view = Some(self.mover.view);
            }

            // Step interactive Sanctuary loot, Marcus, vendors, and doors AFTER `GameplayWorld` with strict `E` priority:
            //   1. Vendor / Inventory modal open (handled above, never falls through)
            //   2. Live GameplayWorld pickup/NPC (`gameplay_interact_used` / `hud.target_prompt`)
            //   3. Ground loot pickup -> `[E] Pick up <Item>`
            //   4. Marcus Fire Mission giver -> `[E] Talk to Marcus` / `[E] Turn In Mission`
            //   5. Vending machine -> `[E] <Vendor Name>`
            //   6. Closed loot container -> `[E] Open <Container>`
            //   7. Sanctuary door -> `[E] Open/Close <Door>`
            if !self.vendors.is_empty() {
                self.vendors.step(DEFAULT_STEP_SECONDS);
            }

            let modal_open = fast_travel_was_open || vendor_was_open || inventory_was_open;
            let host_down_blocking_interact = self.host_down.phase() != DownPhase::Alive
                || self.down_constraints.phase != DownPhase::Alive
                || self.is_in_respawn_cinematic();
            let mut interact_consumed = modal_open || gameplay_interact_used || host_down_blocking_interact;
            if self.fly.is_none() && !modal_open && !host_down_blocking_interact {
                // Firing range trigger zone: GoToRange -> KillTargetWithFire + spawn range targets (lane SL3).
                let entered_range = self
                    .sanctuary_mission
                    .as_mut()
                    .is_some_and(|m| m.on_player_position(self.mover.location));
                if entered_range {
                    self.ensure_default_range_targets();
                    self.sync_sanctuary_range_snapshots();
                    self.push_audio_cue(PlayAudioCue::MissionObjective);
                    let range_line = "You are at the range. Take down the target to complete the drill.";
                    self.set_dialog_subtitle(
                        "Marcus",
                        range_line,
                        Self::dialog_subtitle_duration_sec(range_line, None),
                    );
                    self.set_status_toast("Firing Range Reached - Defeat Target");
                }

                let hud_has_target = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.target_prompt.as_deref())
                    .is_some();
                let eye = self.mover.eye();
                let rot = self.mover.view;

                if !hud_has_target {
                    let loot_aim = if !self.loot.is_empty() {
                        self.loot.update_aim(&self.world, eye, rot).map(|(t, _)| t)
                    } else {
                        None
                    };
                    let mission_aim = self
                        .sanctuary_mission
                        .as_ref()
                        .and_then(|m| m.aim_prompt(eye, rot));
                    let vendor_aim = if !self.vendors.is_empty() {
                        self.vendors.update_aim(&self.world, eye, rot).map(|(idx, _)| idx)
                    } else {
                        None
                    };
                    let ft_aim = if !self.fast_travel_stations.stations().is_empty() {
                        let [fwd_d, _, _] = rotator_axes(rot);
                        self.fast_travel_stations.aimed_station(
                            [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                            [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                        ).is_some()
                    } else {
                        false
                    };
                    let wd2_container_aim = if !self.loot_containers.is_empty() {
                        let [fwd_d, _, _] = rotator_axes(rot);
                        self.loot_containers.nearest_closed_in_range(
                            [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                            [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                            LOOT_CONTAINER_INTERACT_RANGE_UU,
                        )
                    } else {
                        None
                    };

                    // Consume buffered Use (`[E]`) press from `InputBuffer` when an interactive
                    // target is ready (Wave 5 P5-04 / P5-19; interactive mode only).
                    if self.script.is_none()
                        && !interact_consumed
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let use_target_ready = self.vehicles.is_driving()
                            || (self.vehicles.supports_vehicles
                                && (self
                                    .vehicles
                                    .nearest_enterable_vehicle(
                                        self.mover.location,
                                        DEFAULT_VEHICLE_ENTER_RADIUS_UU,
                                    )
                                    .is_some()
                                    || self
                                        .vehicles
                                        .nearest_station_in_range(self.mover.location)
                                        .is_some()))
                            || loot_aim.is_some()
                            || mission_aim.is_some()
                            || vendor_aim.is_some()
                            || ft_aim
                            || wd2_container_aim.is_some()
                            || ec_accum.interact_prompt.is_some()
                            || self.campaign_npc_interact_prompt().is_some()
                            || (!self.doors.is_empty()
                                && self.doors.update_aim(&self.world, eye, rot).is_some());
                        if actions.interact {
                            let _ = bridge.consume_buffered_use();
                        } else if use_target_ready && bridge.consume_buffered_use() {
                            actions.interact = true;
                        }
                    }

                    if actions.interact && !interact_consumed {
                        // Priority #2b: Catch-A-Ride vehicle collision-safe exit / enter / station deploy (lane PHASE-BC-LIVE-WIRE / P5-18 / P5-19; UNVERIFIED).
                        if self.vehicles.is_driving() {
                            if let Some(VehicleSeatTransition::Exited(dismount)) =
                                self.vehicles.toggle_enter_exit_with_collision(
                                    self.mover.location,
                                    Some(&self.world),
                                )
                            {
                                self.mover.location = dismount;
                                self.mover.velocity = ZERO;
                                let _ = self.mover.lift_out_of_solid(&self.world);
                                self.prev_location = self.mover.location;
                                self.prev_eye = self.mover.eye();
                                if let Some(bridge) = self.action_bridge.as_ref() {
                                    bridge.clear_crouch_toggle();
                                }
                                self.set_status_toast("Exited Vehicle");
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            }
                        } else if self.vehicles.supports_vehicles
                            && self
                                .vehicles
                                .nearest_enterable_vehicle(
                                    self.mover.location,
                                    DEFAULT_VEHICLE_ENTER_RADIUS_UU,
                                )
                                .is_some()
                        {
                            if let Some(VehicleSeatTransition::Entered(v_idx)) =
                                self.vehicles.toggle_enter_exit_with_collision(
                                    self.mover.location,
                                    Some(&self.world),
                                )
                            {
                                if let Some(ec) = self.early_campaign.as_mut() {
                                    ec.notify_vehicle_entered();
                                }
                                if let Some(bridge) = self.action_bridge.as_ref() {
                                    bridge.clear_crouch_toggle();
                                    bridge.clear_ads_toggle();
                                }
                                let label = self
                                    .vehicles
                                    .vehicles
                                    .get(v_idx)
                                    .map_or("Vehicle", |v| v.chassis.label());
                                self.set_status_toast(format!("Driving {label}"));
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            }
                        } else if self.vehicles.supports_vehicles
                            && let Some(st_idx) =
                                self.vehicles.nearest_station_in_range(self.mover.location)
                        {
                            if self.vehicles.is_station_locked(st_idx) {
                                let msg = self
                                    .vehicles
                                    .station_prompt(st_idx)
                                    .unwrap_or_else(|| "[LOCKED] Power Core Required".to_string());
                                self.set_status_toast(msg);
                                frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                                interact_consumed = true;
                            } else {
                                let chassis = self.vehicles.menu.selected_chassis;
                                let turret = self.vehicles.menu.selected_turret;
                                let skin = self.vehicles.menu.selected_skin_idx;
                                let level = self.player_level.clamp(1, 80) as u8;
                                if self
                                    .vehicles
                                    .deploy_vehicle(st_idx, chassis, turret, skin, level)
                                    .is_some()
                                {
                                    self.vehicles.menu.cycle_chassis();
                                    self.set_status_toast(format!(
                                        "Catch-A-Ride: Deployed {} ({})",
                                        chassis.label(),
                                        turret.label()
                                    ));
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                    interact_consumed = true;
                                }
                            }
                        }
                        // Priority #3: live ground loot pickup (checks backpack capacity before removing item!).
                        else if matches!(loot_aim, Some(LootAimTarget::Pickup(_))) {
                            let aimed_flavor = self.loot.peek_aimed_pickup().and_then(|p| p.flavor);
                            let blocked_by_full_backpack = self.loot.peek_aimed_pickup().is_some_and(|p| match &p.kind {
                                LootPickupKind::Weapon { .. } => {
                                    self.loadout.as_ref().map_or(0, PlayLoadout::len) >= MAX_LOADOUT_SLOTS
                                        && self.inventory.is_full()
                                }
                                LootPickupKind::Gear { .. } => self.inventory.is_full(),
                                _ => false,
                            });
                            if blocked_by_full_backpack {
                                frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                                self.inventory.set_toast("BACKPACK FULL", true);
                                if self.echo {
                                    println!("loot: BACKPACK FULL (cannot pick up item)");
                                }
                                interact_consumed = true;
                            } else if self.mission_turn_in_modal_enabled
                                && !self.mission_turn_in.borrow().is_open()
                                && self.loot.peek_aimed_pickup().is_some_and(|p| {
                                    Some(p.id) == self.cabinet_perched_pistol_id
                                })
                            {
                                let half_h = self.player_capsule_half_height();
                                let player_feet = [
                                    self.mover.location[0] as f32,
                                    self.mover.location[1] as f32,
                                    (self.mover.location[2] - half_h) as f32,
                                ];
                                let [fwd_d, _, _] = rotator_axes(self.mover.view);
                                let forward = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
                                let view = self.build_my_first_gun_turn_in_view();
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                                        player_feet,
                                        forward,
                                    });
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            } else if let Some(collected) = self.loot.collect_aimed_pickup() {
                                let picked_cabinet_pistol =
                                    Some(collected.id) == self.cabinet_perched_pistol_id;
                                if picked_cabinet_pistol {
                                    self.cabinet_perched_pistol_id = None;
                                }
                                frame_world_audio_cues.push(collected.audio_cue);
                                if picked_cabinet_pistol
                                    && let Some(outcome) = self
                                        .early_campaign
                                        .as_mut()
                                        .and_then(|ec| ec.complete_pistol_cabinet_pickup(&mut self.doors))
                                {
                                    self.apply_early_campaign_interact_outcome(
                                        outcome,
                                        &mut frame_arms_action,
                                        &mut starter_pistol_granted_this_step,
                                        true,
                                    );
                                    early_campaign_dirty_after_step = true;
                                } else {
                                    let _ = aimed_flavor;
                                    self.apply_collected_pickup(collected, &mut frame_arms_action);
                                }
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                        // Priority #4: Sanctuary Fire Mission giver (Marcus).
                        else if mission_aim.is_some()
                            && self.mission_turn_in_modal_enabled
                            && !self.mission_turn_in.borrow().is_open()
                            && self
                                .sanctuary_mission
                                .as_ref()
                                .is_some_and(|m| m.stage() == SanctuaryFireMissionStage::ReadyToTurnIn)
                        {
                            if let Some(m) = self.sanctuary_mission.as_ref() {
                                let view = crate::missions_movie::MissionTurnInView {
                                    title: m.mission_title().to_string(),
                                    is_story: false,
                                    level: self.player_level.max(1),
                                    difficulty: "normal".to_string(),
                                    summary: "Report back to Marcus to collect your mission reward."
                                        .to_string(),
                                    description: "Target practice complete. Confirm to receive your XP and credit payout."
                                        .to_string(),
                                    turn_in_giver: "Marcus".to_string(),
                                    xp_reward: m.reward_xp(),
                                    cash_reward: m.reward_credits(),
                                    gear_reward: None,
                                    is_accept_vs_turnin: false,
                                };
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::SanctuaryFireMission { eye, rot });
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                        else if mission_aim.is_some()
                            && let Some(interaction) = self
                                .sanctuary_mission
                                .as_mut()
                                .and_then(|m| m.try_interact(eye, rot))
                        {
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            if interaction.accepted {
                                self.ensure_default_range_targets();
                                self.sync_sanctuary_range_snapshots();
                                self.push_audio_cue(PlayAudioCue::MissionAccept);
                                let accept_line = "Head to the firing range and test your weapon on the target.";
                                self.set_dialog_subtitle(
                                    "Marcus",
                                    accept_line,
                                    Self::dialog_subtitle_duration_sec(accept_line, None),
                                );
                                self.set_status_toast(interaction.status_toast);
                            } else if interaction.completed {
                                self.apply_sanctuary_mission_completion(
                                    interaction.reward_xp,
                                    interaction.reward_credits,
                                    interaction.reward_drop_pos,
                                    interaction.status_toast,
                                );
                            } else {
                                self.set_status_toast(interaction.status_toast);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5: vending machine.
                        else if vendor_aim.is_some()
                            && let Some(cue) = self.vendors.open_aimed()
                        {
                            self.black_market_selected_index = 0;
                            self.black_market_toast = None;
                            frame_world_audio_cues.push(cue);
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5b: Fast Travel Station (`[E] TRAVEL`).
                        else if ft_aim {
                            self.open_fast_travel_menu();
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5c: Data-driven CampaignMissionRunner NPC `!`/`?` marker accept/turn-in
                        // (lane PHASE-BC-LIVE-WIRE + W6-9; UNVERIFIED). When the unlocked Chapter 1
                        // `Ep1_WeaponLocker` is right in front of the player, let Priority #6 open its
                        // two-page turn-in screen instead of letting an adjacent NPC `!` marker shadow it.
                        else if {
                            let half_h = self.player_capsule_half_height();
                            let p_feet = [
                                self.mover.location[0] as f32,
                                self.mover.location[1] as f32,
                                (self.mover.location[2] - half_h) as f32,
                            ];
                            !self.is_near_unlocked_pistol_cabinet(p_feet)
                        } {
                            if self.mission_turn_in_modal_enabled
                                && !self.mission_turn_in.borrow().is_open()
                                && let Some(marker) = self.nearest_campaign_npc_marker_in_range()
                                && marker.kind == crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion
                            {
                                let (title, is_story, level, summary, description, xp_reward, cash_reward) =
                                    if let Some(def) = self.campaign_missions.mission(&marker.mission_id) {
                                        let desc = if def.turn_in_summary.is_empty() {
                                            def.summary.clone()
                                        } else {
                                            def.turn_in_summary.clone()
                                        };
                                        (
                                            def.title.clone(),
                                            def.is_plot,
                                            def.level.max(1),
                                            def.summary.clone(),
                                            desc,
                                            def.reward_xp,
                                            def.reward_money,
                                        )
                                    } else {
                                        (
                                            marker.mission_id.clone(),
                                            false,
                                            self.player_level.max(1),
                                            format!("Turn in to {}.", marker.npc_name),
                                            format!(
                                                "Mission objectives complete. Confirm with {} to collect your reward.",
                                                marker.npc_name
                                            ),
                                            0,
                                            0,
                                        )
                                    };
                                let view = crate::missions_movie::MissionTurnInView {
                                    title,
                                    is_story,
                                    level,
                                    difficulty: "normal".to_string(),
                                    summary,
                                    description,
                                    turn_in_giver: marker.npc_name.clone(),
                                    xp_reward,
                                    cash_reward,
                                    gear_reward: None,
                                    is_accept_vs_turnin: false,
                                };
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::CampaignNpcMarker {
                                        mission_id: marker.mission_id,
                                        npc_name: marker.npc_name,
                                        is_story,
                                    });
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            } else if self.try_interact_campaign_npc_marker() {
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                    }

                    // Priority #6: Early-campaign story NPCs, pickups (gun cabinet, Claptrap's Eye),
                    // switches (power breaker), turrets, & travel portals ALWAYS take priority over
                    // adjacent doors and generic loot containers so scripted/locked doors never
                    // shadow story progression.
                    if actions.interact && !interact_consumed
                        && self.try_interact_early_campaign(
                            &mut frame_arms_action,
                            &mut starter_pistol_granted_this_step,
                        )
                    {
                        interact_consumed = true;
                        early_campaign_dirty_after_step = true;
                    }

                    // Priority #7: Interactive map doors (e.g. Sanctuary doors; checked before WD2
                    // containers, which have no world LOS trace).
                    if !self.doors.is_empty() {
                        let blocked_by_higher = matches!(loot_aim, Some(LootAimTarget::Pickup(_)))
                            || mission_aim.is_some()
                            || vendor_aim.is_some()
                            || ft_aim
                            || interact_consumed;
                        if !blocked_by_higher {
                            self.doors.update_aim(&self.world, eye, rot);
                            if actions.interact
                                && !interact_consumed
                                && let Some(cue) = self.doors.toggle_aimed()
                            {
                                frame_door_audio_cues.push(cue);
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                if self.echo
                                    && let Some(door) = self.doors.aimed_door()
                                {
                                    let verb = match cue {
                                        DoorAudioCue::Open => "opening",
                                        DoorAudioCue::Close => "closing",
                                    };
                                    println!("door: {verb} {} ({})", door.display_name, door.path);
                                }
                                interact_consumed = true;
                            }
                        }
                    }

                    // Priority #8a/#8b: WD2 interactive loot containers & legacy scene loot containers.
                    if actions.interact && !interact_consumed {
                        if let Some((cid, _, _)) = wd2_container_aim
                            && self.open_loot_container_by_id(cid, &mut frame_world_audio_cues)
                        {
                        } else if self.loot_containers.is_empty()
                            && matches!(loot_aim, Some(LootAimTarget::Container(_)))
                            && let Some(opened) = self.loot.open_aimed_container()
                        {
                            frame_world_audio_cues.push(opened.audio_cue);
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            if self.echo {
                                println!(
                                    "loot: opened {} ({} drop(s) spawned)",
                                    opened.container_name,
                                    opened.spawned_pickup_ids.len()
                                );
                            }
                        }
                    }
                }
            }

            if !self.loot.is_empty() {
                let loot_updates = self
                    .loot
                    .step_with_collision(DEFAULT_STEP_SECONDS, Some(&self.world));
                for u in loot_updates {
                    if let Some(slot) = frame_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_loot_updates.push(u);
                    }
                }
                // Settled walk-over auto-pickup for Cash, Eridium, Ammo, Grenades, and Health vials
                // (never weapons or equippable gear; UNVERIFIED host radius/settle).
                let player_feet = [
                    self.mover.location[0] as f32,
                    self.mover.location[1] as f32,
                    (self.mover.location[2] - self.mover.params.shape.half_height()) as f32,
                ];
                let player_hp = self.host_health;
                let player_max_hp = self.host_max_health;
                let grenade_count = self.grenade_count;
                let grenade_max = self.grenade_max;
                let ammo_reserves = self.ammo_reserves;
                let ammo_caps = self.ammo_caps;
                let auto_collected = self.loot.collect_auto_pickups(
                    player_feet,
                    crate::loot::AUTO_PICKUP_RADIUS_UU,
                    |pickup| match &pickup.kind {
                        LootPickupKind::Cash { .. } | LootPickupKind::Eridium { .. } => true,
                        LootPickupKind::Health { .. } => player_hp + 0.5 < player_max_hp,
                        LootPickupKind::Grenade { .. } => grenade_count < grenade_max,
                        LootPickupKind::Ammo { family, .. } => {
                            if pickup.flavor == Some(StaticPickupFlavor::GrenadePickup) {
                                grenade_count < grenade_max
                            } else {
                                let fi = family_index(*family);
                                ammo_reserves[fi] < ammo_caps[fi]
                            }
                        }
                        LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. } => false,
                    },
                );
                for collected in auto_collected {
                    frame_world_audio_cues.push(collected.audio_cue);
                    self.apply_collected_pickup(collected, &mut frame_arms_action);
                }
            }
            if !self.doors.is_empty() {
                let step_res = self.doors.step_with_rider_carry(
                    DEFAULT_STEP_SECONDS,
                    self.mover.location,
                    &self.mover.params.shape,
                );
                if step_res.carried_door_index.is_some()
                    && step_res.rider_carry_delta.iter().all(|c| c.is_finite())
                    && step_res.rider_carry_delta.iter().any(|c| c.abs() > 1e-6)
                {
                    self.mover.location[0] += step_res.rider_carry_delta[0];
                    self.mover.location[1] += step_res.rider_carry_delta[1];
                    self.mover.location[2] += step_res.rider_carry_delta[2];
                    if step_res.rider_carry_delta[2] > 0.0 && self.mover.velocity[2] < 0.0 {
                        self.mover.velocity[2] = 0.0;
                    }
                }
                let updates = step_res.updates;
                let mut dynamic_lc_dirty = false;
                for u in updates {
                    if let Some(source) = u.collision_source {
                        self.set_collision_source_enabled(source, u.collision_enabled);
                        let cur_prog = self
                            .doors
                            .doors()
                            .iter()
                            .find(|d| d.key == u.key)
                            .map(|d| d.progress)
                            .unwrap_or(0.0);
                        if let Some((delta_src, delta_affine)) = self.doors.collision_delta_for_key(u.key)
                            && let Some(lc) = self.level_collision.as_mut()
                            && lc.set_source_transform(delta_src, delta_affine)
                        {
                            let should_rebuild = match self.last_door_bvh_state.get(&u.key).copied() {
                                None => true,
                                Some((prev_prog, prev_coll)) => {
                                    let started = (prev_prog <= 0.001 && cur_prog > 0.001)
                                        || (prev_prog >= 0.999 && cur_prog < 0.999);
                                    let finished = (cur_prog <= 0.001 || cur_prog >= 0.999)
                                        && (cur_prog - prev_prog).abs() > 1e-4;
                                    let crossed_coll = u.collision_enabled != prev_coll;
                                    let stepped_bucket = (cur_prog - prev_prog).abs() >= 0.20;
                                    started || finished || crossed_coll || stepped_bucket
                                }
                            };
                            if should_rebuild {
                                self.last_door_bvh_state
                                    .insert(u.key, (cur_prog, u.collision_enabled));
                                dynamic_lc_dirty = true;
                            }
                        }
                    }
                    if let Some(slot) = frame_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_door_updates.push(u);
                    }
                }
                if dynamic_lc_dirty
                    && let Some(lc) = self.level_collision.as_ref()
                {
                    self.world = lc.with_applied_source_transforms();
                }
            }
            if let (Some(segment), Some(cursor)) = (segment, &self.script)
                && cursor.at_segment_end()
            {
                self.report_segments_before(segment.saturating_add(1));
            }
        }
        // Refresh opening-campaign story presentation on sub-tick (`taken == 0`) frames or when
        // an in-tick `[E]` interaction mutated story state after the tick's `step_early_campaign_slice`,
        // then emit the final frame's story actor poses, pistol cabinet animation, and button bulbs
        // (lanes STORY-C3 / L5-G1; UNVERIFIED host stand-in).
        let mut story_actors: Vec<StoryActorDrawInstance> = Vec::new();
        let mut story_actor_pose_overrides: Vec<(String, crate::story_actors::StoryActorPoseOverride)> =
            Vec::new();
        if !self.front_end_menu.open
            && !self.pause_menu.open
            && !is_front_end_menu_map(&self.map_label)
        {
            if !ec_accum.stepped || early_campaign_dirty_after_step {
                self.step_early_campaign_slice(
                    0.0,
                    &mut ec_accum,
                    &mut frame_arms_action,
                    &mut starter_pistol_granted_this_step,
                );
                self.sync_story_encounters_to_world_director();
                self.sync_world_encounters_snapshots_and_registry();
                self.sync_early_campaign_targets_into_registry();
                if taken == 0 {
                    self.sync_and_tick_angel_vog(ec_accum.echo_caller.as_ref(), 0.0);
                }
            }
            if self.early_campaign.is_some() {
                // Animate Chapter 1's 3D pistol cabinet doors (`MedicalCabinetDoorL_03` /
                // `MedicalCabinetDoorR_03`) smoothly open once looted and disable their closed
                // door collision brushes once swung clear.
                let raw_cab = ec_accum.pistol_cabinet_open_frac.unwrap_or(0.0);
                let cab_open = if raw_cab.is_finite() {
                    raw_cab.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.sync_cabinet_perched_pistol(cab_open);
                if !self.generic_button_slots.is_empty() {
                    let is_green = self
                        .early_campaign
                        .as_ref()
                        .is_some_and(|ec| {
                            ec.save_state()
                                .has_story_flag(crate::early_campaign::FLAG_GLACIAL_GATE_UNLOCKED)
                        });
                    if self.last_generic_button_green != Some(is_green) {
                        self.last_generic_button_green = Some(is_green);
                        let hidden_mat = [
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 1.0],
                        ];
                        for slot in &self.generic_button_slots {
                            let (red_mat, green_mat) = if is_green {
                                (hidden_mat, slot.green_rest_affine.to_engine().cols)
                            } else {
                                (slot.red_rest_affine.to_engine().cols, hidden_mat)
                            };
                            for (key, world_matrix) in
                                [(slot.red_key, red_mat), (slot.green_key, green_mat)]
                            {
                                let upd = DoorTransformUpdate {
                                    key,
                                    world_matrix,
                                    collision_source: None,
                                    collision_enabled: false,
                                };
                                if let Some(prev) =
                                    frame_door_updates.iter_mut().find(|p| p.key == upd.key)
                                {
                                    *prev = upd;
                                } else {
                                    frame_door_updates.push(upd);
                                }
                            }
                        }
                    }
                }
                if !self.cabinet_door_slots.is_empty()
                    && (cab_open - self.last_cabinet_open_frac).abs() > 1e-4
                {
                    self.last_cabinet_open_frac = cab_open;
                    let eased = f64::from(smoothstep(cab_open));
                    let coll_enabled = cab_open < 0.25;
                    for idx in 0..self.cabinet_door_slots.len() {
                        let slot = self.cabinet_door_slots[idx];
                        if let Some(source) = slot.collision_source {
                            self.set_collision_source_enabled(source, coll_enabled);
                        }
                        let angle = slot.open_yaw_rad * eased;
                        let (sa, ca) = (sin_f64(angle), cos_f64(angle));
                        let local_rot = Affine {
                            rows: [[ca, sa, 0.0], [-sa, ca, 0.0], [0.0, 0.0, 1.0]],
                            translation: [0.0, 0.0, 0.0],
                        };
                        let world = local_rot.then(&slot.rest_affine);
                        if world.is_finite() {
                            let upd = DoorTransformUpdate {
                                key: slot.key,
                                world_matrix: world.to_engine().cols,
                                collision_source: slot.collision_source,
                                collision_enabled: coll_enabled,
                            };
                            if let Some(prev) =
                                frame_door_updates.iter_mut().find(|p| p.key == upd.key)
                            {
                                *prev = upd;
                            } else {
                                frame_door_updates.push(upd);
                            }
                        }
                    }
                }
                story_actors.reserve(self.last_early_campaign_actors.len());
                let claptrap_probe_up = self
                    .early_campaign
                    .as_ref()
                    .map_or(90.0, EarlyCampaignController::recommended_claptrap_floor_probe_up_uu);
                let mut grounded_sync: Vec<(usize, String, f32)> =
                    Vec::with_capacity(self.last_early_campaign_actors.len());
                for (idx, pose) in self.last_early_campaign_actors.iter().enumerate() {
                    let world_pos = if pose.matinee_driven {
                        // Authoritative UE3 Matinee world coordinates bypass ground snapping and
                        // grounded-Z feedback so roof-leap trajectories & paired actors land verbatim.
                        pose.feet_pos_uu
                    } else {
                        let snapped_z = if pose.id == "claptrap" {
                            self.probe_story_actor_floor_z(pose.feet_pos_uu, claptrap_probe_up, 140.0)
                                .or_else(|| {
                                    let probe_down_uu = 480.0;
                                    self.probe_story_actor_floor_z(
                                        pose.feet_pos_uu,
                                        claptrap_probe_up.min(40.0),
                                        probe_down_uu,
                                    )
                                })
                                .unwrap_or(pose.feet_pos_uu[2])
                        } else {
                            self.snap_story_actor_feet_z_with_recovery(pose.feet_pos_uu)
                        };
                        grounded_sync.push((idx, pose.id.clone(), snapped_z));
                        [pose.feet_pos_uu[0], pose.feet_pos_uu[1], snapped_z]
                    };
                    let mut inst = StoryActorDrawInstance::new(
                        pose.id.clone(),
                        pose.archetype,
                        world_pos,
                        pose.yaw_rad,
                    );
                    inst.anim_role = pose.anim_role;
                    inst.anim_time_sec = pose.anim_time_sec;
                    inst.visible = true;
                    inst.matinee_driven = pose.matinee_driven;
                    if self
                        .early_campaign_hit_flash_timers
                        .get(&pose.id)
                        .is_some_and(|&rem| rem > 0.0)
                    {
                        inst.emissive_tint = [1.4, 0.45, 0.15];
                    }
                    // Wire live Kismet `ShovelSwitch` + `InterpActor_30` lockstep as primary
                    // authority for Claptrap's held hand-shovel (`Bone_FingerR_A`) whenever live
                    // Kismet is active or has emitted `ShovelSwitch` (Wave A2-1; **UNVERIFIED**).
                    if pose.id == "claptrap"
                        && (self.kismet_live_authority
                            || self.live_claptrap_shovel_switch.is_some()
                            || self.live_planted_shovel_visible)
                    {
                        let authoritative_prop = match pose.anim_role {
                            ow_assets::story_cast::StoryAnimRole::IntroDig => {
                                if self.live_planted_shovel_visible
                                    || self.live_claptrap_shovel_switch == Some(0)
                                {
                                    ow_assets::story_cast::StoryHeldPropKind::None
                                } else {
                                    ow_assets::story_cast::StoryHeldPropKind::Shovel
                                }
                            }
                            _ if self.live_claptrap_shovel_switch == Some(1)
                                && !self.live_planted_shovel_visible =>
                            {
                                ow_assets::story_cast::StoryHeldPropKind::Shovel
                            }
                            _ => pose.held_prop(),
                        };
                        if let Some((_, existing)) = story_actor_pose_overrides
                            .iter_mut()
                            .find(|(id, _)| id == "claptrap")
                        {
                            existing.held_prop = Some(authoritative_prop);
                        } else {
                            story_actor_pose_overrides.push((
                                "claptrap".to_string(),
                                crate::story_actors::StoryActorPoseOverride {
                                    held_prop: Some(authoritative_prop),
                                    ..crate::story_actors::StoryActorPoseOverride::default()
                                },
                            ));
                        }
                    }
                    story_actors.push(inst);
                }
                for (idx, actor_id, snapped_z) in grounded_sync {
                    if let Some(pose) = self.last_early_campaign_actors.get_mut(idx) {
                        pose.feet_pos_uu[2] = snapped_z;
                    }
                    if let Some(ec) = self.early_campaign.as_mut() {
                        ec.sync_actor_grounded_z(&actor_id, snapped_z);
                    }
                }
            }
            // Project ALL live `WorldEncounterDirector` enemies (Monglets, Bullymongs, Knuckle
            // Dragger, Bandits, Bosses, and collapsing corpses) directly into `story_actors` +
            // `story_actor_pose_overrides`!
            self.project_world_enemies_to_story_actors(
                &mut story_actors,
                &mut story_actor_pose_overrides,
            );
        } else if is_front_end_menu_map(&self.map_label) {
            self.boss_intro_freeze_active = false;
            self.last_boss_intro_card_id = None;
            self.last_boss_intro_flavortext_played = false;
            self.last_early_campaign_director_camera = None;
        }
        let world_discovery = ec_accum.world_discovery;
        let echo_caller = ec_accum.echo_caller;
        let echo_vog_movie = ec_accum.echo_vog_movie;
        let mission_fanfare = ec_accum.mission_fanfare;
        let hud_bootup = self
            .turn_in_hud_bootup_override
            .map(|(state, _)| state)
            .or(ec_accum.hud_bootup);
        let boss_intro_card = ec_accum.boss_intro_card;
        let story_dialog_requests = ec_accum.story_dialog_requests;
        let mut story_world_sfx_events = ec_accum.story_world_sfx_events;
        let early_campaign_mission_tracker = ec_accum.mission_tracker;
        let early_campaign_interact_prompt = ec_accum.interact_prompt;

        let finished = self.finished();
        if finished {
            // Trailing segments of no tick.
            let total = self.script.as_ref().map_or(0, |c| c.script().len());
            self.report_segments_before(total);
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.frames = stats.frames.saturating_add(1);
            stats.max_steps_in_frame = stats.max_steps_in_frame.max(taken);
            stats.finished = finished;
            if taken == MAX_STEPS_PER_FRAME && self.accumulator >= dt {
                let whole = floor_index(self.accumulator / dt, i32::MAX as usize);
                stats.dropped_steps = stats.dropped_steps.saturating_add(whole as u64);
                self.accumulator -= whole as f64 * dt;
            }
        }
        if finished {
            self.accumulator = self.accumulator.min(dt);
        }
        if let Some(fly) = self.fly.as_mut() {
            let h = self.held;
            let controls = Controls {
                forward: h.forward,
                back: h.back,
                left: h.left,
                right: h.right,
                down: h.down,
                up: h.up,
                fast: h.fast,
                look: true,
            };
            fly.advance(&controls, real_dt.as_secs_f32());
        }
        let mut view = self.view(self.accumulator / dt);
        let mut menu_stage_fov_deg: Option<f32> = None;
        let mut menu_podium_avatar: Option<([f32; 3], Rotator)> = None;
        if self.vehicles.is_driving()
            && self.fly.is_none()
            && !self.front_end_menu.open
            && let Some(veh) = self.vehicles.active_vehicle()
        {
            let aim_yaw_rad = f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0;
            let aim_pitch_rad = f64::from(self.mover.view.pitch) * std::f64::consts::TAU / 65536.0;
            let (cam_pos, cam_yaw, cam_pitch) =
                veh.compute_chase_camera_with_collision(aim_yaw_rad, aim_pitch_rad, Some(&self.world));
            let yaw_ru = (cam_yaw * 65536.0 / std::f64::consts::TAU).round() as i32;
            let pitch_ru = (cam_pitch * 65536.0 / std::f64::consts::TAU).round() as i32;
            view = ViewPose {
                eye: [cam_pos[0] as f32, cam_pos[1] as f32, cam_pos[2] as f32],
                rotation: Rotator::new(pitch_ru, frame::normalize_axis(yaw_ru), 0),
                fly: false,
            };
        }
        if self.front_end_menu.open
            && self.fly.is_none()
            && let Some(stage) = self.menu_stage.as_ref()
        {
            // Use `MenumapCameraRig::from_stage` (`+11.25 deg` pitch, `90.0 deg` H FOV, smooth
            // cubic-eased dolly transitions) on real multi-slot `Menumap.upk` / zero-pitch /
            // fallback stages while preserving exact `stage.camera_for_front_end` parity for
            // synthetic single-slot custom-pitch test fixtures (Wave 5 P5-02B / P5-19).
            let use_rig = stage.stand_ins.len() >= 4
                || stage.camera.rotation.pitch == 0
                || stage.camera.name.eq_ignore_ascii_case("FallbackMenuCamera");
            if use_rig && let Some(rig) = self.menumap_camera_rig.as_ref() {
                let pose = rig.pose();
                view = ViewPose {
                    eye: pose.eye,
                    rotation: pose.rotation,
                    fly: false,
                };
                if pose.fov_deg.is_finite() {
                    menu_stage_fov_deg = Some(pose.fov_deg);
                }
            } else {
                let menu_time_s = self.sim_time.as_secs_f64();
                let (cam_loc, cam_rot, cam_fov) = stage.camera_for_front_end(
                    self.front_end_menu.page,
                    &self.front_end_menu.podium_preview(),
                    menu_time_s,
                );
                view = ViewPose {
                    eye: [cam_loc[0] as f32, cam_loc[1] as f32, cam_loc[2] as f32],
                    rotation: cam_rot,
                    fly: false,
                };
                if cam_fov.is_finite() {
                    menu_stage_fov_deg = Some(cam_fov as f32);
                }
            }
            let podium = stage.primary_podium_feet_location();
            menu_podium_avatar = Some((
                [podium[0] as f32, podium[1] as f32, podium[2] as f32],
                stage.primary_stand_in.rotation,
            ));
        }
        let vendor_ui = if self.is_open_vendor_black_market() {
            let (bm_view, _) = self.black_market.build_overlay_view(
                self.player_eridium,
                self.black_market_selected_index,
                self.black_market_toast.clone(),
            );
            Some(bm_view)
        } else {
            self.vendors.overlay_view_with_inventory(
                self.player_money,
                self.player_eridium,
                self.loadout.as_ref(),
                Some(&self.inventory),
            )
        };
        let player_level = if self.campaign_start_profile.is_some() {
            self.player_level
        } else {
            self.last_hud
                .as_ref()
                .and_then(|h| h.exp_level)
                .filter(|&lvl| lvl > 0)
                .map_or(self.player_level, |lvl| (lvl as u32).max(self.player_level))
        };
        let inventory_ui = self.inventory.build_overlay_view_arc(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
            self.loadout_revision,
        );
        let modal_now = (self.front_end_menu.open
            || self.mission_turn_in.borrow().is_open()
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open)
            && self.fly.is_none();
        let modal_transitioned = modal_now != self.last_modal_open;
        if modal_transitioned {
            // Mirror `InputCollector::sync_modal_transition` on the sim side across every modal
            // open/close edge so held gameplay inputs never stick after menus close (P5-04 / P5-19).
            self.held = PlayInput::default();
            self.jump = false;
            self.fire = false;
            self.fire_latched = false;
            self.turn = (0, 0);
            self.ads_held = false;
            self.interact_held = false;
            self.grenade_throw_latched = false;
            self.melee_latched = false;
            if !self.pause_menu.open {
                self.pause_options_open = false;
            }
            self.last_modal_open = modal_now;
        }
        let drained_wave5_vfx = std::mem::take(&mut self.pending_wave5_vfx);
        if !drained_wave5_vfx.is_empty() {
            frame_projectile_visuals
                .shield_hits
                .extend(drained_wave5_vfx.shield_hits.iter().copied());
            frame_projectile_visuals
                .shield_breaks
                .extend(drained_wave5_vfx.shield_breaks.iter().copied());
            frame_projectile_visuals
                .crit_sparks
                .extend(drained_wave5_vfx.crit_sparks.iter().copied());
            frame_projectile_visuals
                .loot_opens
                .extend(drained_wave5_vfx.loot_opens.iter().copied());
            frame_projectile_visuals
                .phaselock_kills
                .extend(drained_wave5_vfx.phaselock_kills.iter().copied());
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_modal_open(modal_now);
            if modal_transitioned {
                bridge.clear_buffers();
                if modal_now {
                    bridge.clear_ads_toggle();
                }
            }
            bridge.set_fast_travel_menu(
                self.fast_travel_menu
                    .open
                    .then(|| self.fast_travel_menu.clone()),
            );
            bridge.set_rerez_visual(self.rerez_visual());
            if let Some(ref v_view) = vendor_ui {
                let (details, thumbs) = self.build_vendor_movie_details(v_view, player_level);
                bridge.set_vendor_details(Some(details));
                bridge.set_vendor_thumbs(Some(thumbs));
            } else {
                bridge.set_vendor_details(None);
                bridge.set_vendor_thumbs(None);
            }
            if !frame_projectile_visuals.is_empty()
                || !self.last_projectile_samples.is_empty()
                || self.last_thrown_rocks_non_empty
            {
                bridge.push_projectile_visuals(frame_projectile_visuals.clone());
            }
            if !drained_wave5_vfx.is_empty() {
                push_wave5_vfx_queues(bridge, drained_wave5_vfx);
            }
            if !frame_status_menu_actions.is_empty() {
                bridge.push_status_menu_actions(frame_status_menu_actions.clone());
            }
            let wave2_state = Wave2PlayBridgeState {
                cannon_shells: self.last_cannon_shell_visuals.clone(),
                grenade_warnings: self.last_grenade_warnings.clone(),
                vehicle_hud: self.active_vehicle_hud_state(),
                action_skill_cue: Some(self.active_action_skill_hud_cue()),
                mission_turn_in_banner: self.active_mission_turn_in_banner(),
                vendor_ammo_refill_cue: self.open_vendor_ammo_refill_cue(),
                unspent_points_badge: self.unspent_skill_points_badge(),
                stop_map_audio: false,
                switch_map_audio: None,
            };
            publish_wave2_bridge_state(bridge, wave2_state);
        }
        if self.pause_menu.open {
            let map_name_display = Self::pause_map_display_name(&self.map_label);
            let vh_name = self.selected_vault_hunter().display_name();
            self.pause_menu.map_label = map_name_display.clone();
            let active_mission_title = self
                .sanctuary_mission
                .as_ref()
                .map(|m| m.mission_title().to_string())
                .or_else(|| {
                    early_campaign_mission_tracker
                        .as_ref()
                        .map(|t| t.mission.clone())
                })
                .or_else(|| {
                    let (t, _) = self.campaign_missions.hud_tracker_lines();
                    (!t.is_empty()).then_some(t)
                })
                .unwrap_or(map_name_display);
            self.pause_menu.active_mission = Some(active_mission_title);
            self.pause_menu.player_name = Some(vh_name.to_string());
            self.pause_menu.player_level = Some(player_level);
            self.pause_menu.party_count = 1;
            self.pause_menu.party_capacity = 4;
            self.pause_menu.is_host = true;
            self.pause_menu.fast_warp_respawn =
                self.host_down.speed_mode() == RespawnSpeedMode::FastWarp;
            self.pause_menu.player_summary = format!(
                "{vh_name}  |  Lv {player_level}  |  ${}  |  {} Eridium",
                self.player_money, self.player_eridium
            );
            // Hide `"Return to Sanctuary"` while on `Glacial_P` before fast-travel unlock.
            let allow_return = self.is_fast_travel_unlocked_for_pause();
            if !allow_return {
                self.pause_menu
                    .entries
                    .retain(|e| *e != PauseMenuEntry::ReturnToSanctuary);
                if self.pause_menu.selected >= self.pause_menu.entries.len() {
                    self.pause_menu.selected = self.pause_menu.entries.len().saturating_sub(1);
                }
            }
        }
        let pause_menu = self.pause_menu.open.then(|| self.pause_menu.clone());
        let badass_rank_view = if self.badass_rank_revision != self.badass_rank_synced_rev {
            self.badass_rank_synced_rev = self.badass_rank_revision;
            self.badass_rank_view.clone()
        } else {
            None
        };
        self.last_status_menu_actions = frame_status_menu_actions;
        self.last_projectile_samples = frame_projectile_visuals.samples;
        self.last_thrown_rocks_non_empty = !frame_projectile_visuals.thrown_rocks.is_empty();
        self.last_projectile_explosions = frame_projectile_visuals.explosions;
        self.sync_sanctuary_range_snapshots();
        if self.loadout.is_some() {
            let vm_lifted = self
                .last_hud
                .as_ref()
                .and_then(|h| h.phaselock.as_ref())
                .is_some_and(|p| p.lifted);
            self.sync_host_phaselock_lift(vm_lifted);
        }
        let can_interact_in_world = !(self.front_end_menu.open
            || vendor_ui.is_some()
            || inventory_ui.is_some()
            || pause_menu.is_some()
            || self.fast_travel_menu.open
            || self.fly.is_some()
            || self.host_down.phase() != DownPhase::Alive
            || self.down_constraints.phase != DownPhase::Alive
            || self.is_in_respawn_cinematic());
        let world_loot_aim = if can_interact_in_world && !self.loot.is_empty() {
            let eye = [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])];
            self.loot.update_aim(&self.world, eye, view.rotation)
        } else {
            None
        };
        let ground_loot_card = if can_interact_in_world && matches!(world_loot_aim, Some((LootAimTarget::Pickup(_), _))) {
            self.loot
                .peek_aimed_pickup()
                .and_then(|pickup| self.build_ground_loot_card(pickup))
        } else {
            None
        };
        let interact_prompt = if !can_interact_in_world {
            None
        } else if self.vehicles.is_driving() {
            Some("[E] EXIT VEHICLE".to_string())
        } else {
            let hud_prompt = self
                .last_hud
                .as_ref()
                .and_then(|h| h.target_prompt.clone());
            if hud_prompt.is_some() {
                hud_prompt
            } else if self.vehicles.supports_vehicles
                && let Some(v_idx) = self
                    .vehicles
                    .nearest_enterable_vehicle(self.mover.location, DEFAULT_VEHICLE_ENTER_RADIUS_UU)
            {
                let label = self
                    .vehicles
                    .vehicles
                    .get(v_idx)
                    .map_or("VEHICLE", |v| v.chassis.label());
                Some(format!("[E] ENTER {}", label.to_ascii_uppercase()))
            } else if self.vehicles.supports_vehicles
                && let Some(st_idx) = self
                    .vehicles
                    .nearest_station_in_range(self.mover.location)
            {
                if self.vehicles.is_station_locked(st_idx) {
                    self.vehicles
                        .station_prompt(st_idx)
                        .or_else(|| Some("[LOCKED] CATCH-A-RIDE — Power Core Required".to_string()))
                } else {
                    Some(format!(
                        "[E] CATCH-A-RIDE: DEPLOY {}",
                        self.vehicles.menu.selected_chassis.label().to_ascii_uppercase()
                    ))
                }
            } else {
                let eye = [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])];
                let loot_aim = world_loot_aim;
                if let Some((LootAimTarget::Pickup(_), prompt)) = &loot_aim {
                    Some(prompt.clone())
                } else if let Some(prompt) = self
                    .sanctuary_mission
                    .as_ref()
                    .and_then(|m| m.aim_prompt(eye, view.rotation))
                {
                    Some(format!("[E] {prompt}"))
                } else if let Some(prompt) = self.campaign_npc_interact_prompt() {
                    Some(prompt)
                } else if let Some((_, prompt)) = if !self.vendors.is_empty() {
                    self.vendors.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                } {
                    Some(prompt)
                } else if let Some(station) = if !self.fast_travel_stations.stations().is_empty() {
                    let [fwd_d, _, _] = rotator_axes(view.rotation);
                    self.fast_travel_stations.aimed_station(
                        view.eye,
                        [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                    )
                } else {
                    None
                } {
                    Some(station.prompt_text().to_string())
                } else if let Some(story_prompt) = early_campaign_interact_prompt {
                    Some(story_prompt)
                } else if let Some(door_prompt) = if !self.doors.is_empty() {
                    self.doors.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                } {
                    Some(door_prompt)
                } else if let Some((cid, kind, _)) = if !self.loot_containers.is_empty() {
                    let [fwd_d, _, _] = rotator_axes(view.rotation);
                    self.loot_containers.nearest_closed_in_range(
                        view.eye,
                        [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                        LOOT_CONTAINER_INTERACT_RANGE_UU,
                    )
                } else {
                    None
                } {
                    let is_bullymong_pile = self.loot_containers.get(cid).is_some_and(|c| {
                        c.mesh_hint == crate::interact::LootContainerMeshHint::BullymongPile
                    });
                    if is_bullymong_pile {
                        // Clean-room host prompt wording for smashable Bullymong piles (`UNVERIFIED`).
                        let verb = self
                            .text_catalog
                            .as_ref()
                            .and_then(|c| c.map_text.interaction_prompt("Icon_DefaultSmash"))
                            .unwrap_or("SMASH");
                        Some(format!("[E] {} BULLYMONG PILE", verb.to_ascii_uppercase()))
                    } else {
                        let verb = self
                            .text_catalog
                            .as_ref()
                            .and_then(|c| c.map_text.interaction_prompt("Icon_DefaultOpen"))
                            .unwrap_or("OPEN");
                        Some(format!(
                            "[E] {} {}",
                            verb.to_ascii_uppercase(),
                            kind.display_name().to_ascii_uppercase()
                        ))
                    }
                } else if self.loot_containers.is_empty()
                    && let Some((LootAimTarget::Container(_), prompt)) = loot_aim
                {
                    Some(prompt)
                } else {
                    None
                }
            }
        };
        let mission_log_view = if let Some(mission) = self.sanctuary_mission.as_ref() {
            let rev = mission.revision();
            if rev != self.sanctuary_mission_synced_rev {
                self.sanctuary_mission_synced_rev = rev;
                Some(mission.to_mission_log_view())
            } else {
                None
            }
        } else {
            let built = self.build_generic_mission_log_view(early_campaign_mission_tracker.as_ref());
            if built != self.last_generic_mission_log_view {
                self.last_generic_mission_log_view = built.clone();
                built
            } else {
                None
            }
        };
        let mission_tracker = self
            .sanctuary_mission
            .as_ref()
            .and_then(SanctuaryFireMissionState::to_hud_tracker)
            .or(early_campaign_mission_tracker)
            .or_else(|| self.campaign_missions.to_hud_tracker());
        let (down_phase, ffyl_remaining_ratio) = if self.host_down.phase() != DownPhase::Alive {
            (self.host_down.phase(), self.host_down.ffyl_remaining_ratio())
        } else if let Some(hud) = self.last_hud.as_ref()
            && hud.down_phase != DownPhase::Alive
        {
            let ratio = (hud.down_phase == DownPhase::Downed && hud.bleedout_remaining.is_finite())
                .then(|| (hud.bleedout_remaining / 12.0).clamp(0.0, 1.0));
            (hud.down_phase, ratio)
        } else {
            (DownPhase::Alive, None)
        };
        let second_wind_active = self.host_down.second_wind_flash_sec() > 0.0;
        let status_toast = self.status_toast.as_ref().map(|(text, _)| text.clone());
        let give_up_progress = self.host_down.give_up_progress();
        let injured_tip = if self.host_down.phase() == DownPhase::Downed && give_up_progress > 0.0 {
            let pct = (give_up_progress * 100.0).round().clamp(0.0, 100.0) as u32;
            let filled = ((give_up_progress * 10.0).round() as usize).min(10);
            let bar: String = (0..10).map(|i| if i < filled { '#' } else { '-' }).collect();
            Some(format!("HOLD [E] TO GIVE UP [{bar}] {pct}%"))
        } else {
            None
        };
        let (down_post_process, fast_travel_warp_alpha) = if self.fast_travel_warp.is_active() {
            let speed_mode = self.host_down.speed_mode();
            let warp_alpha = self.fast_travel_warp.tunnel_alpha().clamp(0.0, 1.0);
            let arrival_flash = self.fast_travel_warp.arrival_flash_alpha().clamp(0.0, 1.0);
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: warp_alpha,
                    new_u_tunnel_time: self.sim_time_sec * speed_mode.tunnel_visual_speed_scale(),
                    rerez_flash_alpha: arrival_flash,
                    ..DownPostProcessParams::default()
                },
                warp_alpha,
            )
        } else if self.quit_requested && self.pending_map_transition.is_some() {
            let speed_mode = self.host_down.speed_mode();
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: 1.0,
                    new_u_tunnel_time: self.sim_time_sec * speed_mode.tunnel_visual_speed_scale(),
                    ..DownPostProcessParams::default()
                },
                1.0,
            )
        } else if let Some(elapsed) = self.fast_travel_tunnel_sec {
            let speed_mode = self.host_down.speed_mode();
            let ft_dur = speed_mode.travel_tunnel_duration_sec();
            let fade_in_dur = (ft_dur * 0.14).clamp(0.08, 0.25);
            let fade_out_dur = (ft_dur * 0.12).clamp(0.08, 0.22);
            let flash_dur = (ft_dur * 0.14).clamp(0.08, 0.25);
            let flash_start = (ft_dur - flash_dur).max(0.0);
            let fade_in = (elapsed / fade_in_dur).clamp(0.0, 1.0);
            let fade_out = ((ft_dur - elapsed) / fade_out_dur).clamp(0.0, 1.0);
            let flash = if elapsed > flash_start {
                ((elapsed - flash_start) / flash_dur).clamp(0.0, 1.0) * 0.65
            } else {
                0.0
            };
            let warp_alpha = (fade_in * fade_out).clamp(0.0, 1.0);
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: warp_alpha,
                    new_u_tunnel_time: elapsed * speed_mode.tunnel_visual_speed_scale(),
                    rerez_flash_alpha: flash,
                    ..DownPostProcessParams::default()
                },
                warp_alpha,
            )
        } else {
            let combat_vignette = self.host_down.combat_feedback().current_output();
            (
                self.host_down
                    .combined_post_process_params(self.sim_time_sec, &combat_vignette),
                0.0,
            )
        };
        let down_camera = self.host_down.camera_overlay(self.sim_time_sec);
        let loadout_slots_sync = if self.loadout_revision != self.last_emitted_loadout_revision {
            self.last_emitted_loadout_revision = self.loadout_revision;
            self.loadout.as_ref().map(|lo| lo.slots.clone())
        } else {
            None
        };
        let mut loot_beams = if self.loot.is_empty() {
            Vec::new()
        } else {
            self.loot.loot_beams()
        };
        let mut claptrap_eye_pickup_pose = self
            .early_campaign
            .as_ref()
            .and_then(EarlyCampaignController::active_claptrap_eye_pickup_pose);
        if let Some((ref mut eye_pos, _)) = claptrap_eye_pickup_pose {
            let snapped_z = self.snap_story_actor_feet_z(*eye_pos);
            if (snapped_z - eye_pos[2]).abs() <= 140.0 && eye_pos[2] < snapped_z + 18.0 {
                eye_pos[2] = snapped_z + 12.0;
            }
            loot_beams.push(crate::loot::LootBeamVisual {
                position: *eye_pos,
                color_rgb: [0.18, 0.78, 1.0],
                height: 120.0,
                radius: 3.0,
                rarity_label: "Mission".to_string(),
            });
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            for mut beacon in ec.world_objective_beacons() {
                if beacon.position.iter().all(|c| c.is_finite()) {
                    let snapped_z = self.snap_story_actor_feet_z(beacon.position);
                    // Only ground-snap when the beacon sits near terrain (preserve elevated wall switches/fuse boxes).
                    if (snapped_z - beacon.position[2]).abs() <= 140.0
                        && beacon.position[2] < snapped_z + 18.0
                    {
                        beacon.position[2] = snapped_z;
                    }
                    loot_beams.push(beacon);
                }
            }
        }
        let mut floating_damage: Vec<FloatingDamageView> = self
            .sanctuary_range
            .recent_damage_events()
            .iter()
            .map(|ev| {
                FloatingDamageView::new(
                    ev.world_pos,
                    ev.amount,
                    range_element_to_srgb(ev.element, ev.is_critical),
                    ev.is_critical,
                    ev.is_dot,
                    ev.age_sec,
                )
            })
            .collect();
        floating_damage.extend(self.early_campaign_floating_damage.iter().cloned());
        let modal_active = self.front_end_menu.open
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.is_in_respawn_cinematic();
        let (mut target_enemy_hud, mut boss_enemy_hud, enemy_health_bars) =
            self.select_enemy_hud_bars(view, modal_active);
        if !modal_active && self.early_campaign.is_some() {
            // Story-owned boss and targeted story enemies take precedence over generic bars so a
            // phantom generic boss bar can never mask the live story fight (lane L5-G1).
            let (ec_target, ec_boss) = self.select_early_campaign_enemy_hud_bars(view);
            if ec_target.is_some() {
                target_enemy_hud = ec_target;
            }
            if ec_boss.is_some() {
                boss_enemy_hud = ec_boss;
            }
        }
        let snapshot_hud = match self.last_hud.clone() {
            Some(mut hud) => {
                self.apply_campaign_vitals_to_hud(&mut hud);
                hud.target_enemy_hud = target_enemy_hud;
                hud.boss_enemy_hud = boss_enemy_hud;
                Some(hud)
            }
            None if self.campaign_start_profile.is_some()
                || target_enemy_hud.is_some()
                || boss_enemy_hud.is_some() =>
            {
                let mut hud = HudSnapshot {
                    target_enemy_hud,
                    boss_enemy_hud,
                    ..HudSnapshot::default()
                };
                self.apply_campaign_vitals_to_hud(&mut hud);
                Some(hud)
            }
            None => None,
        };
        let dialog_subtitle = self.dialog_subtitle.clone();
        let front_end_menu = self
            .front_end_menu
            .open
            .then(|| self.front_end_menu.clone());
        let extra_audio_cues = std::mem::take(&mut self.pending_extra_audio_cues);
        let vfx_element_hint = self.active_vfx_element();
        let elemental_bursts = std::mem::take(&mut self.pending_elemental_bursts);
        let minimap_visible = !self.front_end_menu.open
            && vendor_ui.is_none()
            && inventory_ui.is_none()
            && pause_menu.is_none()
            && !self.fast_travel_menu.open
            && self.fly.is_none()
            && !self.is_in_respawn_cinematic();
        let minimap = Some(self.build_minimap_overlay(minimap_visible));
        let hitmarker = self.hitmarker.map(|(mut hm, rem)| {
            hm.alpha = (rem / HITMARKER_DURATION_S).clamp(0.0, 1.0);
            hm
        });
        let directional_damage: Vec<DirectionalDamageArc> = self
            .directional_damage_arcs
            .iter()
            .map(|(arc, rem)| DirectionalDamageArc {
                alpha: (rem / DIRECTIONAL_DAMAGE_DURATION_S).clamp(0.0, 1.0),
                ..*arc
            })
            .collect();
        let xp_popups = self.xp_popups.clone();
        let level_up_banner = self.level_up_banner.map(|(mut b, rem)| {
            b.alpha = (rem / 0.8).clamp(0.0, 1.0);
            b
        });
        let grenade_t = if self.grenade_throw_timer_s > 0.0 {
            (1.0 - self.grenade_throw_timer_s / GRENADE_THROW_ANIM_DURATION_S).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let combat_viewmodel_pose = CombatViewmodelPose::new(
            self.ads_state.smooth_blend(),
            self.melee_state.swing_t,
            grenade_t,
        );
        let hud_skill_class = Some(self.build_hud_skill_class_overlay());
        let active_grenades = self.grenade_pool.active_render_positions();
        let effective_fov_deg = menu_stage_fov_deg.or_else(|| {
            (self.vehicles.is_driving()
                || self.ads_state.blend > 1e-4
                || self.sprint_blend > 1e-4
                || self.user_options_fov_override)
                .then(|| self.effective_fov_deg())
        });
        let scope_alpha = if modal_active {
            0.0
        } else {
            self.ads_state.scope_overlay_alpha()
        };
        let scope_overlay = (scope_alpha > 0.01).then(|| {
            let active_mfr = self
                .loadout
                .as_ref()
                .and_then(PlayLoadout::active_slot)
                .map(|s| s.manufacturer.as_str())
                .unwrap_or("");
            let active_elem_rgb = vfx_element_hint.and_then(|elem| match elem {
                VfxElement::Kinetic => None,
                VfxElement::Fire => Some([1.0, 0.42, 0.12]),
                VfxElement::Shock => Some([0.24, 0.72, 1.0]),
                VfxElement::Corrosive => Some([0.44, 0.96, 0.24]),
                VfxElement::Explosive => Some([1.0, 0.78, 0.22]),
                VfxElement::Slag => Some([0.74, 0.26, 0.98]),
            });
            let active_ammo_ratio = self
                .gun
                .ammo()
                .and_then(|a| {
                    (a.clip_size > 0)
                        .then(|| (a.in_clip.max(0) as f32 / a.clip_size as f32).clamp(0.0, 1.0))
                })
                .unwrap_or(1.0);
            ScopeOverlayState {
                alpha: scope_alpha,
                zoom_magnification: self.ads_state.zoom_magnification(self.fov_deg as f32),
                style: ScopeReticleStyle::from_manufacturer(active_mfr),
                element_rgb: active_elem_rgb,
                ammo_ratio: active_ammo_ratio,
            }
        });
        let hud_booted = self
            .early_campaign
            .as_ref()
            .map_or(true, |ec| ec.is_hud_booted());
        let hide_viewmodel_for_scope = self.front_end_menu.open
            || self.vehicles.is_driving()
            || boss_intro_card.is_some()
            || (!modal_active && self.ads_state.should_hide_viewmodel());
        let hide_hip_crosshair = !modal_active
            && (self.ads_state.should_hide_hip_crosshair()
                || self.sprint_active
                || self.is_unarmed()
                || boss_intro_card.is_some()
                || !hud_booted);
        let grenade_counts = Some((self.grenade_count, self.grenade_max));
        if finished
            && self.entered_live_play
            && self.pending_map_transition.is_none()
            && !is_front_end_menu_map(&self.map_label)
            && let Some(bridge) = self.action_bridge.as_ref()
        {
            let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
            bridge.set_session_save(save);
        }
        let active_podium_class = if self.front_end_menu.open {
            if self.front_end_menu.page == FrontEndPage::SelectCharacter {
                VaultHunterClass::ALL
                    .get(self.front_end_menu.selected_index)
                    .copied()
                    .unwrap_or(self.front_end_menu.selected_class)
            } else {
                self.front_end_menu.selected_class
            }
        } else {
            self.selected_vault_hunter()
        };
        let zone_music_track = self.compute_zone_music_track();
        let loot_container_updates = if self.loot_containers.is_empty() {
            Vec::new()
        } else {
            self.loot_containers
                .collect_transform_updates(f64::from(self.sim_time_sec))
        };
        let shot_fired_this_frame =
            self.stats.borrow().shots.len() > shots_before || !frame_shot_vfx.is_empty();
        let muzzle_light_flash = shot_fired_this_frame.then(|| {
            let [fwd, right, up] = rotator_axes(view.rotation);
            let muzzle_pos = [
                view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
            ];
            let linear_rgb = match vfx_element_hint.unwrap_or(VfxElement::Kinetic) {
                VfxElement::Kinetic => [1.0, 0.78, 0.45],
                VfxElement::Fire => [1.0, 0.35, 0.08],
                VfxElement::Shock => [0.25, 0.72, 1.0],
                VfxElement::Corrosive => [0.35, 1.0, 0.22],
                VfxElement::Explosive => [1.0, 0.65, 0.15],
                VfxElement::Slag => [0.75, 0.22, 1.0],
            };
            (muzzle_pos, linear_rgb)
        });
        let zone_profile = map_zone_profile_for(&self.map_label);
        let biome_atmosphere = match zone_profile.biome {
            MapBiomeKind::SanctuaryHub | MapBiomeKind::FrontEnd => None,
            _ => Some(zone_profile.atmosphere_hint()),
        };
        let clear = if let Some(atmo) = biome_atmosphere {
            [
                f64::from(atmo.fog_tint[0].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[0] * 0.55,
                f64::from(atmo.fog_tint[1].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[1] * 0.55,
                f64::from(atmo.fog_tint[2].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[2] * 0.55,
                1.0,
            ]
        } else {
            crate::sim::STUB_CLEAR
        };
        let campaign_npc_markers = self.campaign_missions.npc_markers_for_map(&self.map_label);
        let (camp_title, camp_lines) = self.campaign_missions.hud_tracker_lines();
        let campaign_tracker_lines = (!camp_title.is_empty()).then_some((camp_title, camp_lines));
        let deployed_actor = self
            .skill_runtime
            .deployed_actor()
            .cloned()
            .map(|actor| (self.skill_runtime.archetype(), actor));
        let vehicle_proxies = self.vehicles.render_proxies();
        let driving_vehicle_hud = self.vehicles.active_vehicle().map(|v| DrivingVehicleHudSnapshot {
            chassis_label: v.chassis.label().to_string(),
            turret_label: v.turret.label().to_string(),
            speed_uu: v.speed_uu,
            boost_fuel: v.boost_fuel,
            boost_active: v.boost_active,
            health: v.health,
            max_health: v.max_health,
        });
        if let Some(director) = self.world_encounters.as_mut() {
            story_world_sfx_events.extend(director.drain_pending_sfx_events());
        }
        if !self.pending_world_sfx_events.is_empty() {
            story_world_sfx_events.extend(self.pending_world_sfx_events.drain(..));
        }
        let loot_pickups_3d = self.loot.pickup_3d_visuals();
        if self.gameplay.is_none() && self.kismet_bridge_needs_clear {
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
                if self.live_planted_shovel_visible {
                    publish_kismet_presentation(
                        bridge,
                        KismetPresentationBridgeUpdate {
                            visibility_overrides: vec![(
                                "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                                true,
                            )],
                            ..KismetPresentationBridgeUpdate::default()
                        },
                    );
                }
            }
            self.kismet_bridge_needs_clear = false;
        }
        let opening_fade_from_white_alpha = if self.script.is_none() && self.fly.is_none() {
            if self.kismet_live_authority {
                self.live_kismet_camera_fade
                    .as_ref()
                    .map(|f| f.alpha.clamp(0.0, 1.0))
                    .unwrap_or_else(|| {
                        self.early_campaign
                            .as_ref()
                            .map_or(0.0, EarlyCampaignController::opening_white_fade_alpha_raw)
                    })
            } else {
                self.early_campaign
                    .as_ref()
                    .map_or(0.0, EarlyCampaignController::fade_from_white_alpha)
            }
        } else {
            0.0
        };
        let claptrap_blinded = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::is_claptrap_blinded);
        let active_weapon_manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .filter(|m| !m.trim().is_empty());
        let active_reload_duration_secs = self
            .gun
            .reload_state()
            .map(|r| r.duration as f32)
            .or_else(|| {
                let stats = self.gun.stats().as_ref().ok()?;
                let base = stats
                    .reload_time
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
                let mult = f64::from(self.gun.skill_modifiers().reload_speed_mult);
                let dur = if (mult - 1.0).abs() > 1e-6 && mult > 0.0 {
                    (base / mult).max(0.05)
                } else {
                    base
                };
                Some(dur as f32)
            })
            .filter(|d| d.is_finite() && *d > 0.0);
        let active_ads_blend = self.ads_state.smooth_blend();
        let active_walk_blend = if self.mover.physics == Physics::Walking && self.fly.is_none() {
            let vx = self.mover.velocity[0];
            let vy = self.mover.velocity[1];
            let horiz_speed = sqrt_f64(vx * vx + vy * vy);
            let ref_speed = self.mover.params.ground_speed.max(1.0);
            if horiz_speed.is_finite() && ref_speed.is_finite() {
                (horiz_speed / ref_speed).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        let eye_rip_color_scale = ec_accum.eye_rip_color_scale.or_else(|| {
            self.early_campaign
                .as_ref()
                .and_then(EarlyCampaignController::active_eye_rip_color_scale)
        });
        let hide_rotating_fan = ec_accum.hide_rotating_fan
            || self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::is_rotating_fan_hidden);
        let eye_sparks_active = ec_accum.eye_sparks_active
            || self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::is_claptrap_eye_sparks_active);
        let has_cooked_eye_rip_audio_authority = self
            .cooked_eye_rip_matinee
            .as_ref()
            .is_some_and(|m| !m.bullymong.ak_events.is_empty() || !m.claptrap.ak_events.is_empty())
            || self.kismet_live_telemetry.matinee_ak_events_dispatched > 0;
        let pause_options_open = self.is_pause_options_open();
        let pause_options_menu = pause_options_open.then(|| self.pause_options_menu.clone());
        Ok(Snapshot {
            step: self.stats.borrow().steps,
            sim_time: self.sim_time,
            viewport: self.viewport,
            clear,
            view: Some(view),
            finished,
            shot: self.last_shot.map(|(step, impact, damage_known)| ShotView {
                impact: impact.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]),
                age_steps: self.stats.borrow().steps.saturating_sub(step),
                this_frame: self.stats.borrow().shots.len() > shots_before,
                damage_known,
            }),
            pawns: self.stats.borrow().world.as_ref().map(|w| w.last.pawns.clone()),
            arms_action: if self.is_unarmed()
                && matches!(frame_arms_action, Some(ArmsAction::Fire | ArmsAction::Reload))
            {
                None
            } else {
                frame_arms_action
            },
            pawn_snapshots: self.last_pawn_snapshots.clone(),
            hud: snapshot_hud,
            ui: self.last_ui.clone(),
            diagnostics: frame_diagnostics,
            active_weapon_slot: self
                .loadout
                .as_ref()
                .filter(|lo| !lo.is_empty())
                .map(PlayLoadout::active_index),
            weapon_feel_offset: if self.loadout.as_ref().is_some_and(|lo| !lo.is_empty()) {
                let (mut pos, mut rot) = self.weapon_feel.local_offset();
                let (sway_pos, sway_rot) = self.viewmodel_sway.local_offset();
                let (kick_pos, kick_rot) = self.last_muzzle_kick_offset;
                for i in 0..3 {
                    pos[i] += sway_pos[i] + kick_pos[i];
                    rot[i] += sway_rot[i] + kick_rot[i];
                }
                if self.sprint_blend > 1e-4 {
                    let sb = self.sprint_blend * (1.0 - active_ads_blend).clamp(0.0, 1.0);
                    let (sp, sr) = crate::viewmodel::native_arms_sprint_feel_delta(sb);
                    for i in 0..3 {
                        pos[i] += sp[i];
                        rot[i] += sr[i];
                    }
                }
                (pos, rot)
            } else {
                ([0.0; 3], [0.0; 3])
            },
            shot_vfx: frame_shot_vfx,
            phaselock_orb: self.current_phaselock_orb(),
            loadout_hud: self.build_loadout_hud(),
            door_updates: frame_door_updates,
            door_audio_cues: frame_door_audio_cues,
            interact_prompt,
            world_audio_cues: frame_world_audio_cues,
            loot_transform_updates: frame_loot_updates,
            loot_beams,
            vendor_ui,
            inventory_ui,
            loadout_revision: self.loadout_revision,
            loadout_slots_sync,
            mission_log_view,
            mission_tracker,
            down_phase,
            ffyl_remaining_ratio,
            second_wind_active,
            status_toast,
            injured_tip,
            down_post_process,
            down_camera,
            pause_menu,
            badass_rank_view,
            floating_damage,
            enemy_health_bars,
            dialog_subtitle,
            front_end_menu,
            extra_audio_cues,
            vfx_element_hint,
            elemental_bursts,
            minimap,
            hitmarker,
            directional_damage,
            xp_popups,
            level_up_banner,
            combat_viewmodel_pose,
            hud_skill_class,
            active_grenades,
            effective_fov_deg,
            grenade_counts,
            scope_overlay,
            hide_viewmodel_for_scope,
            hide_hip_crosshair,
            menu_podium_avatar,
            ground_loot_card,
            active_podium_class,
            zone_music_track,
            fast_travel_warp_alpha,
            loot_container_updates,
            muzzle_light_flash,
            biome_atmosphere,
            campaign_npc_markers,
            campaign_tracker_lines,
            deployed_actor,
            vehicle_proxies,
            driving_vehicle_hud,
            world_discovery,
            echo_caller,
            echo_vog_movie,
            mission_fanfare,
            hud_bootup,
            boss_intro_card,
            story_actors,
            story_dialog_requests,
            story_world_sfx_events,
            player_sprinting: self.sprint_blend > 0.25,
            hud_booted,
            maya_vfx_events: std::mem::take(&mut self.pending_maya_vfx),
            loot_pickups_3d,
            opening_fade_from_white_alpha,
            claptrap_blinded,
            active_weapon_manufacturer,
            active_reload_duration_secs,
            active_ads_blend,
            active_walk_blend,
            matinee_director_camera: self
                .live_matinee_director_camera
                .clone()
                .or_else(|| self.last_early_campaign_director_camera.clone()),
            eye_rip_color_scale,
            hide_rotating_fan,
            eye_sparks_active,
            has_cooked_eye_rip_audio_authority,
            weather_exposure: self.last_weather_exposure,
            footstep_surface: self.last_footstep_surface,
            level_up_count: self.level_up_count,
            pause_options_open,
            pause_options_menu,
            claptrap_eye_pickup_pose,
            story_actor_pose_overrides,
        })
    }
}


/// Runs `script` from `mover` in `world` through [`PlayWorld`] with no window, the frame times cycling through
/// `frames` (each frame one [`Simulation::step`] with no messages), until the script is done. The weapon is the
/// player's equipped one, which is `NotYet` ([`crate::weapon::equipped_weapon`]); [`run_headless_with`] gives one.
pub fn run_headless(world: CollisionWorld, mover: Mover, script: Vec<Segment>, frames: &[Duration]) -> Result<PlayStats, SimError> {
    run_headless_with(world, mover, script, frames, Gun::new(Err(crate::weapon::equipped_weapon())), Vec::new())
}

/// [`run_headless`] with `gun` held and `labels` naming each brush's placement in the shot log.
pub fn run_headless_with(
    world: CollisionWorld,
    mover: Mover,
    script: Vec<Segment>,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
) -> Result<PlayStats, SimError> {
    run_headless_on(world, mover, script, frames, gun, labels, None)
}

/// A loaded world for a play run (lane H-WORLD): the world and its pawns as loaded.
pub type LoadedWorld = (Box<dyn WorldTick>, Vec<crate::world::PawnActor>);

/// [`run_headless_with`] on a loaded world when `loaded` gives one (lane H-WORLD).
pub fn run_headless_on(
    world: CollisionWorld,
    mover: Mover,
    script: Vec<Segment>,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
    loaded: Option<LoadedWorld>,
) -> Result<PlayStats, SimError> {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world, mover, Some(script), Rc::clone(&stats)).with_gun(gun, labels, false);
    if let Some((w, pawns)) = loaded {
        sim = sim.with_world(w, pawns);
    }
    let frames = if frames.is_empty() { &HEADLESS_FRAMES[..] } else { frames };
    // Ten million frames at the shortest pattern frame is hours of game time: a guard, not a limit anyone meets.
    for i in 0..10_000_000usize {
        let snapshot = sim.step(&[], frames[i % frames.len()])?;
        if snapshot.finished {
            break;
        }
    }
    let out = stats.borrow().clone();
    Ok(out)
}

/// Runs an extended [`PlayScript`] headlessly with optional Wave-2 [`GameplayStep`] and standalone
/// [`HeadlessUiHost`] (lane H-PLAY-SYNC).
#[allow(clippy::too_many_arguments)]
pub fn run_headless_gameplay(
    world: CollisionWorld,
    mover: Mover,
    script: PlayScript,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
    gameplay: Option<Box<dyn GameplayStep>>,
    headless_ui: Option<HeadlessUiHost>,
) -> Result<PlayStats, SimError> {
    run_headless_gameplay_with_loadout(world, mover, script, frames, gun, None, labels, gameplay, headless_ui)
}

/// Like [`run_headless_gameplay`], attaching an optional rolled [`PlayLoadout`] (used by `--play-script --roll-gun`;
/// lane W2B).
#[allow(clippy::too_many_arguments)]
pub fn run_headless_gameplay_with_loadout(
    world: CollisionWorld,
    mover: Mover,
    script: PlayScript,
    frames: &[Duration],
    gun: Gun,
    loadout: Option<PlayLoadout>,
    labels: Vec<String>,
    gameplay: Option<Box<dyn GameplayStep>>,
    headless_ui: Option<HeadlessUiHost>,
) -> Result<PlayStats, SimError> {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world, mover, None, Rc::clone(&stats))
        .with_play_script(script)
        .with_gun(gun, labels, false);
    if let Some(lo) = loadout {
        sim = sim.with_loadout(lo);
    }
    if let Some(g) = gameplay {
        sim = sim.with_gameplay_world(g);
    }
    if let Some(ui) = headless_ui {
        sim = sim.with_headless_ui(ui);
    }
    let frames = if frames.is_empty() { &HEADLESS_FRAMES[..] } else { frames };
    for i in 0..10_000_000usize {
        let snapshot = sim.step(&[], frames[i % frames.len()])?;
        if snapshot.finished {
            break;
        }
    }
    let out = stats.borrow().clone();
    Ok(out)
}

/// `origin + direction x length`.
fn add_v(origin: V3, direction: V3, length: f64) -> V3 {
    [origin[0] + direction[0] * length, origin[1] + direction[1] * length, origin[2] + direction[2] * length]
}

/// One shot's log line: where it went, what it hit, and its damage number or why there is none.
pub fn shot_text(n: usize, shot: &Shot, label: &str) -> String {
    let f = |x: f64| ow_core::fmt::fmt_f(x, 2);
    let p3 = |v: V3| format!("{} {} {}", f(v[0]), f(v[1]), f(v[2]));
    let range = match shot.range_source {
        RangeSource::Weapon => format!("{} uu (WeaponRange)", f(shot.range)),
        _ => format!("{} uu (host probe range, no weapon range)", f(shot.range)),
    };
    let hit = match &shot.hit {
        Some(h) => format!("hit {} (normal {}) on {label} after {} uu", p3(h.point), p3(h.normal), f(h.distance)),
        None => "no hit".to_string(),
    };
    let damage = match &shot.damage {
        Ok(d) => {
            let pellets = shot.projectiles.map_or_else(String::new, |p| format!(" x{} projectiles", f(p)));
            format!("damage {} per projectile{pellets} (WeaponDamage); against the target: {}", f(*d), crate::weapon::target_damage())
        }
        Err(e) => format!("damage: {e}"),
    };
    format!(
        "shot {n} step {} t={}: from {} along {} for {range}: {hit}; {damage}",
        shot.step,
        f(shot.step as f64 * step_seconds()),
        p3(shot.origin),
        p3(shot.direction),
    )
}

/// The text of a play run's stats: steps, frames, drops, each segment's digest (the same digests `--walk` prints for
/// the same script), the end and the whole path's digest.
pub fn stats_text(s: &PlayStats) -> String {
    use std::fmt::Write as _;
    let p3 = |v: V3| {
        format!(
            "{} {} {}",
            ow_core::fmt::fmt_f(v[0], 2),
            ow_core::fmt::fmt_f(v[1], 2),
            ow_core::fmt::fmt_f(v[2], 2)
        )
    };
    let mut out = String::new();
    for (step, at) in &s.trace {
        let _ = writeln!(out, "play t={} at {}", ow_core::fmt::fmt_f(*step as f64 * step_seconds(), 2), p3(*at));
    }
    for (i, (shot, label)) in s.shots.iter().enumerate() {
        let _ = writeln!(out, "play {}", shot_text(i, shot, label));
    }
    for (i, name, steps, digest) in &s.segments {
        let _ = writeln!(out, "play segment {i} {name}: steps {steps}, digest {:016x}", digest.0);
    }
    let _ = writeln!(
        out,
        "play: {} steps over {} frames, at most {} steps in a frame, {} steps' time dropped, script finished: {}, \
         fly toggles {}, end {}, digest {:016x}",
        s.steps,
        s.frames,
        s.max_steps_in_frame,
        s.dropped_steps,
        s.finished,
        s.fly_toggles,
        p3(s.end),
        s.digest.0
    );
    let _ = writeln!(out, "play shots: {}, shot digest {:016x}", s.shots.len(), s.shot_digest.0);
    if let Some(w) = &s.world {
        out.push_str(&world_text(w));
    }
    if let Some(hud) = &s.hud {
        let _ = writeln!(
            out,
            "play gameplay: hits {}, kills {}, interacts {}, phaselocks {}, respawns {}, down {:?}, stops {}",
            s.combat_hits,
            s.combat_kills,
            s.interact_uses,
            s.phaselock_casts,
            s.respawns,
            hud.down_phase,
            s.gameplay_stops.len()
        );
    }
    if let Some(ui) = &s.ui {
        let _ = writeln!(
            out,
            "play ui: {} movies (wgpu={}), {} callbacks, {} watched vars",
            ui.movies.len(),
            ui.backend_wgpu,
            ui.total_callbacks,
            ui.variables.len()
        );
    }
    for stop in &s.gameplay_stops {
        let kind = if stop.not_yet { "NotYet" } else { "error" };
        let partial = if stop.partial_writes { ", stopped after partial writes" } else { "" };
        let _ = writeln!(
            out,
            "play gameplay stop step {} [{}] ({kind}{partial}): {}",
            stop.step, stop.subsystem, stop.message
        );
    }
    out
}

/// The loaded world's lines of a play run's stats (lane H-WORLD): the trace, the pawns, the clock and the digest, and
/// why the world halted if it did.
pub fn world_text(w: &WorldStats) -> String {
    use std::fmt::Write as _;
    let time = |t: Option<f32>| t.map_or_else(|| "none".to_string(), |t| ow_core::fmt::fmt_f(f64::from(t), 6));
    let mut out = String::new();
    for (step, ticks, t) in &w.trace {
        let _ = writeln!(out, "play world step {step}: {ticks} ticks, TimeSeconds {}", time(*t));
    }
    for p in &w.last.pawns {
        let _ = writeln!(out, "play world pawn {}", crate::world::pawn_text(p));
    }
    for p in &w.last.unplaced {
        let _ = writeln!(out, "play world pawn left out: {p}");
    }
    let _ = writeln!(
        out,
        "play world: {} ticks asked, {} completed, TimeSeconds {}, DeltaSeconds {}, {} pawns, world digest {:016x}",
        w.requested,
        w.last.ticks,
        time(w.last.time_seconds),
        time(w.last.delta_seconds),
        w.last.pawns.len(),
        w.digest.0
    );
    match &w.last.halted {
        Some(h) => {
            let kind = if h.not_yet { "NotYet" } else { "error" };
            let partial = if h.partial_writes { ", stopped after partial writes" } else { "" };
            let _ = writeln!(out, "play world halted at tick {} ({kind}{partial}): {}", h.tick, h.message);
        }
        None => {
            let _ = writeln!(out, "play world halted: no");
        }
    }
    out
}

// --------------------------------------------------------------------------------------------------- drawing

/// Dynamic pawn spawner callback invoked by [`PlayDrawer`] when a newly appeared world pawn is synced.
pub type PawnSpawner = Box<dyn FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>>;

/// Dynamic 3D Gestalt weapon slot builder invoked by [`PlayDrawer`] when a looted/bought weapon changes a slot.
pub type WeaponSlotBuilder = Box<dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String>>;

/// Dynamic 3D non-weapon gear builder invoked by [`PlayDrawer`] so 3D Shield/Grenade/ClassMod/Relic thumbnails
/// and `[F]` Inspect reuse Sanctuary's already-loaded packages & materials instead of opening a second `DefStore`.
pub type GearSlotBuilder = Box<
    dyn FnMut(
        &GearVisualSpec,
        [f32; 3],
        Option<u32>,
        Option<&Package>,
        &mut DetMap<String, NativeSkeletalMesh>,
    ) -> Result<WeaponVisualSlot, String>,
>;

/// Where the play drawer's screenshots went, or why they did not.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct PlayDrawReport {
    pub draw: DrawReport,
    pub start_shot: Option<Result<PathBuf, String>>,
    pub end_shot: Option<Result<PathBuf, String>>,
    /// Any `ArmsActionError` recorded when triggering an arms one-shot (never fabricated or panicked).
    pub arms_action_errors: Vec<String>,
    /// Last `PawnLayer::sync_snapshots` summary.
    pub pawn_sync: Option<SyncReport>,
    /// Last windowed Ruffle UI snapshot.
    pub ui: Option<UiSnapshot>,
    /// Live-play audio bridge diagnostics, when attached (lane A3).
    pub audio: Option<AudioBridgeStats>,
    /// Wall-clock encode+present interval (ms) of the very first frame Inventory opened (lane T1-WIRE).
    pub first_inventory_open_ms: Option<f64>,
    /// Steady-state frame intervals recorded while Inventory was open (excluding the first-open frame; lane T1-WIRE).
    pub inventory_open_intervals: Vec<Duration>,
    /// Presented frame index on which background inventory pre-warm finished (`None` if disabled/unfinished).
    pub inventory_prewarm_done_frame: Option<u64>,
}

/// Whether the start screenshot (asked for at presented frame `frame`) is due at presented frame `presented`: at
/// that frame, or earlier when the run is finishing, so a script shorter than `frame` frames still gets one (it is
/// then the same frame as the end shot).
pub fn start_shot_due(frame: u64, presented: u64, finished: bool) -> bool {
    presented >= frame || finished
}

/// Selects the [`InventoryBackdropParams`] for [`crate::postprocess::PostProcessPass::encode_resolve_with_backdrop`]
/// based on the active [`InventoryOverlayView`] state (`disabled()` = 0 cost when closed).
pub fn inventory_backdrop_for_view(view: Option<&InventoryOverlayView>) -> InventoryBackdropParams {
    match view {
        None => InventoryBackdropParams::disabled(),
        Some(v) if v.inspect_open => InventoryBackdropParams::inspect(),
        Some(v) if v.compare_active || v.pending_swap_label.is_some() => {
            InventoryBackdropParams::compare()
        }
        Some(_) => InventoryBackdropParams::inventory(),
    }
}

/// Tab-aware variant of [`inventory_backdrop_for_view`]: keeps curved ECHO glass + dim/DOF enabled
/// across all 5 `UI_StatusMenu` tabs while open, forcing [`InventoryBackdropParams::inventory()`]
/// on non-Inventory tabs (`Skills`, `Map`, `MissionLog`, `BadassRank`) so Inspect never lingers
/// (lane A6; **UNVERIFIED**).
pub fn inventory_backdrop_for_tab(
    view: Option<&InventoryOverlayView>,
    wants_inventory_3d_overlay: bool,
) -> InventoryBackdropParams {
    match view {
        None => InventoryBackdropParams::disabled(),
        Some(_) if !wants_inventory_3d_overlay => InventoryBackdropParams::inventory(),
        Some(v) => inventory_backdrop_for_view(Some(v)),
    }
}

/// Dimmed & blurred world backdrop (without cyan ECHO glass) applied behind native Scaleform
/// Vending Machine and Pause Menu screens (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host presentation).
pub const fn modal_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.48,
        desaturation: 0.35,
        vignette_strength: 0.50,
        glass_opacity: 0.0,
        blur_strength: 0.85,
    }
}

/// Subtle dark backdrop (without cyan ECHO glass or heavy blur) applied behind the native Pause Menu
/// so the paused world stays sharp and legible like `Borderlands2.exe` (`03_real_pause_menu.png`;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub const fn pause_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.54,
        desaturation: 0.22,
        vignette_strength: 0.34,
        glass_opacity: 0.0,
        blur_strength: 0.0,
    }
}

/// Moody stormy overcast vignette & subtle exposure trim (no blur, no cyan glass) applied behind
/// the transparent `Menumap` Front-End Main Menu so the rocky canyon matches `Borderlands2.exe`'s
/// dark atmospheric mood (`00b_menu.png`) and left-column menu items stay crisp and legible
/// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub const fn front_end_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.58,
        desaturation: 0.28,
        vignette_strength: 0.44,
        glass_opacity: 0.0,
        blur_strength: 0.0,
    }
}

/// 3rd-person Maya profile framing for Vending Machine & Fast Travel ECHO screens (standing in
/// profile on the right side of the curved blue ECHO glass, matching `02_real_fast_travel_menu.png`,
/// `04_real_vendor_ammo_buy.png`, and `05_real_vendor_weapons_buy.png`; Wave 2, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host calibration).
pub const fn profile_maya_stage_config() -> MayaStageConfig {
    MayaStageConfig {
        screen_x: 0.895,
        head_top_screen_y: 0.13,
        distance_cm: 192.0,
        vfov_deg: 43.0,
        yaw_deg: 252.0,
        ink_strength: 0.62,
        rim_strength: 0.45,
    }
}


#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod inspect_calibration_tests {
    use super::*;

    #[test]
    fn inspect_weapon_and_gear_framing_clears_main_card_and_preserves_zoom() {
        assert_eq!(INSPECT_WEAPON_CENTER_OFFSET_NDC, [0.24, 0.01]);
        assert!((INSPECT_WEAPON_BASE_ZOOM - 0.72).abs() < 1e-6);
        assert!((INSPECT_GEAR_BASE_ZOOM - 0.74).abs() < 1e-6);

        let w_params = inspect_view_params_for_item(12.0, -4.0, 1.0, true);
        assert!((w_params.zoom - 0.72).abs() < 1e-6);
        assert_eq!(w_params.center_offset_ndc, [0.24, 0.01]);

        let g_params = inspect_view_params_for_item(12.0, -4.0, 1.0, false);
        assert!((g_params.zoom - 0.74).abs() < 1e-6);
        assert_eq!(g_params.center_offset_ndc, [0.24, 0.01]);

        // User zoom multiplier (`Wheel` / `+/-`) scales linearly from the calibrated base zoom.
        let zoomed_weapon = inspect_view_params_for_item(0.0, 0.0, 1.5, true);
        assert!((zoomed_weapon.zoom - 1.5 * INSPECT_WEAPON_BASE_ZOOM).abs() < 1e-6);
        let zoomed_gear = inspect_view_params_for_item(0.0, 0.0, 1.5, false);
        assert!((zoomed_gear.zoom - 1.5 * INSPECT_GEAR_BASE_ZOOM).abs() < 1e-6);

        // At 1280x720 with Inspect's 14% viewport margin (`margin_px = 720 * 0.14 = 100.8`,
        // `fill_x = (1280 - 2 * 100.8) / 1280 = 0.8425`), a wide weapon at user zoom 1.0 frames
        // cleanly clear of `mainCard`'s right edge (`x = 362`) and the right screen edge (`1280`).
        let width = 1280.0f32;
        let height = 720.0f32;
        let margin_px = (width.min(height) * 0.14).max(24.0);
        let fill_x = (width - 2.0 * margin_px) / width;
        let half_ndc_x = fill_x * INSPECT_WEAPON_BASE_ZOOM;
        let left_px = (0.5 + 0.5 * (INSPECT_WEAPON_CENTER_OFFSET_NDC[0] - half_ndc_x)) * width;
        let right_px = (0.5 + 0.5 * (INSPECT_WEAPON_CENTER_OFFSET_NDC[0] + half_ndc_x)) * width;
        assert!(
            left_px > 362.0 + 30.0,
            "3D weapon left edge ({left_px}) must sit cleanly clear of mainCard right edge (362 px)"
        );
        assert!(
            right_px < width - 60.0,
            "3D weapon right edge ({right_px}) must sit cleanly clear of 1280 px viewport right edge"
        );
    }
}

#[cfg(test)]
mod projectile_play_tests {
    use super::*;
    use crate::loadout::GestaltParts;
    use crate::movement::collide::Brush;
    use crate::projectiles::EXPLOSIVE_FALLOFF;
    use crate::weapon_firing_data::{SplashSpec, SpinUpSpec, TedioreThrowSpec};
    use ow_package::testkit::{Export, PackageBuilder};

    const FRAME_60: Duration = Duration::from_micros(16_667);

    fn cuboid(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic brush")
    }

    fn test_arena() -> CollisionWorld {
        CollisionWorld::new(vec![
            cuboid([-2000.0, -2000.0, -50.0], [2000.0, 2000.0, 0.0], 0),
            cuboid([600.0, -500.0, 0.0], [660.0, 500.0, 400.0], 1),
        ])
    }

    fn facing_x_mover() -> Mover {
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 82.0], Rotator::default())
    }

    fn slot_with_profile(name: &str, mfr: &str, family: WeaponFamily, mut ws: WeaponStats, profile: WeaponFiringProfile) -> LoadoutSlot {
        ws.firing_profile = profile;
        LoadoutSlot::new(name, mfr, family, "Legendary", 8, ws, GestaltParts::default())
    }

    #[test]
    fn play_world_steps_light_bullet_hit_and_publishes_vfx_samples() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::LightBullet;
        profile.speed_uu_s = 3_000.0;
        profile.element = DamageElement::Fire;

        let mut ws = WeaponStats::new(30.0, 0.25, Some(1.0), Some(4000.0));
        ws.clip_size = Some(10);
        ws.initial_clip = Some(10);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Gyro",
                "Torgue",
                WeaponFamily::Pistol,
                ws,
                profile,
            )]));

        // Register a Flesh dummy directly downrange at x = 400 (eye z = 152, target center z = 110..190).
        let dummy = sim.register_projectile_target(
            "TargetDummy_0",
            [400.0, 0.0, 140.0],
            Shape::Cylinder { radius: 24.0, half_height: 60.0 },
            200.0,
            TargetSurface::Flesh,
        );

        // Fire one shot: projectile launches into ProjectileWorld and emits render samples over ActionBridge.
        let fire = PlayInput { fire: true, ..PlayInput::default() };
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
        assert_eq!(sim.projectile_world().len(), 1, "light bullet must be in flight after launch step");
        assert_eq!(sim.last_projectile_samples().len(), 1);
        let pvf = bridge.take_projectile_visuals().expect("bridge must carry live projectile samples");
        assert_eq!(pvf.samples.len(), 1);
        let mut vfx = VfxState::new();
        render_projectile_visual_frame(&mut vfx, &pvf);
        assert!(vfx.tracer_count() >= 1, "in-flight light bullet must emit tracer VFX");

        // Advance simulation until bullet strikes target (~400 / 3000 = 0.133 s ~ 8 steps).
        for _ in 0..12 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        assert!(sim.projectile_world().is_empty(), "bullet should have impacted and been removed");
        // Fire vs Flesh = 1.5x -> 30.0 * 1.5 = 45.0 damage (or 90.0 if crit head zone).
        let hp_after = sim.target_health(dummy).unwrap();
        assert!(hp_after < 200.0, "target must take projectile damage, got hp={hp_after}");
        assert!(stats.borrow().combat_hits >= 1);
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == dummy && e.kind == ProjectileDamageKind::Direct && e.element == DamageElement::Fire)
        );
    }

    #[test]
    fn play_world_rocket_splash_explosion_and_elemental_dot_plus_slag_multiplier() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::RocketProjectile;
        profile.speed_uu_s = 3_600.0;
        profile.element = DamageElement::Fire;
        profile.impact_splash = Some(SplashSpec {
            radius: 250.0,
            damage_scale: 1.0,
            full_damage: true,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 1_000.0,
            element: DamageElement::Fire,
        });
        profile.status = Some(StatusEffectSpec {
            element: DamageElement::Fire,
            dps: 60.0,
            duration_s: 2.0,
            base_chance: 1.0,
        });

        let mut ws = WeaponStats::new(50.0, 0.8, Some(1.0), Some(4000.0));
        ws.clip_size = Some(4);
        ws.initial_clip = Some(4);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Launcher",
                "Maliwan",
                WeaponFamily::Launcher,
                ws,
                profile,
            )]));

        // Place target beside the wall at x=590, y=80 so rocket hits wall at x=600 and splashes target!
        let bystander = sim.register_projectile_target(
            "SplashTarget_0",
            [590.0, 80.0, 140.0],
            Shape::Cylinder { radius: 20.0, half_height: 60.0 },
            500.0,
            TargetSurface::Flesh,
        );
        // Pre-apply Slag to verify 2.0x multiplier on both splash and subsequent Fire DOT ticks!
        sim.status_tracker.apply(
            bystander,
            StatusEffectSpec {
                element: DamageElement::Slag,
                dps: 0.0,
                duration_s: 8.0,
                base_chance: 1.0,
            },
            Some(1),
        );
        assert!(sim.status_tracker().is_slagged(bystander));

        let fire = PlayInput { fire: true, ..PlayInput::default() };
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();

        let mut saw_explosion = false;
        let mut vfx = VfxState::new();
        for _ in 0..20 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
            if !sim.last_projectile_explosions().is_empty() {
                saw_explosion = true;
            }
            if let Some(pvf) = bridge.take_projectile_visuals() {
                render_projectile_visual_frame(&mut vfx, &pvf);
            }
        }
        assert!(saw_explosion, "rocket wall impact must emit ExplosionVfxEvent");
        assert!(vfx.muzzle_flash_count() > 0 && vfx.spark_count() > 0, "explosion must spawn flash + sparks in VfxState");

        // Splash damage = 50.0 * 1.5 (Fire vs Flesh) * 2.0 (Slag) = 150.0 -> HP <= 350.0.
        let hp_after_splash = sim.target_health(bystander).unwrap();
        assert!(
            hp_after_splash <= 350.0 + 1e-3,
            "slagged flesh splash should deal >= 150 dmg, remaining HP={hp_after_splash}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == bystander && e.kind == ProjectileDamageKind::Splash)
        );

        // Advance another 0.5 s (> 0.33 s DOT clock) -> Fire DOT tick must fire and further reduce HP!
        for _ in 0..30 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let hp_after_dot = sim.target_health(bystander).unwrap();
        assert!(
            hp_after_dot < hp_after_splash,
            "0.33 s Fire DOT tick must reduce HP further: {hp_after_splash} -> {hp_after_dot}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == bystander && e.kind == ProjectileDamageKind::StatusDot)
        );
    }

    #[test]
    fn play_world_tediore_reload_spawns_parabolic_spinning_throw_and_damages_target() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();

        let mut ws = WeaponStats::new(25.0, 0.1, Some(1.0), Some(3000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(60);
        ws.reload_time = Some(1.0);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Tediore",
                "Tediore",
                WeaponFamily::Smg,
                ws,
                profile,
            )]));

        let target = sim.register_projectile_target(
            "TedioreVictim",
            [240.0, 0.0, 120.0],
            Shape::Cylinder { radius: 28.0, half_height: 70.0 },
            500.0,
            TargetSurface::Flesh,
        );

        // Press R -> throws weapon with 10 rounds left (total 250 dmg: 125 direct + 125 splash).
        sim.step(
            &[HostCommand::PlayActions(PlayActions::new(false, true, false))],
            FRAME_60,
        )
        .unwrap();
        assert_eq!(sim.projectile_world().len(), 1);
        assert_eq!(sim.projectile_world().active()[0].kind, ProjectileKind::ThrownWeapon);
        assert!(sim.gun().is_reloading());

        let pvf = bridge.take_projectile_visuals().expect("thrown weapon visual sample");
        let mut vfx = VfxState::new();
        render_projectile_visual_frame(&mut vfx, &pvf);
        assert!(vfx.tracer_count() >= 3, "spinning Tediore throw renders trail + cross-beams");

        // Step forward until the thrown gun hits the target.
        for _ in 0..25 {
            sim.step(&[], FRAME_60).unwrap();
        }
        let hp_after = sim.target_health(target).unwrap();
        assert!(
            hp_after < 300.0,
            "Tediore throw direct + splash must deal ~250 dmg (HP 500 -> ~250), got {hp_after}"
        );
    }

    #[test]
    fn play_world_dahl_ads_burst_via_right_mouse_action_bridge_and_spinup() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.quirks.dahl_ads_burst_count = 3;

        let mut ws = WeaponStats::new(15.0, 0.1, Some(1.0), Some(3000.0));
        ws.burst_interval = 0.3;

        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Dahl",
                "Dahl",
                WeaponFamily::Smg,
                ws,
                profile,
            )]));

        // Engage right mouse ADS while grabbed -> ActionBridge sets ads_held = true.
        input.right_button(true);
        assert!(input.is_ads_held());
        assert!(bridge.is_ads_held());
        input.left_button(true);
        let first_in = input.take();
        sim.step(&[HostCommand::Play(first_in)], FRAME_60).unwrap();
        assert!(sim.ads_held());
        assert_eq!(sim.gun().effective_burst_count(), 3);

        // Release LMB immediately (single tap) while holding RMB ADS -> completes all 3 burst rounds!
        input.left_button(false);
        for _ in 0..30 {
            let next_in = input.take();
            sim.step(&[HostCommand::Play(next_in)], FRAME_60).unwrap();
        }
        assert_eq!(stats.borrow().shots.len(), 3, "Dahl ADS single tap must fire exactly 3-round burst");

        // Release RMB ADS -> hip-fire reverts to full-auto (burst count 0).
        input.right_button(false);
        let rel_in = input.take();
        sim.step(&[HostCommand::Play(rel_in)], FRAME_60).unwrap();
        assert!(!sim.ads_held());
        assert_eq!(sim.gun().effective_burst_count(), 0);

        // Spin-up profile sanity check inside PlayWorld.
        let mut spin_prof = WeaponFiringProfile::default_hitscan();
        spin_prof.spin_up = SpinUpSpec {
            spins_up_to_full_rate: true,
            start_multiplier: 3.0,
            spin_up_duration: 0.5,
            spin_down_duration: 0.5,
        };
        let spin_stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut spin_sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&spin_stats))
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Vladof",
                "Vladof",
                WeaponFamily::AssaultRifle,
                WeaponStats::new(12.0, 0.1, Some(1.0), Some(3000.0)),
                spin_prof,
            )]));
        let hold_fire = PlayInput { fire: true, ..PlayInput::default() };
        for _ in 0..45 {
            spin_sim.step(&[HostCommand::Play(hold_fire)], FRAME_60).unwrap();
        }
        assert!(spin_sim.gun().spin_percent() > 0.9, "Vladof barrel must spin up while trigger is held");
        assert!(spin_stats.borrow().shots.len() >= 4);
    }

    #[test]
    fn extract_slot_firing_profile_resolves_unique_barrel_from_balance_collection() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_part = b.add_import("Core", "Class", 0, "WeaponPartDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_coll = b.add_import("Core", "Class", 0, "WeaponPartListCollectionDefinition");
        let cls_bal = b.add_import("Core", "Class", 0, "WeaponBalanceDefinition");

        let export_payload = |b: &mut PackageBuilder, tags: &[u8]| {
            let mut p = vec![0u8; 4];
            p.extend_from_slice(tags);
            p.extend_from_slice(&b.none());
            p
        };
        let tagged_struct = |b: &mut PackageBuilder, fields: &[u8]| {
            let mut out = fields.to_vec();
            out.extend_from_slice(&b.none());
            out
        };

        let mut fm_tags = Vec::new();
        fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Bullet"));
        fm_tags.extend_from_slice(&b.float_tag("Speed", 950.0));
        fm_tags.extend_from_slice(&b.float_tag("AirFriction", -10.0));
        let fm_payload = export_payload(&mut b, &fm_tags);
        let fm_ref = b.add_export_with(Export::new(cls_fm, "SynthUniqueGyroMode", fm_payload));

        let mut barrel_tags = Vec::new();
        barrel_tags.extend_from_slice(&b.object_tag("CustomFiringModeDefinition", fm_ref));
        let barrel_payload = export_payload(&mut b, &barrel_tags);
        let barrel_ref = b.add_export_with(Export::new(cls_part, "SynthUniqueBarrel", barrel_payload));

        let wt_tags = b.float_tag("Range", 9000.0);
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "SynthPistolType", wt_payload));

        // Build WeaponPartListCollectionDefinition -> BarrelPartData -> WeightedParts[0].Part = barrel_ref.
        let wp_inner = b.object_tag("Part", barrel_ref);
        let wp_body = tagged_struct(&mut b, &wp_inner);
        let bpd_inner = b.array_tag("WeightedParts", 1, &wp_body);
        let bpd_body = tagged_struct(&mut b, &bpd_inner);
        let coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &bpd_body);
        let coll_payload = export_payload(&mut b, &coll_tags);
        let coll_ref = b.add_export_with(Export::new(cls_coll, "SynthPartColl", coll_payload));

        let bal_tags = b.object_tag("WeaponPartListCollection", coll_ref);
        let bal_payload = export_payload(&mut b, &bal_tags);
        b.add_export_with(Export::new(cls_bal, "SynthUniqueBalance", bal_payload));

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthUniq.upk"), "SynthUniq".to_string(), &raw).unwrap();

        let mut slot = LoadoutSlot::new(
            "Synth Unique",
            "Torgue",
            WeaponFamily::Pistol,
            "Legendary",
            8,
            WeaponStats::new(40.0, 0.25, Some(1.0), None),
            GestaltParts::default(),
        );
        slot.weapon_type_path = Some("SynthUniq.SynthPistolType".to_string());
        slot.balance_path = Some("SynthUniq.SynthUniqueBalance".to_string());

        let (resolved_barrel, _) = resolve_slot_parts_from_package(&pkg, &slot);
        assert_eq!(resolved_barrel.as_deref(), Some("SynthUniqueBarrel"));

        let prof = extract_slot_firing_profile_from_packages(&slot, &pkg, Some(&pkg), None);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof.speed_uu_s - 950.0).abs() < 1e-6);
        assert!((prof.air_friction - (-10.0)).abs() < 1e-6);
        assert!((prof.max_range_uu - 9000.0).abs() < 1e-6);

        // Fallback profile works cleanly with no packages present.
        let mut elem_slot = LoadoutSlot::new(
            "Synth Slag",
            "Dahl",
            WeaponFamily::Smg,
            "Rare",
            8,
            WeaponStats::new(20.0, 0.1, Some(1.0), None),
            GestaltParts::default(),
        );
        elem_slot.card_element = Some("slag".to_string());
        elem_slot.card_status_chance = Some(25.0);
        let fb = fallback_firing_profile_for_slot(&elem_slot);
        assert_eq!(fb.quirks.dahl_ads_burst_count, crate::weapon_firing_data::DEFAULT_DAHL_ADS_BURST_COUNT);
        assert_eq!(fb.element, DamageElement::Slag);
        let st = fb.status.expect("slag status spec");
        assert!((st.base_chance - 0.25).abs() < 1e-6);
        assert!((st.duration_s - SLAG_DEFAULT_DURATION_S).abs() < 1e-6);
    }

    #[test]
    fn resolve_slot_parts_base_inheritance_and_non_elemental_safety() {
        let mut b = PackageBuilder::new_empty();
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_part = b.add_import("Core", "Class", willow, "WeaponPartDefinition");
        let cls_coll = b.add_import("Core", "Class", willow, "WeaponPartListCollectionDefinition");
        let cls_bal = b.add_import("Core", "Class", willow, "WeaponBalanceDefinition");

        let export_payload = |b: &mut PackageBuilder, tags: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(4 + tags.len() + 8);
            out.extend_from_slice(&0i32.to_le_bytes());
            out.extend_from_slice(tags);
            out.extend_from_slice(&b.none());
            out
        };
        let tagged_struct = |b: &mut PackageBuilder, inner: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(inner.len() + 8);
            out.extend_from_slice(inner);
            out.extend_from_slice(&b.none());
            out
        };

        let uniq_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_UniqueBarrel");
        let uniq_payload = export_payload(&mut b, &uniq_tag);
        let uniq_barrel = b.add_export_with(Export::new(cls_part, "Barrel_UniqueChild", uniq_payload));

        let gen_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_GenericBarrel");
        let gen_payload = export_payload(&mut b, &gen_tag);
        let generic_barrel = b.add_export_with(Export::new(cls_part, "Barrel_BaseGeneric", gen_payload));

        let fire_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_ElemFire");
        let fire_payload = export_payload(&mut b, &fire_tag);
        let fire_elem = b.add_export_with(Export::new(cls_part, "Elemental_Fire", fire_payload));

        let none_payload = export_payload(&mut b, &[]);
        let none_elem = b.add_export_with(Export::new(cls_part, "Elemental_None", none_payload));

        // Base balance has generic barrel + [Elemental_None, Elemental_Fire].
        let make_wp = |b: &mut PackageBuilder, part_ref: i32| {
            let inner = b.object_tag("Part", part_ref);
            tagged_struct(b, &inner)
        };
        let base_b_wp = make_wp(&mut b, generic_barrel);
        let base_b_arr = b.array_tag("WeightedParts", 1, &base_b_wp);
        let mut base_e_items = make_wp(&mut b, none_elem);
        base_e_items.extend_from_slice(&make_wp(&mut b, fire_elem));
        let base_e_arr = b.array_tag("WeightedParts", 2, &base_e_items);
        let base_b_body = tagged_struct(&mut b, &base_b_arr);
        let base_e_body = tagged_struct(&mut b, &base_e_arr);
        let mut base_coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &base_b_body);
        base_coll_tags.extend_from_slice(&b.struct_tag("ElementalPartData", "WeaponPartListData", &base_e_body));
        let base_coll_payload = export_payload(&mut b, &base_coll_tags);
        let base_coll = b.add_export_with(Export::new(cls_coll, "BaseColl", base_coll_payload));
        let base_bal_tag = b.object_tag("WeaponPartListCollection", base_coll);
        let base_bal_payload = export_payload(&mut b, &base_bal_tag);
        let base_bal = b.add_export_with(Export::new(cls_bal, "BaseBalance", base_bal_payload));

        // Child unique balance overrides ONLY BarrelPartData with Barrel_UniqueChild and inherits BaseDefinition.
        let child_b_wp = make_wp(&mut b, uniq_barrel);
        let child_b_arr = b.array_tag("WeightedParts", 1, &child_b_wp);
        let child_b_body = tagged_struct(&mut b, &child_b_arr);
        let child_coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &child_b_body);
        let child_coll_payload = export_payload(&mut b, &child_coll_tags);
        let child_coll = b.add_export_with(Export::new(cls_coll, "ChildColl", child_coll_payload));
        let mut child_bal_tags = b.object_tag("WeaponPartListCollection", child_coll);
        child_bal_tags.extend_from_slice(&b.object_tag("BaseDefinition", base_bal));
        let child_bal_payload = export_payload(&mut b, &child_bal_tags);
        b.add_export_with(Export::new(cls_bal, "ChildUniqueBalance", child_bal_payload));

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthInherit.upk"), "SynthInherit".to_string(), &raw).unwrap();

        // Non-elemental roll (`card_element = None`): must keep Barrel_UniqueChild (not clobbered by BaseBalance)
        // AND must NOT falsely pick Elemental_Fire just because Elemental_None was stripped.
        let mut non_elem_slot = LoadoutSlot::new(
            "NonElem Unique",
            "Jakobs",
            WeaponFamily::Pistol,
            "Legendary",
            8,
            WeaponStats::new(50.0, 0.2, Some(1.0), None),
            GestaltParts::default(),
        );
        non_elem_slot.balance_path = Some("SynthInherit.ChildUniqueBalance".to_string());
        let (b1, e1) = resolve_slot_parts_from_package(&pkg, &non_elem_slot);
        assert_eq!(b1.as_deref(), Some("Barrel_UniqueChild"), "BaseDefinition must not clobber child BarrelPartData");
        assert_eq!(e1, None, "non-elemental weapon must not be falsely assigned Elemental_Fire");

        // Elemental roll (`card_element = Some("fire")`): keeps Barrel_UniqueChild AND inherits Elemental_Fire.
        let mut fire_slot = non_elem_slot.clone();
        fire_slot.card_element = Some("fire".to_string());
        let (b2, e2) = resolve_slot_parts_from_package(&pkg, &fire_slot);
        assert_eq!(b2.as_deref(), Some("Barrel_UniqueChild"));
        assert_eq!(e2.as_deref(), Some("Elemental_Fire"));
    }

    #[test]
    fn host_target_registry_preserves_local_deaths_and_prunes_despawned_enemies() {
        let mut reg = HostTargetRegistry::new();
        let make_snap = |path: &str, x: f32, pose: PawnPoseState, visible: bool| WorldPawnSnapshot {
            actor: crate::world::PawnActor {
                path: path.to_string(),
                class: "WillowAIPawn".to_string(),
                location: [x, 0.0, 0.0],
                rotation: Rotator::default(),
                archetype: Some("Bandit_Marauder".to_string()),
            },
            role: PawnRole::Enemy,
            visible: Some(visible),
            pose_state: pose,
        };

        let mut snaps = vec![
            make_snap("EnemyA", 200.0, PawnPoseState::Alive, true),
            make_snap("EnemyB", 400.0, PawnPoseState::Alive, true),
        ];
        reg.sync_from_pawn_snapshots(&mut snaps);
        let live = reg.collect_pawn_targets();
        assert_eq!(live.len(), 2);

        // Kill EnemyA locally via projectile damage.
        let enemy_a_obj = reg.targets.iter().find(|t| t.name == "EnemyA").unwrap().obj;
        let (_, _, _, killed) = reg.apply_damage(enemy_a_obj, 150.0).unwrap();
        assert!(killed);

        // Next GameplayWorld tick reports EnemyA still Alive and EnemyB despawned (absent).
        let mut next_snaps = vec![make_snap("EnemyA", 200.0, PawnPoseState::Alive, true)];
        reg.sync_from_pawn_snapshots(&mut next_snaps);
        assert_eq!(
            next_snaps[0].pose_state,
            PawnPoseState::Dead,
            "locally killed enemy must remain Dead across GameplayWorld snapshot refreshes"
        );
        assert!(
            reg.collect_pawn_targets().is_empty(),
            "killed EnemyA and despawned EnemyB must both be excluded from active hitboxes"
        );
    }

    #[test]
    fn action_bridge_projectile_visuals_caps_queues_and_clears_stale_samples() {
        let bridge = ActionBridge::default();
        for i in 0..300usize {
            let mut f = ProjectileVisualFrame::default();
            f.samples.push(crate::projectiles::ProjectileRenderSample {
                id: i as u64,
                kind: ProjectileKind::LightBullet,
                pos: [i as f64, 0.0, 0.0],
                prev_pos: [0.0, 0.0, 0.0],
                vel: [1000.0, 0.0, 0.0],
                element: DamageElement::Fire,
                age_s: 0.05,
                trace_extent_uu: 4.0,
            });
            f.impacts.push(([i as f32, 0.0, 0.0], [0.0, 0.0, 1.0], DamageElement::Fire));
            f.elemental_tracers.push(([0.0, 0.0, 0.0], [i as f32, 0.0, 0.0], DamageElement::Shock));
            bridge.push_projectile_visuals(f);
        }
        // Pushing an empty frame clears stale active samples while retaining capped transient events.
        bridge.push_projectile_visuals(ProjectileVisualFrame::default());
        let drained = bridge.take_projectile_visuals().expect("capped events retained");
        assert!(drained.samples.is_empty(), "empty push must clear stale samples");
        assert_eq!(drained.impacts.len(), 256, "impacts queue must be bounded");
        assert_eq!(drained.elemental_tracers.len(), 256, "elemental tracers queue must be bounded");
    }

    #[test]
    fn slot_switch_and_ads_modal_suppression_work_cleanly() {
        // Slot 0: fast LightBullet; Slot 1: Dahl ADS burst hitscan.
        let mut p0 = WeaponFiringProfile::default_hitscan();
        p0.fire_kind = WeaponFireKind::LightBullet;
        p0.speed_uu_s = 1200.0;
        let s0 = slot_with_profile(
            "Gyro",
            "Torgue",
            WeaponFamily::Pistol,
            WeaponStats::new(30.0, 0.15, Some(1.0), Some(3000.0)),
            p0,
        );

        let mut p1 = WeaponFiringProfile::default_hitscan();
        p1.quirks.dahl_ads_burst_count = 3;
        let s1 = slot_with_profile(
            "Burst",
            "Dahl",
            WeaponFamily::Smg,
            WeaponStats::new(15.0, 0.10, Some(1.0), Some(3000.0)),
            p1,
        );

        let loadout = PlayLoadout::new(vec![s0, s1]);
        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(loadout);

        // Fire slot 0 to spawn an in-flight LightBullet, then swap to slot 1:
        // in-flight projectile must keep stepping while active profile switches to Dahl.
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60).unwrap();
        assert_eq!(sim.projectile_world().len(), 1);

        bridge.push(PlayActions { slot_select: Some(2), ..PlayActions::default() });
        bridge.set_ads_held(true);
        sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        assert_eq!(sim.loadout.as_ref().unwrap().active_index(), 1);
        assert_eq!(sim.projectile_world().len(), 1, "in-flight projectile must survive weapon swap");
        assert!(sim.ads_held, "ADS should stay active during normal play");

        // Opening Inventory modal must immediately clear ads_held.
        bridge.push(PlayActions { ui_inventory_toggle: true, ..PlayActions::default() });
        sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        assert!(!sim.ads_held, "ADS must be suppressed when Inventory modal opens");

        // While Inventory modal is open (`bridge.is_modal_open()`), RMB must NOT engage ADS.
        let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());
        collector.set_look(true);
        collector.right_button(true);
        assert!(!bridge.is_ads_held(), "RMB while Inventory modal is open must not engage ADS");
        collector.right_button(false);

        // Close modal and verify ungrabbed RMB drag-look (`!look`) vs grabbed RMB ADS (`look`).
        bridge.set_modal_open(false);
        collector.set_look(false);
        bridge.set_ads_held(false);
        collector.right_button(true);
        assert!(!bridge.is_ads_held(), "ungrabbed RMB drag-look must not engage ADS");
        collector.right_button(false);
        collector.set_look(true);
        collector.right_button(true);
        assert!(bridge.is_ads_held(), "grabbed RMB must engage ADS");
        collector.focus_lost();
        assert!(!bridge.is_ads_held(), "focus loss must clear ADS");
    }

    #[test]
    fn projectile_direct_splash_tediore_and_dot_bridge_into_gameplay_step() {
        use crate::anim::pawns::{PawnPoseState, PawnRole, WorldPawnSnapshot};
        use crate::down::{DownConfig, DownConstraints, DownPhase};
        use crate::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest, HostProjectileDamage};
        use crate::sim::{HudSnapshot, UiSnapshot};
        use crate::world::{PawnActor, WorldFrame};

        struct RecordingGameplayStep {
            enemy_hp: f32,
            enemy_max_hp: f32,
            received_hits: Rc<RefCell<Vec<HostProjectileDamage>>>,
        }

        impl RecordingGameplayStep {
            fn enemy_snapshot(&self) -> WorldPawnSnapshot {
                let pose = if self.enemy_hp <= 0.0 {
                    PawnPoseState::Dead
                } else {
                    PawnPoseState::Alive
                };
                WorldPawnSnapshot::from_actor(PawnActor {
                    path: "TestMap.Bandit_Bridge_0".to_string(),
                    class: "WillowGame.WillowAIPawn".to_string(),
                    archetype: None,
                    location: [220.0, 0.0, 82.0],
                    rotation: Rotator::new(0, 0, 0),
                })
                .with_role(PawnRole::Enemy)
                .with_pose_state(pose)
            }
        }

        impl GameplayStep for RecordingGameplayStep {
            fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
                let mut hits = 0u64;
                let mut kills = 0u64;
                for h in &req.host_projectile_hits {
                    if h.target_path == "TestMap.Bandit_Bridge_0" && self.enemy_hp > 0.0 {
                        self.received_hits.borrow_mut().push(h.clone());
                        let before = self.enemy_hp;
                        self.enemy_hp = (self.enemy_hp - h.damage as f32).max(0.0);
                        hits += 1;
                        if before > 0.0 && self.enemy_hp <= 0.0 {
                            kills += 1;
                        }
                    }
                }
                GameplayStepReply {
                    pawn_snapshots: vec![self.enemy_snapshot()],
                    pawn_health: vec![(
                        "TestMap.Bandit_Bridge_0".to_string(),
                        self.enemy_hp,
                        self.enemy_max_hp,
                    )],
                    combat_hits: hits,
                    combat_kills: kills,
                    ..GameplayStepReply::default()
                }
            }
            fn initial_frame(&self) -> WorldFrame {
                WorldFrame::default()
            }
            fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
                vec![self.enemy_snapshot()]
            }
            fn initial_down_constraints(&self) -> DownConstraints {
                DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false)
            }
            fn initial_hud(&self) -> HudSnapshot {
                HudSnapshot::default()
            }
            fn initial_ui(&self) -> Option<UiSnapshot> {
                None
            }
        }

        // Slot 0: Fire LightBullet with 100% Burn DOT.
        let mut p_fire = WeaponFiringProfile::default_hitscan();
        p_fire.fire_kind = WeaponFireKind::LightBullet;
        p_fire.speed_uu_s = 2400.0;
        p_fire.element = DamageElement::Fire;
        p_fire.status = Some(StatusEffectSpec {
            element: DamageElement::Fire,
            base_chance: 1.0,
            dps: 30.0,
            duration_s: 3.0,
        });
        let s_fire = slot_with_profile(
            "Burner",
            "Maliwan",
            WeaponFamily::Pistol,
            WeaponStats::new(20.0, 0.2, Some(1.0), Some(3000.0)),
            p_fire,
        );

        // Slot 1: Explosive Rocket with Splash.
        let mut p_rocket = WeaponFiringProfile::default_hitscan();
        p_rocket.fire_kind = WeaponFireKind::RocketProjectile;
        p_rocket.speed_uu_s = 2400.0;
        p_rocket.element = DamageElement::Explosive;
        p_rocket.impact_splash = Some(SplashSpec {
            radius: 200.0,
            damage_scale: 0.75,
            element: DamageElement::Explosive,
            full_damage: true,
            ..SplashSpec::default()
        });
        let s_rocket = slot_with_profile(
            "Boomer",
            "Torgue",
            WeaponFamily::Launcher,
            WeaponStats::new(40.0, 0.5, Some(1.0), Some(3000.0)),
            p_rocket,
        );

        // Slot 2: Tediore reload-throw Pistol (10 rounds * 30 dmg = 300 dmg -> finishes 400-HP Bandit!).
        let mut ws_tediore = WeaponStats::new(30.0, 0.2, Some(1.0), Some(3000.0));
        ws_tediore.clip_size = Some(12);
        ws_tediore.initial_clip = Some(10);
        ws_tediore.initial_total_ammo = Some(60);
        ws_tediore.reload_time = Some(1.0);
        let mut p_tediore = WeaponFiringProfile::default_hitscan();
        p_tediore.element = DamageElement::Shock;
        p_tediore.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();
        let s_tediore = slot_with_profile(
            "Toss",
            "Tediore",
            WeaponFamily::Pistol,
            ws_tediore,
            p_tediore,
        );

        let received = Rc::new(RefCell::new(Vec::new()));
        let rec_step = RecordingGameplayStep {
            enemy_hp: 400.0,
            enemy_max_hp: 400.0,
            received_hits: Rc::clone(&received),
        };
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_loadout(PlayLoadout::new(vec![s_fire, s_rocket, s_tediore]))
            .with_gameplay_world(Box::new(rec_step));

        // 1. Fire Slot 0 -> Direct Fire hit + Burn DOT tick delivered into GameplayStep!
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
            .unwrap();
        for _ in 0..32 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let fire_hits: Vec<_> = received
            .borrow()
            .iter()
            .filter(|h| h.element == DamageElement::Fire)
            .cloned()
            .collect();
        assert!(
            fire_hits.len() >= 2,
            "expected Fire direct hit + at least 1 Fire DOT tick in GameplayStep, got {fire_hits:?}"
        );

        // 2. Switch to Slot 1 (Rocket) & fire -> Direct + Splash Explosive hits delivered into GameplayStep!
        sim.step(
            &[HostCommand::PlayActions(PlayActions {
                slot_select: Some(2),
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
            .unwrap();
        for _ in 0..15 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let explosive_hits: Vec<_> = received
            .borrow()
            .iter()
            .filter(|h| h.element == DamageElement::Explosive)
            .cloned()
            .collect();
        assert!(
            !explosive_hits.is_empty() && (explosive_hits[0].damage - 30.0).abs() < 1e-6,
            "expected Explosive rocket splash hit (30.0 dmg) in GameplayStep, got {explosive_hits:?}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.kind == ProjectileDamageKind::Splash && e.element == DamageElement::Explosive),
            "expected Splash event in projectile_damage_log"
        );

        // 3. Switch to Slot 2 (Tediore) & reload -> Tediore throw delivered into GameplayStep and kills Bandit!
        sim.step(
            &[HostCommand::PlayActions(PlayActions {
                slot_select: Some(3),
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
        sim.step(
            &[HostCommand::PlayActions(PlayActions::new(false, true, false))],
            FRAME_60,
        )
        .unwrap();
        let mut last_snap = None;
        for _ in 0..35 {
            last_snap = Some(sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap());
        }
        assert!(
            received.borrow().iter().any(|h| h.element == DamageElement::Shock),
            "expected Shock Tediore throw hit delivered to GameplayStep"
        );
        assert_eq!(stats.borrow().combat_kills, 1, "Bandit must be killed exactly once");
        let final_snap = last_snap.unwrap();
        let bandit = final_snap
            .pawn_snapshots
            .as_ref()
            .and_then(|s| s.iter().find(|p| p.actor.path == "TestMap.Bandit_Bridge_0"))
            .expect("Bandit snapshot present");
        assert_eq!(bandit.pose_state, PawnPoseState::Dead, "Bandit must stay Dead after kill");

        // Subsequent ticks must not revive Bandit or deliver extra hits.
        let hits_at_death = received.borrow().len();
        for _ in 0..15 {
            let s = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
            let b = s
                .pawn_snapshots
                .as_ref()
                .and_then(|v| v.iter().find(|p| p.actor.path == "TestMap.Bandit_Bridge_0"))
                .unwrap();
            assert_eq!(b.pose_state, PawnPoseState::Dead);
        }
        assert_eq!(received.borrow().len(), hits_at_death, "no hits delivered to dead VM enemy");
    }

    #[test]
    fn we_polish_maya_podium_style_and_grounded_feet_separate_from_hologram() {
        let holo = maya_renderer_style(true);
        assert_eq!(holo.emissive_color, [0.02, 0.24, 0.44]);
        assert!((holo.rim_strength - 0.95).abs() < 1e-6);

        let natural = maya_renderer_style(false);
        assert_eq!(natural.emissive_color, [0.0, 0.0, 0.0]);
        assert!((natural.rim_strength - 0.42).abs() < 1e-6);
        assert!((natural.ink_strength - 0.72).abs() < 1e-6);
        assert!((natural.specular_intensity - 0.22).abs() < 1e-6);
        assert!((natural.metallic - 0.06).abs() < 1e-6);

        // UE3 Pawn capsule center sits +80 UU above boots; live `Menumap` `PlayerStandIn`
        // `SkeletalMeshComponent.Translation.Z` is confirmed at `-86.0 UU` (2026-12-13 real-game probe).
        let grounded = maya_grounded_feet_pos([1000.0, 2000.0, 3080.0]);
        assert_eq!(grounded, [1000.0, 2000.0, 3000.0]);
        let standin_grounded = maya_standin_feet_pos([1000.0, 2000.0, 3086.0]);
        assert_eq!(standin_grounded, [1000.0, 2000.0, 3000.0]);

        // ADS render projection must NOT clamp zoomed FOVs (< 60 deg) up to MIN_FOV_DEG, while still
        // clamping to `MIN_RENDER_FOV_DEG..=MAX_FOV_DEG` and rejecting non-finite / zero-size inputs.
        assert!(
            vertical_fov_deg_for_render(32.0) < vertical_fov_deg_for_render(60.0) - 10.0,
            "32 deg Sniper ADS must narrow vertical FOV well below 60 deg floor"
        );
        assert!(
            (vertical_fov_deg_for_render(1.0) - vertical_fov_deg_for_render(MIN_RENDER_FOV_DEG)).abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(175.0) - vertical_fov_deg_for_render(MAX_FOV_DEG)).abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(f64::NAN) - vertical_fov_deg_for_render(PLAY_DEFAULT_FOV_DEG))
                .abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(f64::INFINITY)
                - vertical_fov_deg_for_render(PLAY_DEFAULT_FOV_DEG))
            .abs()
                < 1e-12
        );
        let synth_view = ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        assert!(view_projection_fov_render(&synth_view, 1280, 720, NEAR, 32.0).is_some());
        assert!(view_projection_fov_render(&synth_view, 0, 720, NEAR, 32.0).is_none());
        assert!(view_projection_fov_render(&synth_view, 1280, 720, NEAR, f64::NAN).is_none());

        let renderer = RerezMayaRenderer::new();
        assert!(!renderer.ready_to_draw);
    }
}

#[cfg(test)]
mod ui_parity_a_enemy_gating_tests {
    use super::*;
    use crate::ai::{WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::movement::collide::Brush;

    fn synth_box(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic cuboid brush")
    }

    fn open_floor_world() -> CollisionWorld {
        CollisionWorld::new(vec![synth_box(
            [-5000.0, -5000.0, -100.0],
            [5000.0, 5000.0, 0.0],
            0,
        )])
    }

    fn walled_world() -> CollisionWorld {
        CollisionWorld::new(vec![
            synth_box([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0], 0),
            // Solid opaque wall between player at x=0 and enemy at x=420.
            synth_box([200.0, -500.0, 0.0], [240.0, 500.0, 350.0], 1),
        ])
    }

    fn single_enemy_director(loc: [f64; 3], archetype: WorldEnemyKind, is_boss: bool, level: u32) -> WorldEncounterDirector {
        let spawn = WorldEnemySpawnPoint {
            id: "synth.den0".to_string(),
            level_name: "Synth_P".to_string(),
            location: loc,
            yaw_deg: 180.0,
            archetype,
            is_boss,
            den_radius_uu: 80.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
            blueprint: None,
        };
        WorldEncounterDirector::new(vec![spawn], 0xABCD_1234).with_enemy_level(level)
    }

    #[test]
    fn looking_away_or_occluded_behind_wall_emits_zero_enemy_bars() {
        let dt = Duration::from_millis(20);

        // 1. Enemy at +X (420, 0, 44), player looking -X (yaw = 32768 = 180 deg): ZERO enemy bars!
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 32768, 0));
        let mut sim = PlayWorld::new(open_floor_world(), mover, None, stats)
            .with_world_encounters(single_enemy_director(
                [420.0, 0.0, 44.0],
                WorldEnemyKind::MarauderRanged,
                false,
                8,
            ));
        let snap = sim.step(&[], dt).unwrap();
        assert_eq!(sim.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            snap.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "looking away from an undamaged enemy must keep target_enemy_hud None"
        );
        assert!(
            snap.enemy_health_bars.is_empty(),
            "looking away must emit zero fallback enemy_health_bars"
        );

        // 2. Enemy at +X (420, 0, 44), player aiming straight +X, solid wall at x=200..240: ZERO enemy bars!
        let stats_wall = Rc::new(RefCell::new(PlayStats::default()));
        let mover_wall = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim_wall = PlayWorld::new(walled_world(), mover_wall, None, stats_wall)
            .with_world_encounters(single_enemy_director(
                [420.0, 0.0, 44.0],
                WorldEnemyKind::MarauderRanged,
                false,
                8,
            ));
        let snap_wall = sim_wall.step(&[], dt).unwrap();
        assert_eq!(sim_wall.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            snap_wall.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "enemy occluded behind a collision wall must NOT appear on target_enemy_hud"
        );
        assert!(
            snap_wall.enemy_health_bars.is_empty(),
            "occluded enemy must emit zero fallback enemy_health_bars"
        );
    }

    #[test]
    fn aiming_with_clear_los_picks_single_closest_angular_enemy_and_respects_3s_damage_linger() {
        let dt = Duration::from_millis(20);
        let spawns = vec![
            // Enemy A: directly on crosshair (+X, 0 deg offset, armored LoaderBot).
            WorldEnemySpawnPoint {
                id: "synth.center".to_string(),
                level_name: "Synth_P".to_string(),
                location: [500.0, 0.0, 44.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::LoaderBot,
                is_boss: false,
                den_radius_uu: 40.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            },
            // Enemy B: ~4 deg off crosshair inside the 6-deg cone.
            WorldEnemySpawnPoint {
                id: "synth.offaxis".to_string(),
                level_name: "Synth_P".to_string(),
                location: [500.0, 35.0, 44.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                is_boss: false,
                den_radius_uu: 40.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            },
        ];
        let director = WorldEncounterDirector::new(spawns, 0x5555_1111).with_enemy_level(14);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim = PlayWorld::new(open_floor_world(), mover, None, stats)
            .with_world_encounters(director);

        let snap = sim.step(&[], dt).unwrap();
        let target = snap
            .hud
            .as_ref()
            .and_then(|h| h.target_enemy_hud.as_ref())
            .expect("aimed enemy with clear LOS must populate target_enemy_hud");
        assert_eq!(target.display_name, "Loader Bot");
        assert_eq!(target.health_kind, EnemyBarHealthKind::Armor);
        assert_eq!(target.threat, EnemyBarThreatKind::Deadly);
        assert_eq!(
            snap.enemy_health_bars.len(),
            1,
            "at most ONE targeted enemy may populate fallback enemy_health_bars"
        );
        assert_eq!(snap.enemy_health_bars[0].display_name, "Loader Bot");

        // Damage the LoaderBot, then turn 180 degrees away: bar must linger for ~3.0 s then clear!
        let loader_id = *sim
            .world_encounters()
            .unwrap()
            .enemies()
            .iter()
            .find(|(_, e)| e.archetype == WorldEnemyKind::LoaderBot)
            .unwrap()
            .0;
        let outcome = sim
            .damage_world_enemy(loader_id, 5.0, None, false, 0.0, 0.0, None)
            .expect("non-lethal hit must apply");
        assert!(!outcome.killed);

        // Turn 180 deg away (`yaw = 32768`).
        sim.mover.view = Rotator::new(0, 32768, 0);
        // Step ~1.5 s (90 ticks at 1/60 s): still lingering!
        let mut snap_mid = Snapshot::default();
        for _ in 0..90 {
            snap_mid = sim.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert_eq!(
            snap_mid
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .map(|t| t.display_name.as_str()),
            Some("Loader Bot"),
            "recently damaged enemy must linger on target_enemy_hud at 1.5s while looking away"
        );

        // Step another ~1.7 s (total > 3.0 s): linger must expire and clear to None!
        let mut snap_expired = Snapshot::default();
        for _ in 0..105 {
            snap_expired = sim.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert!(
            snap_expired
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "target_enemy_hud must clear after 3.0s linger expires"
        );
        assert!(snap_expired.enemy_health_bars.is_empty());

        // Killing a lingering enemy clears target_enemy_hud immediately.
        let _ = sim.damage_world_enemy(loader_id, 5.0, None, false, 0.0, 0.0, None);
        let kill_out = sim
            .damage_world_enemy(loader_id, 999_999.0, None, false, 0.0, 0.0, None)
            .unwrap();
        assert!(kill_out.killed);
        let snap_dead = sim.step(&[], dt).unwrap();
        assert!(
            snap_dead
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "killed enemy must clear target_enemy_hud immediately"
        );
    }

    #[test]
    fn boss_enemy_hud_requires_range_and_los_or_recent_damage() {
        let dt = Duration::from_millis(20);

        // 1. Boss behind wall & undamaged: boss_enemy_hud must be None.
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim_wall = PlayWorld::new(walled_world(), mover, None, stats)
            .with_world_encounters(single_enemy_director(
                [600.0, 0.0, 44.0],
                WorldEnemyKind::BossKnuckleDragger,
                true,
                10,
            ));
        let s_hidden = sim_wall.step(&[], dt).unwrap();
        assert_eq!(sim_wall.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            s_hidden.hud.as_ref().and_then(|h| h.boss_enemy_hud.as_ref()).is_none(),
            "undamaged boss occluded behind wall must NOT show boss_enemy_hud"
        );

        // 2. Damage the boss (now engaged): boss_enemy_hud turns ON even behind wall for 6.0 s!
        let boss_id = *sim_wall
            .world_encounters()
            .unwrap()
            .enemies()
            .keys()
            .next()
            .unwrap();
        let hit = sim_wall
            .damage_world_enemy(boss_id, 10.0, None, false, 0.0, 0.0, None)
            .unwrap();
        assert!(!hit.killed);
        let s_engaged = sim_wall.step(&[], dt).unwrap();
        let boss_hud = s_engaged
            .hud
            .as_ref()
            .and_then(|h| h.boss_enemy_hud.as_ref())
            .expect("recently damaged boss within 2800 uu must populate boss_enemy_hud");
        assert_eq!(boss_hud.display_name, "Knuckle Dragger");
        assert_eq!(boss_hud.level, 10);

        // After > 6.0 s behind wall without LOS, boss_enemy_hud clears.
        let mut s_after = Snapshot::default();
        for _ in 0..375 {
            s_after = sim_wall.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert!(
            s_after.hud.as_ref().and_then(|h| h.boss_enemy_hud.as_ref()).is_none(),
            "occluded boss_enemy_hud must clear once 6.0s post-hit window expires"
        );

        // 3. Boss in clear LOS within 2800 uu turns ON even before damaging it (and even when looking away).
        let stats_los = Rc::new(RefCell::new(PlayStats::default()));
        let mover_los = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 32768, 0));
        let mut sim_los = PlayWorld::new(open_floor_world(), mover_los, None, stats_los)
            .with_world_encounters(single_enemy_director(
                [900.0, 0.0, 44.0],
                WorldEnemyKind::BossCaptainFlynt,
                true,
                11,
            ));
        let s_los = sim_los.step(&[], dt).unwrap();
        assert_eq!(
            s_los
                .hud
                .as_ref()
                .and_then(|h| h.boss_enemy_hud.as_ref())
                .map(|b| b.display_name.as_str()),
            Some("Captain Flynt"),
            "boss within 2800 uu with clear LOS must populate boss_enemy_hud"
        );
        assert!(
            s_los.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "looking away from boss must still keep target_enemy_hud None"
        );
    }

    #[test]
    fn story_c3_snap_story_actor_feet_z_handles_terrain_triangles_plate_seams_and_deep_voids() {
        // 1. Zero-thickness terrain triangle (`Brush::from_triangle`) at Z = 120.0 must be caught
        //    instead of tunneled through (a zero-half-height probe gives `enter == leave` in clip()).
        let tri = Brush::from_triangle(
            [-200.0, -200.0, 120.0],
            [200.0, -200.0, 120.0],
            [0.0, 200.0, 120.0],
            1,
        )
        .expect("synthetic terrain triangle");
        let sim_tri = PlayWorld::new(
            CollisionWorld::new(vec![tri]),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 200.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_tri = sim_tri.snap_story_actor_feet_z([0.0, 0.0, 150.0]);
        assert!(
            (z_tri - 120.0).abs() < 1.0,
            "expected terrain triangle snap near Z=120.0, got {z_tri}"
        );

        // 2. Narrow seam (10 uu) beside a discrete snow/ice plate at Z=100 over a buried canyon
        //    floor at Z=-175 (-275 uu below): Stage-2 footprint probe catches the upper plate
        //    at Z=100 and never drops the actor -275 uu into the canyon below.
        let seam_world = CollisionWorld::new(vec![
            synth_box([10.0, -100.0, 85.0], [200.0, 100.0, 100.0], 10),
            synth_box([-500.0, -500.0, -210.0], [500.0, 500.0, -175.0], 11),
        ]);
        let sim_seam = PlayWorld::new(
            seam_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 180.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_seam = sim_seam.snap_story_actor_feet_z([0.0, 0.0, 100.0]);
        assert!(
            (z_seam - 100.0).abs() < 1.0,
            "expected character-footprint fallback to catch plate at Z=100.0 across 10 uu seam, got {z_seam}"
        );

        // 3. Open gap above a deep floor (-275 uu below, outside the -140 uu downward bound):
        //    must keep input feet_z (100.0) instead of plunging to -175.0.
        let z_deep_void = sim_seam.snap_story_actor_feet_z([-200.0, 0.0, 100.0]);
        assert!(
            (z_deep_void - 100.0).abs() < 1e-3,
            "must not drop actor -275 uu past the -140 uu downward snap bound, got {z_deep_void}"
        );

        // 4. Overhead roof at Z=[140..180] above floor at Z=0: starting at feet_z + 90 + 8 = 98
        //    avoids `start_solid` inside the ceiling and snaps cleanly to Z=0.0.
        let roofed_world = CollisionWorld::new(vec![
            synth_box([-500.0, -500.0, -40.0], [500.0, 500.0, 0.0], 20),
            synth_box([-500.0, -500.0, 140.0], [500.0, 500.0, 180.0], 21),
        ]);
        let sim_roofed = PlayWorld::new(
            roofed_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_roofed = sim_roofed.snap_story_actor_feet_z([0.0, 0.0, 4.0]);
        assert!(
            z_roofed.abs() < 1.0,
            "expected roofed snap to clear ceiling at Z=140 and land on Z=0.0, got {z_roofed}"
        );

        // 5. Load-time perched-den grounding: an already-grounded anchor at Z=0 under a +140..180
        //    overhang must stay at Z=0.0 (never ratchet up onto the roof), while a perched den at
        //    Z=260 above an open floor at Z=0 snaps down cleanly to Z=0.0.
        let z_already_grounded = sim_roofed.snap_perched_den_to_floor([0.0, 0.0, 0.0]);
        assert!(
            z_already_grounded.abs() < 1.0,
            "already-grounded anchor under roof must stay at Z=0.0, got {z_already_grounded}"
        );
        let open_world = CollisionWorld::new(vec![synth_box(
            [-500.0, -500.0, -40.0],
            [500.0, 500.0, 0.0],
            22,
        )]);
        let sim_open = PlayWorld::new(
            open_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_perched = sim_open.snap_perched_den_to_floor([0.0, 0.0, 260.0]);
        assert!(
            z_perched.abs() < 1.0,
            "perched den at Z=260 must snap down onto open floor at Z=0.0, got {z_perched}"
        );
    }

    #[test]
    fn real_parity_glacial_unarmed_start_ignores_fire_ads_reload_and_equips_on_locker_loot() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_GOT_FIRST_GUN, INTERACTABLE_PISTOL_CABINET,
            STARTER_PISTOL_BALANCE_PATH,
        };
        use crate::loadout::{CampaignStartProfile, GestaltParts, LoadoutSlot, PlayLoadout};
        use crate::weapon::WeaponStats;

        let mut starter_stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(5000.0));
        starter_stats.clip_size = Some(12);
        starter_stats.initial_clip = Some(12);
        starter_stats.reload_time = Some(1.5);
        let mut pre_rolled = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            starter_stats,
            GestaltParts::default(),
        );
        pre_rolled.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

        let syn_cab = [420.0, 0.0, 20.0];
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([480.0, 80.0, 0.0]),
            pistol_cabinet: Some(syn_cab),
            power_switch: Some([620.0, -120.0, 44.0]),
            knuckle_dragger: Some([1400.0, 40.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };

        let profile = CampaignStartProfile::for_map("Glacial_P");
        assert!(profile.starts_unarmed);
        assert_eq!(profile.max_health, 90.0);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::clone(&stats),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled.clone()))
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&profile);

        assert!(sim.is_unarmed(), "fresh Glacial_P must start unarmed");
        assert_eq!(sim.host_health(), 90.0);

        let dt = Duration::from_micros(16_667);
        // Step 1: Fire, ADS, and Reload inputs are cleanly ignored while unarmed; melee still works.
        let unarmed_play = PlayInput {
            fire: true,
            ..PlayInput::default()
        };
        let unarmed_actions = PlayActions {
            ads_held: Some(true),
            reload: true,
            melee: true,
            ..PlayActions::default()
        };
        let s1 = sim
            .step(
                &[
                    HostCommand::Play(unarmed_play),
                    HostCommand::PlayActions(unarmed_actions),
                ],
                dt,
            )
            .expect("unarmed step");
        assert!(sim.is_unarmed());
        assert_eq!(s1.active_weapon_slot, None);
        assert!(!sim.ads_held(), "ADS must stay suppressed while unarmed");
        assert!(
            stats.borrow().shots.is_empty(),
            "firing while unarmed must emit zero shots"
        );
        assert!(
            !matches!(s1.arms_action, Some(ArmsAction::Fire | ArmsAction::Reload)),
            "unarmed step must not emit Fire/Reload arms action: {:?}",
            s1.arms_action
        );
        assert!(
            sim.melee_state.swing_t > 0.0,
            "melee (V) must remain available while unarmed (swing_t={})",
            sim.melee_state.swing_t
        );
        assert_eq!(
            sim.early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_PISTOL_CABINET)
                .unwrap()
                .position_uu,
            syn_cab,
            "pistol cabinet must be anchored to synthetic cooked anchor"
        );

        // Step 2: Walk to the anchored pistol cabinet and interact [E] twice (2-step BL2 flow:
        // Step 1 opens cabinet doors; Step 2 equips pre-rolled starter pistol, bumps
        // loadout_revision, sets active_weapon_slot = Some(0), and emits ArmsAction::Equip).
        sim.mover.location = [f64::from(syn_cab[0]) - 60.0, f64::from(syn_cab[1]), 78.0];
        sim.mover.view = Rotator::new(0, 0, 0);
        let rev_before = sim.loadout_revision();
        let loot_actions = PlayActions {
            interact: true,
            ..PlayActions::default()
        };
        let _s2_open = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(loot_actions),
                ],
                dt,
            )
            .expect("open pistol cabinet doors step 1");
        let s2 = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(loot_actions),
                ],
                dt,
            )
            .expect("loot pistol cabinet step 2");
        assert!(!sim.is_unarmed(), "looting pistol cabinet must exit unarmed state");
        assert_eq!(s2.active_weapon_slot, Some(0));
        assert_eq!(s2.arms_action, Some(ArmsAction::Equip));
        assert!(
            sim.loadout_revision() > rev_before,
            "loadout_revision must bump on pistol cabinet equip"
        );
        let synced = s2
            .loadout_slots_sync
            .as_ref()
            .expect("loadout_slots_sync must carry newly equipped starter pistol");
        assert_eq!(synced.len(), 1);
        assert_eq!(
            synced[0].balance_path.as_deref(),
            Some(STARTER_PISTOL_BALANCE_PATH)
        );
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN)
        );

        // Step 3: Continuing a Glacial_P save that ALREADY has FLAG_GOT_FIRST_GUN equips starter pistol
        // automatically instead of leaving the player unarmed.
        let mut resumed_save = CampaignSaveState::new_game_opening();
        resumed_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        let resumed = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled))
        .with_campaign_save(resumed_save);
        assert!(
            !resumed.is_unarmed(),
            "save with FLAG_GOT_FIRST_GUN must restore armed starter pistol"
        );
    }

    #[test]
    fn subtitle_queue_plays_fifo_and_gunfire_smashes_open_space_pile_without_campaign() {
        let mut ws = WeaponStats::new(40.0, 0.15, Some(1.0), Some(4200.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.2);
        let slot = LoadoutSlot::new(
            "Synthetic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let piles = LootContainerRegistry::from_placements(vec![crate::interact::LootContainerPlacement {
            object_path: "Test.BullymongPile_OpenAir".into(),
            kind: LootContainerKind::TrashPile,
            pos: [400.0, 0.0, 0.0],
            yaw_rad: 0.0,
        }]);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            // Aim slightly down (~-10 deg) so the open-air shot ray passes directly through the pile at X=400, Z=24
            // while continuing past it to the distant floor/max-range impact point.
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(-1800, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]))
        .with_loot_containers(piles);

        // Enqueue two subtitles back-to-back and verify FIFO handoff.
        sim.enqueue_dialog_subtitle("Speaker A", "First synthetic line", 0.5);
        sim.enqueue_dialog_subtitle("Speaker B", "Second synthetic line", 1.0);
        assert_eq!(
            sim.dialog_subtitle
                .as_ref()
                .map(|sub| (sub.speaker.as_str(), sub.line.as_str())),
            Some(("Speaker A", "First synthetic line"))
        );
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        for _ in 0..40 {
            let _ = sim.step(&[HostCommand::Play(PlayInput::default())], dt);
        }
        assert_eq!(
            sim.dialog_subtitle
                .as_ref()
                .map(|sub| (sub.speaker.as_str(), sub.line.as_str())),
            Some(("Speaker B", "Second synthetic line"))
        );

        // Flood queue with 40 lines -> active stays intact and queue stays strictly bounded at 32
        // retaining the newest 32 lines in exact FIFO order (oldest evicted).
        for i in 0..40usize {
            sim.enqueue_dialog_subtitle("Burst", format!("Burst line {i}"), 1.0);
        }
        assert_eq!(sim.dialog_subtitle_queue.len(), 32);
        assert_eq!(
            sim.dialog_subtitle_queue.front().map(|(_, ln, _)| ln.as_str()),
            Some("Burst line 8")
        );
        assert_eq!(
            sim.dialog_subtitle_queue.back().map(|(_, ln, _)| ln.as_str()),
            Some("Burst line 39")
        );
        // Map rebuild clears both active and queued headless subtitles cleanly.
        sim.rebuild_early_campaign_for_current_map();
        assert!(sim.dialog_subtitle.is_none());
        assert!(sim.dialog_subtitle_queue.is_empty());

        // Fire straight ahead in open space (shot.end_point lands ~4200 uu away, far behind the pile at X=400).
        let fire = PlayInput { fire: true, ..PlayInput::default() };
        let snap = sim
            .step(&[HostCommand::Play(fire)], dt)
            .expect("fire step");
        let pile = sim.loot_containers.containers().first().expect("pile");
        assert!(
            !pile.is_closed(),
            "gunfire along ray segment must smash pile even without early_campaign"
        );
        assert!(
            snap.story_world_sfx_events
                .iter()
                .any(|e| e.event_name == "Ak_Play_Obj_BullyMong_Pile_Open"),
            "smashing pile must emit Ak_Play_Obj_BullyMong_Pile_Open"
        );
    }

    #[test]
    fn weapon_fire_triggers_damped_camera_recoil_that_recovers_to_zero_without_mutating_mover_view() {
        let mut ws = WeaponStats::new(20.0, 0.25, Some(1.0), Some(4500.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.2);
        let slot = LoadoutSlot::new(
            "Synthetic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let initial_rot = Rotator::new(120, 4096, 0);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], initial_rot),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]));

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0));

        // Shot 1 (hip-fire): triggers positive upward pitch kick and positive first-shot yaw micro-kick
        // on Snapshot::view without mutating mover.view.
        let s_fire1 = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("shot 1");
        let (p1, y1) = sim.camera_recoil_rad();
        assert!(p1 > 0.005, "pistol shot must apply upward pitch kick, got {p1}");
        assert!(y1 > 0.0, "first shot must apply deterministic +yaw micro-kick, got {y1}");
        assert_eq!(sim.mover.view, initial_rot, "camera recoil must never mutate mover.view");
        let v1 = s_fire1.view.expect("view pose");
        assert!(
            v1.rotation.pitch > initial_rot.pitch,
            "Snapshot view pitch ({}) must kick above mover.view.pitch ({})",
            v1.rotation.pitch,
            initial_rot.pitch
        );

        // Idle frames smoothly decay recoil pitch and yaw back to exact zero (~0.7 s at 14/s).
        let mut last_snap = s_fire1;
        for _ in 0..50 {
            last_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("recover step");
        }
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0), "recoil must smoothly recover to zero");
        assert_eq!(
            last_snap.view.expect("recovered view").rotation,
            initial_rot,
            "recovered Snapshot view must match mover.view exactly"
        );

        // Shot 2: deterministic alternating horizontal yaw micro-kick flips sign (-yaw).
        let _ = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("shot 2");
        let (p2, y2) = sim.camera_recoil_rad();
        assert!(p2 > 0.005);
        assert!(y2 < 0.0, "second shot must alternate to -yaw micro-kick, got {y2}");
        assert_eq!(sim.mover.view, initial_rot);

        // Recover, engage ADS until blended in, then fire -> ADS recoil multiplier scales kick down.
        for _ in 0..50 {
            let _ = sim
                .step(
                    &[
                        HostCommand::Play(PlayInput::default()),
                        HostCommand::PlayActions(PlayActions {
                            ads_held: Some(true),
                            ..PlayActions::default()
                        }),
                    ],
                    dt,
                )
                .expect("ads settle");
        }
        assert!(sim.ads_state.recoil_multiplier() < 1.0);
        let _ = sim
            .step(
                &[
                    HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() }),
                    HostCommand::PlayActions(PlayActions {
                        ads_held: Some(true),
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("ads shot");
        let (p_ads, _) = sim.camera_recoil_rad();
        assert!(
            p_ads > 0.0 && p_ads < p1,
            "ADS pitch kick ({p_ads}) must be strictly smaller than hip pitch kick ({p1})"
        );
    }

    #[test]
    fn cabinet_perched_starter_pistol_and_snapshot_waypoint_world_uu_lifecycle() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_GOT_FIRST_GUN, STARTER_PISTOL_BALANCE_PATH,
        };
        use crate::loadout::{CampaignStartProfile, GestaltParts};

        let mut starter_stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(5000.0));
        starter_stats.clip_size = Some(12);
        starter_stats.initial_clip = Some(12);
        starter_stats.reload_time = Some(1.5);
        let mut pre_rolled = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            starter_stats,
            GestaltParts::default(),
        );
        pre_rolled.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

        let syn_cab = [420.0_f32, 0.0, 20.0];
        let syn_sock_pos = [432.5_f32, 11.25, 68.5];
        let syn_sock_rot = Rotator::new(4096, -2048, 0);
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([480.0, 80.0, 0.0]),
            pistol_cabinet: Some(syn_cab),
            power_switch: Some([620.0, -120.0, 44.0]),
            knuckle_dragger: Some([1400.0, 40.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let profile = CampaignStartProfile::for_map("Glacial_P");
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled.clone()))
        .with_cooked_chapter1_anchors(anchors.clone())
        .with_cabinet_item1_socket(syn_sock_pos, syn_sock_rot)
        .with_campaign_start_profile(&profile);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let s0 = sim
            .step(&[HostCommand::Play(PlayInput::default())], dt)
            .expect("initial step");

        // 1. Perched 3D starter pistol spawns stationary at the cooked Item1 socket world transform,
        //    with beam and aim gated while doors remain closed.
        let pid = sim
            .cabinet_perched_pistol_id()
            .expect("perched starter pistol spawned inside cabinet");
        let perched = sim
            .loot()
            .pickups()
            .iter()
            .find(|p| p.id == pid)
            .expect("perched pickup in loot");
        assert!(perched.perched);
        assert!(!perched.is_airborne());
        assert_eq!(perched.position, syn_sock_pos);
        assert!(perched.suppress_beam);
        assert!(perched.non_interactive);
        assert!(s0.loot_beams.is_empty(), "closed cabinet must not leak a vertical loot beam");

        // 2. Waypoint helpers forward early_campaign's active_objective_waypoint() cleanly.
        let expected_wp = sim
            .early_campaign()
            .and_then(|ec| ec.active_objective_waypoint())
            .map(|(pos, _)| pos);
        assert!(expected_wp.is_some(), "active Chapter 1 objective must have a waypoint");
        assert_eq!(sim.active_waypoint_world_uu(), expected_wp);
        assert_eq!(snapshot_waypoint_world_uu(&s0), expected_wp);

        // 3. Two-step [E] interact at the pistol cabinet: Step 1 opens doors, Step 2 equips
        //    the starter pistol and clears the perched cabinet pickup cleanly.
        sim.mover.location = [f64::from(syn_cab[0]) - 60.0, f64::from(syn_cab[1]), 78.0];
        sim.mover.view = Rotator::new(0, 0, 0);
        let _s1_open = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("open cabinet step 1");
        let s1 = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("loot cabinet step 2");
        assert!(!sim.is_unarmed());
        assert_eq!(s1.active_weapon_slot, Some(0));
        assert_eq!(s1.arms_action, Some(ArmsAction::Equip));
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN)
        );
        assert_eq!(
            sim.cabinet_perched_pistol_id(),
            None,
            "perched starter pistol must clear once player equips it"
        );
        assert!(
            sim.loot().pickups().iter().all(|p| p.id != pid),
            "perched pickup must be removed from LootWorldState on equip"
        );

        // 4. Without a cooked socket table, fallback perches at cabinet anchor + [0, 0, 48].
        let mut fallback_sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled))
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&profile);
        let _ = fallback_sim
            .step(&[HostCommand::Play(PlayInput::default())], dt)
            .expect("fallback step");
        let fb_pid = fallback_sim
            .cabinet_perched_pistol_id()
            .expect("fallback perched pistol");
        let fb_pickup = fallback_sim
            .loot()
            .pickups()
            .iter()
            .find(|p| p.id == fb_pid)
            .expect("fallback pickup");
        assert_eq!(fb_pickup.position, [syn_cab[0], syn_cab[1], syn_cab[2] + 48.0]);
    }

    #[test]
    fn playworld_wires_cooked_pistol_kick_and_viewmodel_sway_into_view_and_feel_offset() {
        let mut ws = WeaponStats::new(15.0, 0.20, Some(1.0), Some(4500.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.4);
        let slot = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let initial_rot = Rotator::new(0, 0, 0);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], initial_rot),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]));

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));

        // 1. Verify cooked Pistol KickData on WeaponFeel & Gun, and pure view offset on PlayWorld::view.
        assert_eq!(*sim.weapon_feel().kick_data(), crate::weapon::COOKED_PISTOL_KICK_DATA);
        let s_fire = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("pistol fire");
        assert!(sim.weapon_feel().view_kick().current_pitch > 0.0);
        assert_eq!(sim.mover.view, initial_rot);
        let fired_view = s_fire.view.expect("view pose");
        assert!(fired_view.rotation.pitch > initial_rot.pitch);

        // Settle cleanly back to 0 kick & original aim.
        let mut settled = s_fire;
        for _ in 0..50 {
            settled = sim.step(&[HostCommand::Play(PlayInput::default())], dt).expect("settle");
        }
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0));
        assert_eq!(settled.view.expect("settled view").rotation, initial_rot);

        // 2. Verify ViewModelSway clamps to 256 ru and drives Snapshot::weapon_feel_offset when turning.
        assert!(sim.viewmodel_sway().is_at_rest());
        let turn_snap = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    yaw: 4096,
                    pitch: 2048,
                    ..PlayInput::default()
                })],
                dt,
            )
            .expect("turn step");
        assert!(!sim.viewmodel_sway().is_at_rest());
        let (sway_pos, sway_rot) = turn_snap.weapon_feel_offset;
        assert!(sway_pos[1].abs() > 0.0 || sway_rot[1].abs() > 0.0);
        let max_lead_rad = crate::viewmodel::VIEW_MODEL_MAX_LEAD_RAD;
        assert!(sway_rot[0].abs() <= max_lead_rad + 1e-5);
        assert!(sway_rot[1].abs() <= max_lead_rad + 1e-5);
    }

    #[test]
    fn w3_integration_zone_music_shelf_dedup_black_market_and_respawn_exits() {
        use crate::ai::{WorldEnemyKind, WorldEnemySpawnPoint, WorldEncounterDirector};
        use crate::fast_travel_station::{
            FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
        };
        use crate::vendors::VendorMachine;
        use ow_mission::vendors::ShopKind;

        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::default());
        let stats = Rc::new(RefCell::new(PlayStats::default()));

        // 1. SouthernShelf_P zone music resolves to SouthernShelf (not Glacial) and dedups story spawns.
        let mut shelf_sim =
            PlayWorld::new(CollisionWorld::new(Vec::new()), mover.clone(), None, Rc::clone(&stats))
                .with_map_name("SouthernShelf_P");
        assert_eq!(shelf_sim.compute_zone_music_track(), ZoneMusicTrack::SouthernShelf);

        let shelf_spawns = vec![
            WorldEnemySpawnPoint {
                id: "Shelf_Boss_Flynt".to_string(),
                level_name: "SouthernShelf_Combat".to_string(),
                location: [500.0, 0.0, 80.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::BossCaptainFlynt,
                is_boss: true,
                den_radius_uu: 300.0,
                max_active: 1,
                respawn_delay_sec: 999.0,
                blueprint: None,
            },
            WorldEnemySpawnPoint {
                id: "Shelf_Mid_BanditCamp".to_string(),
                level_name: "SouthernShelf_Combat".to_string(),
                location: [900.0, 0.0, 80.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::MarauderRanged,
                is_boss: false,
                den_radius_uu: 300.0,
                max_active: 2,
                respawn_delay_sec: 30.0,
                blueprint: None,
            },
        ];
        shelf_sim = shelf_sim.with_world_encounters(WorldEncounterDirector::new(shelf_spawns, 42));
        // Unified Phase 3 architecture: SouthernShelf_P keeps ALL spawns in ONE WorldEncounterDirector
        // and gates Captain Flynt via `set_encounter_enabled` instead of deleting dens!
        let remaining_ids: Vec<&str> = shelf_sim
            .world_encounters
            .as_ref()
            .unwrap()
            .spawns()
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert!(
            remaining_ids.contains(&"Shelf_Boss_Flynt"),
            "Captain Flynt den must stay unified in WorldEncounterDirector: {remaining_ids:?}"
        );
        assert!(
            remaining_ids.contains(&"Shelf_Mid_BanditCamp"),
            "Non-story bandit camp must remain active: {remaining_ids:?}"
        );

        // 2. FastTravelStationsState populates HostPlayDownRuntime round-robin respawn exit points.
        let station = PlacedTravelStation {
            level: "Synthetic".to_string(),
            path: "Synthetic.FastTravelStation_0".to_string(),
            kind: TravelStationKind::FastTravel,
            travel_definition: None,
            teleport_dest_path: None,
            location: [0.0, 0.0, 0.0],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
            world_affine: Affine::IDENTITY,
            world_aabb: crate::sanctuary_pillar::Aabb {
                min: [-50.0, -50.0, 0.0],
                max: [50.0, 50.0, 120.0],
            },
            can_resurrect: true,
            touch_radius: None,
            touch_height: None,
            exit_points: vec![
                StationExitPoint::new("Exit_0", [100.0, 0.0, 80.0], Rotator::default()),
                StationExitPoint::new("Exit_1", [200.0, 0.0, 80.0], Rotator::new(0, 16384, 0)),
            ],
        };
        let ft_state = FastTravelStationsState::from_stations(vec![station]);
        let mut sanc_sim = PlayWorld::new(CollisionWorld::new(Vec::new()), mover, None, stats)
            .with_map_name("Sanctuary_P")
            .with_fast_travel_stations(ft_state)
            .with_eridium(12);
        assert_eq!(sanc_sim.host_down.respawn_exit_points().len(), 2);
        assert_eq!(sanc_sim.host_down.next_respawn_exit_index(), 1);

        // 3. Crazy Earl's Black Market uses the 9-row Eridium SDU catalog and upgrades backpack capacity.
        let bm_machine = VendorMachine {
            id: "Synthetic_BlackMarket".to_string(),
            point: "Synthetic_BlackMarket_Point".to_string(),
            kind: ShopKind::BlackMarket,
            display_name: "Crazy Earl's Black Market".to_string(),
            location: [100.0, 0.0, 80.0],
            rotation: Rotator::default(),
            world_min: [60.0, -40.0, 0.0],
            world_max: [140.0, 40.0, 160.0],
            stock: Vec::new(),
            restock_count: 0,
        };
        sanc_sim = sanc_sim.with_vendors(VendorsState::from_machines(
            vec![bm_machine],
            20.0,
            8,
            Vec::new(),
        ));
        let mut cues = Vec::new();
        sanc_sim.open_nearest_vendor(&mut cues);
        assert!(sanc_sim.is_open_vendor_black_market());
        assert_eq!(sanc_sim.black_market().rows.len(), 9);
        let cap_before = sanc_sim.inventory.capacity();
        let eridium_before = sanc_sim.player_eridium();
        let mut arms_action = None;
        sanc_sim.confirm_open_vendor(&mut cues, &mut arms_action);
        assert!(sanc_sim.player_eridium() < eridium_before);
        assert!(sanc_sim.inventory.capacity() > cap_before);
        assert!(cues.contains(&WorldAudioCue::VendorBuy));
    }

    #[test]
    fn w6_4_light_bullet_hits_and_kills_early_campaign_boss_at_800_uu() {
        use crate::early_campaign::{
            CookedChapter1Anchors, EarlyCampaignController, FLAG_EYE_RIP_COMPLETED,
            FLAG_GLACIAL_GATE_UNLOCKED,
        };
        use crate::weapon_firing_data::WeaponFireKind;
        use ow_save::campaign::{FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED};

        let mut ws = WeaponStats::new(700.0, 0.04, Some(1.0), Some(6000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.4);
        ws.spread_degrees = 0.0;
        ws.firing_profile.fire_kind = WeaponFireKind::LightBullet;
        ws.firing_profile.speed_uu_s = 21_500.0;
        let slot = LoadoutSlot::new(
            "Test LightBullet Pistol",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );

        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        let anchors = CookedChapter1Anchors {
            knuckle_dragger: Some([800.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let ec = EarlyCampaignController::for_map(
            "Glacial_P",
            [0.0, 0.0, 0.0],
            save,
            LevelTravelPortalSet::default(),
        )
        .with_cooked_chapter1_anchors(anchors);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::clone(&stats),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(vec![slot]));
        sim.early_campaign = Some(ec);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Step past initial boss-intro freeze so Knuckle Dragger is live & combat-active inside
        // the ONE unified `WorldEncounterDirector`.
        for _ in 0..320 {
            let _ = sim.step(&[HostCommand::Play(PlayInput::default())], dt).expect("warmup");
            let kd_ready = sim
                .world_encounters()
                .is_some_and(|d| d.enemies_matching_boss_id("knuckle_dragger").iter().any(|e| e.is_alive()));
            if kd_ready && !sim.is_boss_intro_freeze_active() {
                break;
            }
        }
        assert!(
            !sim.is_boss_intro_freeze_active(),
            "boss intro freeze must finish before firing"
        );
        assert!(
            sim.last_early_campaign_actors.iter().all(|a| !a.hostile),
            "early_campaign must emit zero duplicate hostile actors when unified with WorldEncounterDirector"
        );
        // Position player exactly 800 uu in front of Knuckle Dragger aiming straight at his torso.
        let kd_inst = sim
            .world_encounters()
            .unwrap()
            .enemies_matching_boss_id("knuckle_dragger")
            .into_iter()
            .find(|e| e.is_alive())
            .expect("live hostile Knuckle Dragger in WorldEncounterDirector")
            .clone();
        let kd_id = kd_inst.entity_id;
        let hp_before = kd_inst.hp;
        assert!(hp_before > 0.0, "Knuckle Dragger must start with positive HP");
        sim.mover.location = [
            kd_inst.location[0] - 800.0,
            kd_inst.location[1],
            kd_inst.location[2],
        ];
        sim.mover.view = Rotator::new(0, 0, 0);
        sim.sync_world_encounters_snapshots_and_registry();

        let kd_target_name = combat::world_enemy_target_name(kd_id);
        let kd_obj = sim
            .target_registry
            .find_by_name(&kd_target_name)
            .expect("Knuckle Dragger must be registered in target_registry");
        assert!(
            sim.target_registry
                .collect_pawn_targets()
                .iter()
                .any(|pt| pt.pawn == kd_obj),
            "Knuckle Dragger must be present in pawn_targets for LightBullet sweeps"
        );

        // Fire first LightBullet shot: must NOT emit a fake 75 uu ShotVfxEvent stub!
        let fire_snap = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    fire: true,
                    ..PlayInput::default()
                })],
                dt,
            )
            .expect("fire shot 1");
        assert!(
            fire_snap.shot_vfx.is_empty(),
            "LightBullet must not emit a fake 75 uu ShotVfxEvent tracer stub"
        );

        // Step for ~0.067 s (4 ticks at 60 Hz; 21,500 uu/s travels ~1,433 uu > 800 uu) and confirm hit.
        let mut saw_floating_dmg = !fire_snap.floating_damage.is_empty();
        for _ in 0..4 {
            let s = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("bullet flight");
            if !s.floating_damage.is_empty() {
                saw_floating_dmg = true;
            }
        }
        let hp_after_shot_1 = sim
            .world_encounters()
            .and_then(|d| d.enemy(kd_id))
            .map_or(0.0, |e| e.hp);
        assert!(
            hp_after_shot_1 < hp_before,
            "LightBullet at 800 uu must hit and reduce Knuckle Dragger HP (before={hp_before:?}, after={hp_after_shot_1:?})"
        );
        assert!(
            saw_floating_dmg,
            "LightBullet hit on Knuckle Dragger must emit floating damage numbers"
        );
        assert!(
            sim.projectile_damage_log
                .iter()
                .any(|ev| ev.target_name == kd_target_name && ev.damage > 0.0),
            "projectile_damage_log must record direct hit on Knuckle Dragger"
        );

        // Keep firing within 0.15 s total (9 ticks at 60 Hz) until Knuckle Dragger dies.
        for _ in 0..9 {
            let _ = sim
                .step(
                    &[HostCommand::Play(PlayInput {
                        fire: true,
                        ..PlayInput::default()
                    })],
                    dt,
                )
                .expect("follow-up fire");
            let alive = sim
                .world_encounters()
                .and_then(|d| d.enemy(kd_id))
                .is_some_and(|e| e.is_alive());
            if !alive {
                break;
            }
        }
        let kd_after = sim.world_encounters().and_then(|d| d.enemy(kd_id));
        assert!(
            kd_after.is_none_or(|e| !e.is_alive() && e.hp <= 0.0),
            "LightBullet shots must kill Knuckle Dragger within 0.15 s (state={kd_after:?})"
        );
        assert!(
            stats.borrow().combat_kills >= 1,
            "killing Knuckle Dragger with LightBullets must increment combat_kills"
        );
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .is_boss_defeated(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER),
            "killing Knuckle Dragger in WorldEncounterDirector must advance EarlyCampaignController boss defeat"
        );
        assert!(
            !sim.target_registry
                .collect_pawn_targets()
                .iter()
                .any(|pt| pt.pawn == kd_obj),
            "defeated Knuckle Dragger must be removed from live pawn_targets"
        );
    }

    #[test]
    fn w6_4_eye_rip_cutscene_hides_knuckle_dragger_boss_bar_and_target_hitbox() {
        use crate::doors::{Door, DoorLockState, DoorMotion, DoorPhase, DoorsState};
        use crate::early_campaign::{CookedChapter1Anchors, EarlyCampaignController};
        use ow_assets::scene::ExportKey;

        let origin = [0.0_f32, 0.0, 0.0];
        let front_door_pos = [320.0_f32, 0.0, 0.0];
        let shelter_pos = [560.0_f32, 0.0, 0.0];
        let cab_pos = [640.0_f32, 40.0, 0.0];
        let kd_den = [2400.0_f32, 0.0, 0.0];
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some(shelter_pos),
            pistol_cabinet: Some(cab_pos),
            knuckle_dragger: Some(kd_den),
            ..CookedChapter1Anchors::default()
        };
        let min_b = [front_door_pos[0] - 20.0, -60.0, 0.0];
        let max_b = [front_door_pos[0] + 20.0, 60.0, 180.0];
        let front_door = Door {
            key: ExportKey { level: 0, export: 15 },
            path: "Glacial_P.InterpActor_15".to_string(),
            mesh: "BanditDoorVar2Door".to_string(),
            display_name: "BanditDoorVar2Door".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: min_b,
            local_max: max_b,
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 180.0],
            },
            travel_seconds: 0.4,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: Some(15),
            collision_enabled: true,
            world_min: min_b,
            world_max: max_b,
            rest_world_min: min_b,
            rest_world_max: max_b,
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };
        let doors = DoorsState::from_doors(vec![front_door]);

        let mut ec = EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            CampaignSaveState::new_game_opening(),
            LevelTravelPortalSet::default(),
        )
        .with_cooked_chapter1_anchors(anchors);
        ec.skip_opening_cinematic();

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_map_name("Glacial_P");
        sim.doors = doors;
        sim.early_campaign = Some(ec);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Escort Claptrap into the shelter until EyeRipAmbush cutscene becomes active.
        let mut cutscene_snap = None;
        for _ in 0..800 {
            if let Some(ct_pos) = sim
                .early_campaign
                .as_ref()
                .and_then(|c| c.actor_position("claptrap"))
            {
                sim.mover.location = [
                    f64::from(ct_pos[0]) - 120.0,
                    f64::from(ct_pos[1]),
                    f64::from(ct_pos[2]) + 44.0,
                ];
                sim.mover.view = Rotator::new(0, 0, 0);
            }
            let snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("escort step");
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some())
            {
                cutscene_snap = Some(snap);
                break;
            }
        }
        let snap = cutscene_snap.expect("EyeRipAmbush must trigger when Claptrap & player enter shelter");
        assert!(
            sim.early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some()),
            "EyeRipAmbush must remain active on inspection frame"
        );
        assert!(
            sim.last_early_campaign_actors.iter().any(|a| {
                a.id == "eye_rip_knuckle_dragger_prop"
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger
                    && a.anim_role == ow_assets::story_cast::StoryAnimRole::EyeRip
                    && a.suppress_boss_bar
                    && a.matinee_driven
            }),
            "Knuckle Dragger must be staged as non-combat EyeRip cutscene prop"
        );
        assert!(
            !sim.last_early_campaign_actors
                .iter()
                .any(|a| a.id == "knuckle_dragger"),
            "live combat boss knuckle_dragger must remain hidden during EyeRipAmbush"
        );
        assert!(
            snap.hud
                .as_ref()
                .and_then(|h| h.boss_enemy_hud.as_ref())
                .is_none(),
            "boss_enemy_hud (`02 Knuckle Dragger`) must be None during EyeRipAmbush cutscene"
        );
        assert!(
            snap.hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "target_enemy_hud must be None during EyeRipAmbush cutscene"
        );

        let kd_target_name = combat::early_campaign_actor_target_name("knuckle_dragger");
        let pawn_targets = sim.target_registry.collect_pawn_targets();
        let kd_in_pawn_targets = sim
            .target_registry
            .targets
            .iter()
            .filter(|t| t.name == kd_target_name)
            .any(|t| pawn_targets.iter().any(|pt| pt.pawn == t.obj));
        assert!(
            !kd_in_pawn_targets,
            "Knuckle Dragger must be excluded from pawn_targets during EyeRipAmbush cutscene"
        );
    }

    #[test]
    fn w6b_eye_rip_matinee_propagates_director_camera_bypasses_floor_snap_and_suppresses_boss_bar() {
        use crate::early_campaign::{
            CookedChapter1Anchors, CookedEyeRipMatinee, CookedMatineeActorGroup,
            CookedMatineeCameraGroup,
        };
        use crate::world::matinee::track::{
            AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve, DirectorCut, DirectorTrack,
            EventKey, EventTrack, FadeTrack, FloatCurve, FloatKey, Key, Mode, MoveFrame, MoveTrack,
            RotMode, SlomoTrack, VisibilityAction, VisibilityCondition, VisibilityKey,
            VisibilityTrack,
        };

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
        // Synthetic elevated Matinee stage (Z = 320 uu above open_floor_world()'s Z = 0 floor)
        // so any unintended floor-snap immediately flattens Z to 0.0 and gets caught.
        let stage_pos = [560.0_f32, 0.0, 320.0];
        let leap_pos = [420.0_f32, 30.0, 1280.0];
        let cam1_pos = [100.0_f32, 200.0, 900.0];
        let cam2_pos = [300.0_f32, 400.0, 500.0];
        let matinee = CookedEyeRipMatinee {
            interp_length_sec: 12.0,
            director_group_name: "SynthDir".to_string(),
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
                    keys: vec![flt_key(0.0, 0.8), flt_key(0.5, 0.0)],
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
                            keys: vec![vec_key(0.0, cam1_pos)],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(0.0, [0.0, -70.0, -120.0])],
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
                            keys: vec![vec_key(3.5, cam2_pos)],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(3.5, [0.0, 15.0, -45.0])],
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
            ],
            claptrap: CookedMatineeActorGroup {
                group_name: "ClapTrap".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(0.0, stage_pos)],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 30.0])],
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
                            vec_key(11.1, leap_pos),
                        ],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![
                            vec_key(0.0, [0.0, 0.0, 30.0]),
                            vec_key(10.5, [0.0, 0.0, 30.0]),
                            vec_key(11.1, [0.0, 0.0, 30.0]),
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
        };

        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some([1200.0, 0.0, 0.0]),
            knuckle_dragger: Some([3500.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_map_name("Glacial_P")
        .with_cooked_chapter1_anchors(anchors)
        .with_cooked_eye_rip_matinee(matinee);
        sim.rebuild_early_campaign_for_current_map();
        sim.early_campaign
            .as_mut()
            .expect("early_campaign")
            .skip_opening_cinematic();

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let mut first_cutscene_snap = None;
        for _ in 0..800 {
            if let Some(ct_pos) = sim
                .early_campaign
                .as_ref()
                .and_then(|c| c.actor_position("claptrap"))
            {
                sim.mover.location = [
                    f64::from(ct_pos[0]) - 80.0,
                    f64::from(ct_pos[1]),
                    f64::from(ct_pos[2]) + 44.0,
                ];
            }
            let snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("escort step");
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some())
            {
                first_cutscene_snap = Some(snap);
                break;
            }
        }
        let snap0 = first_cutscene_snap.expect("EyeRipAmbush must trigger");
        let cam0 = snap0
            .matinee_director_camera
            .as_ref()
            .expect("Snapshot::matinee_director_camera must populate on EyeRipAmbush");
        assert_eq!(cam0.camera_group, "Camera");
        assert_eq!(cam0.location, cam1_pos);
        assert_eq!(cam0.fov_angle_deg, Some(70.0));
        assert!(
            cam0.fade_alpha.is_some_and(|a| a.is_finite() && a > 0.0),
            "expected active fade_alpha at cutscene start, got {:?}",
            cam0.fade_alpha
        );
        let ct_draw = snap0
            .story_actors
            .iter()
            .find(|a| a.id == "claptrap")
            .expect("matinee claptrap draw instance");
        assert!(ct_draw.matinee_driven, "claptrap draw must be matinee_driven");
        assert!(
            (ct_draw.feet_pos_uu[2] - stage_pos[2]).abs() < 1e-3,
            "matinee_driven claptrap must bypass floor-snap (expected {:?}, got {:?})",
            stage_pos[2],
            ct_draw.feet_pos_uu[2]
        );
        assert_eq!(ct_draw.effective_ground_offset_z_uu(-42.0), 0.0);
        let kd_draw = snap0
            .story_actors
            .iter()
            .find(|a| a.id == "eye_rip_knuckle_dragger_prop")
            .expect("matinee knuckle dragger prop draw instance");
        assert!(kd_draw.matinee_driven, "kd prop draw must be matinee_driven");
        assert!(
            (kd_draw.feet_pos_uu[2] - stage_pos[2]).abs() < 1e-3,
            "matinee_driven kd prop must bypass floor-snap (expected {:?}, got {:?})",
            stage_pos[2],
            kd_draw.feet_pos_uu[2]
        );

        // Advance through Camera2 cut and the t = 10.5..11.1 s roof-leap trajectory, then to completion.
        let mut saw_cam2 = false;
        let mut saw_roof_leap_verbatim = false;
        let mut cleared_after_end = false;
        for _ in 0..850 {
            let s = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("cutscene tick");
            if let Some(cam) = s.matinee_director_camera.as_ref() {
                if cam.camera_group == "Camera2" {
                    saw_cam2 = true;
                    assert_eq!(cam.location, cam2_pos);
                    assert_eq!(cam.fov_angle_deg, Some(50.0));
                }
            }
            if let Some(kd) = s
                .story_actors
                .iter()
                .find(|a| a.id == "eye_rip_knuckle_dragger_prop")
                && kd.feet_pos_uu[2] > 1000.0
            {
                assert!(kd.matinee_driven);
                saw_roof_leap_verbatim = true;
            }
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_none())
            {
                assert!(
                    s.matinee_director_camera.is_none(),
                    "matinee_director_camera must clear once EyeRipAmbush completes"
                );
                cleared_after_end = true;
                break;
            }
        }
        assert!(saw_cam2, "must transition to Camera2 director cut");
        assert!(
            saw_roof_leap_verbatim,
            "matinee_driven KD prop must preserve Z > 1000 uu roof leap without floor-snapping"
        );
        assert!(
            cleared_after_end,
            "EyeRipAmbush must complete and clear Snapshot::matinee_director_camera"
        );

        // Defense-in-depth check: even outside an active EyeRip cutscene, an actor with
        // `suppress_boss_bar: true` must never surface in `boss_enemy_hud`.
        sim.last_early_campaign_actors.push(EarlyCampaignActorPose {
            id: "suppressed_boss_synth".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            display_name: "Suppressed Boss".to_string(),
            feet_pos_uu: [200.0, 0.0, 0.0],
            yaw_rad: 0.0,
            anim_role: ow_assets::story_cast::StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            hostile: true,
            is_boss: true,
            level: 2,
            health: 100.0,
            max_health: 100.0,
            shield: 0.0,
            max_shield: 0.0,
            alive: true,
            mission_giver_marker: None,
            matinee_driven: false,
            suppress_boss_bar: true,
        });
        let view = ViewPose {
            eye: [0.0, 0.0, 120.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let (_, boss_hud) = sim.select_early_campaign_enemy_hud_bars(view);
        assert!(
            boss_hud.is_none(),
            "suppress_boss_bar actor must be excluded from boss_enemy_hud, got {boss_hud:?}"
        );
    }

    #[test]
    fn w6b_hyperion_ammo_container_spawns_socket_perched_pickups_and_tracks_open_fraction() {
        use crate::interact::{
            LootContainerKind, LootContainerPlacement, LootContainerRegistry,
        };

        let container_pos = [220.0_f32, 0.0, 0.0];
        let reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.HyperionAmmo_AlwaysHealth_0".to_string(),
            kind: LootContainerKind::AmmoCrate,
            pos: container_pos,
            yaw_rad: 0.25,
        }]);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_loot_containers(reg)
        .with_container_socket_poses(crate::loot_meshes::ContainerSocketPoseTable::new());

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Press [E] while looking directly at the HyperionAmmo crate.
        let open_snap = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("open HyperionAmmo crate");

        assert_eq!(
            sim.loot.pickups().len(),
            6,
            "HyperionAmmo_AlwaysHealth must spawn 6 perched socket pickups"
        );
        assert_eq!(
            open_snap.loot_pickups_3d.len(),
            6,
            "all 6 perched pickups must emit LootPickup3dVisual entries"
        );
        for p in sim.loot.pickups() {
            assert!(p.perched, "container drop must be perched");
            assert!(
                matches!(p.container_socket, Some((1, _))),
                "perched pickup must stay bound to container id 1 socket, got {:?}",
                p.container_socket
            );
            assert!(
                p.suppress_beam && p.non_interactive,
                "perched pickup must suppress beam and prompt at open_fraction=0.0"
            );
        }

        // Advance ~0.40 s (24 ticks at 60 Hz; open_fraction ~= 0.40 / 1.6333 ~= 0.245 < 0.45).
        let mut mid_snap = open_snap;
        for _ in 0..24 {
            mid_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("early open tick");
        }
        let frac_early = mid_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            frac_early > 0.15 && frac_early < crate::loot::PERCHED_CONTAINER_REVEAL_FRACTION,
            "expected early linear open fraction in (0.15, 0.45), got {frac_early:?}"
        );
        assert!(
            sim.loot
                .pickups()
                .iter()
                .all(|p| p.suppress_beam && p.non_interactive),
            "perched pickups must stay non-interactive & beam-suppressed below 0.45"
        );

        // Advance another ~0.50 s (30 ticks -> total ~0.90 s; open_fraction ~= 0.55 >= 0.45).
        for _ in 0..30 {
            mid_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("reveal open tick");
        }
        let frac_reveal = mid_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            frac_reveal >= crate::loot::PERCHED_CONTAINER_REVEAL_FRACTION && frac_reveal < 1.0,
            "expected reveal open fraction in [0.45, 1.0), got {frac_reveal:?}"
        );
        assert!(
            sim.loot
                .pickups()
                .iter()
                .all(|p| !p.suppress_beam && !p.non_interactive),
            "perched pickups must become interactive with beams once open_fraction >= 0.45"
        );

        // Advance past full 1.6333 s open duration (60 more ticks -> total ~1.90 s; open_fraction == 1.0).
        let mut end_snap = mid_snap;
        for _ in 0..60 {
            end_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("fully open tick");
        }
        let frac_done = end_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            (frac_done - 1.0).abs() < 1e-4,
            "container must finish at linear open_fraction 1.0, got {frac_done:?}"
        );
        assert_eq!(end_snap.loot_pickups_3d.len(), 6);
        // Verify all 6 perched pickups rest cleanly spread above the unfolded trays (Z >= base + 50 uu).
        let positions: Vec<[f32; 3]> = end_snap.loot_pickups_3d.iter().map(|v| v.position).collect();
        for pos in &positions {
            assert!(
                pos[2] >= container_pos[2] + 50.0,
                "perched pickup must rest above open tray (Z >= 50 uu), got {pos:?}"
            );
        }
        let mut min_pair = f64::INFINITY;
        let mut max_pair = 0.0_f64;
        for i in 0..positions.len() {
            for j in (i + 1)..positions.len() {
                let dx = f64::from(positions[i][0]) - f64::from(positions[j][0]);
                let dy = f64::from(positions[i][1]) - f64::from(positions[j][1]);
                let dz = f64::from(positions[i][2]) - f64::from(positions[j][2]);
                let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if d < min_pair {
                    min_pair = d;
                }
                if d > max_pair {
                    max_pair = d;
                }
            }
        }
        assert!(
            min_pair >= 20.0 && max_pair >= 120.0,
            "6 perched HyperionAmmo drops must spread across unfolded trays (min={min_pair:?}, max={max_pair:?})"
        );
    }
}

#[cfg(test)]
mod tests_wave5_p5_19 {
    use super::*;
    use ow_ui::movie::MoviePlayer;
    use crate::angel_vog::VogCaller;
    use crate::audio::cues::PlayAudioBridge;
    use crate::hud_movie::{Bl2HudDriver, Bl2HudState, EchoCallerHudState};
    use crate::movement::collide::Brush;
    use crate::pause_movie::{
        FRONT_END_MENU_MAP_NAME, HostUserOptions, MenuCameraPose, MenuStageLayout,
        MenuStandInSlot, OptionsCategory, OptionsRow,
    };
    use crate::ui::RuffleMoviePlayer;
    use ow_ui::movie::{AsValue, MovieDescriptor};

    fn synth_box(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic cuboid brush")
    }

    fn open_floor_world() -> CollisionWorld {
        CollisionWorld::new(vec![synth_box(
            [-5000.0, -5000.0, -100.0],
            [5000.0, 5000.0, 0.0],
            0,
        )])
    }

    fn build_minimal_p5_19_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct A(Vec<u8>);
        impl A {
            fn op(&mut self, b: u8) {
                self.0.push(b);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                self.push_i32(depth);
                self.push_str(name);
                self.push_i32(2);
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str("createEmptyMovieClip");
                self.op(OP_CALL_METHOD);
                self.op(OP_POP);
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                let mut b = A(Vec::new());
                b.push_str("this");
                b.op(OP_GET_VAR);
                b.push_str(field);
                b.push_str("arg");
                b.op(OP_GET_VAR);
                b.op(OP_SET_MEMBER);
                b.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method);
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&1u16.to_le_bytes());
                p.extend_from_slice(b"arg\0");
                p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(&b.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = A(Vec::new());
        a.create_mc(&[], "p1", 1);
        for clip in [
            "health",
            "shield",
            "bullets",
            "levelClassMod",
            "triggeredSkills",
            "character",
            "grenades",
            "MissionNotifications",
        ] {
            a.init_obj(&["p1"], clip);
        }
        a.init_obj(&["p1"], "crosshairs");
        a.init_obj(&["p1", "crosshairs"], "outer");
        a.init_obj(&["p1", "crosshairs", "outer"], "weapon");
        a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "stopFrame");

        a.init_obj(&["p1"], "minimapEcho");
        a.init_obj(&["p1", "minimapEcho"], "echo");
        a.init_obj(&["p1", "minimapEcho", "echo"], "name");
        a.init_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");

        a.op(OP_END);

        let mut tags = Vec::new();
        tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
        tags.extend_from_slice(&[0u8, 0, 0]);
        tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
        tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
        tags.extend_from_slice(&a.0);
        tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
        tags.extend_from_slice(&0u16.to_le_bytes());

        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&(24u16 << 8).to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&tags);

        let total_len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(total_len as usize);
        out.extend_from_slice(b"FWS");
        out.push(8);
        out.extend_from_slice(&total_len.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn minimal_test_drawer() -> PlayDrawer {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
    }

    #[test]
    fn p5_19_angel_vog_activates_ticks_opacity_suppresses_minimap_echo_and_ends_cleanly() {
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        );
        let mut drawer = minimal_test_drawer();

        // Starts completely idle.
        assert!(!sim.angel_vog_state().is_visible());
        assert_eq!(sim.angel_vog_state().opacity(), 0.0);
        assert_eq!(sim.angel_vog_state().active_caller(), None);

        // Trigger synthetic Angel dialog lasting 1.0 s (well above the 0.5 s fade-in).
        sim.set_dialog_subtitle("Angel", "Synthetic guidance test line.", 1.0);

        // After 15 ticks (0.25 s): active and halfway through the 0.5 s fade-in.
        for _ in 0..15 {
            let snap = sim.step(&[], dt).expect("step");
            drawer.snapshot(&snap);
        }
        assert_eq!(sim.angel_vog_state().active_caller(), Some(VogCaller::Angel));
        assert!(sim.angel_vog_state().desired_visible());
        assert!(
            (sim.angel_vog_state().opacity() - 0.5).abs() < 0.05,
            "expected ~0.5 opacity at 0.25 s, got {:?}",
            sim.angel_vog_state().opacity()
        );
        assert_eq!(drawer.angel_vog_state().active_caller(), Some(VogCaller::Angel));
        assert!(drawer.angel_vog_state().opacity() > 0.35);

        // After 15 more ticks (0.50 s total): full opacity 1.0 reached cleanly.
        for _ in 0..15 {
            let snap = sim.step(&[], dt).expect("step");
            drawer.snapshot(&snap);
        }
        assert!(
            (sim.angel_vog_state().opacity() - 1.0).abs() < 1e-4,
            "expected full opacity 1.0 at 0.50 s, got {:?}",
            sim.angel_vog_state().opacity()
        );
        assert!(sim.angel_vog_state().is_visible());

        // Verify Bl2HudDriver with screen-space VoG enabled keeps `p1.minimapEcho.echo` idle.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_p5_19_vog.swf",
                build_minimal_p5_19_hud_swf(),
            ))
            .expect("load synth HUD");
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_use_screen_space_vog_overlay(true);
        let mut hud_state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &hud_state, 1.0 / 24.0).expect("boot tick"));
        hud_state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("angel tick"));
        assert_eq!(
            player.get_variable(handle, "p1.minimapEcho.echo.playFrame").expect("echo frame"),
            AsValue::Undefined,
            "p1.minimapEcho.echo must stay idle at Frame 1 when Angel speaks via Part_VoG_Echo"
        );

        // Switching speaker to non-VoG (Claptrap) calls `end_call()` and fades smoothly over 0.5 s.
        sim.set_dialog_subtitle("Claptrap", "Synthetic non-VoG line.", 2.0);
        let snap_switch = sim.step(&[], dt).expect("switch step");
        drawer.snapshot(&snap_switch);
        assert!(!sim.angel_vog_state().desired_visible());
        assert!(sim.angel_vog_state().opacity() < 1.0);
        for _ in 0..32 {
            let snap = sim.step(&[], dt).expect("fade out step");
            drawer.snapshot(&snap);
        }
        assert!(!sim.angel_vog_state().is_visible());
        assert_eq!(sim.angel_vog_state().opacity(), 0.0);
        assert_eq!(sim.angel_vog_state().active_caller(), None);
        assert!(!drawer.angel_vog_state().is_visible());
    }

    #[test]
    fn p5_19_host_user_options_propagates_to_4bus_audio_input_and_fov() {
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let bridge = ActionBridge::default();
        let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());
        collector.set_look(true);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_action_bridge(bridge.clone());
        let audio = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
        let mut drawer = minimal_test_drawer()
            .with_audio(audio)
            .with_action_bridge(bridge.clone());

        // Apply custom options via Pause -> Options controller so `take_options_changed` drains live.
        let custom = HostUserOptions {
            fov_deg: 104.0,
            mouse_sensitivity: 2.0,
            invert_y: true,
            toggle_crouch: true,
            toggle_ads: true,
            master_volume: 0.50,
            sfx_volume: 0.40,
            music_volume: 0.25,
            voice_volume: 0.75,
            ..HostUserOptions::default()
        };
        sim.open_pause_options();
        sim.apply_user_options(custom);
        sim.close_pause_options();
        sim.pause_menu.open = false;

        // Also test direct interactive Options adjustment draining on `PlayWorld::step`.
        sim.pause_options_menu_mut().set_category(OptionsCategory::Video);
        assert!(sim.pause_options_menu_mut().select_row(OptionsRow::Fov));
        assert!(sim.pause_options_menu_mut().handle_key_input(PauseMenuKey::Right).is_some()); // 104.0 -> 106.0
        let snap = sim.step(&[], dt).expect("step after options change");
        drawer.snapshot(&snap);

        // 1. Live horizontal FOV propagated to PlayWorld, Snapshot, and PlayDrawer!
        assert!((sim.fov_deg() - 106.0).abs() < 1e-4);
        assert!((snap.effective_fov_deg.expect("live FOV") - 106.0).abs() < 1e-3);
        assert!((drawer.fov_deg() - 106.0).abs() < 1e-4);

        // 2. ActionBridge -> InputCollector received sensitivity, Invert Y, Toggle Crouch, Toggle ADS!
        let _ = collector.take();
        assert!((collector.mouse_sensitivity() - 2.0).abs() < 1e-5);
        assert!(collector.invert_y());
        assert!(collector.is_toggle_crouch_mode());
        assert!(collector.is_toggle_ads_mode());
        collector.mouse_motion(2.0, 1.0);
        let looked = collector.take();
        assert_eq!((looked.yaw, looked.pitch), (80, 40));

        // 3. PlayDrawer propagated all 4 audio buses (Master/SFX/Music/Dialogue) to PlayAudioBridge!
        let vols = drawer.audio.as_ref().expect("audio").bus_volumes();
        assert!((vols.master - 0.50).abs() < 1e-4, "master={:?}", vols.master);
        assert!((vols.sfx - 0.40).abs() < 1e-4, "sfx={:?}", vols.sfx);
        assert!((vols.music - 0.25).abs() < 1e-4, "music={:?}", vols.music);
        assert!((vols.dialogue - 0.75).abs() < 1e-4, "dialogue={:?}", vols.dialogue);
    }

    #[test]
    fn p5_19_crosshair_outer_hides_on_ads_and_sprint_and_restores_on_hipfire() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_p5_19_xhair.swf",
                build_minimal_p5_19_hud_swf(),
            ))
            .expect("load synth HUD");
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut hud_state = Bl2HudState::default();
        hud_state.weapon_out = true;
        hud_state.hud_booted = true;

        // 1. Hipfire -> `p1.crosshairs._visible = true`, `p1.crosshairs.outer._visible = true`.
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.tick(&mut player, &hud_state, 1.0 / 24.0).expect("hipfire tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").expect("crosshairs"),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer"),
            AsValue::Bool(true)
        );

        // 2. Full ADS -> `p1.crosshairs.outer._visible = false` while `p1.crosshairs._visible` stays true.
        let mut ui = WindowedUiLayer::new();
        ui.set_ads_crosshair_state(0.95, false, false);
        assert!(ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("ads tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").expect("crosshairs"),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer ads"),
            AsValue::Bool(false)
        );

        // 3. Sprint -> `p1.crosshairs.outer._visible = false`.
        ui.set_ads_crosshair_state(0.0, false, true);
        assert!(ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("sprint tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer sprint"),
            AsValue::Bool(false)
        );

        // 4. Return to hipfire -> `p1.crosshairs.outer._visible = true` restores cleanly!
        ui.set_ads_crosshair_state(0.0, false, false);
        assert!(!ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("restore tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer hipfire"),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn p5_19_reflex_optics_loot_beam_dedup_vfx_ambient_clear_zone_menumap_and_vehicle_seat_swap() {
        use crate::ambient_vfx::AmbientVfxState;
        use crate::loadout::{LoadoutSlot, PlayLoadout};
        use crate::loot::{
            LOOT_BEAM_COLOR_LEGENDARY, LOOT_BEAM_COLOR_RARE, LootBeamVisual, LootPickup3dKind,
            LootPickup3dVisual,
        };
        use crate::vehicles::{VehicleChassisKind, VehicleTurretKind};

        // 1. Reflex sight (`Pistol_Scope_Dahl`) keeps `WeaponOpticKind::ReflexSight` (`bScoped = false`).
        let mut reflex_slot = LoadoutSlot::new(
            "Synth Reflex Pistol",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            WeaponStats::new(18.0, 0.2, Some(1.0), Some(3000.0)),
            crate::loadout::GestaltParts::default(),
        );
        reflex_slot.gestalt_fragments.push("Pistol_Scope_Dahl".to_string());
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let sim_reflex = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_loadout(PlayLoadout::new(vec![reflex_slot.clone()]));
        assert_eq!(sim_reflex.active_weapon_optic_kind(), WeaponOpticKind::ReflexSight);

        // 2. Loot beam deduplication strips 3D pickup beams drawn by LootBeamFxRenderer while keeping beacons.
        let pickup_beam = LootBeamVisual {
            position: [120.0, 0.0, 40.0],
            color_rgb: LOOT_BEAM_COLOR_LEGENDARY,
            height: 150.0,
            radius: 3.0,
            rarity_label: "Legendary".to_string(),
        };
        let objective_beacon = LootBeamVisual {
            position: [480.0, 120.0, 20.0],
            color_rgb: LOOT_BEAM_COLOR_RARE,
            height: 120.0,
            radius: 2.5,
            rarity_label: "Objective".to_string(),
        };
        let pickup_3d = LootPickup3dVisual {
            id: 7,
            position: [120.0, 0.0, 40.0],
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            orientation: None,
            scale: 1.0,
            kind: LootPickup3dKind::Weapon {
                slot: Box::new(reflex_slot),
            },
            beam: Some(pickup_beam.clone()),
        };
        let unmatched = filter_unmatched_legacy_loot_beams(
            &[pickup_beam, objective_beacon.clone()],
            &[pickup_3d],
        );
        assert_eq!(unmatched.len(), 1);
        assert_eq!(unmatched[0].rarity_label, objective_beacon.rarity_label);

        // 3. PlayDrawer propagates live `ads_blend` into `ambient_vfx` for `CameraViewFilter` clear-zone
        //    and starts multi-stage Phaselock timeline on `PhaselockCast`.
        let mut drawer = minimal_test_drawer().with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0));
        let mut snap = Snapshot::default();
        snap.active_ads_blend = 0.90;
        snap.maya_vfx_events.push(MayaVfxEvent::PhaselockCast {
            center: [220.0, 0.0, 90.0],
            radius_uu: 48.0,
        });
        drawer.snapshot(&snap);
        assert!(
            (drawer.ambient_vfx().expect("ambient").ads_blend() - 0.90).abs() < 1e-5,
            "ambient_vfx must receive live ads_blend for CameraViewFilter clear-zone"
        );
        assert!(
            drawer.vfx_state.phaselock_timeline_eval().is_some(),
            "PhaselockCast must start multi-stage Phaselock VFX timeline"
        );

        // 4. Vehicle `C` key seat-swap (`Driver -> Gunner`) & collision-safe exit in PlayWorld.
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);
        let idx = vehicles
            .deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 0, 8)
            .expect("deploy runner");
        let veh_pos = vehicles.vehicles[idx].position;
        assert!(matches!(
            vehicles.toggle_enter_exit(veh_pos),
            Some(VehicleSeatTransition::Entered(_))
        ));
        let mut sim_veh = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_vehicles(vehicles);
        assert_eq!(
            sim_veh.vehicles().active_vehicle().and_then(|v| v.active_seat()),
            Some(VehicleSeatRole::Driver)
        );
        let _ = sim_veh
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_compare: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("seat swap step");
        assert_eq!(
            sim_veh.vehicles().active_vehicle().and_then(|v| v.active_seat()),
            Some(VehicleSeatRole::Gunner),
            "C key (`ui_compare`) while driving must swap seats cleanly"
        );

        // 5. 4-slot Menumap stage uses MenumapCameraRig::from_stage (`+11.25 deg` / 2048 RU pitch, 90 deg FOV).
        let stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: [100.0, 0.0, 90.0],
                rotation: Rotator::new(0, 0, 0),
                fov_deg: 52.0,
            },
            primary_stand_in: MenuStandInSlot {
                name: "PlayerStandIn_2".to_string(),
                is_primary: true,
                location: [220.0, 0.0, 86.0],
                rotation: Rotator::new(0, 32768, 0),
            },
            stand_ins: (0..4)
                .map(|i| MenuStandInSlot {
                    name: format!("PlayerStandIn_{i}"),
                    is_primary: i == 2,
                    location: [220.0 + (i as f64) * 40.0, 0.0, 86.0],
                    rotation: Rotator::new(0, 32768, 0),
                })
                .collect(),
        };
        let mut sim_menu = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_menu_stage(Some(stage))
        .with_front_end_open(true, false, 0, None);
        let snap_menu = sim_menu.step(&[], dt).expect("menumap step");
        let view_menu = snap_menu.view.expect("menumap view");
        assert!(
            (view_menu.rotation.pitch - 2048).abs() <= 40,
            "MenumapCameraRig must apply confirmed +11.25 deg (2048 RU) pitch, got {:?}",
            view_menu.rotation.pitch
        );
        assert!(
            (snap_menu.effective_fov_deg.expect("menumap fov") - 90.0).abs() < 1e-2,
            "MenumapCameraRig must apply confirmed 90.0 deg horizontal FOV, got {:?}",
            snap_menu.effective_fov_deg
        );
    }

    #[test]
    fn mission_turn_in_modal_two_page_flow_and_no_floating_kill_xp_on_plot_turnin() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_EYE_RIP_COMPLETED, FLAG_GOT_FIRST_GUN,
            INTERACTABLE_PISTOL_CABINET,
        };
        use crate::missions_movie::MissionTurnInPhase;

        let cab_pos = [120.0, 0.0, 0.0];
        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some(cab_pos),
            ..CookedChapter1Anchors::default()
        };
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&crate::loadout::CampaignStartProfile::for_map("Glacial_P"))
        .with_mission_turn_in_modal(true);

        // Seed save state with Eye-Rip completed so Ep1_WeaponLocker is unlocked while still unarmed.
        let mut save = sim.export_host_save(0, "Glacial_P");
        save.campaign.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        sim.import_host_save(&save);

        let dt = Duration::from_millis(20);
        let _ = sim.step(&[], dt).expect("init step");
        sim.early_campaign
            .as_mut()
            .expect("early_campaign")
            .skip_opening_cinematic();
        let _ = sim.step(&[], dt).expect("post-skip step");
        assert!(sim.is_unarmed(), "fresh Glacial_P must start unarmed");
        assert!(
            sim.early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_PISTOL_CABINET)
                .is_some()
        );
        assert!(
            sim.early_campaign().unwrap().is_pistol_cabinet_unlocked(),
            "Ep1_WeaponLocker must be unlocked after FLAG_EYE_RIP_COMPLETED"
        );

        let handle = sim.mission_turn_in_handle();
        let xp_before = sim.player_experience;

        // 1. Press [E] near cabinet to open doors (Step 1), then [E] again to pick up Basic
        //    Repeater -> opens Page 1 (`ReviewTurnIn`) WITHOUT committing yet.
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("interact open cabinet doors step 1");
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("interact open turnin");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::ReviewTurnIn);
        assert!(sim.is_unarmed(), "weapon must not be granted until Page 2 Accept");

        // 2. Press [Escape] on Page 1 -> cancels cleanly with zero state committed.
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_cancel: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("cancel page 1");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::Closed);
        assert!(sim.is_unarmed());

        // 3. Re-open with [E] -> press [Enter] -> advances to Page 2 (`RewardsConfirm`).
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("re-open turnin");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::ReviewTurnIn);

        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_confirm: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("advance to rewards");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::RewardsConfirm);

        // 4. Press [Escape] on Page 2 (`RewardsConfirm`) -> strictly no-op!
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_cancel: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("escape noop on rewards");
        assert_eq!(
            handle.borrow().phase(),
            MissionTurnInPhase::RewardsConfirm,
            "Escape must be strictly ignored on RewardsConfirm"
        );

        // 5. Press [Enter] on Page 2 -> closes modal, equips reward weapon, triggers `"weapon"`
        //    HUD bootup, grants plot XP WITHOUT spawning a floating `p1.xp` kill popup!
        let snap_after = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_confirm: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("accept rewards");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::Closed);
        assert!(!sim.is_unarmed(), "starter pistol must be equipped on Accept");
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN),
            "FLAG_GOT_FIRST_GUN must be set after turn-in accept"
        );
        assert!(
            snap_after.hud_bootup.is_some_and(|b| {
                b.active && b.module == crate::hud_movie::HudBootupModule::Weapon
            }),
            "My First Gun turn-in must trigger `weapon` HUD bootup"
        );
        assert!(
            sim.player_experience > xp_before || sim.player_level > 1,
            "plot mission turn-in must award XP"
        );
        assert!(
            snap_after.xp_popups.is_empty(),
            "plot mission turn-in must NOT spawn a floating p1.xp kill popup"
        );
    }

    #[test]
    fn w7_6_live_tune_params_to_all_override_structs_and_clear_to_defaults() {
        use crate::angel_vog::AngelVogLiveOverrides;
        use crate::hud_movie::{HudBootupHudState, HudBootupModule};
        use crate::live_tune::LiveTuneParams;
        use crate::postprocess::PostProcessLiveOverrides;
        use crate::render::LiveRenderOverrides;

        // 1. Default LiveTuneParams maps cleanly to empty/default overrides (no active overrides).
        let empty = LiveTuneParams::default();
        assert_eq!(live_render_overrides_from_params(&empty), LiveRenderOverrides::default());
        let empty_pp = post_process_live_overrides_from_params(&empty);
        assert_eq!(empty_pp, PostProcessLiveOverrides::default());
        assert!(empty_pp.is_empty());
        assert_eq!(angel_vog_live_overrides_from_params(&empty), AngelVogLiveOverrides::default());

        // 2. Populated LiveTuneParams maps every W7-1 / W7-2 / W7-4 field accurately.
        let full = LiveTuneParams {
            sun_elevation_deg: Some(45.0),
            sun_azimuth_deg: Some(90.0),
            sun_intensity_scale: Some(1.4),
            sun_color_rgb: Some([1.0, 0.9, 0.8]),
            shadow_strength: Some(0.65),
            shadow_bias: Some(0.002),
            time_of_day: Some(0.36),

            sky_tint_rgb: Some([0.7, 0.85, 1.0]),
            aurora_intensity: Some(1.6),
            star_visibility: Some(1.2),
            cloud_brightness: Some(0.95),
            fog_density_scale: Some(0.8),
            fog_color_rgb: Some([0.3, 0.4, 0.5]),

            ink_strength: Some(0.85),
            ink_depth_threshold_scale: Some(1.25),
            ink_normal_threshold_scale: Some(1.1),
            ink_far_fade_start_uu: Some(2200.0),
            ink_far_fade_end_uu: Some(7500.0),
            exposure_scale: Some(1.15),
            bloom_intensity: Some(0.55),
            bloom_threshold: Some(0.9),
            ssao_strength: Some(0.4),
            contrast: Some(1.1),
            saturation: Some(1.05),

            angel_brightness: Some(1.35),
            angel_dot_grid_cols: Some(96.0),
            angel_square_cell_fill: Some(0.72),
            angel_core_white_boost: Some(0.5),
            viewmodel_hfov_deg: Some(52.0),
            viewmodel_offset_xyz: Some([18.0, 3.0, 1.5]),

            teleport_camera: None,
            capture_now: false,
            capture_path: None,
            scene_wgsl_path: None,
            postprocess_wgsl_path: None,
        };

        let render_ov = live_render_overrides_from_params(&full);
        let sun_dir = render_ov.sun_direction.expect("sun_direction from elev+azim");
        let len = sqrt_f64(
            f64::from(sun_dir[0]) * f64::from(sun_dir[0])
                + f64::from(sun_dir[1]) * f64::from(sun_dir[1])
                + f64::from(sun_dir[2]) * f64::from(sun_dir[2]),
        );
        assert!((len - 1.0).abs() < 1e-4, "sun_direction must be unit length, got {len}");
        assert!(sun_dir[0].abs() < 1e-4, "azim=90 deg -> x ~ 0, got {}", sun_dir[0]);
        assert!((sun_dir[1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert!((sun_dir[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert_eq!(render_ov.sun_intensity_scale, Some(1.4));
        assert_eq!(render_ov.sun_color_rgb, Some([1.0, 0.9, 0.8]));
        assert_eq!(render_ov.shadow_strength, Some(0.65));
        assert_eq!(render_ov.shadow_bias, Some(0.002));
        assert_eq!(render_ov.fog_density_scale, Some(0.8));
        assert_eq!(render_ov.fog_color_rgb, Some([0.3, 0.4, 0.5]));
        assert_eq!(render_ov.sky_tint_rgb, Some([0.7, 0.85, 1.0]));
        assert_eq!(render_ov.aurora_intensity, Some(1.6));
        assert_eq!(render_ov.star_visibility, Some(1.2));
        assert_eq!(render_ov.cloud_brightness, Some(0.95));

        let pp_ov = post_process_live_overrides_from_params(&full);
        assert!(!pp_ov.is_empty());
        assert_eq!(pp_ov.exposure_scale, Some(1.15));
        assert_eq!(pp_ov.bloom_intensity, Some(0.55));
        assert_eq!(pp_ov.bloom_threshold, Some(0.9));
        assert_eq!(pp_ov.ssao_strength, Some(0.4));
        assert_eq!(pp_ov.contrast, Some(1.1));
        assert_eq!(pp_ov.saturation, Some(1.05));
        let ink_ov = pp_ov.ink_overrides.expect("nested InkLiveOverrides");
        assert_eq!(ink_ov.ink_strength, Some(0.85));
        assert_eq!(ink_ov.depth_threshold_scale, Some(1.25));
        assert_eq!(ink_ov.normal_threshold_scale, Some(1.1));
        assert_eq!(ink_ov.far_fade_start_uu, Some(2200.0));
        assert_eq!(ink_ov.far_fade_end_uu, Some(7500.0));

        let angel_ov = angel_vog_live_overrides_from_params(&full);
        assert_eq!(angel_ov.brightness, Some(1.35));
        assert_eq!(angel_ov.dot_grid_cols, Some(96.0));
        assert_eq!(angel_ov.square_cell_fill, Some(0.72));
        assert_eq!(angel_ov.core_white_boost, Some(0.5));
        assert_eq!(angel_ov.alpha_scale, None);

        // 3. Clearing fields back to None restores exact defaults cleanly.
        assert_eq!(
            live_render_overrides_from_params(&LiveTuneParams::default()),
            LiveRenderOverrides::default()
        );
        assert_eq!(
            post_process_live_overrides_from_params(&LiveTuneParams::default()),
            PostProcessLiveOverrides::default()
        );
        assert_eq!(
            angel_vog_live_overrides_from_params(&LiveTuneParams::default()),
            AngelVogLiveOverrides::default()
        );

        // 4. Companion camera telemetry path naming.
        assert_eq!(
            companion_camera_telemetry_path(Path::new("local/live_tune_snapshot.png")),
            PathBuf::from("local/live_tune_camera.json")
        );
        assert_eq!(
            companion_camera_telemetry_path(Path::new("local/scratch/shot_a.png")),
            PathBuf::from("local/scratch/shot_a_camera.json")
        );

        // 5. W7-4 pre-ECHO mission tracker gating helper.
        assert!(!mission_tracker_unlocked_for_hud(false, None));
        assert!(!mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Health,
                sequence_id: 1,
            })
        ));
        assert!(!mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Objective,
                sequence_id: 2,
            })
        ));
        assert!(mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Weapon,
                sequence_id: 3,
            })
        ));
        assert!(mission_tracker_unlocked_for_hud(true, None));
    }

    #[test]
    fn w7_6_camera_pose_application_and_one_shot_live_tune_teleport_edge_behavior() {
        use crate::live_tune::LiveTuneSession;

        let bridge = ActionBridge::default();
        let initial_pose = [120.0_f32, -45.0, 148.0, -15.0, 90.0, 5.0];
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_action_bridge(bridge.clone())
        .with_camera_pose_deg(initial_pose);

        // Eye Z = 148.0 -> cylinder center Z = 148.0 - 70.0 = 78.0 (standing on open_floor_world).
        let snap0 = sim.step(&[], Duration::ZERO).expect("initial pose snapshot");
        let view0 = snap0.view.expect("initial pose view");
        assert!((view0.eye[0] - 120.0).abs() < 1e-3);
        assert!((view0.eye[1] - (-45.0)).abs() < 1e-3);
        assert!((view0.eye[2] - 148.0).abs() < 1e-3);
        let expected_rot = rotator_from_deg(-15.0, 90.0, 5.0);
        assert_eq!(view0.rotation.pitch, expected_rot.pitch);
        assert_eq!(view0.rotation.yaw, expected_rot.yaw);
        assert_eq!(view0.rotation.roll, expected_rot.roll);

        // Non-finite camera pose is safely rejected without corrupting state.
        assert!(!sim.apply_camera_pose_deg([f32::NAN, 0.0, 148.0, 0.0, 0.0, 0.0]));
        let snap_still = sim.step(&[], Duration::ZERO).expect("unchanged after NaN");
        assert!((snap_still.view.expect("unchanged view").eye[0] - 120.0).abs() < 1e-3);

        // Edge-triggered one-shot teleport via LiveTuneSession + ActionBridge:
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow-host-w7-6-teleport-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create tmp dir");
        let tune_path = tmp_dir.join("live_tune.json");
        let mut session =
            LiveTuneSession::open(tune_path.clone()).with_poll_interval(Duration::ZERO);
        let _ = session.poll_now();

        // Revision 1: set teleport_camera -> fires once!
        std::fs::write(
            &tune_path,
            r#"{ "teleport_camera": [300.0, 200.0, 148.0, -5.0, 0.0, 0.0] }"#,
        )
        .expect("write teleport json");
        let upd1 = session.poll_now().expect("rev 1 update");
        let tp1 = upd1.teleport_triggered.expect("first teleport must trigger");
        push_live_tune_camera_teleport(&bridge, tp1);

        let snap_tp = sim
            .step(&[HostCommand::Play(PlayInput::default())], Duration::from_millis(16))
            .expect("step after teleport");
        let view_tp = snap_tp.view.expect("post-teleport view");
        assert!((view_tp.eye[0] - 300.0).abs() < 1e-2);
        assert!((view_tp.eye[1] - 200.0).abs() < 1e-2);

        // Walk forward + turn right across several frames; teleport must NOT re-trigger!
        let walk_input = PlayInput {
            forward: true,
            yaw: 1200,
            ..PlayInput::default()
        };
        for _ in 0..10 {
            let _ = sim
                .step(&[HostCommand::Play(walk_input)], Duration::from_millis(16))
                .expect("walk step");
        }
        let snap_walked = sim
            .step(&[HostCommand::Play(PlayInput::default())], Duration::from_millis(16))
            .expect("post-walk snapshot");
        let view_walked = snap_walked.view.expect("post-walk view");
        assert!(
            view_walked.eye[0] > 320.0,
            "player must walk freely after one-shot teleport, got eye x={}",
            view_walked.eye[0]
        );
        assert_ne!(
            view_walked.rotation.yaw, 0,
            "player must look freely after one-shot teleport"
        );

        // Revision 2: change an unrelated knob while keeping teleport_camera identical ->
        // teleport_triggered stays None and walked pose is preserved!
        std::fs::write(
            &tune_path,
            r#"{ "teleport_camera": [300.0, 200.0, 148.0, -5.0, 0.0, 0.0], "exposure_scale": 1.2 }"#,
        )
        .expect("write unrelated knob json");
        let upd2 = session.poll_now().expect("rev 2 update");
        assert_eq!(
            upd2.teleport_triggered, None,
            "unchanged teleport_camera must NOT re-trigger on unrelated JSON edits"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
