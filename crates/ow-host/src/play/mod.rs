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

/// Bounded hold-`[E]` consumable area-vacuum radius in `PlayWorld` (within ~260..=320 uu;
/// **UNVERIFIED** host tuning).
pub(super) const PLAY_HOLD_VACUUM_RADIUS_UU: f32 = 300.0;

/// Minimum interval (seconds) between repeated `PlayAudioCue::VendorDenied` cues when mashing or
/// holding `[E]` on ground loot with a full backpack (**UNVERIFIED** host tuning).
pub(super) const BACKPACK_FULL_DENIED_THROTTLE_SEC: f32 = 0.45;

/// Per-world hold-`[E]` direct-equip & area-vacuum tracker stored directly on [`PlayWorld`]
/// (eliminates thread-local fragility across worker threads; Wave 8C, **UNVERIFIED**).
pub(super) struct PlayHoldInteractState {
    pub(super) tracker: crate::interact::HoldInteractTracker,
    pub(super) vacuum: crate::interact::VacuumLootCandidates,
    pub(super) vacuum_items_scratch: Vec<crate::interact::VacuumLootItem>,
    pub(super) denied_cooldown_sec: f32,
}

impl Default for PlayHoldInteractState {
    fn default() -> Self {
        let cfg = crate::interact::HoldInteractConfig {
            vacuum_radius_uu: PLAY_HOLD_VACUUM_RADIUS_UU,
            ..crate::interact::HoldInteractConfig::default()
        };
        Self {
            tracker: crate::interact::HoldInteractTracker::with_config(cfg),
            vacuum: crate::interact::VacuumLootCandidates::with_capacity(32),
            vacuum_items_scratch: Vec::with_capacity(32),
            denied_cooldown_sec: 0.0,
        }
    }
}

/// Live per-actor elemental status coating & Fresnel shield-hit pulse snapshot produced by
/// [`PlayWorld`] and forwarded onto [`crate::story_actors::StoryActorLayer`] (Wave 8C; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct ActorStatusVisualEntry {
    pub actor_id: String,
    pub visual: crate::story_actors::StatusEffectVisual,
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
    /// Live per-actor elemental status coatings & shield-hit Fresnel pulses bridged from `PlayWorld`
    /// to `PlayDrawer` (`StoryActorLayer::set_actor_status_visual`, Wave 8C; **UNVERIFIED**).
    actor_status_visuals: Vec<ActorStatusVisualEntry>,
    /// True when `actor_status_visuals` was updated since last drawer consumption.
    actor_status_visuals_dirty: bool,
    /// Per-actor floor/terrain [`crate::audio::FootstepSurface`] classifications computed by
    /// `PlayWorld::classify_surface_at` for spatialized NPC/enemy footsteps (Wave 8C; **UNVERIFIED**).
    actor_footstep_surfaces: DetMap<String, crate::audio::FootstepSurface>,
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

/// Publishes live per-actor elemental status visuals onto the per-bridge side channel for
/// [`PlayDrawer`] (`StoryActorLayer::set_actor_status_visual`, Wave 8C; **UNVERIFIED**).
pub(super) fn publish_actor_status_visuals(
    bridge: &ActionBridge,
    entries: Vec<ActorStatusVisualEntry>,
) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        let ch = guard.entry(key).or_default();
        ch.actor_status_visuals = entries;
        ch.actor_status_visuals_dirty = true;
    }
}

/// Drains the latest per-actor elemental status visual snapshot from `bridge` if updated since the
/// previous drain (Wave 8C; **UNVERIFIED**).
pub(super) fn take_actor_status_visuals(
    bridge: &ActionBridge,
) -> Option<Vec<ActorStatusVisualEntry>> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    let ch = guard.get_mut(&key)?;
    if !ch.actor_status_visuals_dirty {
        return None;
    }
    ch.actor_status_visuals_dirty = false;
    Some(ch.actor_status_visuals.clone())
}

/// Publishes per-actor floor/terrain surface classifications onto the per-bridge side channel for
/// spatialized NPC/enemy footsteps (Wave 8C; **UNVERIFIED**).
pub(super) fn publish_actor_footstep_surfaces(
    bridge: &ActionBridge,
    surfaces: DetMap<String, crate::audio::FootstepSurface>,
) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.entry(key).or_default().actor_footstep_surfaces = surfaces;
    }
}

/// Reads the latest per-actor floor/terrain surface classifications from `bridge` (Wave 8C; **UNVERIFIED**).
pub(super) fn read_actor_footstep_surfaces(
    bridge: &ActionBridge,
) -> Option<DetMap<String, crate::audio::FootstepSurface>> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE5_BRIDGE_CHANNELS.get()?;
    let guard = map.lock().ok()?;
    let ch = guard.get(&key)?;
    if ch.actor_footstep_surfaces.is_empty() {
        None
    } else {
        Some(ch.actor_footstep_surfaces.clone())
    }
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
    /// Snapshot of `saved_skill_allocations` last synchronized into `live_skill_mods` so save-load,
    /// spend, and respec update live modifiers automatically without clobbering direct test overrides
    /// (Wave 6 live wire; **UNVERIFIED**).
    last_synced_skill_allocations: Vec<SaveSkillAllocation>,
    /// Live camera impulse & explosion trauma shake controller (`camera.rs::CombatCameraFeel::add_explosion_shake`;
    /// Wave 6 live wire; **UNVERIFIED** host feel).
    camera_impulses: crate::camera::CombatCameraFeel,
    /// In-flight enemy explosive rockets (e.g. Three Horns `BanditTechnical` rocket volleys) tracked
    /// separately so `ActiveEnemyProjectile`'s struct layout stays unchanged (Wave 6; **UNVERIFIED**).
    enemy_explosive_rockets: Vec<ActiveEnemyProjectile>,
    /// Idempotent per-boss drop keys (`"knuckle_dragger"`, `"boom_bewm"`, `"captain_flynt"`) ensuring
    /// `spawn_first_hour_boss_loot` never double-drops (Wave 6 live wire; **UNVERIFIED**).
    dropped_first_hour_bosses: DetSet<String>,
    /// Idempotent latch ensuring Hammerlock's Liar's Berg starter shield reward is granted once
    /// (Wave 6 live wire; **UNVERIFIED**).
    hammerlock_starter_shield_gifted: bool,
    /// Live first-hour Badass Rank & Challenge tracker advancing on kills, crits, elemental damage,
    /// loot opens, Second Winds, and Three Horns vehicle roadkills (Wave 6 live wire; **UNVERIFIED**).
    challenge_tracker: crate::challenges_movie::ChallengeTracker,
    /// Live prioritized HUD toast queue emitting `HudToastKind::BadassRank` / `ChallengeCompleted`
    /// notifications (Wave 6 live wire; **UNVERIFIED**).
    hud_toast_queue: crate::hud_movie::HudToastQueue,
    /// Live `hud_movie` directional incoming-damage arc state synced alongside overlay arcs
    /// (Wave 6 live wire; **UNVERIFIED**).
    hud_damage_arcs: crate::hud_movie::DirectionalDamageArcState,
    /// Live `hud_movie` floating damage number feed (`CRITICAL!`, elemental hues) emitted on enemy
    /// hits (Wave 6 live wire; **UNVERIFIED**).
    hud_damage_number_feed: crate::hud_movie::FloatingDamageNumberFeed,
    /// Live [`crate::movement::PlayerMovementController`] tracking Maya's pre-landing jump buffer
    /// (`JUMP_BUFFER_WINDOW_SEC`) alongside `mover` (Wave 6 live wire; **UNVERIFIED**).
    movement_controller: crate::movement::PlayerMovementController,
    /// Per-world hold-`[E]` direct-equip & area-vacuum state (direct field on `PlayWorld`; Wave 8C, **UNVERIFIED**).
    hold_interact: PlayHoldInteractState,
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


mod headless;
mod simulation;
mod wave17_20_glue;
mod wave21_25_world_glue;
mod world_impl_a;
mod world_impl_b;

pub use headless::*;
pub use wave17_20_glue::{
    ActiveWeaponQuirkSummary, LiveAmmoRefillOutcome, LiveVendorIotdStatus,
    MayaPhaselockCapstoneState,
};
pub use wave21_25_world_glue::AppliedQuickChangeCustomization;
use headless::add_v;

#[cfg(test)]
mod inline_tests;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
