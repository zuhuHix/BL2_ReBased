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
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_assets::skill_tree::VaultHunterId;
use ow_assets::terrain::TerrainMesh;
use ow_core::DetMap;
use ow_core::num::{atan2_f64, atan_f64, cos_f64, exp_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::rand::GameRng;
use ow_core::sim::DEFAULT_STEP_SECONDS;
use ow_core::units::Rotator;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef};
use ow_package::package::Package;
use ow_package::props::{self, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use ow_save::model::{
    HOST_SESSION_VERSION, LoadStage, MAX_LEVEL, MIN_LEVEL, PlayerSaveGame, SaveAmmoPool,
    SaveMissionRecord, SaveMissionStatus, SaveSkillAllocation,
};

use crate::ambient_vfx::AmbientVfxState;
use crate::anim::arms::ArmsAction;
use crate::anim::gpu::{SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines, bind_normals};
use crate::anim::pawns::{Pawn, PawnLayer, PawnPoseState, PawnRole, SyncReport, WorldPawnSnapshot, loot_marker_pawn};
use crate::anim::pose::Skeleton;
use crate::anim::skin::skin_matrices;
use crate::audio::action_skill_cue_for_class;
use crate::audio::cues::{AudioBridgeStats, PlayAudioBridge, PlayAudioCue};
use crate::bsp_draw::BspRenderer;
use crate::camera::{Controls, FlyCamera, PITCH_LIMIT};
use crate::doors::{DoorAudioCue, DoorTransformUpdate, DoorsState};
use crate::down::{
    DownCameraOverlay, DownConfig, DownConstraints, DownPhase, HOST_PLAY_GIVE_UP_HOLD_SEC,
    HostPlayDownRuntime, RespawnCostNotice, RespawnSpeedMode, RespawnStage,
    compute_respawn_ammo_refill,
};
use crate::draw::DrawPlan;
use crate::fast_travel_movie::{
    FastTravelAction, FastTravelClickTarget, FastTravelLocationEntry, FastTravelMenuState,
    FastTravelMissionEntry, FastTravelMissionIcon, FastTravelSortMode,
};
use crate::fast_travel_station::{
    FastTravelStationsState, InstalledTravelDestination, MapTransitionRequest,
    plan_fast_travel_transition,
};
use crate::frame::{self, Affine, Mat4, Placement, ToEngine, rotator_axes};
use crate::gear_visuals::GearVisualSpec;
use crate::hud_movie::{
    Bl2HudSkillClassOverlay, HudSkillBuffSlot, HudVaultHunterIcon, MissionTrackerState,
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
use crate::lighting::{DynamicLight, PostProcessSettings};
use crate::overlay::{
    DialogSubtitleView, DirectionalDamageArc, FloatingDamageView, HitmarkerOverlayState,
    LevelUpBannerState, MinimapBlip, MinimapBlipKind, MinimapOverlayState, OverheadEnemyBarView,
    OverlayRenderer, ScopeOverlayState, ScopeReticleStyle, XpPopupEntry,
};
use crate::pause_movie::{
    DEFAULT_LIVE_PLAY_MAP_NAME, FrontEndMenuAction, FrontEndMenuState, FrontEndPage,
    MenuStageLayout, PauseMenuAction, PauseMenuEntry, PauseMenuState, VaultHunterClass,
    is_front_end_menu_map,
};
use crate::postprocess::{DownPostProcessParams, InventoryBackdropParams};
use crate::loadout::{
    BadassRankProfile, BadassStat, EquippedGearCombatStats, LoadoutSlot, MAX_LOADOUT_SLOTS,
    PHASELOCK_COOLDOWN_SECONDS, PHASELOCK_DURATION_SECONDS, PhaselockCastResult,
    PhaselockPlayState, PhaselockTargetCandidate, PlayLoadout, WeaponFamily, WeaponFeel,
    WeaponRegistryScope, eval_amp_shot, eval_roid_melee_bonus, eval_shield_break_nova,
};
use crate::loot::{
    DEFAULT_STARTING_MONEY, LootAimTarget, LootPickupKind, LootTransformUpdate, LootWorldState,
    StaticPickupFlavor,
};
use crate::material::BspMaterialPaths;
use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, ZERO, floor_index, length, normalize};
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
    ActionSkillRuntime, ActiveActionSkillKind, DEFAULT_RANGE_CENTER,
    DamageElement as RangeDamageElement, RANGE_SKIRMISHER_ID, RANGE_TARGET_DUMMY_ID,
    RangeKillEvent, SANCTUARY_FIRE_MISSION_PATH, SanctuaryFireMissionStage,
    SanctuaryFireMissionState, SanctuaryRangeCombatState, SanctuaryRangeCombatant, is_headshot_hit,
};
use crate::sim::{
    GameplayStop, HostCommand, HudSnapshot, InventoryMouseCommand, LoadoutHudView, PlayActions,
    PlayInput, ShotVfxEvent, ShotView, SimError, Simulation, Snapshot, StatusMenuAction, UiSnapshot,
    ViewPose, WorldAudioCue,
};
use crate::skill_effects::LiveMayaSkillModifiers;
use crate::terrain_draw::TerrainRenderer;
use crate::vendor_movie::{
    VendorAmmoPanelSnapshot, VendorAmmoPoolEntry, VendorCardDetail, VendorCardStat,
    VendorClickAction, VendorCompareArrow, VendorFunStatLine, VendorHealthShieldSnapshot,
    VendorMovieDetails, VendorMovieTab, VendorVisualLayout,
};
use crate::vendors::{
    BuyBackItemKind, VendorItemKind, VendorOverlayView, VendorPage, VendorTransactionContext,
    VendorsState, family_index,
};
use crate::vfx::{PhaselockOrb, VfxElement, VfxRenderer, VfxState};
use crate::viewmodel::{CombatViewmodelPose, LoadoutVisuals, WeaponVisualSlot};
use crate::weapon::{
    AdsState, Gun, MeleeState, PawnTarget, RangeSource, Shot, ShotHit, WeaponOpticKind, WeaponSpec,
    WeaponStats, infer_weapon_optic_kind, zoom_fov_for_sight,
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

/// Builds a clean fallback [`WeaponFiringProfile`] from a [`LoadoutSlot`]'s manufacturer and card metadata when no
/// cooked `.upk` packages are available (e.g. synthetic tests; manufacturer quirks & default durations **UNVERIFIED**).
pub fn fallback_firing_profile_for_slot(slot: &LoadoutSlot) -> WeaponFiringProfile {
    let mut profile = WeaponFiringProfile::default_hitscan();
    let mfr_hint = if !slot.manufacturer.trim().is_empty() && !slot.manufacturer.eq_ignore_ascii_case("Unknown") {
        slot.manufacturer.as_str()
    } else {
        slot.weapon_type_path.as_deref().unwrap_or("")
    };
    profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr_hint);
    if let Some(elem) = slot.card_element.as_deref().map(DamageElement::from_str_lossy) {
        profile.element = elem;
    }
    let status_dps = slot.card_status_dps.map(f64::from).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
    let status_chance = slot
        .card_status_chance
        .map(|c| (f64::from(c) / 100.0).clamp(0.0, 1.0))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    if profile.element.has_status_effect() && (status_chance > 0.0 || status_dps > 0.0) {
        let duration_s = default_status_duration_s(profile.element);
        if duration_s > 0.0 {
            profile.status = Some(StatusEffectSpec {
                element: profile.element,
                dps: status_dps,
                duration_s,
                base_chance: status_chance,
            });
        }
    }
    profile
}

/// Attaches `profile` to `slot.stats` and rebuilds `slot.gun` while preserving any current magazine/reserve ammo.
pub fn attach_firing_profile_to_slot(slot: &mut LoadoutSlot, profile: WeaponFiringProfile) {
    let prev_ammo = slot.gun.ammo();
    slot.stats.firing_profile = profile;
    let mut gun = Gun::new(Ok(slot.stats.clone()));
    if let Some(a) = prev_ammo {
        gun.sync_ammo(a.in_clip, a.total_ammo);
    }
    slot.gun = gun;
}

fn part_list_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("WeightedParts=StructProperty:WeightedPart\n");
    typer
}

fn find_export_ci(pkg: &Package, object_path: &str) -> Option<i32> {
    if object_path.is_empty() {
        return None;
    }
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if let Ok(p) = pkg.path_of(export_i32)
            && p.eq_ignore_ascii_case(object_path)
        {
            return Some(export_i32);
        }
    }
    pkg.find_export(object_path).ok().flatten()
}

fn export_class_short_name(pkg: &Package, export_idx: i32) -> String {
    let Ok(obj) = pkg.object(export_idx) else {
        return String::new();
    };
    if obj.class == 0 {
        return String::new();
    }
    pkg.object(obj.class).map(|c| c.name.clone()).unwrap_or_default()
}

fn read_entries_with_typer(pkg: &Package, export_idx: i32, typer: &SchemaTyper) -> Option<Vec<PropEntry>> {
    props::read_tagged(pkg, export_idx, 4, typer)
        .or_else(|_| props::read_tagged(pkg, export_idx, 4, &props::NoArrayTypes))
        .ok()
        .map(|t| t.entries)
}

fn collect_weighted_part_paths(pkg: &Package, entries: &[PropEntry], field_name: &str, out: &mut Vec<String>) {
    let Some(PropValue::Struct { fields, .. }) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(field_name))
        .map(|e| &e.value)
    else {
        return;
    };
    let Some(PropValue::Array(items)) = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("WeightedParts"))
        .map(|e| &e.value)
    else {
        return;
    };
    for item in items {
        let PropValue::Struct { fields: wf, .. } = item else {
            continue;
        };
        if let Some(PropValue::Object(r)) = wf
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("Part"))
            .map(|e| &e.value)
            && *r != 0
            && let Ok(path) = pkg.path_of(*r)
            && !path.is_empty()
            && !path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase().ends_with("_none")
            && !out.iter().any(|existing| existing.eq_ignore_ascii_case(&path))
        {
            out.push(path);
        }
    }
}

fn export_matches_slot_fragments(pkg: &Package, idx: i32, slot: &LoadoutSlot) -> bool {
    let Ok(tagged) = props::read_tagged(pkg, idx, 4, &props::NoArrayTypes) else {
        return false;
    };
    let entries = tagged.entries;
    for e in &entries {
        match (e.name.as_str(), &e.value) {
            ("GestaltModeSkeletalMeshName", PropValue::Name(n) | PropValue::Str(n)) => {
                if slot.gestalt_fragments.iter().any(|f| f.eq_ignore_ascii_case(n.trim())) {
                    return true;
                }
            }
            ("NongestaltSkeletalMesh", PropValue::Object(r)) if *r != 0 => {
                if let Ok(ng_path) = pkg.path_of(*r) {
                    let short = ng_path.rsplit('.').next().unwrap_or(&ng_path);
                    if slot.nongestalt_meshes.iter().any(|m| m.eq_ignore_ascii_case(&ng_path))
                        || slot.gestalt_fragments.iter().any(|f| f.eq_ignore_ascii_case(short))
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn part_matches_slot_fragments(pkg: &Package, part_path: &str, slot: &LoadoutSlot) -> bool {
    let Some(idx) = find_export_ci(pkg, part_path) else {
        return false;
    };
    export_matches_slot_fragments(pkg, idx, slot)
}

/// Resolves a rolled [`LoadoutSlot`]'s `(barrel_part, elemental_part)` UE3 object paths from `pkg` using the
/// balance's `WeaponPartListCollection` / `RuntimePartListCollection` (`BarrelPartData` / `ElementalPartData`)
/// and matching against `slot.gestalt_fragments` / `slot.nongestalt_meshes` / `slot.card_element` (**UNVERIFIED**
/// host lookup helper; zero hardcoded per-gun names).
pub fn resolve_slot_parts_from_package(pkg: &Package, slot: &LoadoutSlot) -> (Option<String>, Option<String>) {
    let typer = part_list_typer();
    let mut barrel_candidates: Vec<String> = Vec::new();
    let mut elem_candidates: Vec<String> = Vec::new();

    // 1. Walk WeaponBalanceDefinition -> BaseDefinition chain (up to 4 hops) collecting BarrelPartData / ElementalPartData.
    // Child balances own their overridden part lists: never let a BaseDefinition clobber an already-populated slot list.
    if let Some(mut cur_path) = slot.balance_path.clone() {
        for _ in 0..4 {
            let Some(bal_idx) = find_export_ci(pkg, &cur_path) else {
                break;
            };
            let Some(bal_entries) = read_entries_with_typer(pkg, bal_idx, &typer) else {
                break;
            };
            let mut level_barrels: Vec<String> = Vec::new();
            let mut level_elems: Vec<String> = Vec::new();
            // Inline RuntimePartListCollection (if present on balance).
            if let Some(PropValue::Struct { fields, .. }) = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("RuntimePartListCollection"))
                .map(|e| &e.value)
            {
                if barrel_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, fields, "BarrelPartData", &mut level_barrels);
                }
                if elem_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, fields, "ElementalPartData", &mut level_elems);
                }
            }
            // Referenced WeaponPartListCollection object.
            if let Some(PropValue::Object(r)) = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("WeaponPartListCollection"))
                .map(|e| &e.value)
                && *r != 0
                && let Ok(coll_path) = pkg.path_of(*r)
                && let Some(coll_idx) = find_export_ci(pkg, &coll_path)
                && let Some(coll_entries) = read_entries_with_typer(pkg, coll_idx, &typer)
            {
                if barrel_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, &coll_entries, "BarrelPartData", &mut level_barrels);
                }
                if elem_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, &coll_entries, "ElementalPartData", &mut level_elems);
                }
            }
            if barrel_candidates.is_empty() {
                barrel_candidates = level_barrels;
            }
            if elem_candidates.is_empty() {
                elem_candidates = level_elems;
            }
            if !barrel_candidates.is_empty() && !elem_candidates.is_empty() {
                break;
            }
            let next_base = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("BaseDefinition"))
                .and_then(|e| match e.value {
                    PropValue::Object(r) if r != 0 => pkg.path_of(r).ok(),
                    _ => None,
                });
            match next_base {
                Some(b) if !b.eq_ignore_ascii_case(&cur_path) => cur_path = b,
                _ => break,
            }
        }
    }

    let barrel = if barrel_candidates.len() == 1 {
        Some(barrel_candidates.remove(0))
    } else if !barrel_candidates.is_empty() {
        barrel_candidates
            .iter()
            .find(|p| part_matches_slot_fragments(pkg, p, slot))
            .cloned()
            .or_else(|| barrel_candidates.into_iter().next())
    } else {
        None
    };

    let elem_hint = slot.card_element.as_deref().map(DamageElement::from_str_lossy);
    let wants_element = elem_hint.is_some_and(|e| e != DamageElement::Normal);
    let elemental = if elem_candidates.is_empty() {
        None
    } else if wants_element {
        if elem_candidates.len() == 1 {
            Some(elem_candidates.remove(0))
        } else {
            elem_candidates
                .iter()
                .find(|p| {
                    elem_hint
                        .is_some_and(|want| want != DamageElement::Normal && DamageElement::from_str_lossy(p) == want)
                })
                .or_else(|| elem_candidates.iter().find(|p| part_matches_slot_fragments(pkg, p, slot)))
                .cloned()
        }
    } else {
        // Non-elemental card: only bind an elemental part if the rolled weapon explicitly carries its mesh fragment.
        elem_candidates
            .iter()
            .find(|p| part_matches_slot_fragments(pkg, p, slot))
            .cloned()
    };

    if barrel.is_some() && (elemental.is_some() || !wants_element) {
        return (barrel, elemental);
    }

    // 2. Fallback: match WeaponPartDefinition exports in `pkg` against `slot.gestalt_fragments` / `nongestalt_meshes`.
    let mut found_barrel = barrel;
    let mut found_elem = elemental;
    if !slot.gestalt_fragments.is_empty() || !slot.nongestalt_meshes.is_empty() {
        for idx in 1..=pkg.exports.len() {
            if found_barrel.is_some() && (found_elem.is_some() || !wants_element) {
                break;
            }
            let Ok(export_i32) = i32::try_from(idx) else {
                break;
            };
            if !export_class_short_name(pkg, export_i32).eq_ignore_ascii_case("WeaponPartDefinition") {
                continue;
            }
            let Ok(path) = pkg.path_of(export_i32) else {
                continue;
            };
            let lower = path.to_ascii_lowercase();
            let looks_barrel = lower.contains("barrel") && found_barrel.is_none();
            let looks_elem = lower.contains("elemental") && found_elem.is_none() && wants_element;
            if !looks_barrel && !looks_elem {
                continue;
            }
            if export_matches_slot_fragments(pkg, export_i32, slot) {
                if looks_barrel {
                    found_barrel = Some(path);
                } else if looks_elem {
                    found_elem = Some(path);
                }
            }
        }
    }

    (found_barrel, found_elem)
}

fn slot_query<'a>(
    slot: &'a LoadoutSlot,
    barrel_part: Option<&'a str>,
    elemental_part: Option<&'a str>,
) -> WeaponPackageQuery<'a> {
    let elem_hint = slot.card_element.as_deref().map(DamageElement::from_str_lossy);
    let status_dps = slot
        .card_status_dps
        .map(f64::from)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let status_chance = slot
        .card_status_chance
        .map(|c| (f64::from(c) / 100.0).clamp(0.0, 1.0))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let status_duration_s = if status_dps > 0.0 || status_chance > 0.0 {
        elem_hint.map_or(0.0, default_status_duration_s)
    } else {
        0.0
    };
    let mut q = WeaponPackageQuery::new(slot.weapon_type_path.as_deref().unwrap_or(""));
    q.barrel_part = barrel_part;
    q.elemental_part = elemental_part;
    q.manufacturer = Some(slot.manufacturer.as_str());
    q.element_hint = elem_hint;
    q.card_damage = slot.stats.damage;
    q.status_dps = status_dps;
    q.status_duration_s = status_duration_s;
    q.status_chance = status_chance;
    q
}

/// Extracts a generic, part-driven [`WeaponFiringProfile`] for `slot` from its owning package `primary_pkg` and
/// optional base `startup_pkg` (used for `Default__<Class>` defaults and cross-package base `WeaponTypeDefinition`
/// inheritance on DLC weapons).
pub fn extract_slot_firing_profile_from_packages(
    slot: &LoadoutSlot,
    primary_pkg: &Package,
    startup_pkg: Option<&Package>,
    explicit_parts: Option<&[(String, String)]>,
) -> WeaponFiringProfile {
    let (explicit_barrel, explicit_elem) = match explicit_parts {
        Some(parts) => (
            parts
                .iter()
                .find(|(s, _)| s.eq_ignore_ascii_case("Barrel"))
                .map(|(_, p)| p.clone()),
            parts
                .iter()
                .find(|(s, _)| s.eq_ignore_ascii_case("Elemental"))
                .map(|(_, p)| p.clone()),
        ),
        None => (None, None),
    };

    let (mut barrel, mut elem) = (explicit_barrel, explicit_elem);
    if barrel.is_none() || (elem.is_none() && slot.card_element.is_some()) {
        let (b, e) = resolve_slot_parts_from_package(primary_pkg, slot);
        if barrel.is_none() {
            barrel = b;
        }
        if elem.is_none() {
            elem = e;
        }
        if (barrel.is_none() || (elem.is_none() && slot.card_element.is_some()))
            && let Some(sp) = startup_pkg
            && !std::ptr::eq(primary_pkg, sp)
        {
            let (sb, se) = resolve_slot_parts_from_package(sp, slot);
            if barrel.is_none() {
                barrel = sb;
            }
            if elem.is_none() {
                elem = se;
            }
        }
    }

    let query = slot_query(slot, barrel.as_deref(), elem.as_deref());
    let defaults = startup_pkg.or(Some(primary_pkg));
    let mut profile = extract_firing_profile_from_package_objects(primary_pkg, defaults, &query);

    // Cross-package DLC weapon: WeaponTypeDefinition often lives in Startup.upk while the unique barrel/firing mode
    // lives in the DLC package. Merge WeaponType defaults from Startup.upk without overriding DLC barrel firing mode.
    if let Some(sp) = startup_pkg
        && !std::ptr::eq(primary_pkg, sp)
    {
        let wt_in_primary = slot
            .weapon_type_path
            .as_deref()
            .is_some_and(|wt| find_export_ci(primary_pkg, wt).is_some());
        if !wt_in_primary {
            let base = extract_firing_profile_from_package_objects(sp, Some(sp), &query);
            let default_hitscan = WeaponFiringProfile::default_hitscan();
            if (profile.max_range_uu - default_hitscan.max_range_uu).abs() < 1e-6 {
                profile.max_range_uu = base.max_range_uu;
            }
            if profile.quirks.dahl_ads_burst_count == 0 {
                profile.quirks.dahl_ads_burst_count = base.quirks.dahl_ads_burst_count;
            }
            profile.quirks.hyperion_reverse_recoil |= base.quirks.hyperion_reverse_recoil;
            profile.quirks.jakobs_semi_auto |= base.quirks.jakobs_semi_auto;
            if !profile.quirks.tediore_reload_throw.enabled && base.quirks.tediore_reload_throw.enabled {
                profile.quirks.tediore_reload_throw = base.quirks.tediore_reload_throw;
            }
            if !profile.spin_up.spins_up_to_full_rate && base.spin_up.spins_up_to_full_rate {
                profile.spin_up = base.spin_up;
            }
            let primary_had_custom_fm = profile.fire_kind != WeaponFireKind::InstantHit
                || profile.impact_splash.is_some()
                || !profile.pattern.lines.is_empty()
                || profile.trace_extent_uu > 0.0
                || profile.air_friction != 0.0
                || profile.max_bounces > 0;
            if !primary_had_custom_fm {
                profile.fire_kind = base.fire_kind;
                profile.speed_uu_s = base.speed_uu_s;
                profile.air_friction = base.air_friction;
                profile.gravity_scale = base.gravity_scale;
                profile.trace_extent_uu = base.trace_extent_uu;
                profile.max_lifetime_s = base.max_lifetime_s;
                profile.pattern = base.pattern;
                profile.impact_splash = base.impact_splash;
                profile.max_bounces = base.max_bounces;
            }
            if profile.element == DamageElement::Normal && base.element != DamageElement::Normal {
                profile.element = base.element;
            }
            if profile.status.is_none() && base.status.is_some() {
                profile.status = base.status;
            }
        }
    }

    profile
}

/// Extracts and attaches a generic part-driven [`WeaponFiringProfile`] onto every slot in `loadout` from the
/// installed cooked `.upk` packages (using `Startup.upk` only when `scope == BaseStartupOnly`, and also loading the
/// owning DLC `.upk` for any DLC balance when `scope == BaseAndDlc`). Falls back cleanly to
/// [`fallback_firing_profile_for_slot`] when packages are absent (e.g. synthetic tests).
pub fn populate_loadout_firing_profiles(
    loadout: &mut PlayLoadout,
    cooked_or_install: &std::path::Path,
    scope: WeaponRegistryScope,
    weapon_override_spec: Option<&WeaponSpec>,
) {
    let startup_path = crate::loadout::discover_weapon_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly)
        .into_iter()
        .next();
    let startup_pkg = startup_path.as_deref().and_then(|p| Package::load(p).ok());

    let mut balance_to_pkg_path: DetMap<String, PathBuf> = DetMap::new();
    let needs_dlc_catalog = scope == WeaponRegistryScope::BaseAndDlc
        && loadout.slots.iter().any(|slot| {
            slot.balance_path.as_deref().is_some_and(|bp| {
                startup_pkg
                    .as_deref()
                    .is_none_or(|sp| find_export_ci(sp, bp).is_none())
            })
        });
    if needs_dlc_catalog
        && let Ok(catalog) = crate::loadout::list_weapon_balances(cooked_or_install, WeaponRegistryScope::BaseAndDlc)
    {
        for entry in catalog {
            if !entry.source_package.as_os_str().is_empty() {
                balance_to_pkg_path.insert(entry.balance_path.to_ascii_lowercase(), entry.source_package);
            }
        }
    }
    let mut extra_pkgs: DetMap<PathBuf, Arc<Package>> = DetMap::new();

    for (idx, slot) in loadout.slots.iter_mut().enumerate() {
        let explicit_parts = if idx == 0 {
            weapon_override_spec.map(|s| s.parts.as_slice())
        } else {
            None
        };
        let owner_path = slot
            .balance_path
            .as_deref()
            .and_then(|bp| balance_to_pkg_path.get(&bp.to_ascii_lowercase()))
            .cloned();
        let owner_pkg = owner_path.and_then(|p| {
            if startup_path.as_ref() == Some(&p) {
                startup_pkg.clone()
            } else if let Some(cached) = extra_pkgs.get(&p) {
                Some(Arc::clone(cached))
            } else {
                let loaded = Package::load(&p).ok()?;
                extra_pkgs.insert(p, Arc::clone(&loaded));
                Some(loaded)
            }
        });
        let primary = owner_pkg.as_deref().or(startup_pkg.as_deref());
        let profile = match primary {
            Some(pkg) => extract_slot_firing_profile_from_packages(
                slot,
                pkg,
                startup_pkg.as_deref(),
                explicit_parts,
            ),
            None => fallback_firing_profile_for_slot(slot),
        };
        attach_firing_profile_to_slot(slot, profile);
    }
}

/// Extracts a [`WeaponFiringProfile`] for a standalone `--weapon FILE` [`WeaponSpec`] from `Startup.upk` (falling back
/// cleanly to manufacturer quirks + hitscan when packages are absent).
pub fn extract_weapon_spec_firing_profile(
    cooked_or_install: &std::path::Path,
    spec: &WeaponSpec,
    stats: &WeaponStats,
) -> WeaponFiringProfile {
    let barrel = spec
        .parts
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case("Barrel"))
        .map(|(_, p)| p.as_str());
    let elem = spec
        .parts
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case("Elemental"))
        .map(|(_, p)| p.as_str());
    let mut query = WeaponPackageQuery::new(&spec.definition);
    query.barrel_part = barrel;
    query.elemental_part = elem;
    query.manufacturer = spec.manufacturer.as_deref();
    query.card_damage = stats.damage;
    if let Some(startup_path) =
        crate::loadout::discover_weapon_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly)
            .into_iter()
            .next()
        && let Ok(pkg) = Package::load(&startup_path)
    {
        return extract_firing_profile_from_package_objects(&pkg, Some(&pkg), &query);
    }
    let mut fallback = WeaponFiringProfile::default_hitscan();
    if let Some(mfr) = spec.manufacturer.as_deref() {
        fallback.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    } else {
        fallback.quirks = ManufacturerQuirks::for_manufacturer_name(&spec.definition);
    }
    fallback
}

/// Per-frame live projectile & explosion visual samples published from [`PlayWorld`] to [`PlayDrawer`] over
/// [`ActionBridge`] (zero overhead when no projectiles or explosions are active; lane W2B, **UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectileVisualFrame {
    pub samples: Vec<ProjectileRenderSample>,
    pub explosions: Vec<ExplosionVfxEvent>,
    pub impacts: Vec<([f32; 3], [f32; 3], DamageElement)>,
    pub elemental_tracers: Vec<([f32; 3], [f32; 3], DamageElement)>,
}

impl ProjectileVisualFrame {
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
            && self.explosions.is_empty()
            && self.impacts.is_empty()
            && self.elemental_tracers.is_empty()
    }
}

/// Source channel of a host-side projectile or elemental status damage event (lane W2B; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileDamageKind {
    Direct,
    Splash,
    StatusDot,
}

/// One live damage event applied to a host target by [`ProjectileWorld`] or [`TargetStatusTracker`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileDamageEvent {
    pub step: u64,
    pub target: ObjRef,
    pub target_name: String,
    pub kind: ProjectileDamageKind,
    pub element: DamageElement,
    pub damage: f64,
    pub is_crit: bool,
    pub killed: bool,
}

/// Hard cap on retained [`ProjectileDamageEvent`] log entries in [`PlayWorld`] so long runs stay bounded.
const MAX_PROJECTILE_DAMAGE_LOG: usize = 512;

/// Host-side combat target registry mapping live enemy snapshots and synthetic test targets to deterministic
/// [`ObjRef`] handles for [`ProjectileWorld`] and [`TargetStatusTracker`] (host stand-in, **UNVERIFIED**).
struct HostCombatTarget {
    obj: ObjRef,
    name: String,
    location: V3,
    shape: Shape,
    hp: f64,
    max_hp: f64,
    surface: TargetSurface,
    alive: bool,
    present: bool,
    from_snapshot: bool,
}

struct HostTargetRegistry {
    space: ObjectSpace,
    dummy_cls: ClassId,
    targets: Vec<HostCombatTarget>,
}

impl HostTargetRegistry {
    fn new() -> Self {
        let mut space = ObjectSpace::new();
        let dummy_cls = space
            .classes
            .define("OpenWillow.HostCombatTarget", None, Vec::new())
            .expect("synthetic HostCombatTarget class");
        Self { space, dummy_cls, targets: Vec::new() }
    }

    fn register(
        &mut self,
        name: impl Into<String>,
        location: V3,
        shape: Shape,
        max_hp: f64,
        surface: TargetSurface,
        from_snapshot: bool,
    ) -> ObjRef {
        let name = name.into();
        let hp = if max_hp.is_finite() && max_hp > 0.0 { max_hp } else { 100.0 };
        let idx = self.targets.len();
        let obj = self
            .space
            .alloc(self.dummy_cls, &format!("Target_{idx}"), None, Origin::Runtime)
            .expect("allocate HostCombatTarget");
        self.targets.push(HostCombatTarget {
            obj,
            name,
            location,
            shape,
            hp,
            max_hp: hp,
            surface,
            alive: true,
            present: true,
            from_snapshot,
        });
        obj
    }

    /// Synchronizes snapshot-backed targets from `snaps`, pruning any despawned/hidden snapshot enemies so they never
    /// leave ghost hitboxes and re-applying locally killed dead pose state back onto `snaps` so killed enemies do not
    /// snap back to `Alive` on the next `GameplayWorld` tick (host stand-in, **UNVERIFIED**).
    fn sync_from_pawn_snapshots(&mut self, snaps: &mut [WorldPawnSnapshot]) {
        for target in &mut self.targets {
            if target.from_snapshot {
                target.present = false;
            }
        }
        for snap in snaps.iter_mut() {
            if snap.role != PawnRole::Enemy
                || !snap.visible.unwrap_or(true)
                || world_sync::is_friendly_npc_hint(&snap.actor.path, snap.actor.archetype.as_deref())
            {
                continue;
            }
            let loc_f = snap.actor.location;
            if !loc_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let loc = [f64::from(loc_f[0]), f64::from(loc_f[1]), f64::from(loc_f[2])];
            if let Some(existing) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == snap.actor.path) {
                existing.location = loc;
                existing.present = true;
                if snap.pose_state == PawnPoseState::Dead {
                    existing.alive = false;
                } else if !existing.alive {
                    // Preserve local projectile/splash/DOT kill across GameplayWorld snapshot refreshes.
                    snap.pose_state = PawnPoseState::Dead;
                }
            } else if snap.pose_state == PawnPoseState::Alive {
                self.register(
                    snap.actor.path.clone(),
                    loc,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    100.0,
                    TargetSurface::Flesh,
                    true,
                );
            }
        }
    }

    /// Synchronizes snapshot-backed targets from authoritative `GameplayWorld` snapshots + live VM health pools
    /// (lane A1/A3; **UNVERIFIED**). Dead or despawned VM enemies are marked `!alive` and cleared from
    /// `status_tracker`, while live VM enemies mirror their real VM `HealthPool` instead of a fixed 100-HP stand-in.
    fn sync_from_vm_snapshots(
        &mut self,
        snaps: &[WorldPawnSnapshot],
        pawn_health: &[(String, f32, f32)],
        status_tracker: &mut TargetStatusTracker,
    ) {
        for target in &mut self.targets {
            if target.from_snapshot {
                target.present = false;
            }
        }
        for snap in snaps {
            if snap.role != PawnRole::Enemy
                || !snap.visible.unwrap_or(true)
                || world_sync::is_friendly_npc_hint(&snap.actor.path, snap.actor.archetype.as_deref())
            {
                continue;
            }
            let loc_f = snap.actor.location;
            if !loc_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let loc = [f64::from(loc_f[0]), f64::from(loc_f[1]), f64::from(loc_f[2])];
            let vm_hp = pawn_health
                .iter()
                .find(|(path, _, _)| path == &snap.actor.path)
                .map(|(_, cur, max)| (f64::from(*cur).max(0.0), f64::from(*max).max(0.0)));
            let vm_alive = snap.pose_state != PawnPoseState::Dead;
            if let Some(existing) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == snap.actor.path) {
                existing.location = loc;
                existing.present = true;
                if let Some((cur, max)) = vm_hp {
                    existing.hp = cur;
                    if max > 0.0 {
                        existing.max_hp = max;
                    }
                }
                if !vm_alive {
                    existing.alive = false;
                    existing.hp = 0.0;
                    status_tracker.clear_target(existing.obj);
                } else {
                    existing.alive = true;
                }
            } else if snap.pose_state == PawnPoseState::Alive {
                let max_hp = vm_hp.map(|(_, m)| m).filter(|&m| m > 0.0).unwrap_or(100.0);
                let obj = self.register(
                    snap.actor.path.clone(),
                    loc,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    max_hp,
                    TargetSurface::Flesh,
                    true,
                );
                if let Some((cur, _)) = vm_hp
                    && let Some(added) = self.targets.iter_mut().find(|t| t.obj == obj)
                {
                    added.hp = cur;
                }
            }
        }
        for target in &mut self.targets {
            if target.from_snapshot && !target.present {
                target.alive = false;
                status_tracker.clear_target(target.obj);
            }
        }
    }

    fn is_from_snapshot(&self, target: ObjRef) -> bool {
        self.targets
            .iter()
            .find(|t| t.obj == target)
            .is_some_and(|t| t.from_snapshot)
    }

    fn alive_target_info(&self, target: ObjRef) -> Option<(String, f64, f64)> {
        let entry = self.targets.iter().find(|t| t.obj == target && t.alive)?;
        Some((entry.name.clone(), entry.hp, entry.max_hp))
    }

    fn collect_pawn_targets(&self) -> Vec<PawnTarget> {
        self.targets
            .iter()
            .filter(|t| t.alive && t.present)
            .map(|t| match t.shape {
                Shape::Capsule { radius, half_height } => PawnTarget::capsule(t.obj, t.location, radius, half_height),
                Shape::Cylinder { radius, half_height } => PawnTarget::cylinder(t.obj, t.location, radius, half_height),
                _ => PawnTarget::cylinder(t.obj, t.location, 42.0, 82.0),
            })
            .collect()
    }

    fn target_surface(&self, target: ObjRef) -> TargetSurface {
        self.targets
            .iter()
            .find(|t| t.obj == target)
            .map_or(TargetSurface::Flesh, |t| t.surface)
    }

    fn target_health(&self, target: ObjRef) -> Option<f64> {
        self.targets.iter().find(|t| t.obj == target).map(|t| t.hp)
    }

    fn find_by_name(&self, name: &str) -> Option<ObjRef> {
        self.targets
            .iter()
            .find(|t| t.alive && t.name == name)
            .map(|t| t.obj)
    }

    fn apply_damage(&mut self, target: ObjRef, damage: f64) -> Option<(String, f64, f64, bool)> {
        if !(damage.is_finite() && damage >= 0.0) {
            return None;
        }
        let entry = self.targets.iter_mut().find(|t| t.obj == target && t.alive)?;
        let before = entry.hp;
        entry.hp = (entry.hp - damage).max(0.0);
        let killed = before > 0.0 && entry.hp <= 0.0;
        if killed {
            entry.alive = false;
        }
        Some((entry.name.clone(), entry.hp, entry.max_hp, killed))
    }

    /// Mirrors exact HP/max-HP/alive state from `SanctuaryRangeCombatState::pawn_health_table` into
    /// snapshot-backed entries so range targets match their configured HP even without a VM (lane SL3; UNVERIFIED).
    fn sync_range_health(&mut self, health_table: &[(String, f32, f32)]) {
        for (path, hp, max_hp) in health_table {
            if let Some(entry) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == *path) {
                let next_max = if max_hp.is_finite() && *max_hp > 0.0 {
                    f64::from(*max_hp)
                } else {
                    entry.max_hp
                };
                let next_hp = if hp.is_finite() {
                    f64::from(*hp).clamp(0.0, next_max)
                } else {
                    0.0
                };
                entry.max_hp = next_max;
                entry.hp = next_hp;
                entry.alive = next_hp > 0.0;
            }
        }
    }
}

/// Linear HDR RGB glow color for each Borderlands 2 damage element (clean-room host approximation, **UNVERIFIED**).
pub const fn element_vfx_color(element: DamageElement) -> [f32; 3] {
    match element {
        DamageElement::Normal => [2.4, 1.75, 0.65],
        DamageElement::Fire => [3.4, 1.05, 0.20],
        DamageElement::Shock => [0.45, 1.95, 3.80],
        DamageElement::Corrosive => [0.85, 3.30, 0.30],
        DamageElement::Slag => [2.45, 0.45, 3.60],
        DamageElement::Explosive => [3.60, 1.85, 0.32],
    }
}

/// True when `gun` carries any Wave-1 part-driven firing profile feature (in-flight bullets/rockets, splash, status,
/// pattern lines, wide trace extent, bounces/splits, spin-up, or Dahl/Hyperion/Jakobs/Tediore manufacturer quirks).
fn gun_uses_projectile_pipeline(gun: &Gun) -> bool {
    let Ok(ws) = gun.stats() else {
        return false;
    };
    let p = &ws.firing_profile;
    p.fire_kind != WeaponFireKind::InstantHit
        || p.impact_splash.is_some()
        || p.status.is_some()
        || p.quirks.tediore_reload_throw.enabled
        || p.quirks.dahl_ads_burst_count > 0
        || p.quirks.hyperion_reverse_recoil
        || p.quirks.jakobs_semi_auto
        || p.spin_up.spins_up_to_full_rate
        || !p.pattern.lines.is_empty()
        || p.trace_extent_uu > 0.0
        || p.max_bounces > 0
        || p.split_after_s.is_some()
        || p.element != DamageElement::Normal
}

// ------------------------------------------------------------------------------------------------------ input

/// Bridge carrying one-shot `E`/`R`/`F`, `1`..`4` slot selection, mouse-wheel slot cycle presses,
/// World-space 3rd-person Maya materialization state bridged from [`PlayWorld`] to [`PlayDrawer`]
/// during [`RespawnStage::ReMaterializing`] (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host visual framing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RerezMayaVisual {
    /// Pawn center location in uu (already includes smooth levitation lift during `progress` `0.15..0.85`).
    pub location: [f32; 3],
    /// Facing yaw in radians (outward from the Fast Travel station).
    pub yaw_rad: f32,
    /// Normalized `Player_ReRez` materialization progress in `0.0..=1.0`.
    pub progress: f32,
    /// Smooth zoom-in blend in `0.0..=1.0` over the final `0.5 s`.
    pub camera_zoom_blend: f32,
}

/// One 3D thumbnail descriptor for a Vending Machine stock cell or `ITEM OF THE DAY` box
/// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub enum VendorThumbItem {
    Weapon {
        item_id: u64,
        slot: LoadoutSlot,
    },
    Gear {
        item_id: u64,
        kind: GearSlotKind,
        spec: GearVisualSpec,
        rarity_color: [f32; 3],
    },
}

/// Per-frame 3D thumbnail payload for an open Vending Machine bridged from [`PlayWorld`] to
/// [`PlayDrawer`] (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VendorThumbPayload {
    /// Per-row 3D thumbnail item keyed by index into `VendorOverlayView::rows`.
    pub rows: BTreeMap<usize, VendorThumbItem>,
    /// Optional 3D thumbnail item for `VendorOverlayView::featured` (`ITEM OF THE DAY`).
    pub featured: Option<VendorThumbItem>,
    /// Optional Scaleform tab override (`Some(VendorMovieTab::BuyBack)` when on [`VendorPage::BuyBack`])
    /// pushed into `WindowedUiLayer::set_vendor_tab_override` (Wave 2 Q4, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub tab_override: Option<VendorMovieTab>,
}

/// Shared one-shot action bridge delivering `E` (interact), `R` (reload), `F` (Phaselock), weapon-slot inputs,
/// modal-menu cursor release state, ADS hold state, live projectile visuals, Fast Travel / Vendor / ReRez visuals,
/// and Inventory mouse commands between [`InputCollector`], [`PlayDrawer`], and [`PlayWorld::step`] without altering
/// `PlayInput`, `Snapshot`, or `app.rs` (lanes H-PLAY-SYNC, G4, INV3, P5, W2B, Wave 2).
#[derive(Debug, Clone, Default)]
pub struct ActionBridge {
    pending: Arc<Mutex<PlayActions>>,
    pending_inv_mouse: Arc<Mutex<Vec<InventoryMouseCommand>>>,
    pending_status_actions: Arc<Mutex<Vec<StatusMenuAction>>>,
    pending_skill_modifiers: Arc<Mutex<Option<LiveMayaSkillModifiers>>>,
    pending_vendor_clicks: Arc<Mutex<Vec<VendorClickAction>>>,
    pending_pause_clicks: Arc<Mutex<Vec<usize>>>,
    pending_front_end_actions: Arc<Mutex<Vec<FrontEndMenuAction>>>,
    pending_front_end_hover: Arc<Mutex<Option<usize>>>,
    pending_fast_travel_actions: Arc<Mutex<Vec<FastTravelAction>>>,
    pending_fast_travel_hover: Arc<Mutex<Option<usize>>>,
    fast_travel_menu: Arc<Mutex<Option<FastTravelMenuState>>>,
    vendor_details: Arc<Mutex<Option<VendorMovieDetails>>>,
    vendor_thumbs: Arc<Mutex<Option<VendorThumbPayload>>>,
    rerez_visual: Arc<Mutex<Option<RerezMayaVisual>>>,
    pending_respawn_notice: Arc<Mutex<Option<RespawnCostNotice>>>,
    skill_allocations_from_ui: Arc<Mutex<Option<(u32, Vec<SaveSkillAllocation>)>>>,
    skill_allocations_to_ui: Arc<Mutex<Option<(u32, Vec<SaveSkillAllocation>)>>>,
    session_save_out: Arc<Mutex<Option<PlayerSaveGame>>>,
    map_transition_out: Arc<Mutex<Option<MapTransitionRequest>>>,
    selected_vault_hunter: Arc<Mutex<Option<VaultHunterId>>>,
    modal_open: Arc<AtomicBool>,
    ads_held: Arc<AtomicBool>,
    interact_held: Arc<AtomicBool>,
    restore_grab_requested: Arc<AtomicBool>,
    projectile_visuals: Arc<Mutex<ProjectileVisualFrame>>,
}

impl ActionBridge {
    /// Records whether a modal overlay (Vendor, Inventory, or Pause Menu) is currently open so
    /// [`InputCollector`] releases cursor grab smoothly while the menu is open and restores play on close.
    pub fn set_modal_open(&self, open: bool) {
        self.modal_open.store(open, Ordering::Relaxed);
    }

    /// True when a modal overlay (Vendor, Inventory, or Pause Menu) is open and wants the cursor released.
    pub fn is_modal_open(&self) -> bool {
        self.modal_open.load(Ordering::Relaxed)
    }

    /// Requests that [`InputCollector`] re-capture the cursor once modal menus close (e.g. Pause -> Resume).
    pub fn request_grab_restore(&self) {
        self.restore_grab_requested.store(true, Ordering::Relaxed);
    }

    /// True if a cursor grab restore was requested by a resumed modal menu.
    pub fn is_grab_restore_requested(&self) -> bool {
        self.restore_grab_requested.load(Ordering::Relaxed)
    }

    /// Consumes a pending cursor grab restore request.
    pub fn take_grab_restore(&self) -> bool {
        self.restore_grab_requested.swap(false, Ordering::Relaxed)
    }

    /// Clears any pending cursor grab restore request (e.g. on focus loss).
    pub fn clear_grab_restore(&self) {
        self.restore_grab_requested.store(false, Ordering::Relaxed);
    }

    /// Publishes whether the interact key (`[E]`) is currently held (used for FFYL Give Up hold).
    pub fn set_interact_held(&self, held: bool) {
        self.interact_held.store(held, Ordering::Relaxed);
    }

    /// True while the interact key (`[E]`) is held.
    pub fn is_interact_held(&self) -> bool {
        self.interact_held.load(Ordering::Relaxed)
    }

    /// Queues a native Scaleform Vending Machine mouse click action for [`PlayWorld::step`].
    pub fn push_vendor_click(&self, action: VendorClickAction) {
        if let Ok(mut queue) = self.pending_vendor_clicks.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued native Scaleform Vending Machine mouse click actions.
    pub fn take_vendor_clicks(&self) -> Vec<VendorClickAction> {
        match self.pending_vendor_clicks.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Queues a Pause Menu entry index click for [`PlayWorld::step`].
    pub fn push_pause_click(&self, index: usize) {
        if let Ok(mut queue) = self.pending_pause_clicks.lock()
            && queue.len() < 64
        {
            queue.push(index);
        }
    }

    /// Drains queued Pause Menu entry index clicks.
    pub fn take_pause_clicks(&self) -> Vec<usize> {
        match self.pending_pause_clicks.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes whether the player is currently holding right mouse button to aim down sights (lane W2B).
    pub fn set_ads_held(&self, held: bool) {
        self.ads_held.store(held, Ordering::Relaxed);
    }

    /// True while right mouse button ADS is held during interactive play.
    pub fn is_ads_held(&self) -> bool {
        self.ads_held.load(Ordering::Relaxed)
    }

    /// Publishes a Vault Hunter class switch so [`PlayDrawer`] can update [`WindowedUiLayer`]'s Skills tab
    /// when installed class packages exist (lane WD-INT; **UNVERIFIED**).
    pub fn set_selected_vault_hunter(&self, hunter: VaultHunterId) {
        if let Ok(mut slot) = self.selected_vault_hunter.lock() {
            *slot = Some(hunter);
        }
    }

    /// Consumes a pending Vault Hunter class switch for [`PlayDrawer`] (lane WD-INT; **UNVERIFIED**).
    pub fn take_selected_vault_hunter(&self) -> Option<VaultHunterId> {
        self.selected_vault_hunter.lock().ok()?.take()
    }

    /// Publishes this frame's active projectile samples, explosions, and elemental tracers for [`PlayDrawer`].
    ///
    /// Always replaces `samples` (so expired projectiles clear immediately rather than lingering stale) and caps
    /// transient event queues so skipped/minimized frames never grow unbounded.
    pub fn push_projectile_visuals(&self, frame: ProjectileVisualFrame) {
        const MAX_QUEUED_EXPLOSIONS: usize = 64;
        const MAX_QUEUED_IMPACTS: usize = 256;
        const MAX_QUEUED_TRACERS: usize = 256;
        fn extend_capped<T>(dst: &mut Vec<T>, src: Vec<T>, cap: usize) {
            if src.is_empty() {
                return;
            }
            dst.extend(src);
            if dst.len() > cap {
                let drop = dst.len() - cap;
                dst.drain(0..drop);
            }
        }
        if let Ok(mut slot) = self.projectile_visuals.lock() {
            slot.samples = frame.samples;
            extend_capped(&mut slot.explosions, frame.explosions, MAX_QUEUED_EXPLOSIONS);
            extend_capped(&mut slot.impacts, frame.impacts, MAX_QUEUED_IMPACTS);
            extend_capped(&mut slot.elemental_tracers, frame.elemental_tracers, MAX_QUEUED_TRACERS);
        }
    }

    /// Drains any pending projectile/explosion visual frame queued by [`PlayWorld`].
    pub fn take_projectile_visuals(&self) -> Option<ProjectileVisualFrame> {
        let mut slot = self.projectile_visuals.lock().ok()?;
        if slot.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut *slot))
        }
    }

    /// Records any pressed flags and slot-selection changes from `actions`.
    pub fn push(&self, actions: PlayActions) {
        if !actions.any() {
            return;
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.interact |= actions.interact;
            pending.reload |= actions.reload;
            pending.phaselock |= actions.phaselock;
            if let Some(slot) = actions.slot_select {
                pending.slot_select = Some(slot);
                pending.slot_cycle = 0;
            }
            if actions.slot_cycle != 0 {
                pending.slot_cycle = pending.slot_cycle.saturating_add(actions.slot_cycle);
            }
            if actions.ui_nav != 0 {
                pending.ui_nav = pending.ui_nav.saturating_add(actions.ui_nav);
            }
            if actions.ui_nav_x != 0 {
                pending.ui_nav_x = pending.ui_nav_x.saturating_add(actions.ui_nav_x);
            }
            pending.ui_tab_toggle |= actions.ui_tab_toggle;
            pending.ui_confirm |= actions.ui_confirm;
            pending.ui_cancel |= actions.ui_cancel;
            pending.ui_inventory_toggle |= actions.ui_inventory_toggle;
            pending.ui_panel_switch |= actions.ui_panel_switch;
            pending.ui_compare |= actions.ui_compare;
            if actions.ui_sort != 0 {
                pending.ui_sort = pending.ui_sort.saturating_add(actions.ui_sort);
            }
            pending.ui_drop |= actions.ui_drop;
            pending.ui_unequip |= actions.ui_unequip;
            pending.ui_inspect |= actions.ui_inspect;
            if actions.ui_zoom != 0 {
                pending.ui_zoom = pending.ui_zoom.saturating_add(actions.ui_zoom);
            }
            pending.ui_mark_fav |= actions.ui_mark_fav;
            pending.ui_mark_junk |= actions.ui_mark_junk;
            if let Some(tab) = actions.ui_status_tab_hotkey {
                pending.ui_status_tab_hotkey = Some(tab);
            }
            if actions.ui_status_tab_cycle != 0 {
                pending.ui_status_tab_cycle = pending
                    .ui_status_tab_cycle
                    .saturating_add(actions.ui_status_tab_cycle);
            }
            pending.ui_skill_confirm |= actions.ui_skill_confirm;
            pending.ui_skill_overview |= actions.ui_skill_overview;
            pending.grenade_throw |= actions.grenade_throw;
            pending.melee |= actions.melee;
            if let Some(ads) = actions.ads_held {
                pending.ads_held = Some(ads);
            }
        }
    }

    /// Drains all recorded action flags and slot changes since the previous take.
    pub fn take(&self) -> PlayActions {
        match self.pending.lock() {
            Ok(mut pending) => std::mem::take(&mut *pending),
            Err(_) => PlayActions::default(),
        }
    }

    /// Queues one typed Inventory mouse interaction command from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_inventory_mouse(&self, cmd: InventoryMouseCommand) {
        if let Ok(mut queue) = self.pending_inv_mouse.lock() {
            // Coalesce consecutive InspectOrbit or Hover commands so rapid pointer motion stays O(1).
            match (queue.last_mut(), cmd) {
                (
                    Some(InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths: py,
                        dpitch_tenths: pp,
                    }),
                    InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths,
                        dpitch_tenths,
                    },
                ) => {
                    *py = py.saturating_add(dyaw_tenths);
                    *pp = pp.saturating_add(dpitch_tenths);
                }
                (
                    Some(InventoryMouseCommand::HoverEquipped(prev)),
                    InventoryMouseCommand::HoverEquipped(next),
                ) => {
                    *prev = next;
                }
                (
                    Some(InventoryMouseCommand::HoverBackpackRow(prev)),
                    InventoryMouseCommand::HoverBackpackRow(next),
                ) => {
                    *prev = next;
                }
                _ => queue.push(cmd),
            }
        }
    }

    /// Drains all queued Inventory mouse interaction commands in FIFO order.
    pub fn take_inventory_mouse(&self) -> Vec<InventoryMouseCommand> {
        match self.pending_inv_mouse.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes ordered [`StatusMenuAction`] commands emitted by [`PlayWorld`] for [`PlayDrawer`]
    /// (capped at 256 queued commands so minimized frames never grow unbounded; lane A6).
    pub fn push_status_menu_actions(&self, actions: Vec<StatusMenuAction>) {
        const MAX_QUEUED_STATUS_ACTIONS: usize = 256;
        if actions.is_empty() {
            return;
        }
        if let Ok(mut queue) = self.pending_status_actions.lock() {
            queue.extend(actions);
            if queue.len() > MAX_QUEUED_STATUS_ACTIONS {
                let drop = queue.len() - MAX_QUEUED_STATUS_ACTIONS;
                queue.drain(0..drop);
            }
        }
    }

    /// Drains all queued [`StatusMenuAction`] commands in FIFO order for [`WindowedUiLayer`].
    pub fn take_status_menu_actions(&self) -> Vec<StatusMenuAction> {
        match self.pending_status_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes updated [`LiveMayaSkillModifiers`] from [`PlayDrawer`] whenever
    /// `MayaSkillTreeState::revision()` changes (O(1) event-driven, 0 idle work; lane SM2).
    pub fn push_skill_modifiers(&self, mods: LiveMayaSkillModifiers) {
        if let Ok(mut slot) = self.pending_skill_modifiers.lock() {
            *slot = Some(mods);
        }
    }

    /// Drains the latest published [`LiveMayaSkillModifiers`] for [`PlayWorld::step`], if updated.
    pub fn take_skill_modifiers(&self) -> Option<LiveMayaSkillModifiers> {
        self.pending_skill_modifiers.lock().ok()?.take()
    }

    /// Publishes the live Fast Travel menu snapshot (`Some` when open, `None` when closed) for [`PlayDrawer`].
    pub fn set_fast_travel_menu(&self, state: Option<FastTravelMenuState>) {
        if let Ok(mut slot) = self.fast_travel_menu.lock() {
            *slot = state;
        }
    }

    /// Reads the latest Fast Travel menu snapshot for [`PlayDrawer`].
    pub fn get_fast_travel_menu(&self) -> Option<FastTravelMenuState> {
        self.fast_travel_menu.lock().ok()?.clone()
    }

    /// Queues a native Scaleform Fast Travel click action from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_fast_travel_action(&self, action: FastTravelAction) {
        if let Ok(mut queue) = self.pending_fast_travel_actions.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued Fast Travel mouse click actions.
    pub fn take_fast_travel_actions(&self) -> Vec<FastTravelAction> {
        match self.pending_fast_travel_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes a hovered location index from [`Bl2FastTravelMovieDriver::pointer_move`].
    pub fn set_fast_travel_hover(&self, selected: usize) {
        if let Ok(mut slot) = self.pending_fast_travel_hover.lock() {
            *slot = Some(selected);
        }
    }

    /// Drains the latest Fast Travel hover location index, if updated.
    pub fn take_fast_travel_hover(&self) -> Option<usize> {
        self.pending_fast_travel_hover.lock().ok()?.take()
    }

    /// Publishes rich [`VendorMovieDetails`] for [`PlayDrawer`] / [`WindowedUiLayer`].
    pub fn set_vendor_details(&self, details: Option<VendorMovieDetails>) {
        if let Ok(mut slot) = self.vendor_details.lock() {
            *slot = details;
        }
    }

    /// Reads the latest [`VendorMovieDetails`] snapshot.
    pub fn get_vendor_details(&self) -> Option<VendorMovieDetails> {
        self.vendor_details.lock().ok()?.clone()
    }

    /// Publishes the open Vending Machine's 3D thumbnail payload for [`PlayDrawer`].
    pub fn set_vendor_thumbs(&self, payload: Option<VendorThumbPayload>) {
        if let Ok(mut slot) = self.vendor_thumbs.lock() {
            *slot = payload;
        }
    }

    /// Reads the open Vending Machine's 3D thumbnail payload.
    pub fn get_vendor_thumbs(&self) -> Option<VendorThumbPayload> {
        self.vendor_thumbs.lock().ok()?.clone()
    }

    /// Publishes the live 3rd-person `Player_ReRez` Maya visual state (`None` outside `ReMaterializing`).
    pub fn set_rerez_visual(&self, visual: Option<RerezMayaVisual>) {
        if let Ok(mut slot) = self.rerez_visual.lock() {
            *slot = visual;
        }
    }

    /// Reads the live 3rd-person `Player_ReRez` Maya visual state.
    pub fn get_rerez_visual(&self) -> Option<RerezMayaVisual> {
        *self.rerez_visual.lock().ok()?
    }

    /// Queues the one-shot post-respawn `Reconstruction` cost notice for [`PlayDrawer`] / [`Bl2HudDriver`].
    pub fn push_respawn_cost_notice(&self, notice: RespawnCostNotice) {
        if let Ok(mut slot) = self.pending_respawn_notice.lock() {
            *slot = Some(notice);
        }
    }

    /// Drains any pending post-respawn `Reconstruction` cost notice.
    pub fn take_respawn_cost_notice(&self) -> Option<RespawnCostNotice> {
        self.pending_respawn_notice.lock().ok()?.take()
    }

    /// Queues a Front-End Title Menu mouse click action from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_front_end_action(&self, action: FrontEndMenuAction) {
        if let Ok(mut queue) = self.pending_front_end_actions.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued Front-End Title Menu click actions.
    pub fn take_front_end_actions(&self) -> Vec<FrontEndMenuAction> {
        match self.pending_front_end_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Updates hovered row index inside the open Front-End Title Menu from pointer motion.
    pub fn set_front_end_hover(&self, selected: usize) {
        if let Ok(mut slot) = self.pending_front_end_hover.lock() {
            *slot = Some(selected);
        }
    }

    /// Consumes the latest hovered row index for the Front-End Title Menu, if any.
    pub fn take_front_end_hover(&self) -> Option<usize> {
        self.pending_front_end_hover.lock().ok()?.take()
    }

    /// Publishes `(unspent_points, allocations)` from `WindowedUiLayer::skill_tree()` into `PlayWorld`
    /// so `export_host_save` captures live skill allocations.
    pub fn set_skill_allocations_from_ui(&self, unspent: u32, allocations: Vec<SaveSkillAllocation>) {
        if let Ok(mut slot) = self.skill_allocations_from_ui.lock() {
            *slot = Some((unspent, allocations));
        }
    }

    /// Drains the latest skill allocations published by `PlayDrawer`.
    pub fn take_skill_allocations_from_ui(&self) -> Option<(u32, Vec<SaveSkillAllocation>)> {
        self.skill_allocations_from_ui.lock().ok()?.take()
    }

    /// Queues restored `(level, allocations)` from `PlayWorld::import_host_save` for `PlayDrawer`
    /// to replay onto `WindowedUiLayer::skill_tree_mut()`.
    pub fn set_skill_allocations_to_ui(&self, level: u32, allocations: Vec<SaveSkillAllocation>) {
        if let Ok(mut slot) = self.skill_allocations_to_ui.lock() {
            *slot = Some((level, allocations));
        }
    }

    /// Drains restored skill allocations for `PlayDrawer`.
    pub fn take_skill_allocations_to_ui(&self) -> Option<(u32, Vec<SaveSkillAllocation>)> {
        self.skill_allocations_to_ui.lock().ok()?.take()
    }

    /// Stores the final exported `PlayerSaveGame` snapshot when a play session exits or transitions maps.
    pub fn set_session_save(&self, save: PlayerSaveGame) {
        if let Ok(mut slot) = self.session_save_out.lock() {
            *slot = Some(save);
        }
    }

    /// Reads and takes the final exported `PlayerSaveGame` snapshot after `app::run_play` returns.
    pub fn take_session_save(&self) -> Option<PlayerSaveGame> {
        self.session_save_out.lock().ok()?.take()
    }

    /// Stores a pending cross-map [`MapTransitionRequest`] once the New-U travel wormhole finishes.
    pub fn set_map_transition(&self, req: MapTransitionRequest) {
        if let Ok(mut slot) = self.map_transition_out.lock() {
            *slot = Some(req);
        }
    }

    /// Reads and takes any pending cross-map [`MapTransitionRequest`] after `app::run_play` returns.
    pub fn take_map_transition(&self) -> Option<MapTransitionRequest> {
        self.map_transition_out.lock().ok()?.take()
    }
}

/// Host-side input: winit events in, one [`PlayInput`] per frame out (module documentation).
#[derive(Debug, Clone, Default)]
pub struct InputCollector {
    /// The player drives the pawn (not a scripted run): movement keys count and the cursor is wanted at start.
    interactive: bool,
    held: PlayInput,
    jump: bool,
    toggle_fly: bool,
    /// Turn not yet sent, rotator units (yaw, pitch), with the fraction kept.
    turn: [f64; 2],
    want_grab: bool,
    /// Whether mouse motion turns the view: set by the host from the grab it got.
    look: bool,
    /// Temporary drag-look while holding right mouse button with the cursor ungrabbed (`!self.look`).
    drag_look: bool,
    /// Aim-down-sights held (right mouse button while cursor is grabbed in interactive play; lane W2B).
    ads_held: bool,
    /// Tracks whether `take_actions()` last emitted `ads_held: Some(true)` so release emits `Some(false)` once.
    ads_held_sent: bool,
    /// Held arrow keys for keyboard look backup (yaw left/right, pitch up/down).
    arrow_left: bool,
    arrow_right: bool,
    arrow_up: bool,
    arrow_down: bool,
    /// The trigger was pressed since the last message (a click shorter than a frame still counts).
    fire_press: bool,
    /// Grenade throw (`G`) pressed since the last message when no modal menu is open (lane WD-INT; UNVERIFIED).
    grenade_throw: bool,
    /// Melee strike (`V`) pressed since the last message when no modal menu is open (lane WD-INT; UNVERIFIED).
    melee: bool,
    /// Interact (`E`) held state for FFYL Give Up hold progression (Wave 2).
    interact_held: bool,
    /// Interact (`E`), reload (`R`), and Phaselock (`F`) presses latched since the last message (lane H-PLAY-SYNC).
    interact: bool,
    reload: bool,
    phaselock: bool,
    /// Direct 1-based weapon slot press (`1`..`4`) and mouse-wheel scroll cycle delta latched since last message (G4).
    slot_select: Option<u8>,
    slot_cycle: i32,
    /// Vendor/Inventory overlay navigation/confirm/cancel presses latched since the last message (lanes I2/P5).
    ui_nav: i32,
    ui_nav_x: i32,
    ui_tab_toggle: bool,
    ui_confirm: bool,
    ui_cancel: bool,
    /// Inventory overlay toggle/panel/compare/sort/drop/unequip/inspect/zoom/mark presses latched since last message.
    ui_inventory_toggle: bool,
    ui_panel_switch: bool,
    ui_compare: bool,
    ui_sort: i32,
    ui_drop: bool,
    ui_unequip: bool,
    ui_inspect: bool,
    ui_zoom: i32,
    ui_mark_fav: bool,
    ui_mark_junk: bool,
    /// Direct StatusMenu tab hotkeys (`K`/`M`/`L`/`B`), tab cycling (`[`/`]`, `,`/`.`), and Skills Space confirm (lane A6).
    ui_status_tab_hotkey: Option<StatusMenuTab>,
    ui_status_tab_cycle: i32,
    ui_skill_confirm: bool,
    ui_skill_overview: bool,
    /// Optional bridge delivering one-shot action presses to `PlayWorld` during `take()`.
    action_bridge: Option<ActionBridge>,
}

impl InputCollector {
    /// A collector for an interactive run (it wants the cursor at once) or a scripted one (keys other than Escape and
    /// F1 do nothing, and the cursor is left alone).
    pub fn new(interactive: bool) -> InputCollector {
        InputCollector { interactive, want_grab: interactive, ..InputCollector::default() }
    }

    /// Connects an [`ActionBridge`] so [`InputCollector::take`] forwards `E`/`R`/`F` and weapon-slot inputs to [`PlayWorld`].
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> InputCollector {
        self.action_bridge = Some(bridge);
        self
    }

    /// Drains pending `E` (interact), `R` (reload), `F` (Phaselock), weapon-slot, and vendor-UI inputs directly.
    pub fn take_actions(&mut self) -> PlayActions {
        let mut actions = PlayActions::new(
            std::mem::take(&mut self.interact),
            std::mem::take(&mut self.reload),
            std::mem::take(&mut self.phaselock),
        );
        actions.slot_select = self.slot_select.take();
        actions.slot_cycle = std::mem::take(&mut self.slot_cycle);
        actions.ui_nav = std::mem::take(&mut self.ui_nav);
        actions.ui_nav_x = std::mem::take(&mut self.ui_nav_x);
        actions.ui_tab_toggle = std::mem::take(&mut self.ui_tab_toggle);
        actions.ui_confirm = std::mem::take(&mut self.ui_confirm);
        actions.ui_cancel = std::mem::take(&mut self.ui_cancel);
        actions.ui_inventory_toggle = std::mem::take(&mut self.ui_inventory_toggle);
        actions.ui_panel_switch = std::mem::take(&mut self.ui_panel_switch);
        actions.ui_compare = std::mem::take(&mut self.ui_compare);
        actions.ui_sort = std::mem::take(&mut self.ui_sort);
        actions.ui_drop = std::mem::take(&mut self.ui_drop);
        actions.ui_unequip = std::mem::take(&mut self.ui_unequip);
        actions.ui_inspect = std::mem::take(&mut self.ui_inspect);
        actions.ui_zoom = std::mem::take(&mut self.ui_zoom);
        actions.ui_mark_fav = std::mem::take(&mut self.ui_mark_fav);
        actions.ui_mark_junk = std::mem::take(&mut self.ui_mark_junk);
        actions.ui_status_tab_hotkey = self.ui_status_tab_hotkey.take();
        actions.ui_status_tab_cycle = std::mem::take(&mut self.ui_status_tab_cycle);
        actions.ui_skill_confirm = std::mem::take(&mut self.ui_skill_confirm);
        actions.ui_skill_overview = std::mem::take(&mut self.ui_skill_overview);
        actions.grenade_throw =
            std::mem::take(&mut self.grenade_throw) && !self.wants_cursor_released();
        actions.melee = std::mem::take(&mut self.melee) && !self.wants_cursor_released();
        let ads_now = self.ads_held && !self.wants_cursor_released();
        actions.ads_held = if ads_now {
            self.ads_held_sent = true;
            Some(true)
        } else if self.ads_held_sent {
            self.ads_held_sent = false;
            Some(false)
        } else {
            None
        };
        actions
    }

    /// True when an open modal menu (Inventory, Vendor, or Pause Menu) wants cursor grab released (lanes INV3/Wave 2).
    pub fn wants_cursor_released(&self) -> bool {
        self.action_bridge.as_ref().is_some_and(ActionBridge::is_modal_open)
    }

    pub fn wants_grab(&self) -> bool {
        let want = self.want_grab
            || (self.interactive
                && self
                    .action_bridge
                    .as_ref()
                    .is_some_and(ActionBridge::is_grab_restore_requested));
        want && !self.wants_cursor_released()
    }

    /// Whether temporary right-click drag-look is active while the cursor is ungrabbed.
    pub fn is_drag_looking(&self) -> bool {
        self.drag_look
    }

    /// Whether right-mouse Aim Down Sights (ADS) is currently held while cursor-grabbed (lane W2B).
    pub fn is_ads_held(&self) -> bool {
        self.ads_held
    }

    /// The host says whether mouse motion should turn the view (the cursor is grabbed, or grabbing was refused and
    /// the raw motion is used with a visible cursor).
    /// With the cursor let go (Escape, focus lost, a refused grab with no fallback) the trigger is let go too, so a
    /// held button does not keep firing behind the menu-less cursor (review r1 of PR #366).
    pub fn set_look(&mut self, look: bool) {
        self.look = look;
        if look {
            self.drag_look = false;
        } else {
            if !self.drag_look {
                self.turn = [0.0; 2];
            }
            self.held.fire = false;
            self.fire_press = false;
            self.ads_held = false;
            self.interact_held = false;
            self.grenade_throw = false;
            self.melee = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
                bridge.set_interact_held(false);
            }
        }
    }

    pub fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
        use winit::keyboard::PhysicalKey;
        match event {
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed, event.repeat, *is_synthetic);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                self.left_button(*state == ElementState::Pressed);
            }
            WindowEvent::MouseInput { state, button: MouseButton::Right, .. } => {
                self.right_button(*state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. } if self.interactive && self.look => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(pos) => pos.y,
                };
                if y.is_finite() && y.abs() > 1e-4 {
                    // Scroll up -> previous slot (-1), scroll down -> next slot (+1).
                    let step = if y > 0.0 { -1 } else { 1 };
                    self.slot_cycle = self.slot_cycle.saturating_add(step);
                }
            }
            WindowEvent::Focused(false) => self.focus_lost(),
            _ => {}
        }
    }

    /// A key went down (`down`) or up; `repeat` for the system's auto-repeat of a held key; `synthetic` for the
    /// presses and releases winit makes up when the window gains or loses focus with keys held. A made-up press is
    /// ignored, so coming back to the window with W or space held neither walks nor jumps (review r1 of PR #355);
    /// a made-up release still releases.
    pub fn key(&mut self, code: winit::keyboard::KeyCode, down: bool, repeat: bool, synthetic: bool) {
        use winit::keyboard::KeyCode;
        if down && synthetic {
            return;
        }
        let press = down && !repeat;
        let nav_fire = press || (self.wants_cursor_released() && down && repeat);
        match code {
            KeyCode::Escape if press => {
                if !self.wants_cursor_released() {
                    self.want_grab = false;
                }
                if self.interactive {
                    self.ui_cancel = true;
                }
            }
            KeyCode::F1 if press => self.toggle_fly = true,
            _ if !self.interactive => {}
            KeyCode::KeyW => {
                self.held.forward = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::KeyS => {
                self.held.back = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::KeyA => {
                self.held.left = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::KeyD => {
                self.held.right = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_add(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowUp => {
                self.arrow_up = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::ArrowDown => {
                self.arrow_down = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::ArrowLeft => {
                self.arrow_left = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowRight => {
                self.arrow_right = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_add(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::Tab if press => {
                self.ui_tab_toggle = true;
                self.ui_inventory_toggle = true;
            }
            KeyCode::KeyI if press => self.ui_inventory_toggle = true,
            KeyCode::KeyK if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::Skills),
            KeyCode::KeyM if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::Map),
            KeyCode::KeyL if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::MissionLog),
            KeyCode::KeyB if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::BadassRank),
            KeyCode::BracketLeft | KeyCode::Comma if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_sub(1);
            }
            KeyCode::BracketRight | KeyCode::Period if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_add(1);
            }
            KeyCode::KeyC if press => self.ui_compare = true,
            KeyCode::PageDown if press => self.ui_sort = self.ui_sort.saturating_add(1),
            KeyCode::PageUp if press => self.ui_sort = self.ui_sort.saturating_sub(1),
            KeyCode::KeyG if press => {
                self.ui_drop = true;
                if !self.wants_cursor_released() {
                    self.grenade_throw = true;
                }
            }
            KeyCode::KeyU | KeyCode::Backspace | KeyCode::Delete if press => self.ui_unequip = true,
            KeyCode::KeyV if press => {
                self.ui_mark_fav = true;
                if !self.wants_cursor_released() {
                    self.melee = true;
                }
            }
            KeyCode::KeyT | KeyCode::KeyX if press => self.ui_mark_junk = true,
            KeyCode::Equal | KeyCode::NumpadAdd if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_add(1);
            }
            KeyCode::Minus | KeyCode::NumpadSubtract if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::NumpadEnter if press => self.ui_confirm = true,
            KeyCode::KeyE => {
                self.held.up = down;
                self.interact_held = down;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_interact_held(down);
                }
                if press {
                    self.interact = true;
                }
            }
            KeyCode::KeyQ => {
                self.held.down = down;
                if press {
                    self.ui_drop = true;
                    self.ui_skill_overview = true;
                }
            }
            KeyCode::KeyR if press => self.reload = true,
            KeyCode::KeyF if press => {
                self.phaselock = true;
                self.ui_inspect = true;
            }
            KeyCode::Digit1 if press => self.slot_select = Some(1),
            KeyCode::Digit2 if press => self.slot_select = Some(2),
            KeyCode::Digit3 if press => self.slot_select = Some(3),
            KeyCode::Digit4 if press => self.slot_select = Some(4),
            KeyCode::ShiftLeft | KeyCode::ShiftRight => self.held.fast = down,
            KeyCode::Space if press => {
                self.jump = true;
                self.ui_skill_confirm = true;
            }
            _ => {}
        }
    }

    /// A left click in the window: an interactive run takes the cursor again.
    pub fn click(&mut self) {
        self.want_grab = self.interactive;
    }

    /// The left mouse button (lane H4-WEAPON): while the cursor is held (the view turns) it is the trigger; else a
    /// press only takes the cursor, so the click that takes it does not fire. A release always lets go of the
    /// trigger.
    pub fn left_button(&mut self, down: bool) {
        if !down {
            self.held.fire = false;
        } else if self.wants_cursor_released() {
            // Modal menu (Inventory / Vendor) is open: pointer clicks are routed to UI hit-testing, never weapon fire.
            self.held.fire = false;
            self.fire_press = false;
        } else if self.look && self.interactive {
            self.held.fire = true;
            self.fire_press = true;
        } else {
            self.click();
        }
    }

    /// The right mouse button: while grabbed (`self.look`), holding it engages Aim Down Sights (ADS, driving Dahl
    /// burst mode and tightened weapon bob; lane W2B). While ungrabbed (`!self.look`), holding it temporarily enables
    /// drag-look without needing cursor grab or confinement.
    pub fn right_button(&mut self, down: bool) {
        if !down {
            self.ads_held = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
            }
            if self.drag_look {
                self.drag_look = false;
                if !self.look {
                    self.turn = [0.0; 2];
                }
            }
        } else if self.wants_cursor_released() {
            self.ads_held = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
            }
        } else if self.interactive {
            if self.look {
                self.ads_held = true;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_ads_held(true);
                }
            } else {
                self.drag_look = true;
            }
        }
    }

    /// The window lost focus: every key counts as released, a pending jump is dropped, the cursor is let go.
    pub fn focus_lost(&mut self) {
        self.held = PlayInput::default();
        self.jump = false;
        self.arrow_left = false;
        self.arrow_right = false;
        self.arrow_up = false;
        self.arrow_down = false;
        self.drag_look = false;
        self.ads_held = false;
        self.interact_held = false;
        self.grenade_throw = false;
        self.melee = false;
        if let Some(bridge) = &self.action_bridge {
            bridge.set_ads_held(false);
            bridge.set_interact_held(false);
            bridge.clear_grab_restore();
        }
        self.turn = [0.0; 2];
        self.interact = false;
        self.reload = false;
        self.phaselock = false;
        self.slot_select = None;
        self.slot_cycle = 0;
        self.ui_nav = 0;
        self.ui_nav_x = 0;
        self.ui_tab_toggle = false;
        self.ui_confirm = false;
        self.ui_cancel = false;
        self.ui_inventory_toggle = false;
        self.ui_panel_switch = false;
        self.ui_compare = false;
        self.ui_sort = 0;
        self.ui_drop = false;
        self.ui_unequip = false;
        self.ui_inspect = false;
        self.ui_zoom = 0;
        self.ui_mark_fav = false;
        self.ui_mark_junk = false;
        self.ui_status_tab_hotkey = None;
        self.ui_status_tab_cycle = 0;
        self.ui_skill_confirm = false;
        self.ui_skill_overview = false;
        self.want_grab = false;
    }

    /// Mouse motion, pixels (right and down positive); counted while the host says the view turns or during
    /// temporary right-click drag-look.
    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        if (!self.look && !self.drag_look) || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
        self.turn[0] = clamp(self.turn[0] + dx * TURN_PER_PIXEL);
        // Mouse down is positive; pitch up is positive.
        self.turn[1] = clamp(self.turn[1] - dy * TURN_PER_PIXEL);
    }

    /// This frame's message: the held keys, the presses since the last one, and the whole rotator units turned (the
    /// fraction stays for the next frame). Uses a nominal 1/60 s step for held arrow-key look; windowed callers with
    /// a measured frame duration should use [`Self::take_with_dt`].
    pub fn take(&mut self) -> PlayInput {
        self.take_with_dt(Duration::from_secs_f64(step_seconds()))
    }

    /// Like [`Self::take`], scaling held keyboard arrow-key look by the measured frame duration `dt` (clamped to
    /// `0.1 s` so a stall frame cannot spin the view).
    pub fn take_with_dt(&mut self, dt: Duration) -> PlayInput {
        if self.interactive && self.look {
            let secs = dt.as_secs_f64().clamp(0.0, MAX_KEY_TURN_DT_SECS);
            let yaw_axis = i32::from(self.arrow_right) - i32::from(self.arrow_left);
            let pitch_axis = i32::from(self.arrow_up) - i32::from(self.arrow_down);
            let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
            if yaw_axis != 0 {
                self.turn[0] = clamp(self.turn[0] + f64::from(yaw_axis) * KEY_TURN_PER_SECOND * secs);
            }
            if pitch_axis != 0 {
                self.turn[1] = clamp(self.turn[1] + f64::from(pitch_axis) * KEY_TURN_PER_SECOND * secs);
            }
        }
        let whole = |v: f64| trunc_i32_f64(v.trunc());
        let (yaw, pitch) = (whole(self.turn[0]), whole(self.turn[1]));
        self.turn[0] -= f64::from(yaw);
        self.turn[1] -= f64::from(pitch);
        let mut out = self.held;
        // Held now, or pressed since the last message (review r1 of PR #366: a click shorter than a frame).
        // The latch is taken first: `held || take(..)` would skip the take while held and fire again next frame.
        let pressed = std::mem::take(&mut self.fire_press);
        out.fire = self.held.fire || pressed;
        out.jump = std::mem::take(&mut self.jump);
        if let Some(bridge) = &self.action_bridge {
            if bridge.take_grab_restore() && self.interactive {
                self.want_grab = true;
            }
            if self.wants_cursor_released() {
                self.ads_held = false;
                self.interact_held = false;
                self.grenade_throw = false;
                self.melee = false;
            }
            bridge.set_ads_held(self.ads_held);
            bridge.set_interact_held(self.interact_held);
            let mut actions = PlayActions::new(
                std::mem::take(&mut self.interact),
                std::mem::take(&mut self.reload),
                std::mem::take(&mut self.phaselock),
            );
            actions.slot_select = self.slot_select.take();
            actions.slot_cycle = std::mem::take(&mut self.slot_cycle);
            actions.ui_nav = std::mem::take(&mut self.ui_nav);
            actions.ui_nav_x = std::mem::take(&mut self.ui_nav_x);
            actions.ui_tab_toggle = std::mem::take(&mut self.ui_tab_toggle);
            actions.ui_confirm = std::mem::take(&mut self.ui_confirm);
            actions.ui_cancel = std::mem::take(&mut self.ui_cancel);
            actions.ui_inventory_toggle = std::mem::take(&mut self.ui_inventory_toggle);
            actions.ui_panel_switch = std::mem::take(&mut self.ui_panel_switch);
            actions.ui_compare = std::mem::take(&mut self.ui_compare);
            actions.ui_sort = std::mem::take(&mut self.ui_sort);
            actions.ui_drop = std::mem::take(&mut self.ui_drop);
            actions.ui_unequip = std::mem::take(&mut self.ui_unequip);
            actions.ui_inspect = std::mem::take(&mut self.ui_inspect);
            actions.ui_zoom = std::mem::take(&mut self.ui_zoom);
            actions.ui_mark_fav = std::mem::take(&mut self.ui_mark_fav);
            actions.ui_mark_junk = std::mem::take(&mut self.ui_mark_junk);
            actions.ui_status_tab_hotkey = self.ui_status_tab_hotkey.take();
            actions.ui_status_tab_cycle = std::mem::take(&mut self.ui_status_tab_cycle);
            actions.ui_skill_confirm = std::mem::take(&mut self.ui_skill_confirm);
            actions.ui_skill_overview = std::mem::take(&mut self.ui_skill_overview);
            actions.grenade_throw =
                std::mem::take(&mut self.grenade_throw) && !self.wants_cursor_released();
            actions.melee = std::mem::take(&mut self.melee) && !self.wants_cursor_released();
            bridge.push(actions);
        }
        out.toggle_fly = std::mem::take(&mut self.toggle_fly);
        out.yaw = yaw;
        out.pitch = pitch;
        out
    }
}

// ------------------------------------------------------------------------------------------------- simulation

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
    /// Tracks `(loadout_revision, active_slot_index)` last synchronized onto `ads_state` so per-tick
    /// stepping refreshes `(family, optic)` on slot/loadout changes without clobbering overrides (lane WE-INT).
    last_ads_weapon_key: Option<(u64, usize)>,
    /// Persistent script override for `ads_on` / `ads_off` play-script directives (lane WD-INT; **UNVERIFIED**).
    script_ads_override: Option<bool>,
    /// Map-extracted interactive loot containers registry (`E` to open + 3D pop-out drops; lane WD-INT / WD2; **UNVERIFIED**).
    loot_containers: LootContainerRegistry,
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
        if self.entered_live_play
            && self.pending_map_transition.is_none()
            && let Some(bridge) = self.action_bridge.as_ref()
        {
            let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
            bridge.set_session_save(save);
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
            status_tracker: TargetStatusTracker::new(),
            projectile_pattern_index: 0,
            empty_collision: CollisionWorld::new(Vec::new()),
            trigger_rng: GameRng::from_world_seed(0x5349_5246, ow_core::ParityMode::Off),
            target_registry: HostTargetRegistry::new(),
            pending_vm_projectile_hits: Vec::new(),
            projectile_damage_log: Vec::new(),
            last_projectile_samples: Vec::new(),
            last_projectile_explosions: Vec::new(),
            sanctuary_mission: None,
            sanctuary_mission_synced_rev: 0,
            sanctuary_range: SanctuaryRangeCombatState::empty(),
            host_down: HostPlayDownRuntime::default(),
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
            last_ads_weapon_key: None,
            script_ads_override: None,
            loot_containers: LootContainerRegistry::new(),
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
        }
    }

    /// Configures the map display label surfaced in the Pause Menu header (Wave 2).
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
            self.map_label = clean;
        }
        self
    }

    /// Configures the optional OWSV v1 save slot index for session persistence (lane WAB-INT; **UNVERIFIED**).
    pub fn with_save_slot(mut self, slot_id: Option<u32>) -> Self {
        self.save_slot_id = slot_id;
        self
    }

    /// Attaches a package-extracted `Menumap.upk` Front-End stage layout (camera rig & `PlayerStandIn`
    /// podium; lane WE-INT / WE3; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_menu_stage(mut self, stage: Option<MenuStageLayout>) -> Self {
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
        let mut fe = FrontEndMenuState::new(has_saved_session);
        fe.open = open;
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
        self.pending_continue_save = save;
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

    /// Active pending cross-map Fast Travel transition request, if any (lane WAB-INT; **UNVERIFIED**).
    pub fn pending_map_transition(&self) -> Option<&MapTransitionRequest> {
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

    /// Host-tracked player experience points persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub const fn player_experience(&self) -> i64 {
        self.player_experience
    }

    /// Visited Fast Travel teleporter identifiers persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub fn visited_teleporters(&self) -> &[String] {
        &self.visited_teleporters
    }

    /// Exports live `PlayWorld` progression, wallet, ammo pools, skills, Sanctuary mission status,
    /// backpack capacity, active weapon slot, and visited teleporters into an `OWSV` v1
    /// [`PlayerSaveGame`] snapshot (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub fn export_host_save(&self, slot_id: u32, map_name: &str) -> PlayerSaveGame {
        let level = self
            .sanctuary_mission
            .as_ref()
            .map(|m| m.to_mission_log_view().player_level)
            .unwrap_or(self.player_level)
            .max(self.player_level)
            .clamp(MIN_LEVEL, MAX_LEVEL);
        let experience = self.player_experience.max(0);
        let character_class = match self.front_end_menu.selected_class {
            VaultHunterClass::Siren => "GD_Siren.Character.CharClass_Siren",
            VaultHunterClass::Commando => "GD_Soldier.Character.CharClass_Soldier",
            VaultHunterClass::Gunzerker => "GD_Mercenary.Character.CharClass_Mercenary",
            VaultHunterClass::Assassin => "GD_Assassin.Character.CharClass_Assassin",
            VaultHunterClass::Mechromancer => "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
            VaultHunterClass::Psycho => "GD_Lilac_Psycho.Character.CharClass_Psycho",
        };
        let mut save = PlayerSaveGame::new(slot_id);
        save.schema_version = HOST_SESSION_VERSION;
        save.character.character_class = character_class.to_string();
        save.character.character_name =
            self.front_end_menu.selected_class.display_name().to_string();
        save.character.level = level;
        save.character.experience = experience;
        save.character.skill_points_unspent = self.saved_skill_points_unspent;
        save.character.head_customization.clear();
        save.character.skin_customization.clear();
        save.wallet.money = self.player_money;
        save.wallet.eridium = self.player_eridium;
        save.wallet.seraph_crystals = 0;
        save.wallet.torgue_tokens = 0;
        save.ammo_pools = AMMO_POOL_KEYS
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let cap = self.ammo_caps[i].max(0) as u32;
                let cur = (self.ammo_reserves[i].max(0) as u32).min(cap);
                SaveAmmoPool::new(*key, cur, cap, 0)
            })
            .collect();
        save.skills = self.saved_skill_allocations.clone();
        if let Some((stage, tracked)) = self
            .sanctuary_mission
            .as_ref()
            .map(|m| (m.stage(), m.tracked()))
            .or(self.saved_sanctuary_mission_state)
        {
            let (status, objective_progress) = match stage {
                SanctuaryFireMissionStage::NotStarted => (SaveMissionStatus::NotStarted, vec![0, 0]),
                SanctuaryFireMissionStage::GoToRange => (SaveMissionStatus::Active, vec![0, 0]),
                SanctuaryFireMissionStage::KillTargetWithFire => (SaveMissionStatus::Active, vec![1, 0]),
                SanctuaryFireMissionStage::ReadyToTurnIn => (SaveMissionStatus::ReadyToTurnIn, vec![1, 1]),
                SanctuaryFireMissionStage::Complete => (SaveMissionStatus::Complete, vec![1, 1]),
            };
            let mut rec = SaveMissionRecord::default();
            rec.mission_path = SANCTUARY_FIRE_MISSION_PATH.to_string();
            rec.status = status;
            rec.objective_progress = objective_progress;
            rec.active_tracked = tracked;
            save.missions.push(rec);
        }
        let clean_map = map_name.trim();
        let last_map_name = if clean_map.is_empty() {
            self.map_label.clone()
        } else {
            clean_map.to_string()
        };
        let active_weapon_slot = self
            .loadout
            .as_ref()
            .map_or(0u8, |l| l.active_index().min(3) as u8);
        let raw_play_time = self.saved_play_time_offset_sec + f64::from(self.sim_time_sec.max(0.0));
        let play_time_seconds = if raw_play_time.is_finite() && raw_play_time >= 0.0 {
            raw_play_time
        } else {
            0.0
        };
        save.world.last_map_name = last_map_name;
        save.world.last_travel_station = self.last_travel_station.clone();
        save.world.visited_teleporters = self.visited_teleporters.clone();
        save.world.playthrough_index = 0;
        save.world.backpack_capacity = self.inventory.capacity() as u32;
        save.world.active_weapon_slot = active_weapon_slot;
        save.world.play_time_seconds = play_time_seconds;
        save.world.badass_rank = 0;
        save.world.badass_tokens = 0;
        save.normalize_for_load();
        save
    }

    /// Restores `PlayWorld` progression, wallet, ammo pools, skills, Sanctuary mission status,
    /// backpack capacity, active weapon slot, and visited teleporters from an `OWSV` v1
    /// [`PlayerSaveGame`] following [`PlayerSaveGame::canonical_load_order`] (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn import_host_save(&mut self, save: &PlayerSaveGame) {
        let mut normalized = save.clone();
        normalized.normalize_for_load();
        for stage in PlayerSaveGame::canonical_load_order() {
            match stage {
                LoadStage::IdentityAndLevel => {
                    if let Some(cls) = VaultHunterClass::ALL.iter().copied().find(|c| {
                        c.character_class_path()
                            .eq_ignore_ascii_case(normalized.character.character_class.trim())
                            || c.class_title()
                                .eq_ignore_ascii_case(normalized.character.character_class.trim())
                            || c.display_name()
                                .eq_ignore_ascii_case(normalized.character.character_class.trim())
                    }) {
                        self.front_end_menu.selected_class = cls;
                    }
                    self.player_level = normalized.character.level.clamp(MIN_LEVEL, MAX_LEVEL);
                    self.player_experience = normalized.character.experience.max(0);
                    self.saved_skill_points_unspent = normalized.character.skill_points_unspent;
                    if let Some(mission) = self.sanctuary_mission.as_mut() {
                        let xp_pct = ((self.player_experience.rem_euclid(1000)) / 10) as u8;
                        mission.set_player_progression(self.player_level, xp_pct);
                    }
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.exp_level = Some(self.player_level as i32);
                    }
                }
                LoadStage::WalletAndSdu => {
                    self.player_money = normalized.wallet.money;
                    self.player_eridium = normalized.wallet.eridium;
                    if normalized.world.backpack_capacity > 0 {
                        let cap = (normalized.world.backpack_capacity as usize)
                            .clamp(DEFAULT_BACKPACK_CAPACITY, MAX_BACKPACK_CAPACITY);
                        if cap > self.inventory.capacity() {
                            let _ = self.inventory.upgrade_capacity(cap - self.inventory.capacity());
                        } else {
                            self.inventory.capacity = cap;
                        }
                    }
                }
                LoadStage::Skills => {
                    self.saved_skill_allocations = normalized.skills.clone();
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.set_skill_allocations_to_ui(
                            self.player_level,
                            self.saved_skill_allocations.clone(),
                        );
                    }
                }
                LoadStage::EquippedAndBackpackItems => {
                    let target_slot = usize::from(normalized.world.active_weapon_slot);
                    if let Some(loadout) = self.loadout.as_mut()
                        && target_slot < loadout.len()
                    {
                        loadout.select_key((target_slot + 1) as u8);
                        if let Some(slot) = loadout.active_slot() {
                            self.gun = slot.gun.clone();
                            self.pending_gun_swap = Some(slot.gun.clone());
                        }
                        self.sync_ads_weapon_optic();
                    }
                }
                LoadStage::AmmoPools => {
                    for pool in &normalized.ammo_pools {
                        if let Some((idx, fam)) = ammo_pool_key_index(&pool.pool_key) {
                            let cap = pool.max.min(i32::MAX as u32) as i32;
                            let cur = pool.current.min(pool.max).min(i32::MAX as u32) as i32;
                            if cap > 0 {
                                self.ammo_caps[idx] = cap;
                            }
                            self.ammo_reserves[idx] = cur.clamp(0, self.ammo_caps[idx]);
                            self.apply_ammo_reserve_to_loadout(fam);
                        }
                    }
                }
                LoadStage::MissionsAndObjectives => {
                    if let Some(rec) = normalized
                        .missions
                        .iter()
                        .find(|m| m.mission_path.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH))
                    {
                        let stage = match rec.status {
                            SaveMissionStatus::NotStarted => SanctuaryFireMissionStage::NotStarted,
                            SaveMissionStatus::Active => {
                                if rec.objective_progress.first().copied().unwrap_or(0) >= 1 {
                                    SanctuaryFireMissionStage::KillTargetWithFire
                                } else {
                                    SanctuaryFireMissionStage::GoToRange
                                }
                            }
                            SaveMissionStatus::ReadyToTurnIn => SanctuaryFireMissionStage::ReadyToTurnIn,
                            SaveMissionStatus::Complete => SanctuaryFireMissionStage::Complete,
                        };
                        self.saved_sanctuary_mission_state = Some((stage, rec.active_tracked));
                        if let Some(mission) = self.sanctuary_mission.as_mut() {
                            mission.force_stage(stage);
                            mission.set_tracked(rec.active_tracked);
                        }
                    }
                }
                LoadStage::WorldAndTeleporters => {
                    if !normalized.world.visited_teleporters.is_empty() {
                        self.visited_teleporters = normalized.world.visited_teleporters.clone();
                    }
                    if !normalized.world.last_travel_station.trim().is_empty() {
                        self.last_travel_station = normalized.world.last_travel_station.clone();
                    }
                    if normalized.world.play_time_seconds.is_finite()
                        && normalized.world.play_time_seconds >= 0.0
                    {
                        self.saved_play_time_offset_sec = normalized.world.play_time_seconds;
                    }
                }
            }
        }
    }

    /// Populates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records via [`BadassRankTabView::with_extracted_challenges`]
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_extracted_challenges(
        mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) -> Self {
        self.set_extracted_challenges(defs);
        self
    }

    /// Updates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records and schedules a one-shot snapshot sync (Wave 2; **UNVERIFIED**).
    pub fn set_extracted_challenges(
        &mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) {
        let mut view = self.badass_rank_view.take().unwrap_or_default();
        view.with_extracted_challenges(defs);
        self.badass_rank_view = Some(view);
        self.badass_rank_revision = self.badass_rank_revision.wrapping_add(1);
    }

    /// Read-only view of the extracted Badass Rank / Challenges tab data, if populated.
    pub fn badass_rank_view(&self) -> Option<&BadassRankTabView> {
        self.badass_rank_view.as_ref()
    }

    /// Read-only view of the interactive Pause Menu state (Wave 2).
    pub fn pause_menu(&self) -> &PauseMenuState {
        &self.pause_menu
    }

    /// Queues a native Scaleform Vending Machine click directly (for host tests without a window).
    pub fn push_vendor_click(&mut self, action: VendorClickAction) {
        self.pending_vendor_clicks.push(action);
    }

    /// Queues a Pause Menu entry click directly (for host tests without a window).
    pub fn push_pause_click(&mut self, index: usize) {
        self.pending_pause_clicks.push(index);
    }

    /// Sets player credits balance directly (for synthetic host tests).
    pub fn set_player_money(&mut self, money: u32) {
        self.player_money = money;
    }

    /// Attaches loaded Sanctuary Fast Travel stations and New-U respawn exit points
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_fast_travel_stations(mut self, stations: FastTravelStationsState) -> Self {
        if let Some(primary) = stations.primary_fast_travel() {
            self.rerez_station_loc = primary.location;
        }
        self.fast_travel_stations = stations;
        self
    }

    /// Read-only access to the attached Fast Travel stations & New-U respawn exit points.
    pub fn fast_travel_stations(&self) -> &FastTravelStationsState {
        &self.fast_travel_stations
    }

    /// Read-only access to the interactive Fast Travel menu state (Wave 2).
    pub fn fast_travel_menu(&self) -> &FastTravelMenuState {
        &self.fast_travel_menu
    }

    /// Queues a native Scaleform Fast Travel click action directly (for host tests without a window).
    pub fn push_fast_travel_action(&mut self, action: FastTravelAction) {
        self.pending_fast_travel_actions.push(action);
    }

    /// Most recent post-respawn `Reconstruction` cost notice emitted by `HostPlayDownRuntime`, if any.
    pub fn last_respawn_cost_notice(&self) -> Option<&RespawnCostNotice> {
        self.last_respawn_cost_notice.as_ref()
    }

    /// Live 3rd-person `Player_ReRez` Maya visual state during `RespawnStage::ReMaterializing`, or `None`.
    pub fn rerez_visual(&self) -> Option<RerezMayaVisual> {
        let RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } = self.host_down.respawn_stage()
        else {
            return None;
        };
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Smooth levitation arch across `progress` `0.15..0.85` landing cleanly at `0.0` by `1.0`
        // (matching `14_real_rerez_at_station.png` & `14b_real_rerez_late.png`; UNVERIFIED).
        let levitation_z = if (0.15..=0.85).contains(&p) {
            let u = (p - 0.15) / 0.70;
            (sin_f64(f64::from(u) * std::f64::consts::PI) * 24.0) as f32
        } else {
            0.0
        };
        Some(RerezMayaVisual {
            location: [
                self.rerez_exit_loc[0],
                self.rerez_exit_loc[1],
                self.rerez_exit_loc[2] + levitation_z,
            ],
            yaw_rad: self.rerez_exit_yaw_rad,
            progress: p,
            camera_zoom_blend: if camera_zoom_blend.is_finite() {
                camera_zoom_blend.clamp(0.0, 1.0)
            } else {
                0.0
            },
        })
    }

    /// True while Maya is inside a New-U wormhole tunnel or 3rd-person `Player_ReRez` materialization.
    fn is_in_respawn_cinematic(&self) -> bool {
        self.host_down.phase() == DownPhase::Respawning
            || matches!(
                self.host_down.respawn_stage(),
                RespawnStage::ReMaterializing { .. }
            )
            || self.fast_travel_tunnel_sec.is_some()
    }

    /// Opens the interactive Fast Travel menu populated with clean-room BL2 station names and
    /// active Sanctuary mission metadata (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    fn open_fast_travel_menu(&mut self) {
        if self.inventory.is_open() {
            let _ = self.inventory.close();
        }
        if self.vendors.is_open() {
            let _ = self.vendors.close();
        }
        self.pause_menu.open = false;

        let mut sanctuary_missions = Vec::new();
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let icon = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted => FastTravelMissionIcon::New,
                SanctuaryFireMissionStage::GoToRange | SanctuaryFireMissionStage::KillTargetWithFire => {
                    FastTravelMissionIcon::InProgressPlot
                }
                SanctuaryFireMissionStage::ReadyToTurnIn => FastTravelMissionIcon::TurnIn,
                SanctuaryFireMissionStage::Complete => FastTravelMissionIcon::None,
            };
            if mission.stage() != SanctuaryFireMissionStage::Complete {
                sanctuary_missions.push(FastTravelMissionEntry {
                    title: mission.mission_title().to_string(),
                    icon,
                });
            }
        }
        if sanctuary_missions.is_empty() {
            sanctuary_missions.push(FastTravelMissionEntry {
                title: "Plan B".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            });
        }

        // Clean-room discovered station catalog: prefer live installed BL2 maps discovered from
        // `CookedPCConsole` (`Startup.upk` + `*_P.upk`), falling back to clean-room station names
        // when no cooked directory was attached (`AGENTS.md` rule 1; UNVERIFIED list order).
        let locations: Vec<FastTravelLocationEntry> = if !self.installed_travel_destinations.is_empty() {
            self.installed_travel_destinations
                .iter()
                .map(|dest| {
                    let is_sanctuary = dest.map_package_name.eq_ignore_ascii_case("Sanctuary_P")
                        || dest.station_id.eq_ignore_ascii_case("Sanctuary");
                    FastTravelLocationEntry {
                        id: dest.station_id.clone(),
                        display_name: dest.display_name.clone(),
                        outpost_name: dest.map_package_name.clone(),
                        category: "Borderlands 2".to_string(),
                        is_current: dest.is_current_map,
                        is_waypoint: is_sanctuary && !sanctuary_missions.is_empty(),
                        missions: if is_sanctuary {
                            sanctuary_missions.clone()
                        } else {
                            Vec::new()
                        },
                    }
                })
                .collect()
        } else {
            vec![
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.GlacialIntro".to_string(),
                    display_name: "Claptrap's Place".to_string(),
                    outpost_name: "GlacialIntro".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.SouthernShelf".to_string(),
                    display_name: "Southern Shelf".to_string(),
                    outpost_name: "SouthernShelf".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.ThreeHornsDivide".to_string(),
                    display_name: "Three Horns Divide".to_string(),
                    outpost_name: "ThreeHornsDivide".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.Sanctuary".to_string(),
                    display_name: "Sanctuary".to_string(),
                    outpost_name: "Sanctuary".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: sanctuary_missions,
                },
            ]
        };
        let sanctuary_idx = locations
            .iter()
            .position(|l| l.is_current)
            .unwrap_or(0);

        self.fast_travel_menu = FastTravelMenuState {
            open: true,
            selected: sanctuary_idx,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Borderlands 2".to_string(),
            locations,
            status_note: None,
        };
        self.push_audio_cue(PlayAudioCue::FastTravelOpen);
    }

    /// Executes a confirmed [`FastTravelAction`] from keyboard or `Bl2FastTravelMovieDriver` mouse input.
    fn execute_fast_travel_action(&mut self, action: FastTravelAction) {
        match action {
            FastTravelAction::Travel {
                location_id,
                outpost_name,
                ..
            } => {
                let planned = if let Some(cooked) = self.cooked_dir.as_deref() {
                    match plan_fast_travel_transition(
                        &self.map_label,
                        &location_id,
                        &outpost_name,
                        cooked,
                    ) {
                        Ok(req) => Some(req),
                        Err(err) => {
                            self.fast_travel_menu.status_note = Some(err);
                            return;
                        }
                    }
                } else {
                    None
                };

                self.pending_map_transition = planned.filter(|req| !req.is_same_map);
                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                // Trigger cobalt-blue New-U hyperspace wormhole tunnel -> either cross-map handoff
                // (`pending_map_transition.is_some()`) or 3rd-person `ReMaterializing` arrival at
                // this map's Fast Travel station with zero death fee (UNVERIFIED).
                self.fast_travel_tunnel_sec = Some(0.0);
                self.fast_travel_arrival_no_fee = true;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FastTravelAction::AlreadyHere { .. } => {
                self.fast_travel_menu.status_note = Some("Already at this location".to_string());
            }
            FastTravelAction::ToggleSort(mode) => {
                self.fast_travel_menu.sort_mode = mode;
                self.fast_travel_menu.status_note = None;
            }
            FastTravelAction::Close => {
                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
        }
    }

    /// Selects the next round-robin respawn exit point from `FastTravelStationsState` when loaded,
    /// falling back cleanly to `(fallback_loc, fallback_rot)` for maps or synthetic tests without stations.
    fn select_respawn_exit_pose(
        &mut self,
        fallback_loc: [f32; 3],
        fallback_rot: Rotator,
    ) -> ([f32; 3], [f32; 3], Rotator) {
        let station_loc = self
            .fast_travel_stations
            .primary_fast_travel()
            .map(|s| s.location)
            .unwrap_or(fallback_loc);
        if let Some((exit_loc, yaw_deg)) = self.fast_travel_stations.next_respawn_exit_point() {
            let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
            (station_loc, exit_loc, Rotator::new(0, frame::normalize_axis(yaw_ru), 0))
        } else if let Some(primary) = self.fast_travel_stations.primary_fast_travel() {
            let yaw_ru = 16384; // +90 deg outward from Sanctuary FastTravelStation_0
            (primary.location, fallback_loc, Rotator::new(0, yaw_ru, 0))
        } else {
            (station_loc, fallback_loc, fallback_rot)
        }
    }

    /// Teleports Maya to `(exit_loc, exit_rot)`, records active `ReMaterializing` station/exit framing,
    /// and settles onto floor collision cleanly.
    fn teleport_to_rerez_exit(
        &mut self,
        station_loc: [f32; 3],
        exit_loc: [f32; 3],
        exit_rot: Rotator,
    ) {
        self.mover.params = self.standing_params;
        self.mover.location = [
            f64::from(exit_loc[0]),
            f64::from(exit_loc[1]),
            f64::from(exit_loc[2]),
        ];
        self.mover.velocity = ZERO;
        self.mover.physics = Physics::Falling;
        self.mover.view = Rotator::new(0, frame::normalize_axis(exit_rot.yaw), 0);
        self.mover.lift_out_of_solid(&self.world);
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        self.rerez_station_loc = station_loc;
        self.rerez_exit_loc = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        self.rerez_exit_yaw_rad =
            (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        self.stats.borrow_mut().end = self.mover.location;
    }

    /// Refills the 5 non-rocket / non-grenade ammo pools on station respawn using BL2's 32%
    /// `compute_respawn_ammo_refill(current, max)` rule (`docs/verification/COMBAT_DOWN_RESPAWN.md`;
    /// **UNVERIFIED** live). Launcher rockets (index 5) and grenades are excluded.
    fn refill_respawn_ammo(&mut self) {
        // Indices 0..5 = [Pistol, SMG, AR, Shotgun, Sniper]; index 5 = Launcher (excluded).
        for i in 0..5 {
            self.ammo_reserves[i] =
                compute_respawn_ammo_refill(self.ammo_reserves[i], self.ammo_caps[i]);
        }
        for fam in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
        ] {
            self.apply_ammo_reserve_to_loadout(fam);
        }
    }

    /// Builds full BL2 [`VendorMovieDetails`] (rolled weapon stats, elemental perks, Ammo/Health
    /// consumable cards, live 7-pool Ammo Dump readout, Dr. Zed health/shield bars, backpack counts)
    /// plus a matching [`VendorThumbPayload`] for GPU 3D cell & IOTD thumbnails (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn build_vendor_movie_details(
        &self,
        vendor_view: &VendorOverlayView,
        player_level: u32,
    ) -> (VendorMovieDetails, VendorThumbPayload) {
        let grenades_cur = self
            .last_hud
            .as_ref()
            .and_then(|_| None::<i32>)
            .unwrap_or(3);
        let grenades_max = 3i32;
        let ammo_panel = VendorAmmoPanelSnapshot {
            pistol: VendorAmmoPoolEntry {
                current: self.ammo_reserves[0],
                max: self.ammo_caps[0],
            },
            smg: VendorAmmoPoolEntry {
                current: self.ammo_reserves[1],
                max: self.ammo_caps[1],
            },
            ar: VendorAmmoPoolEntry {
                current: self.ammo_reserves[2],
                max: self.ammo_caps[2],
            },
            shotgun: VendorAmmoPoolEntry {
                current: self.ammo_reserves[3],
                max: self.ammo_caps[3],
            },
            sniper: VendorAmmoPoolEntry {
                current: self.ammo_reserves[4],
                max: self.ammo_caps[4],
            },
            launcher: VendorAmmoPoolEntry {
                current: self.ammo_reserves[5],
                max: self.ammo_caps[5],
            },
            grenade: VendorAmmoPoolEntry {
                current: grenades_cur,
                max: grenades_max,
            },
            highlighted: None,
        };
        let health_shield = VendorHealthShieldSnapshot {
            health_current: self.host_health.max(0.0),
            health_max: self.host_max_health.max(1.0),
            shield_current: self.host_shield.max(0.0),
            shield_max: self.host_max_shield.max(0.0),
        };

        let equipped_compare = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let active_weapon_idx = self.loadout.as_ref().map(|l| l.active);
        let equipped_gear = &self.inventory.equipped_gear;
        let mut row_details: Vec<Option<VendorCardDetail>> = Vec::with_capacity(vendor_view.rows.len());
        let mut featured_detail: Option<VendorCardDetail> = None;
        let mut thumb_payload = VendorThumbPayload {
            tab_override: self
                .vendors
                .is_buy_back_tab()
                .then_some(VendorMovieTab::BuyBack),
            ..VendorThumbPayload::default()
        };

        if let Some(machine_idx) = self.vendors.open_machine_index()
            && let Some(machine) = self.vendors.machines().get(machine_idx)
        {
            match self.vendors.page() {
                VendorPage::Buy => {
                    for (row_idx, stock) in machine.stock.iter().enumerate() {
                        let synth_id = vendor_synthetic_item_id(&machine.id, 0, row_idx, &stock.title);
                        let (mut detail, mut thumb_opt) =
                            if let Some(gear) = self.vendors.rolled_gear_for(machine_idx, row_idx) {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()].as_ref();
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                let item_id = if gear.id != 0 { gear.id } else { synth_id };
                                let thumb = has_3d.then(|| VendorThumbItem::Gear {
                                    item_id,
                                    kind: gear.slot,
                                    spec: gear.visual.clone(),
                                    rarity_color: gear.rarity_color,
                                });
                                (detail, thumb)
                            } else {
                                build_vendor_stock_card_detail(
                                    stock,
                                    synth_id,
                                    equipped_compare,
                                    equipped_gear,
                                )
                            };
                        if stock.sold_out {
                            detail.has_external_thumbnail = false;
                            thumb_opt = None;
                        }
                        if stock.featured && featured_detail.is_none() {
                            featured_detail = Some(detail.clone());
                            if let Some(th) = thumb_opt.clone() {
                                thumb_payload.featured = Some(th);
                            }
                        }
                        if let Some(th) = thumb_opt {
                            thumb_payload.rows.insert(row_idx, th);
                        }
                        row_details.push(Some(detail));
                    }
                }
                VendorPage::Sell => {
                    // Must match `VendorsState::overlay_view_with_inventory` ordering:
                    // `inventory.backpack` first, then equipped `loadout.slots`.
                    let mut row_idx = 0usize;
                    for item in &self.inventory.backpack {
                        match item {
                            crate::inventory::BackpackItem::Weapon { id, slot, .. } => {
                                let detail = build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: *id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            crate::inventory::BackpackItem::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id: gear.id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                        row_idx += 1;
                    }
                    if let Some(loadout) = self.loadout.as_ref() {
                        for (slot_idx, slot) in loadout.slots.iter().enumerate() {
                            let synth_id =
                                vendor_synthetic_item_id(&machine.id, 1, slot_idx, &slot.formatted_title());
                            let cmp = if active_weapon_idx == Some(slot_idx) {
                                None
                            } else {
                                equipped_compare
                            };
                            let detail = build_vendor_weapon_card_detail(slot, cmp, true);
                            thumb_payload.rows.insert(
                                row_idx,
                                VendorThumbItem::Weapon {
                                    item_id: synth_id,
                                    slot: slot.clone(),
                                },
                            );
                            row_details.push(Some(detail));
                            row_idx += 1;
                        }
                    }
                }
                VendorPage::BuyBack => {
                    for (row_idx, entry) in self.vendors.buy_back_entries().iter().enumerate() {
                        match &entry.kind {
                            BuyBackItemKind::Weapon(slot) => {
                                let synth_id =
                                    vendor_synthetic_item_id(&machine.id, 2, row_idx, &entry.title);
                                let detail =
                                    build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: synth_id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            BuyBackItemKind::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    let item_id = if gear.id != 0 {
                                        gear.id
                                    } else {
                                        vendor_synthetic_item_id(
                                            &machine.id,
                                            2,
                                            row_idx,
                                            &entry.title,
                                        )
                                    };
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                    }
                }
            }
        }

        let details = VendorMovieDetails::default()
            .with_player_level(player_level)
            .with_eridium(self.player_eridium)
            .with_backpack(self.inventory.used(), self.inventory.capacity())
            .with_ammo_panel(ammo_panel)
            .with_health_shield(health_shield)
            .with_row_details(row_details)
            .with_external_thumbnails(false);
        let details = if let Some(feat) = featured_detail {
            details.with_featured_detail(feat)
        } else {
            details
        };
        (details, thumb_payload)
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
            self.fov_deg = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        }
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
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

    /// Effective horizontal camera FOV in degrees after ADS zoom interpolation (lane WD-INT / WD1).
    pub fn effective_fov_deg(&self) -> f32 {
        self.ads_state.effective_fov_deg(self.fov_deg as f32)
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

    /// Attaches Maya's equipped gear and expandable backpack inventory state (lane INV2; UNVERIFIED host stand-in).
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
            crate::loadout::DEFAULT_LOADOUT_LEVEL,
            &self.ammo_reserves,
            &self.ammo_caps,
        )
    }

    pub fn with_inventory(mut self, inventory: InventoryState) -> PlayWorld {
        self.inventory = inventory;
        self.sync_equipped_shield_base_stats(true);
        self.recompute_equipped_gear_stats(true);
        self
    }

    /// Read-only view of Maya's inventory and backpack state.
    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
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
        let next_max_grenades = crate::hud_movie::PLAY_FALLBACK_GRENADES
            .saturating_add(u32::from(stats.grenade.max_grenades_bonus))
            .clamp(1, 30);
        let prev_max_grenades = self.grenade_max;
        self.grenade_max = next_max_grenades;
        if next_max_grenades > prev_max_grenades && self.grenade_count == prev_max_grenades {
            self.grenade_count = next_max_grenades;
        } else {
            self.grenade_count = self.grenade_count.min(self.grenade_max);
        }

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
        if xp == 0 {
            return;
        }
        self.player_experience = self.player_experience.saturating_add(i64::from(xp));
        if self.xp_popups.len() >= 6 {
            self.xp_popups.remove(0);
        }
        self.xp_popups.push(XpPopupEntry {
            xp_amount: xp,
            age_s: 0.0,
            max_age_s: XP_POPUP_DURATION_S,
        });
        let mut leveled_up = false;
        while self.player_level < MAX_LEVEL {
            let need = xp_required_for_next_level(self.player_level);
            if self.player_experience >= need {
                self.player_experience -= need;
                self.player_level = self.player_level.saturating_add(1).min(MAX_LEVEL);
                self.saved_skill_points_unspent = self.saved_skill_points_unspent.saturating_add(1);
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
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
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

        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let thrown = self.grenade_pool.throw_grenade_with_trace(origin, dir, spec, |from, to| {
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
        let enemy_positions: Vec<[f32; 3]> = self
            .sanctuary_range
            .combatants()
            .iter()
            .filter(|c| c.alive)
            .map(|c| [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32])
            .collect();
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let detonations = self.grenade_pool.step(dt, &enemy_positions, |from, to| {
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
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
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
        let was_stealth = self.action_skill.stealth_active();
        let action_melee_mult = if was_stealth {
            self.action_skill.break_deception_on_attack().1
        } else {
            self.action_skill.melee_damage_multiplier()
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
            // When `strike.stagger` is set, route exact damage through `apply_elemental_damage` with
            // `is_critical: true` and `raw_damage = total_damage * 0.5` so `SanctuaryRangeCombatant::stagger_sec`
            // engages cleanly without inflating non-crit melee damage (UNVERIFIED host stand-in).
            let (raw_arg, crit_arg) = if strike.stagger {
                (f64::from(total_damage) * 0.5, true)
            } else {
                (f64::from(total_damage), was_stealth)
            };
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &target_id,
                raw_arg,
                RangeDamageElement::Kinetic,
                crit_arg,
                0.0,
                0.0,
                Some(hit_pt),
            ) {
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
                self.trigger_hitmarker(was_stealth, dmg_ev.killed, None);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
        }
    }

    /// Spawns real 3D pop-out [`LootPickup`] items from WD2 [`ContainerLootDropSpec`] entries
    /// (lane WD-INT / WD2; **UNVERIFIED** host stand-in).
    fn spawn_container_loot_drops(&mut self, drops: &[crate::interact::ContainerLootDropSpec]) {
        let level = self.player_level.max(1);
        for (idx, drop_spec) in drops.iter().enumerate() {
            let origin = drop_spec.origin;
            let rest_pos = [
                origin[0] + drop_spec.velocity[0] * 0.38,
                origin[1] + drop_spec.velocity[1] * 0.38,
                (origin[2] - 28.0).max((self.mover.location[2] - self.mover.params.shape.half_height()) as f32),
            ];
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
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Ammo { family: fam, amount },
                        None,
                    );
                }
                ContainerDropItemKind::GrenadePickup => {
                    self.loot.spawn_grenade_pickup(origin, rest_pos, 1, None);
                }
                ContainerDropItemKind::HealthVial => {
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Health { amount: 35.0 },
                        None,
                    );
                }
                ContainerDropItemKind::MoneyStack(amount) => {
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Cash { amount: amount.max(1) },
                        None,
                    );
                }
                ContainerDropItemKind::EridiumBar(amount) => {
                    self.loot
                        .spawn_eridium_pickup(origin, rest_pos, amount.max(1), amount >= 4, None);
                }
                ContainerDropItemKind::RolledWeapon => {
                    let slot = if let Some(loadout) = self.loadout.as_ref()
                        && !loadout.slots.is_empty()
                    {
                        let pick = (self.loot_container_open_seq as usize + idx) % loadout.slots.len();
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
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Weapon { slot: Box::new(slot) },
                        None,
                    );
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
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Gear { item: Box::new(item) },
                        None,
                    );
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
                    self.loot.spawn_pickup_with_arc(
                        origin,
                        rest_pos,
                        LootPickupKind::Gear { item: Box::new(item) },
                        None,
                    );
                }
            }
        }
    }

    /// Opens a closed WD2 container by `id`, emitting `ChestOpen` audio, 3D pop-out drops, and a status toast
    /// (lane WD-INT / WD2; **UNVERIFIED** host stand-in).
    fn open_loot_container_by_id(
        &mut self,
        id: u32,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> bool {
        let kind = match self.loot_containers.get(id) {
            Some(c) if c.is_closed() => c.kind,
            _ => return false,
        };
        self.loot_container_open_seq = self.loot_container_open_seq.wrapping_add(1);
        let seed = crate::loot::DEFAULT_LOOT_SEED
            ^ self.loot_container_open_seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let level = self.player_level.clamp(1, 80) as u8;
        let Some(drops) = self.loot_containers.open_container(id, level, seed) else {
            return false;
        };
        self.spawn_container_loot_drops(&drops);
        frame_world_audio_cues.push(WorldAudioCue::ChestOpen);
        self.push_audio_cue(PlayAudioCue::ChestOpen);
        self.set_status_toast(format!("OPENED {}", kind.display_name().to_ascii_uppercase()));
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
            || !self.sanctuary_range.combatants().is_empty()
        {
            return;
        }
        self.outdoor_encounters_seeded = true;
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
        if self.action_skill.is_active()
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
            } else {
                None
            }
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
        self.sync_active_weapon_skill_modifiers();
        self.sync_fleet_move_speed();
    }

    /// Reads equipped Shield card stats into `host_base_*` whenever the equipped shield item changes.
    fn sync_equipped_shield_base_stats(&mut self, preserve_ratio_now: bool) {
        let shield_item = self.inventory.equipped_gear[GearSlotKind::Shield.index()].as_ref();
        let next_id = shield_item.map(|g| g.id);
        if next_id == self.last_equipped_shield_id {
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
        let pl_active = self.phaselock_play.is_active();
        let prev_wmods = self.gun.skill_modifiers();
        let wmods = self.live_skill_mods.to_weapon_modifiers(pl_active);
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
        }
    }

    /// Applies Fleet movement speed bonus while Maya's shield is depleted (restores `standing_params.ground_speed`
    /// cleanly when shield recharges or on respec; stays disabled while downed/dead; **UNVERIFIED** host stand-in).
    fn sync_fleet_move_speed(&mut self) {
        if self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive {
            return;
        }
        let bonus = self.live_skill_mods.move_speed_bonus;
        let fleet_mult = if bonus.is_finite() && bonus > 0.0 && self.host_shield <= 0.0 {
            f64::from((1.0 + bonus).clamp(0.5, 3.0))
        } else {
            1.0
        };
        let skill_speed_mult = f64::from(self.action_skill.move_speed_multiplier().clamp(0.5, 3.0));
        let target_speed = self.standing_params.ground_speed * fleet_mult * skill_speed_mult;
        if target_speed.is_finite() && target_speed > 0.0 {
            self.mover.params.ground_speed = target_speed;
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
    const DIALOG_SUBTITLE_DURATION_SEC: f32 = 4.0;

    fn set_status_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !text.trim().is_empty() {
            self.status_toast = Some((text, Self::STATUS_TOAST_DURATION_SEC));
        }
    }

    /// Sets a neutral own-words host stand-in NPC dialog subtitle (`UNVERIFIED`, zero game prose; `AGENTS.md` rule 1).
    fn set_dialog_subtitle(&mut self, speaker: impl Into<String>, line: impl Into<String>, duration_sec: f32) {
        let line = line.into();
        if !line.trim().is_empty() && duration_sec.is_finite() && duration_sec > 0.0 {
            self.dialog_subtitle = Some(DialogSubtitleView::new(speaker, line, duration_sec));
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

    /// Merges live `SanctuaryRangeCombatState` pawn snapshots into `self.last_pawn_snapshots`
    /// without overwriting or duplicating VM pawns (lane SL3; **UNVERIFIED** host stand-in).
    fn sync_sanctuary_range_snapshots(&mut self) {
        if self.sanctuary_range.combatants().is_empty() {
            return;
        }
        let range_snaps = self.sanctuary_range.to_pawn_snapshots();
        let snaps = self.last_pawn_snapshots.get_or_insert_with(Vec::new);
        snaps.retain(|existing| !range_snaps.iter().any(|rs| rs.actor.path == existing.actor.path));
        snaps.extend(range_snaps);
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
        let drop_slot = if let Some(loadout) = self.loadout.as_ref()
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
            self.award_player_xp(reward_xp);
        }
        if let Some(drop_pos) = reward_drop_pos {
            self.spawn_range_weapon_drop(drop_pos);
        }
        self.push_audio_cue(PlayAudioCue::MissionComplete);
        self.set_dialog_subtitle(
            "Marcus",
            "Good shooting. Here is your payout for completing the training drill.",
            Self::DIALOG_SUBTITLE_DURATION_SEC,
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
            self.set_dialog_subtitle(
                "Marcus",
                "Head to the firing range and test your weapon on the target.",
                Self::DIALOG_SUBTITLE_DURATION_SEC,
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
            self.set_dialog_subtitle(
                "Marcus",
                "You are at the range. Take down the target to complete the drill.",
                Self::DIALOG_SUBTITLE_DURATION_SEC,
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
            let (station_loc, exit_loc, exit_rot) = self.select_respawn_exit_pose(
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
            let (station_loc, exit_loc, exit_rot) = self.select_respawn_exit_pose(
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
            let rank = f64::from(ruin_rank);
            if self.is_sanctuary_range_target(target_path) {
                for (elem, dps) in [
                    (RangeDamageElement::Slag, 0.0),
                    (RangeDamageElement::Shock, 10.0 * rank),
                    (RangeDamageElement::Corrosive, 10.0 * rank),
                ] {
                    let _ = self.sanctuary_range.apply_elemental_damage(
                        target_path,
                        5.0 * rank,
                        elem,
                        false,
                        dps,
                        1.0,
                        Some(point),
                    );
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
        let initial_frame = gameplay.initial_frame();
        let initial_pawns = gameplay.initial_pawn_snapshots();
        let initial_constraints = gameplay.initial_down_constraints();
        let initial_hud = gameplay.initial_hud();
        let initial_ui = gameplay.initial_ui();
        self.down_constraints = initial_constraints;
        self.down_constraints_active = true;
        self.last_pawn_snapshots = Some(initial_pawns);
        self.last_hud = Some(initial_hud.clone());
        self.last_ui = initial_ui.clone();
        {
            let mut stats = self.stats.borrow_mut();
            stats.world = Some(WorldStats { last: initial_frame, ..WorldStats::default() });
            stats.hud = Some(initial_hud);
            stats.ui = initial_ui;
        }
        self.gameplay = Some(gameplay);
        self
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
            match infer_weapon_optic_kind(slot.weapon_type, Some(part)) {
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

    /// Returns the first sight-like Gestalt/non-Gestalt fragment name on the active loadout slot, if any.
    fn active_weapon_sight_part(&self) -> Option<&str> {
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        slot.gestalt_fragments
            .iter()
            .chain(slot.nongestalt_meshes.iter())
            .find(|name| {
                let lower = name.to_ascii_lowercase();
                lower.contains("sight")
                    || lower.contains("scope")
                    || lower.contains("reflex")
                    || lower.contains("holo")
                    || lower.contains("reddot")
                    || lower.contains("red_dot")
            })
            .map(String::as_str)
    }

    fn sync_ads_weapon_optic(&mut self) {
        let family = self.active_weapon_family();
        let optic = self.active_weapon_optic_kind();
        self.ads_state.set_weapon_family_and_optic(family, optic);
        if let Some(sight) = self.active_weapon_sight_part() {
            let exact_fov = zoom_fov_for_sight(family, Some(sight));
            self.ads_state.set_zoom_fov_deg(exact_fov);
        }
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
            LootPickupKind::Cash { amount } => {
                let next = ow_mission::vendors::capped_currency_amount(
                    0,
                    (self.player_money as i32).saturating_add(amount as i32),
                );
                self.player_money = u32::try_from(next.max(0)).unwrap_or(self.player_money);
                if self.echo {
                    println!("loot: picked up ${amount} Cash (wallet: ${})", self.player_money);
                }
            }
            LootPickupKind::Ammo { family, amount } => {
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

    fn kick_crosshair_bloom(&mut self, family: WeaponFamily) {
        let base_kick = match family {
            WeaponFamily::Shotgun | WeaponFamily::Launcher => 0.85,
            WeaponFamily::SniperRifle => 0.70,
            WeaponFamily::Pistol | WeaponFamily::AssaultRifle => 0.45,
            WeaponFamily::Smg => 0.30,
        };
        let kick = base_kick * self.ads_state.recoil_multiplier();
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
                hud.cooldown_max = Some(self.action_skill.cooldown_duration_s);
                let label = if self.action_skill.is_active() {
                    hud.state_name = Some("Active".to_string());
                    hud.duration_seconds = Some(self.action_skill.active_remaining_s);
                    format!("{skill_name} ACTIVE")
                } else if self.action_skill.cooldown_remaining_s > 0.0 {
                    hud.state_name = Some("Cooldown".to_string());
                    hud.on_cooldown = true;
                    hud.cooldown_remaining = Some(self.action_skill.cooldown_remaining_s);
                    let rem_secs = (self.action_skill.cooldown_remaining_s + 0.99).max(1.0) as u32;
                    format!("{skill_name} ({rem_secs}S)")
                } else {
                    hud.state_name = Some("Ready".to_string());
                    hud.cooldown_remaining = Some(0.0);
                    format!("{skill_name} READY")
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
                // Strictly hostile enemy pawns ONLY: alive, visible, never friendly NPCs or loot markers.
                if s.role != PawnRole::Enemy
                    || s.pose_state != PawnPoseState::Alive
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
            self.sweet_release_triggered = false;
            locked_path = Some((snap.actor.path.clone(), orb_position));
            if self.gameplay.is_none() {
                snap.actor.location[2] = orb_position[2];
            }
        }
        if let Some((path, orb_position)) = locked_path {
            self.sync_active_weapon_skill_modifiers();
            self.trigger_phaselock_elemental_burst(step, &path, orb_position);
        }
        result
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
        let axis = |plus: bool, minus: bool| f64::from(u8::from(plus)) - f64::from(u8::from(minus));
        let (yaw, pitch) = std::mem::take(&mut self.turn);
        Some((
            None,
            MoveInput::new(
                axis(self.held.forward, self.held.back),
                axis(self.held.right, self.held.left),
                std::mem::take(&mut self.jump),
                yaw,
                pitch,
            ),
        ))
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
        let effective = if modal_open {
            PlayInput::default()
        } else if self.down_constraints_active && self.fly.is_none() {
            self.down_constraints.gate_play_input(*input)
        } else {
            *input
        };
        self.held = effective;
        self.fire = effective.fire;
        self.fire_latched |= effective.fire;
        if modal_open {
            self.ads_held = false;
        }
        if modal_open {
            self.fire = false;
            self.fire_latched = false;
            self.jump = false;
            self.turn = (0, 0);
        }
        match self.fly.as_mut() {
            Some(fly) => {
                fly.yaw = (f64::from(fly.yaw) + f64::from(input.yaw)).rem_euclid(65536.0) as f32;
                fly.pitch = (fly.pitch + input.pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT);
            }
            None if self.script.is_none() => {
                self.jump |= effective.jump;
                self.turn = (
                    self.turn.0.saturating_add(effective.yaw),
                    self.turn.1.saturating_add(effective.pitch),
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
            let can_ads = !self.down_constraints_active || self.down_constraints.allow_fire;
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
        let pitch = self.mover.view.pitch.saturating_add(turn_pitch).clamp(min_pitch, max_pitch);
        let yaw = frame::normalize_axis(self.mover.view.yaw.wrapping_add(turn_yaw));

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
                    rotation: Rotator::new(pitch, yaw, 0),
                    fly: false,
                }
            }
        }
    }

    fn finished(&self) -> bool {
        self.quit_requested || self.script.as_ref().is_some_and(ScriptCursor::done)
    }

    /// Applies a confirmed [`PauseMenuAction`] (`Resume`, `Options`, `ReturnToSanctuary`, `QuitToDesktop`)
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn execute_pause_action(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::Resume => {
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            PauseMenuAction::ToggleOptionsHint => {
                let (w, h) = if self.viewport.0 > 0 && self.viewport.1 > 0 {
                    self.viewport
                } else {
                    (1280, 720)
                };
                let fov_int = self.fov_deg.round() as i32;
                if self.pause_menu.selected_entry() == Some(PauseMenuEntry::Options) {
                    let mode = self.host_down.toggle_speed_mode();
                    let mode_label = match mode {
                        RespawnSpeedMode::FastWarp => "RESPAWN MODE: FAST WARP (2.4s)",
                        RespawnSpeedMode::ClassicBl2 => "RESPAWN MODE: CLASSIC BL2 (12.3s)",
                    };
                    self.pause_menu.fast_warp_respawn = mode == RespawnSpeedMode::FastWarp;
                    self.set_status_toast(mode_label);
                    self.pause_menu.status_note = Some(format!(
                        "{mode_label}  |  RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                } else if self.pause_menu.status_note.is_some() {
                    self.pause_menu.status_note = None;
                } else {
                    self.pause_menu.status_note = Some(format!(
                        "RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                }
            }
            PauseMenuAction::ReturnToSanctuary => {
                self.mover.params = self.standing_params;
                self.mover.location = self.spawn_location;
                self.mover.velocity = ZERO;
                self.mover.physics = Physics::Falling;
                self.mover.view = Rotator::new(0, frame::normalize_axis(self.spawn_rotation.yaw), 0);
                self.mover.lift_out_of_solid(&self.world);
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.stats.borrow_mut().end = self.mover.location;
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
                self.set_status_toast("Returned to Sanctuary Spawn");
            }
            PauseMenuAction::QuitToDesktop => {
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                    bridge.set_session_save(save);
                }
                self.quit_requested = true;
            }
        }
    }

    /// Transitions out of `Menumap.upk` into live gameplay on `target_map`, exporting a carryover
    /// `PlayerSaveGame` (preserving chosen Vault Hunter class & save state) and publishing a
    /// cross-map [`MapTransitionRequest`] onto [`ActionBridge`] (lane WE-INT; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    fn trigger_menumap_live_transition(&mut self, target_map: String) {
        self.entered_live_play = true;
        self.front_end_menu.open = false;
        self.front_end_menu.status_hint = None;
        self.fire = false;
        self.fire_latched = false;
        self.jump = false;
        self.turn = (0, 0);
        self.ads_held = false;
        self.interact_held = false;
        let target_upk_path = self
            .cooked_dir
            .as_deref()
            .and_then(|dir| {
                ow_core::install::resolve(dir, &format!("{target_map}.upk"))
                    .ok()
                    .flatten()
            })
            .unwrap_or_else(|| PathBuf::from(format!("{target_map}.upk")));
        let req = MapTransitionRequest {
            target_map_name: target_map.clone(),
            target_station_id: target_map.clone(),
            target_display_name: target_map.clone(),
            target_upk_path,
            is_same_map: false,
        };
        let carryover = self.export_host_save(self.save_slot_id.unwrap_or(0), &target_map);
        self.pending_map_transition = Some(req.clone());
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_session_save(carryover);
            bridge.set_map_transition(req);
        }
        self.quit_requested = true;
    }

    /// Applies a confirmed [`FrontEndMenuAction`] from keyboard or `Bl2PauseMovieDriver` mouse clicks
    /// (lane WAB-INT / WE-INT, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn execute_front_end_action(&mut self, action: FrontEndMenuAction) {
        match action {
            FrontEndMenuAction::ContinueSession { .. } => {
                let saved_target_map = self
                    .pending_continue_save
                    .as_ref()
                    .map(|s| s.world.last_map_name.trim().to_string())
                    .filter(|m| !m.is_empty() && !is_front_end_menu_map(m));
                if let Some(save) = self.pending_continue_save.take() {
                    self.import_host_save(&save);
                }
                if is_front_end_menu_map(&self.map_label) {
                    let target_map = saved_target_map
                        .unwrap_or_else(|| DEFAULT_LIVE_PLAY_MAP_NAME.to_string());
                    self.trigger_menumap_live_transition(target_map);
                    return;
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::StartNewGame { .. } => {
                self.pending_continue_save = None;
                if is_front_end_menu_map(&self.map_label) {
                    self.trigger_menumap_live_transition(DEFAULT_LIVE_PLAY_MAP_NAME.to_string());
                    return;
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::OpenSelectCharacter => {
                self.front_end_menu.page = FrontEndPage::SelectCharacter;
                self.front_end_menu.selected_index = VaultHunterClass::ALL
                    .iter()
                    .position(|c| *c == self.front_end_menu.selected_class)
                    .unwrap_or(0);
            }
            FrontEndMenuAction::SelectVaultHunter { class } => {
                self.select_vault_hunter(class);
            }
            FrontEndMenuAction::OpenOptions => {
                self.front_end_menu.page = FrontEndPage::Options;
                self.front_end_menu.selected_index = 0;
            }
            FrontEndMenuAction::ToggleFastWarpRespawn => {
                let new_mode = self.host_down.toggle_speed_mode();
                let is_fast = new_mode == RespawnSpeedMode::FastWarp;
                self.front_end_menu.fast_warp_respawn = is_fast;
                self.pause_menu.fast_warp_respawn = is_fast;
            }
            FrontEndMenuAction::BackToMain => {
                self.front_end_menu.page = FrontEndPage::Main;
                self.front_end_menu.move_selection(0);
            }
            FrontEndMenuAction::Quit => {
                self.front_end_menu.open = false;
                // Do not export/overwrite a save slot when quitting straight from the Front-End
                // without ever entering live play; if live play was already entered, `Drop` persists it.
                self.quit_requested = true;
            }
        }
    }

    /// Executes one vendor buy/sell confirmation and syncs loadout, ammo, and health side effects.
    fn confirm_open_vendor(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        let hp_before = self.host_health;
        let mut ctx = VendorTransactionContext {
            player_money: &mut self.player_money,
            player_eridium: &mut self.player_eridium,
            player_health: &mut self.host_health,
            player_max_health: self.host_max_health,
            ammo_reserves: &mut self.ammo_reserves,
            ammo_caps: &self.ammo_caps,
            loadout: self.loadout.as_mut(),
            inventory: Some(&mut self.inventory),
        };
        if let Some(outcome) = self.vendors.confirm(&mut ctx) {
            frame_world_audio_cues.push(outcome.audio_cue);
            if outcome.succeeded {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            if outcome.loadout_changed {
                self.sync_loadout_mutation(frame_arms_action);
            }
            if let Some(fam) = outcome.ammo_family_refilled {
                self.apply_ammo_reserve_to_loadout(fam);
            }
            if outcome.health_changed {
                let gained = (self.host_health - hp_before).max(0.0);
                self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
                let hp = self.host_health;
                let max_hp = self.host_max_health;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(hp);
                    hud.max_health = Some(max_hp);
                }
            }
            if self.echo {
                println!(
                    "vendor: {} (wallet: ${}, eridium: {})",
                    outcome.toast, self.player_money, self.player_eridium
                );
            }
        }
    }

    /// Opens the nearest vending machine to Maya regardless of distance (used by `vendor_open` play scripts).
    fn open_nearest_vendor(&mut self, frame_world_audio_cues: &mut Vec<WorldAudioCue>) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let nearest = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        if let Some(idx) = nearest {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            if let Some(cue) = self.vendors.open_index(idx) {
                frame_world_audio_cues.push(cue);
            }
        }
    }

    /// Opens the nearest vending machine matching `kind` to Maya regardless of distance,
    /// falling back to the nearest machine of any kind (used by `vendor_open_weapons` / `vendor_open_health` scripts).
    fn open_nearest_vendor_of_kind(
        &mut self,
        kind: ow_mission::vendors::ShopKind,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let matching_idx = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == kind)
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        let chosen = matching_idx.or_else(|| {
            self.vendors
                .machines()
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
                .map(|(idx, _)| idx)
        });
        if let Some(idx) = chosen {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            if let Some(cue) = self.vendors.open_index(idx) {
                frame_world_audio_cues.push(cue);
            }
        }
    }

    fn record_shot(&mut self, shot: Shot, label_override: Option<String>) {
        let label = match label_override {
            Some(l) => l,
            None => shot.hit.map_or_else(String::new, |h| {
                if h.brush == PAWN_HIT_BRUSH_SENTINEL {
                    "pawn".to_string()
                } else {
                    self.label(h.brush)
                }
            }),
        };
        let mut stats = self.stats.borrow_mut();
        let end = shot
            .hit
            .map_or_else(|| add_v(shot.origin, shot.direction, shot.range), |h| h.point);
        stats.shot_digest.push(end);
        stats.shot_digest.push([shot.step as f64, *shot.damage.as_ref().unwrap_or(&-1.0), shot.range]);
        self.last_shot = Some((shot.step, shot.hit.map(|h| h.point), shot.damage.is_ok()));
        if self.echo {
            println!("{}", shot_text(stats.shots.len(), &shot, &label));
        }
        stats.shots.push((shot, label));
    }

    fn active_weapon_source_id(&self) -> Option<u32> {
        self.loadout
            .as_ref()
            .map(|l| u32::try_from(l.active_index() + 1).unwrap_or(1))
    }

    fn push_damage_event(&mut self, evt: ProjectileDamageEvent) {
        if self.projectile_damage_log.len() >= MAX_PROJECTILE_DAMAGE_LOG {
            self.projectile_damage_log.remove(0);
        }
        self.projectile_damage_log.push(evt);
    }

    fn mark_snapshot_dead_if_needed(&mut self, target_name: &str) {
        if let Some(snaps) = self.last_pawn_snapshots.as_mut() {
            for snap in snaps.iter_mut() {
                if snap.actor.path == target_name {
                    snap.pose_state = PawnPoseState::Dead;
                }
            }
        }
    }

    fn apply_direct_hit(
        &mut self,
        step: u64,
        hit: &DirectHitEvent,
        source_weapon_id: Option<u32>,
        frame_impacts: &mut Vec<([f32; 3], [f32; 3], DamageElement)>,
    ) {
        frame_impacts.push((
            [hit.point[0] as f32, hit.point[1] as f32, hit.point[2] as f32],
            [hit.normal[0] as f32, hit.normal[1] as f32, hit.normal[2] as f32],
            hit.element,
        ));
        let Some(target) = hit.target else {
            return;
        };
        let surface = self.target_registry.target_surface(target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(target, hit.element);
        let surf_mult = element_surface_multiplier(hit.element, surface);
        let crit_skill_mult = f64::from(self.gun.skill_modifiers().crit_damage_mult);
        let crit_mult = if hit.is_crit { 2.0 * crit_skill_mult } else { 1.0 }; // host stand-in crit multiplier (UNVERIFIED)
        let final_dmg = hit.damage * slag_mult * surf_mult * crit_mult;
        let elem_chance_mult = f64::from(self.gun.skill_modifiers().elemental_chance_mult);
        let scaled_status = hit.status.map(|mut spec| {
            if (elem_chance_mult - 1.0).abs() > 1e-6 {
                spec.base_chance = (spec.base_chance * elem_chance_mult).clamp(0.0, 1.0);
            }
            spec
        });
        let is_range_target = self
            .target_registry
            .alive_target_info(target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
        if is_range_target
            && let Some((name, _, _)) = self.target_registry.alive_target_info(target)
        {
            let (card_elem, card_dps, card_chance) = self.active_card_element_and_status();
            let range_elem = if hit.element != DamageElement::Normal {
                weapon_element_to_range(hit.element)
            } else {
                card_elem
            };
            let headshot = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.id == name)
                .is_some_and(|c| is_headshot_hit(c, hit.point));
            let is_crit = hit.is_crit || headshot;
            let (status_dps, status_chance) = if let Some(spec) = scaled_status {
                (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
            } else {
                (card_dps, card_chance)
            };
            // Scale critical bonus by Maya's live skill crit multiplier (`apply_elemental_damage` applies base 2.0x).
            let raw_scaled = if is_crit && crit_skill_mult.is_finite() && crit_skill_mult > 0.0 {
                hit.damage * crit_skill_mult
            } else {
                hit.damage
            };
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &name,
                raw_scaled,
                range_elem,
                is_crit,
                status_dps,
                status_chance,
                Some(hit.point),
            ) {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                if dmg_ev.is_critical {
                    self.push_audio_cue(PlayAudioCue::CritHit);
                } else {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                let elem_rgb = (range_elem != RangeDamageElement::Kinetic)
                    .then(|| range_elem.color_rgb());
                self.trigger_hitmarker(dmg_ev.is_critical, dmg_ev.killed, elem_rgb);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
                if dmg_ev.killed {
                    self.status_tracker.clear_target(target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target,
                    target_name: name,
                    kind: ProjectileDamageKind::Direct,
                    element: hit.element,
                    damage: f64::from(dmg_ev.amount),
                    is_crit: dmg_ev.is_critical,
                    killed: dmg_ev.killed,
                });
            }
            return;
        }
        let vm_backed = self.gameplay.is_some() && self.target_registry.is_from_snapshot(target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: hit.is_crit,
                    element: hit.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if hit.is_crit {
                    self.push_audio_cue(PlayAudioCue::CritHit);
                } else {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                self.trigger_hitmarker(hit.is_crit, predicted_killed, None);
                if predicted_killed {
                    self.push_audio_cue(PlayAudioCue::EnemyDeath);
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if let Some(spec) = scaled_status {
                    self.status_tracker
                        .roll_and_apply(target, spec, 1.0, 1.0, source_weapon_id, &mut self.loadout_rng);
                }
                if self.echo {
                    let crit_tag = if hit.is_crit { " CRIT" } else { "" };
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "hit [{}]{crit_tag} {} dmg on {name} (HP {}/{}){kill_tag}",
                        hit.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target,
                    target_name: name,
                    kind: ProjectileDamageKind::Direct,
                    element: hit.element,
                    damage: final_dmg,
                    is_crit: hit.is_crit,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if hit.is_crit {
                self.push_audio_cue(PlayAudioCue::CritHit);
            } else {
                self.push_audio_cue(PlayAudioCue::EnemyHit);
            }
            self.trigger_hitmarker(hit.is_crit, killed, None);
            if killed {
                self.push_audio_cue(PlayAudioCue::EnemyDeath);
                self.award_player_xp(75u32.saturating_add(self.player_level.saturating_mul(15)));
                self.status_tracker.clear_target(target);
                self.mark_snapshot_dead_if_needed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            } else if let Some(spec) = scaled_status {
                self.status_tracker
                    .roll_and_apply(target, spec, 1.0, 1.0, source_weapon_id, &mut self.loadout_rng);
            }
            if self.echo {
                let crit_tag = if hit.is_crit { " CRIT" } else { "" };
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "hit [{}]{crit_tag} {} dmg on {name} (HP {}/{}){kill_tag}",
                    hit.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target,
                target_name: name,
                kind: ProjectileDamageKind::Direct,
                element: hit.element,
                damage: final_dmg,
                is_crit: hit.is_crit,
                killed,
            });
        }
    }

    fn apply_splash_hit(&mut self, step: u64, hit: &SplashHitEvent, source_weapon_id: Option<u32>) {
        let surface = self.target_registry.target_surface(hit.target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(hit.target, hit.element);
        let surf_mult = element_surface_multiplier(hit.element, surface);
        let final_dmg = hit.damage * slag_mult * surf_mult;
        let elem_chance_mult = f64::from(self.gun.skill_modifiers().elemental_chance_mult);
        let scaled_status = hit.status.map(|mut spec| {
            if (elem_chance_mult - 1.0).abs() > 1e-6 {
                spec.base_chance = (spec.base_chance * elem_chance_mult).clamp(0.0, 1.0);
            }
            spec
        });
        let is_range_target = self
            .target_registry
            .alive_target_info(hit.target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
        if is_range_target
            && let Some((name, _, _)) = self.target_registry.alive_target_info(hit.target)
        {
            let range_elem = weapon_element_to_range(hit.element);
            let (status_dps, status_chance) = if let Some(spec) = scaled_status {
                (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
            } else {
                (0.0, 0.0)
            };
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &name,
                hit.damage,
                range_elem,
                false,
                status_dps,
                status_chance,
                None,
            ) {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                self.push_audio_cue(PlayAudioCue::EnemyHit);
                let elem_rgb = (range_elem != RangeDamageElement::Kinetic)
                    .then(|| range_elem.color_rgb());
                self.trigger_hitmarker(false, dmg_ev.killed, elem_rgb);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
                if dmg_ev.killed {
                    self.status_tracker.clear_target(hit.target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: hit.target,
                    target_name: name,
                    kind: ProjectileDamageKind::Splash,
                    element: hit.element,
                    damage: f64::from(dmg_ev.amount),
                    is_crit: false,
                    killed: dmg_ev.killed,
                });
            }
            return;
        }
        let vm_backed = self.gameplay.is_some() && self.target_registry.is_from_snapshot(hit.target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(hit.target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: false,
                    element: hit.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if predicted_killed {
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if let Some(spec) = scaled_status {
                    self.status_tracker.roll_and_apply(
                        hit.target,
                        spec,
                        1.0,
                        hit.status_radius_scale,
                        source_weapon_id,
                        &mut self.loadout_rng,
                    );
                }
                if self.echo {
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "splash [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                        hit.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: hit.target,
                    target_name: name,
                    kind: ProjectileDamageKind::Splash,
                    element: hit.element,
                    damage: final_dmg,
                    is_crit: false,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(hit.target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if killed {
                self.push_audio_cue(PlayAudioCue::EnemyDeath);
                self.status_tracker.clear_target(hit.target);
                self.mark_snapshot_dead_if_needed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            } else if let Some(spec) = scaled_status {
                self.status_tracker.roll_and_apply(
                    hit.target,
                    spec,
                    1.0,
                    hit.status_radius_scale,
                    source_weapon_id,
                    &mut self.loadout_rng,
                );
            }
            if self.echo {
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "splash [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                    hit.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target: hit.target,
                target_name: name,
                kind: ProjectileDamageKind::Splash,
                element: hit.element,
                damage: final_dmg,
                is_crit: false,
                killed,
            });
        }
    }

    fn apply_status_tick(&mut self, step: u64, tick: &StatusTickEvent) {
        let surface = self.target_registry.target_surface(tick.target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(tick.target, tick.element);
        let surf_mult = element_surface_multiplier(tick.element, surface);
        let final_dmg = tick.damage * slag_mult * surf_mult;
        let is_range_target = self
            .target_registry
            .alive_target_info(tick.target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
        let vm_backed = !is_range_target && self.gameplay.is_some() && self.target_registry.is_from_snapshot(tick.target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(tick.target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: false,
                    element: tick.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if predicted_killed {
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if self.echo {
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "dot [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                        tick.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: tick.target,
                    target_name: name,
                    kind: ProjectileDamageKind::StatusDot,
                    element: tick.element,
                    damage: final_dmg,
                    is_crit: false,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(tick.target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if is_range_target {
                let range_elem = weapon_element_to_range(tick.element);
                // Pass raw `tick.damage` because `sanctuary_range.apply_elemental_damage` applies
                // Slag and elemental surface multipliers internally (avoiding double-multiplied DoTs).
                let _ = self.sanctuary_range.apply_elemental_damage(
                    &name,
                    tick.damage,
                    range_elem,
                    false,
                    0.0,
                    0.0,
                    None,
                );
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            if killed {
                self.status_tracker.clear_target(tick.target);
                self.mark_snapshot_dead_if_needed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            }
            if self.echo {
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "dot [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                    tick.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target: tick.target,
                target_name: name,
                kind: ProjectileDamageKind::StatusDot,
                element: tick.element,
                damage: final_dmg,
                is_crit: false,
                killed,
            });
        }
    }

    fn spawn_tediore_throw_if_pending(&mut self, throw_req: Option<crate::weapon::TedioreThrowRequest>) {
        let Some(req) = throw_req else {
            return;
        };
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        if let Some(proj_id) = self.projectile_world.spawn_tediore_throw(
            &req.spec,
            eye,
            fwd,
            req.card_damage,
            req.rounds_left,
            req.element,
            req.status,
            None,
        ) && self.echo
        {
            println!(
                "tediore throw #{proj_id}: {} rounds left, total dmg {} ({})",
                req.rounds_left,
                ow_core::fmt::fmt_f(req.card_damage * f64::from(req.rounds_left), 1),
                req.element.label(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_local_gun_and_spawn_projectiles(
        &mut self,
        step: u64,
        dt: f64,
        held: bool,
        reload_pressed: bool,
        pawn_targets: &[PawnTarget],
        frame_arms_action: &mut Option<ArmsAction>,
        frame_shot_vfx: &mut Vec<ShotVfxEvent>,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        self.gun.set_aiming_down_sights(self.ads_held);
        if reload_pressed {
            let (started, throw_req) = self.gun.begin_reload_with_throw();
            if started {
                *frame_arms_action = Some(ArmsAction::Reload);
            }
            self.spawn_tediore_throw_if_pending(throw_req);
        }
        let was_reloading = self.gun.is_reloading();
        let eye = self.mover.eye();
        let view = self.mover.view;
        let fired = self.gun.step_combat(
            &self.empty_collision,
            &[],
            &mut self.trigger_rng,
            held,
            eye,
            view,
            dt,
            step,
        );
        if let Some(throw_req) = self.gun.take_pending_tediore_throw() {
            self.spawn_tediore_throw_if_pending(Some(throw_req));
        }
        if !was_reloading && self.gun.is_reloading() {
            frame_arms_action.get_or_insert(ArmsAction::Reload);
        }
        if let Some(combat_shot) = fired {
            *frame_arms_action = Some(ArmsAction::Fire);
            let family = self.active_weapon_family();
            if self.loadout.is_some() {
                self.weapon_feel.kick_fire(family);
                self.kick_crosshair_bloom(family);
            }
            let profile = self.gun.effective_firing_profile();
            let spread_deg =
                self.gun.effective_spread_degrees() * f64::from(self.ads_state.spread_multiplier());
            let pellet_count = combat_shot.pellets.len().max(1);
            let mut damage_val = combat_shot.damage.as_ref().copied().unwrap_or(0.0);
            // Apply equipped gear / Badass Rank gun damage bonus + Gunzerking / Decepti0n multipliers
            // and Amp Shield bonus on full-shield shots (lane WD-INT / WD5 / WD6; UNVERIFIED host stand-in).
            let gear_gun_mult = (1.0 + f64::from(self.equipped_gear_stats.gun_damage_bonus)).max(0.1);
            let skill_gun_mult = if self.action_skill.stealth_active() {
                f64::from(self.action_skill.break_deception_on_attack().0)
            } else {
                f64::from(self.action_skill.gun_damage_multiplier())
            };
            damage_val *= gear_gun_mult * skill_gun_mult;
            let (amp_dmg, amp_drain) = eval_amp_shot(
                self.host_shield,
                self.host_max_shield,
                &self.equipped_gear_stats.shield,
            );
            if amp_dmg > 0.0 {
                damage_val += f64::from(amp_dmg);
                if amp_drain > 0.0 {
                    let prev_sh = self.host_shield;
                    self.host_shield = (self.host_shield - amp_drain).max(0.0);
                    self.host_shield_delay_timer = self.host_shield_recharge_delay;
                    self.on_player_shield_damaged(prev_sh);
                }
            }
            let source_id = self.active_weapon_source_id();
            let spawn_rep = self.projectile_world.spawn_shot(
                &profile,
                eye,
                view,
                pellet_count,
                spread_deg,
                damage_val,
                None,
                &mut self.projectile_pattern_index,
                &mut self.loadout_rng,
                &self.world,
                pawn_targets,
            );
            if !spawn_rep.instant_hits.is_empty() {
                let mut primary_hit: Option<ShotHit> = None;
                let mut primary_label: Option<String> = None;
                let mut best_dist = f64::INFINITY;
                let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
                let is_elemental = profile.element != DamageElement::Normal;
                for (idx, ih) in spawn_rep.instant_hits.iter().enumerate() {
                    let end_f = [ih.end_point[0] as f32, ih.end_point[1] as f32, ih.end_point[2] as f32];
                    let mut hit_normal = None;
                    if let Some(dh) = &ih.direct_hit {
                        hit_normal = Some([dh.normal[0] as f32, dh.normal[1] as f32, dh.normal[2] as f32]);
                        // Normal instant-hit spawns its impact sparks via `frame_shot_vfx`; only elemental instant-hit
                        // routes impact sparks through `frame_visuals.impacts` to avoid duplicate impact bursts.
                        let mut discarded_impacts = Vec::new();
                        let impact_sink = if is_elemental {
                            &mut frame_visuals.impacts
                        } else {
                            &mut discarded_impacts
                        };
                        self.apply_direct_hit(step, dh, source_id, impact_sink);
                        let dx = dh.point[0] - eye[0];
                        let dy = dh.point[1] - eye[1];
                        let dz = dh.point[2] - eye[2];
                        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                        if dist < best_dist {
                            best_dist = dist;
                            let brush = if dh.target.is_some() {
                                PAWN_HIT_BRUSH_SENTINEL
                            } else {
                                let ext = profile.trace_extent_uu.max(0.0);
                                self.world
                                    .trace(
                                        &Shape::Cylinder { radius: ext, half_height: ext },
                                        eye,
                                        add_v(eye, ih.direction, dist + 1.0),
                                    )
                                    .brush
                                    .unwrap_or(0)
                            };
                            primary_hit = Some(ShotHit {
                                point: dh.point,
                                normal: dh.normal,
                                brush,
                                distance: dist,
                            });
                            primary_label = dh.target.map(|_| "pawn".to_string());
                        }
                    }
                    for sh in &ih.splash_hits {
                        self.apply_splash_hit(step, sh, source_id);
                    }
                    if let Some(exp) = ih.explosion_vfx {
                        frame_visuals.explosions.push(exp);
                    }
                    if is_elemental {
                        frame_visuals.elemental_tracers.push((eye_f, end_f, profile.element));
                    } else {
                        frame_shot_vfx.push(ShotVfxEvent {
                            end_point: end_f,
                            hit_normal,
                            weapon_family: family,
                            primary_pellet: idx == 0,
                        });
                    }
                }
                let shot = Shot {
                    step: combat_shot.step,
                    origin: combat_shot.origin,
                    direction: combat_shot.aim_direction,
                    range: combat_shot.range,
                    range_source: combat_shot.range_source,
                    hit: primary_hit,
                    damage: combat_shot.damage,
                    projectiles: Some(pellet_count as f64),
                };
                self.record_shot(shot, primary_label);
            } else {
                // LightBullet / RocketProjectile launched into ProjectileWorld: emit muzzle-exit flash VFX & log shot.
                let muzzle_end = add_v(eye, combat_shot.aim_direction, 75.0);
                frame_shot_vfx.push(ShotVfxEvent {
                    end_point: [muzzle_end[0] as f32, muzzle_end[1] as f32, muzzle_end[2] as f32],
                    hit_normal: None,
                    weapon_family: family,
                    primary_pellet: true,
                });
                let shot = Shot {
                    step: combat_shot.step,
                    origin: combat_shot.origin,
                    direction: combat_shot.aim_direction,
                    range: combat_shot.range,
                    range_source: combat_shot.range_source,
                    hit: None,
                    damage: combat_shot.damage,
                    projectiles: Some(pellet_count as f64),
                };
                self.record_shot(shot, None);
            }
        }
        self.sync_active_slot_ammo(
            self.gun.ammo().map(|a| a.in_clip),
            self.gun.ammo().and_then(|a| a.total_ammo),
        );
    }

    fn step_projectiles_and_statuses(
        &mut self,
        step: u64,
        dt: f64,
        pawn_targets: &[PawnTarget],
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        let source_id = self.active_weapon_source_id();
        if !self.projectile_world.is_empty() {
            let rep = self
                .projectile_world
                .step(dt, &self.world, pawn_targets, &mut self.loadout_rng);
            for dh in &rep.direct_hits {
                self.apply_direct_hit(step, dh, source_id, &mut frame_visuals.impacts);
            }
            for sh in &rep.splash_hits {
                self.apply_splash_hit(step, sh, source_id);
            }
            frame_visuals.explosions.extend(rep.explosions);
            frame_visuals.samples = rep.render_samples;
        } else {
            frame_visuals.samples.clear();
        }
        let dot_ticks = self.status_tracker.step(dt);
        for tick in &dot_ticks {
            self.apply_status_tick(step, tick);
        }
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
                && hover_idx < self.front_end_menu.entry_count()
                && !self.front_end_menu.is_entry_disabled(hover_idx)
            {
                self.front_end_menu.selected_index = hover_idx;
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
        let dt = step_seconds();
        self.sim_time = self.sim_time.saturating_add(real_dt);
        self.accumulator += real_dt.as_secs_f64();
        let mut taken = 0u32;
        let shots_before = self.stats.borrow().shots.len();
        let mut frame_arms_action: Option<ArmsAction> = None;
        let mut frame_diagnostics: Vec<GameplayStop> = Vec::new();
        let mut frame_shot_vfx: Vec<ShotVfxEvent> = Vec::new();
        let mut frame_projectile_visuals = ProjectileVisualFrame::default();
        let mut frame_door_updates: Vec<DoorTransformUpdate> = Vec::new();
        let mut frame_door_audio_cues: Vec<DoorAudioCue> = Vec::new();
        let mut frame_world_audio_cues: Vec<WorldAudioCue> = Vec::new();
        let mut frame_loot_updates: Vec<LootTransformUpdate> = Vec::new();
        let mut frame_status_menu_actions: Vec<StatusMenuAction> = Vec::new();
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
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                for fe_act in fe_actions {
                    if !self.front_end_menu.open {
                        break;
                    }
                    self.execute_front_end_action(fe_act);
                }
                if self.front_end_menu.open {
                    if ui_cancel {
                        if let Some(act) = self.front_end_menu.back() {
                            self.execute_front_end_action(act);
                        }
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

            // Interaction priority #0: Pause Menu pauses combat, movement, and FFYL stepping cleanly
            // while still consuming Escape/W/S/Up/Down/Enter/Space/clicks and scripted `pause` toggles.
            if self.pause_menu.open && self.fly.is_none() {
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                if ui_cancel || actions.pause_toggle {
                    self.execute_pause_action(PauseMenuAction::Resume);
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
                        self.execute_pause_action(act);
                    } else if (ui_confirm || ui_skill_confirm)
                        && let Some(act) = self.pause_menu.activate_selected()
                    {
                        self.execute_pause_action(act);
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
                    self.dialog_subtitle = None;
                }
            }

            self.inventory.step(DEFAULT_STEP_SECONDS);

            // Interaction priority #1a: Fast Travel Station modal (`UI_FastTravelStation`).
            let fast_travel_was_open = self.fast_travel_menu.open && self.fly.is_none();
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
                        if ui_skill_overview || ui_drop {
                            self.fast_travel_menu.toggle_sort();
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
            let vendor_was_open = !fast_travel_was_open && self.vendors.is_open() && self.fly.is_none();
            if vendor_was_open {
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
                } else {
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
                            }
                            VendorClickAction::SelectTab(tab) => {
                                let target = match tab {
                                    VendorMovieTab::Buy => VendorPage::Buy,
                                    VendorMovieTab::BuyBack => VendorPage::BuyBack,
                                    VendorMovieTab::Sell => VendorPage::Sell,
                                };
                                self.vendors.set_page(target);
                            }
                            VendorClickAction::SelectRow(row_idx) => {
                                if self.vendors.selected_index() == row_idx {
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
                                if self.vendors.page() == VendorPage::Buy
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
                        if ui_tab_toggle {
                            let delta = if ui_nav_x < 0 { -1 } else { 1 };
                            self.vendors.cycle_tab(delta);
                        }
                        if ui_nav != 0 {
                            self.vendors.move_selection(ui_nav, sell_len);
                        }
                        if ui_confirm || actions.interact {
                            self.confirm_open_vendor(
                                &mut frame_world_audio_cues,
                                &mut frame_arms_action,
                            );
                        }
                    }
                }
                actions.interact = false;
            }

            // Interaction priority #1b: StatusMenu multi-tab & Inventory ECHO menu (mutually exclusive with Vendor, Fast Travel & Respawn cinematics).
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
                } else if ui_inventory_toggle {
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
                } else if let Some(target_tab) = ui_status_tab_hotkey {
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
                                    if ui_drop
                                        && let Some((dropped, loadout_changed)) =
                                            self.inventory.drop_selected(&mut self.loadout)
                                    {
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
                                        frame_world_audio_cues.push(WorldAudioCue::InventoryDrop);
                                        if loadout_changed {
                                            self.sync_loadout_mutation(&mut frame_arms_action);
                                        }
                                        if self.echo {
                                            println!("inventory: dropped {title} to ground");
                                        }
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

            // Interaction priority #1c: Escape (when neither Fast Travel, Vendor nor Inventory/StatusMenu is open)
            // or scripted `pause` opens the Pause Menu cleanly and pauses this step!
            if !fast_travel_was_open
                && !vendor_was_open
                && !inventory_was_open
                && self.fly.is_none()
                && (ui_cancel || actions.pause_toggle)
            {
                self.pause_menu.open = true;
                self.pause_menu.selected = 0;
                self.pause_menu.status_note = None;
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

            // Advance voluntary Fast Travel blue wormhole tunnel (`0.55 s` FastWarp or `1.8 s` ClassicBl2
            // -> cross-map transition handoff or 3rd-person `ReMaterializing` at station; Wave 2 Q4 / WAB-INT, UNVERIFIED).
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
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            self.mover.tick(&self.world, &input, dt);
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

            let step_modal_open = vendor_was_open || inventory_was_open;
            if let Some(script_ads) = self.script_ads_override {
                self.ads_held = script_ads;
            }
            if step_modal_open
                || fast_travel_was_open
                || self.is_in_respawn_cinematic()
                || self.fly.is_some()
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
                if melee_pressed {
                    let _ = self.trigger_melee_strike();
                }
                if actions.open_chest {
                    let _ = self.open_nearest_or_fallback_chest(&mut frame_world_audio_cues);
                }
            }
            self.step_grenades(DEFAULT_STEP_SECONDS);
            self.step_melee(DEFAULT_STEP_SECONDS);
            if !self.loot_containers.is_empty() {
                self.loot_containers.step(DEFAULT_STEP_SECONDS);
            }

            let handle_gun_locally = self.gameplay.is_none()
                || gun_uses_projectile_pipeline(&self.gun)
                || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok());
            let mut gameplay_interact_used = false;
            if let Some(mut gameplay) = self.gameplay.take() {
                let req = GameplayStepRequest {
                    step,
                    dt: DEFAULT_STEP_SECONDS,
                    mover_location: self.mover.location,
                    mover_rotation: self.mover.view,
                    mover_velocity: self.mover.velocity,
                    eye: self.mover.eye(),
                    fire_held: if handle_gun_locally { false } else { held },
                    reload_pressed: if handle_gun_locally { false } else { actions.reload },
                    interact_pressed: actions.interact,
                    phaselock_pressed: actions.phaselock,
                    fly_active: self.fly.is_some(),
                    swap_gun: self.pending_gun_swap.take(),
                    collision_toggles: std::mem::take(&mut self.pending_collision_toggles),
                    host_projectile_hits: std::mem::take(&mut self.pending_vm_projectile_hits),
                };
                let reply = gameplay.step_gameplay(&req);
                gameplay_interact_used = reply.interact_used;
                self.gameplay = Some(gameplay);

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
                if let (Some(vm_hp), Some(vm_max)) = (hud.health, hud.max_health)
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
                let pawn_targets = self.target_registry.collect_pawn_targets();
                if handle_gun_locally {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        held,
                        actions.reload,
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
                } else {
                    self.sync_active_slot_ammo(hud.ammo_in_clip, hud.ammo_total);
                }
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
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
                    if actions.phaselock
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
                let pawn_targets = self.target_registry.collect_pawn_targets();
                if self.loadout.is_some()
                    || gun_uses_projectile_pipeline(&self.gun)
                    || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok())
                {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        held,
                        actions.reload,
                        &pawn_targets,
                        &mut frame_arms_action,
                        &mut frame_shot_vfx,
                        &mut frame_projectile_visuals,
                    );
                } else {
                    if actions.reload && self.gun.begin_reload() {
                        frame_arms_action = Some(ArmsAction::Reload);
                    }
                    let was_reloading = self.gun.is_reloading();
                    if let Some(shot) = self.gun.step(&self.world, held, self.mover.eye(), self.mover.view, dt, step) {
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
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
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
                    if actions.phaselock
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

            // 6-Vault-Hunter ActionSkillRuntime activation & ticking for non-Siren classes (lane WD-INT / WD5; UNVERIFIED).
            let active_class = self.front_end_menu.selected_class;
            if active_class != VaultHunterClass::Siren {
                let player_pos_f32 = [
                    self.mover.location[0] as f32,
                    self.mover.location[1] as f32,
                    self.mover.location[2] as f32,
                ];
                let player_yaw_rad =
                    (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                if actions.phaselock && combat_actions_allowed {
                    let kind = vault_hunter_to_action_skill(active_class);
                    let cd_mult = (1.0 / (1.0 + self.equipped_gear_stats.cooldown_rate_bonus).max(0.25))
                        .clamp(0.25, 2.0);
                    if let Ok(ev) = self.action_skill.activate(
                        kind,
                        player_pos_f32,
                        player_yaw_rad,
                        cd_mult,
                        0.0,
                    ) {
                        self.push_audio_cue(action_skill_cue_for_class(vault_hunter_class_key(
                            active_class,
                        )));
                        if ev.instant_heal_fraction > 0.0 {
                            self.heal_host_player(self.host_max_health * ev.instant_heal_fraction);
                        }
                        self.set_status_toast(ev.status_toast);
                        let mut stats = self.stats.borrow_mut();
                        stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                    }
                }
                let skill_rep = self.action_skill.step(
                    DEFAULT_STEP_SECONDS,
                    player_pos_f32,
                    &mut self.sanctuary_range,
                );
                for [origin, target] in skill_rep.tracers {
                    let tracer_elem = match self.action_skill.kind {
                        ActiveActionSkillKind::Deathtrap => DamageElement::Shock,
                        _ => DamageElement::Normal,
                    };
                    frame_projectile_visuals
                        .elemental_tracers
                        .push((origin, target, tracer_elem));
                }
                if skill_rep.shots_fired > 0 || skill_rep.damage_dealt > 0.0 {
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.combat_hits = stats
                            .combat_hits
                            .saturating_add(u64::from(skill_rep.shots_fired.max(1)));
                        stats.combat_kills =
                            stats.combat_kills.saturating_add(u64::from(skill_rep.kills));
                    }
                    let elem_rgb = (self.action_skill.kind == ActiveActionSkillKind::Deathtrap)
                        .then(|| RangeDamageElement::Shock.color_rgb());
                    self.trigger_hitmarker(false, skill_rep.kills > 0, elem_rgb);
                    for kill_ev in self.sanctuary_range.drain_kill_events() {
                        self.handle_range_kill_event(kill_ev);
                    }
                }
                if skill_rep.health_regen_fraction > 0.0 {
                    self.heal_host_player(self.host_max_health * skill_rep.health_regen_fraction);
                }
                if skill_rep.ammo_regen_delta > 0.0 {
                    self.gunzerk_ammo_accum += skill_rep.ammo_regen_delta;
                    let whole = self.gunzerk_ammo_accum.floor() as i32;
                    if whole > 0 {
                        self.gunzerk_ammo_accum -= whole as f32;
                        let fam = self.active_weapon_family();
                        let fi = family_index(fam);
                        self.ammo_reserves[fi] =
                            self.ammo_reserves[fi].saturating_add(whole).min(self.ammo_caps[fi]);
                        self.apply_ammo_reserve_to_loadout(fam);
                    }
                }
                self.sync_fleet_move_speed();
            }

            // Step hostile Sanctuary range combatants and route attacks into HostPlayDownRuntime (lane SL3; UNVERIFIED).
            if !self.sanctuary_range.combatants().is_empty() {
                let player_alive_for_range = self.host_down.phase() == DownPhase::Alive
                    && !self.is_player_downed_by_vm()
                    && !self.is_in_respawn_cinematic()
                    && !self.action_skill.stealth_active();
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

            // Decay WD3 hitmarker, directional damage arcs, +XP popups, and LEVEL UP! banner timers.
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
            if self.is_in_respawn_cinematic() {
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
                    self.select_respawn_exit_pose(handoff.location, handoff.rotation);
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
            if self.loadout.is_some() {
                let vx = self.mover.velocity[0];
                let vy = self.mover.velocity[1];
                let speed = sqrt_f64(vx * vx + vy * vy) as f32;
                let grounded = self.mover.physics == Physics::Walking;
                self.weapon_feel.step(DEFAULT_STEP_SECONDS, speed, grounded, self.ads_held);
                self.crosshair_bloom = (self.crosshair_bloom - 2.8 * DEFAULT_STEP_SECONDS).max(0.0);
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
                    self.set_dialog_subtitle(
                        "Marcus",
                        "You are at the range. Take down the target to complete the drill.",
                        Self::DIALOG_SUBTITLE_DURATION_SEC,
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

                    if actions.interact && !interact_consumed {
                        // Priority #3: live ground loot pickup (checks backpack capacity before removing item!).
                        if matches!(loot_aim, Some(LootAimTarget::Pickup(_))) {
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
                            } else if let Some(collected) = self.loot.collect_aimed_pickup() {
                                frame_world_audio_cues.push(collected.audio_cue);
                                match aimed_flavor {
                                    Some(StaticPickupFlavor::GrenadePickup) => {
                                        if let LootPickupKind::Ammo { amount, .. } = collected.kind {
                                            self.grenade_count = self
                                                .grenade_count
                                                .saturating_add(amount.max(1) as u32)
                                                .min(self.grenade_max);
                                        }
                                    }
                                    Some(
                                        StaticPickupFlavor::EridiumBar
                                        | StaticPickupFlavor::EridiumContainer,
                                    ) => {
                                        if let LootPickupKind::Cash { amount } = collected.kind {
                                            self.player_eridium =
                                                self.player_eridium.saturating_add(amount);
                                        }
                                    }
                                    _ => {
                                        self.apply_collected_pickup(collected, &mut frame_arms_action);
                                    }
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
                                self.set_dialog_subtitle(
                                    "Marcus",
                                    "Head to the firing range and test your weapon on the target.",
                                    Self::DIALOG_SUBTITLE_DURATION_SEC,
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
                    }

                    // Priority #6: Sanctuary doors (checked before WD2 containers, which have no world LOS trace).
                    if !self.doors.is_empty() {
                        let blocked_by_higher = matches!(loot_aim, Some(LootAimTarget::Pickup(_)))
                            || mission_aim.is_some()
                            || vendor_aim.is_some()
                            || ft_aim;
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

                    // Priority #7a/#7b: WD2 interactive loot containers & legacy scene loot containers.
                    if actions.interact && !interact_consumed {
                        if let Some((cid, _, _)) = wd2_container_aim
                            && self.open_loot_container_by_id(cid, &mut frame_world_audio_cues)
                        {
                        } else if matches!(loot_aim, Some(LootAimTarget::Container(_)))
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
                let loot_updates = self.loot.step(DEFAULT_STEP_SECONDS);
                for u in loot_updates {
                    if let Some(slot) = frame_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_loot_updates.push(u);
                    }
                }
            }
            if !self.doors.is_empty() {
                let updates = self.doors.step(
                    DEFAULT_STEP_SECONDS,
                    self.mover.location,
                    &self.mover.params.shape,
                );
                for u in updates {
                    if let Some(source) = u.collision_source {
                        let prev = self.world.is_source_enabled(source);
                        self.world.set_source_enabled(source, u.collision_enabled);
                        if prev != u.collision_enabled {
                            self.pending_collision_toggles.push((source, u.collision_enabled));
                        }
                    }
                    if let Some(slot) = frame_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_door_updates.push(u);
                    }
                }
            }
            if let (Some(segment), Some(cursor)) = (segment, &self.script)
                && cursor.at_segment_end()
            {
                self.report_segments_before(segment.saturating_add(1));
            }
        }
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
        if self.front_end_menu.open
            && self.fly.is_none()
            && let Some(stage) = self.menu_stage.as_ref()
        {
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
            let podium = stage.primary_podium_feet_location();
            menu_podium_avatar = Some((
                [podium[0] as f32, podium[1] as f32, podium[2] as f32],
                stage.primary_stand_in.rotation,
            ));
        }
        let vendor_ui = self.vendors.overlay_view_with_inventory(
            self.player_money,
            self.player_eridium,
            self.loadout.as_ref(),
            Some(&self.inventory),
        );
        let player_level = self
            .last_hud
            .as_ref()
            .and_then(|h| h.exp_level)
            .filter(|&lvl| lvl > 0)
            .map_or(crate::loadout::DEFAULT_LOADOUT_LEVEL, |lvl| {
                (lvl as u32).max(crate::loadout::DEFAULT_LOADOUT_LEVEL)
            });
        let inventory_ui = self.inventory.build_overlay_view_arc(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
            self.loadout_revision,
        );
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_modal_open(
                (self.front_end_menu.open
                    || self.vendors.is_open()
                    || self.inventory.is_open()
                    || self.pause_menu.open
                    || self.fast_travel_menu.open)
                    && self.fly.is_none(),
            );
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
            if !frame_projectile_visuals.is_empty() || !self.last_projectile_samples.is_empty() {
                bridge.push_projectile_visuals(frame_projectile_visuals.clone());
            }
            if !frame_status_menu_actions.is_empty() {
                bridge.push_status_menu_actions(frame_status_menu_actions.clone());
            }
        }
        if self.pause_menu.open {
            self.pause_menu.map_label = self.map_label.clone();
            let active_mission_title = self
                .sanctuary_mission
                .as_ref()
                .map(|m| m.mission_title().to_string())
                .unwrap_or_else(|| "Sanctuary".to_string());
            self.pause_menu.active_mission = Some(active_mission_title);
            self.pause_menu.player_name = Some("Maya".to_string());
            self.pause_menu.player_level = Some(player_level);
            self.pause_menu.party_count = 1;
            self.pause_menu.party_capacity = 4;
            self.pause_menu.is_host = true;
            self.pause_menu.fast_warp_respawn =
                self.host_down.speed_mode() == RespawnSpeedMode::FastWarp;
            self.pause_menu.player_summary = format!(
                "Maya  |  Lv {player_level}  |  ${}  |  {} Eridium",
                self.player_money, self.player_eridium
            );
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
        let interact_prompt = if self.front_end_menu.open
            || vendor_ui.is_some()
            || inventory_ui.is_some()
            || pause_menu.is_some()
            || self.fast_travel_menu.open
            || self.fly.is_some()
            || self.host_down.phase() != DownPhase::Alive
            || self.down_constraints.phase != DownPhase::Alive
            || self.is_in_respawn_cinematic()
        {
            None
        } else {
            let hud_prompt = self
                .last_hud
                .as_ref()
                .and_then(|h| h.target_prompt.clone());
            if hud_prompt.is_some() {
                hud_prompt
            } else {
                let eye = [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])];
                let loot_aim = if !self.loot.is_empty() {
                    self.loot.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                };
                if let Some((LootAimTarget::Pickup(_), prompt)) = &loot_aim {
                    Some(prompt.clone())
                } else if let Some(prompt) = self
                    .sanctuary_mission
                    .as_ref()
                    .and_then(|m| m.aim_prompt(eye, view.rotation))
                {
                    Some(format!("[E] {prompt}"))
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
                } else if let Some(door_prompt) = if !self.doors.is_empty() {
                    self.doors.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                } {
                    Some(door_prompt)
                } else if let Some((_, kind, _)) = if !self.loot_containers.is_empty() {
                    let [fwd_d, _, _] = rotator_axes(view.rotation);
                    self.loot_containers.nearest_closed_in_range(
                        view.eye,
                        [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                        LOOT_CONTAINER_INTERACT_RANGE_UU,
                    )
                } else {
                    None
                } {
                    Some(format!("[E] OPEN {}", kind.display_name().to_ascii_uppercase()))
                } else if let Some((LootAimTarget::Container(_), prompt)) = loot_aim {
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
            None
        };
        let mission_tracker = self
            .sanctuary_mission
            .as_ref()
            .and_then(SanctuaryFireMissionState::to_hud_tracker);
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
        let down_post_process = if let Some(elapsed) = self.fast_travel_tunnel_sec {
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
            DownPostProcessParams {
                new_u_tunnel_alpha: (fade_in * fade_out).clamp(0.0, 1.0),
                new_u_tunnel_time: elapsed * speed_mode.tunnel_visual_speed_scale(),
                rerez_flash_alpha: flash,
                ..DownPostProcessParams::default()
            }
        } else {
            self.host_down.down_post_process_params(self.sim_time_sec)
        };
        let down_camera = self.host_down.camera_overlay(self.sim_time_sec);
        let loadout_slots_sync = if self.loadout_revision != self.last_emitted_loadout_revision {
            self.last_emitted_loadout_revision = self.loadout_revision;
            self.loadout.as_ref().map(|lo| lo.slots.clone())
        } else {
            None
        };
        let loot_beams = if self.loot.is_empty() {
            Vec::new()
        } else {
            self.loot.loot_beams()
        };
        let floating_damage: Vec<FloatingDamageView> = self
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
        let enemy_health_bars: Vec<OverheadEnemyBarView> = self
            .sanctuary_range
            .enemy_health_bars()
            .into_iter()
            .map(|bar| {
                let mut view = OverheadEnemyBarView::new(
                    bar.world_head_pos,
                    bar.display_name,
                    bar.level,
                    bar.health_frac,
                    bar.shield_frac,
                    bar.has_shield,
                );
                view.slagged = bar.slagged;
                view.burning = bar.burning;
                view.electrocuted = bar.electrocuted;
                view.corroding = bar.corroding;
                view.phaselocked = bar.phaselocked;
                view
            })
            .collect();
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
        let modal_active = self.front_end_menu.open
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.is_in_respawn_cinematic();
        let effective_fov_deg = menu_stage_fov_deg
            .or_else(|| (self.ads_state.blend > 1e-4).then(|| self.effective_fov_deg()));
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
        let hide_viewmodel_for_scope = self.front_end_menu.open
            || (!modal_active && self.ads_state.should_hide_viewmodel());
        let hide_hip_crosshair = !modal_active && self.ads_state.should_hide_hip_crosshair();
        let grenade_counts = Some((self.grenade_count, self.grenade_max));
        if finished
            && self.entered_live_play
            && self.pending_map_transition.is_none()
            && let Some(bridge) = self.action_bridge.as_ref()
        {
            let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
            bridge.set_session_save(save);
        }
        Ok(Snapshot {
            step: self.stats.borrow().steps,
            sim_time: self.sim_time,
            viewport: self.viewport,
            clear: crate::sim::STUB_CLEAR,
            view: Some(view),
            finished,
            shot: self.last_shot.map(|(step, impact, damage_known)| ShotView {
                impact: impact.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]),
                age_steps: self.stats.borrow().steps.saturating_sub(step),
                this_frame: self.stats.borrow().shots.len() > shots_before,
                damage_known,
            }),
            pawns: self.stats.borrow().world.as_ref().map(|w| w.last.pawns.clone()),
            arms_action: frame_arms_action,
            pawn_snapshots: self.last_pawn_snapshots.clone(),
            hud: self.last_hud.clone(),
            ui: self.last_ui.clone(),
            diagnostics: frame_diagnostics,
            active_weapon_slot: self.loadout.as_ref().map(PlayLoadout::active_index),
            weapon_feel_offset: if self.loadout.is_some() {
                self.weapon_feel.local_offset()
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
        })
    }
}

/// Deterministic synthetic item ID for vendor stock/sell thumbnails (`>= 0x9000_0000_0000_0000` so
/// it never collides with live [`InventoryState`] monotonic IDs; **UNVERIFIED**).
fn vendor_synthetic_item_id(machine_id: &str, tab_tag: u8, idx: usize, title: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, machine_id.as_bytes());
    mix(&mut h, &[0xff, tab_tag]);
    mix(&mut h, &(idx as u64).to_le_bytes());
    mix(&mut h, title.as_bytes());
    h | 0x9000_0000_0000_0000
}

fn vendor_weapon_type_icon(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::SniperRifle => "Sniper",
        WeaponFamily::Launcher => "Rocket",
    }
}

fn vendor_ammo_family_label(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::AssaultRifle => "Assault Rifle",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::SniperRifle => "Sniper Rifle",
        WeaponFamily::Launcher => "Rocket",
    }
}

fn vendor_compare_f64(cand: f64, equip: f64, higher_is_better: bool) -> VendorCompareArrow {
    if !cand.is_finite() || !equip.is_finite() {
        return VendorCompareArrow::None;
    }
    let delta = cand - equip;
    if delta.abs() < 1e-4 {
        return VendorCompareArrow::Equal;
    }
    let better = if higher_is_better { delta > 0.0 } else { delta < 0.0 };
    if better {
        VendorCompareArrow::Better
    } else {
        VendorCompareArrow::Worse
    }
}

/// Builds a rich BL2 [`VendorCardDetail`] for a rolled weapon [`LoadoutSlot`] (matching Inventory's
/// `ItemCard` stat layout & compare arrows; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED**).
fn build_vendor_weapon_card_detail(
    slot: &LoadoutSlot,
    equipped_compare: Option<&LoadoutSlot>,
    has_external_thumbnail: bool,
) -> VendorCardDetail {
    let ws = &slot.stats;
    let dmg = if ws.damage.is_finite() { ws.damage.ceil().max(0.0) } else { 0.0 };
    let pellets = ws
        .projectiles
        .filter(|p| p.is_finite() && *p > 1.5)
        .map(|p| p.round() as u32);
    let dmg_display = match pellets {
        Some(n) => format!("{}x{n}", ow_core::fmt::fmt_f(dmg, 0)),
        None => ow_core::fmt::fmt_f(dmg, 0),
    };
    let acc = slot
        .card_accuracy
        .filter(|v| v.is_finite())
        .map(f64::from)
        .unwrap_or_else(|| {
            if !ws.spread_degrees.is_finite() || ws.spread_degrees <= 0.0 {
                100.0
            } else {
                (100.0 - ws.spread_degrees * 10.0).clamp(0.0, 100.0)
            }
        });
    let fire_rate = if ws.fire_interval.is_finite() && ws.fire_interval > 1e-4 {
        1.0 / ws.fire_interval
    } else {
        0.0
    };
    let reload = ws.reload_time.unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
    let mag = f64::from(ws.clip_size.unwrap_or(0).max(0));

    // Compare every vendor weapon against Maya's active equipped weapon regardless of weapon family
    // (confirmed visually in `05_real_vendor_weapons_buy.png`: Pistol equipped vs Sniper/SMG/AR vendor cards).
    let cmp = equipped_compare;
    let dmg_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let cand_total = dmg * f64::from(pellets.unwrap_or(1));
        let eq_pellets = eq
            .stats
            .projectiles
            .filter(|p| p.is_finite() && *p > 1.5)
            .map_or(1.0, f64::round);
        let eq_total = eq.stats.damage.ceil().max(0.0) * eq_pellets;
        vendor_compare_f64(cand_total, eq_total, true)
    });
    let acc_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let eq_acc = eq
            .card_accuracy
            .filter(|v| v.is_finite())
            .map(f64::from)
            .unwrap_or_else(|| (100.0 - eq.stats.spread_degrees.max(0.0) * 10.0).clamp(0.0, 100.0));
        vendor_compare_f64(acc, eq_acc, true)
    });
    let fr_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let eq_fr = if eq.stats.fire_interval.is_finite() && eq.stats.fire_interval > 1e-4 {
            1.0 / eq.stats.fire_interval
        } else {
            0.0
        };
        vendor_compare_f64(fire_rate, eq_fr, true)
    });
    let rel_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let eq_rel = eq.stats.reload_time.unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
        vendor_compare_f64(reload, eq_rel, false)
    });
    let mag_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        vendor_compare_f64(mag, f64::from(eq.stats.clip_size.unwrap_or(0).max(0)), true)
    });

    let mut dmg_stat = VendorCardStat::new("Damage", dmg_display, "weaponDamage").with_compare(dmg_cmp);
    if let Some(p) = pellets {
        dmg_stat = dmg_stat.with_pellets(p);
    }
    let mut stats = vec![
        dmg_stat,
        VendorCardStat::new("Accuracy", ow_core::fmt::fmt_f(acc, 1), "weaponAccuracy")
            .with_compare(acc_cmp),
        VendorCardStat::new("Fire Rate", ow_core::fmt::fmt_f(fire_rate, 1), "weaponFireRate")
            .with_compare(fr_cmp),
        VendorCardStat::new("Reload Speed", ow_core::fmt::fmt_f(reload, 1), "weaponsReloadSpeed")
            .with_compare(rel_cmp),
        VendorCardStat::new("Magazine Size", ow_core::fmt::fmt_f(mag, 0), "weaponClipSize")
            .with_compare(mag_cmp),
    ];

    let element = slot
        .card_element
        .as_deref()
        .and_then(crate::loadout::normalize_card_element);
    let status_meta: Option<(Option<&'static str>, &'static str, &'static str)> = match element.as_deref() {
        Some("fire") => Some((Some("Burn Damage / sec."), "Ignite Chance", "elementFire")),
        Some("shock") => Some((Some("Shock Damage / sec."), "Electrocute Chance", "elementShock")),
        Some("corrosive") => Some((Some("Corrode Damage / sec."), "Corrode Chance", "elementCorrosive")),
        Some("slag") => Some((None, "Chance to Slag", "elementSlag")),
        _ => None,
    };
    if let Some((dps_label, chance_label, icon)) = status_meta {
        if let (Some(label), Some(raw_dps)) = (
            dps_label,
            slot.card_status_dps.filter(|v| v.is_finite() && *v > 0.0),
        ) {
            stats.push(VendorCardStat::new(
                label,
                ow_core::fmt::fmt_f(f64::from(raw_dps), 1),
                icon,
            ));
        }
        if let Some(raw_chance) = slot.card_status_chance.filter(|v| v.is_finite() && *v > 0.0) {
            stats.push(VendorCardStat::new(
                chance_label,
                format!("{}%", ow_core::fmt::fmt_f(f64::from(raw_chance), 1)),
                icon,
            ));
        }
    }

    let fun_stats: Vec<VendorFunStatLine> = slot
        .card_text_lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| VendorFunStatLine::bullet(l.trim()))
        .collect();

    VendorCardDetail {
        manufacturer: slot.manufacturer.trim().to_ascii_lowercase(),
        type_icon: Some(vendor_weapon_type_icon(slot.weapon_type).to_string()),
        element,
        level_requirement: (slot.level > 1).then_some(slot.level),
        stats,
        consumable_subtitle: None,
        fun_stats,
        fun_stats_markup: slot.card_fun_stats_markup.clone(),
        thumbnail_url: None,
        has_external_thumbnail,
    }
}

/// Builds a rich BL2 [`VendorCardDetail`] for a non-weapon [`crate::inventory::GearItem`], including
/// stat compare arrows against Maya's currently equipped gear in the same slot (PP4; **UNVERIFIED**).
fn build_vendor_gear_card_detail(
    gear: &crate::inventory::GearItem,
    equipped_compare: Option<&crate::inventory::GearItem>,
    has_external_thumbnail: bool,
) -> VendorCardDetail {
    let cmp_gear = equipped_compare.filter(|eq| eq.slot == gear.slot);
    let stats: Vec<VendorCardStat> = gear
        .stats
        .iter()
        .map(|st| {
            let icon = crate::inventory::gear_stat_icon(&st.key);
            let arrow = cmp_gear
                .and_then(|eq| {
                    eq.stats
                        .iter()
                        .find(|es| {
                            (!st.key.is_empty() && es.key.eq_ignore_ascii_case(&st.key))
                                || (!st.label.is_empty() && es.label.eq_ignore_ascii_case(&st.label))
                        })
                        .and_then(|es| {
                            st.higher_is_better
                                .or(es.higher_is_better)
                                .map(|hib| vendor_compare_f64(f64::from(st.value), f64::from(es.value), hib))
                        })
                })
                .unwrap_or(VendorCompareArrow::None);
            VendorCardStat::new(st.label.clone(), st.display.clone(), icon).with_compare(arrow)
        })
        .collect();
    let fun_stats = gear
        .flavor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| vec![VendorFunStatLine::bullet(s)])
        .unwrap_or_default();
    VendorCardDetail {
        manufacturer: gear.manufacturer.trim().to_ascii_lowercase(),
        type_icon: Some(gear.slot.movie_type_icon().to_string()),
        element: gear.element.clone(),
        level_requirement: (gear.level > 1).then_some(gear.level),
        stats,
        consumable_subtitle: None,
        fun_stats,
        fun_stats_markup: gear.fun_stats_markup.clone(),
        thumbnail_url: None,
        has_external_thumbnail,
    }
}

/// Builds a [`VendorCardDetail`] and optional 3D [`VendorThumbItem`] for a single vending machine
/// stock row (Wave 2 & PP4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
fn build_vendor_stock_card_detail(
    stock: &crate::vendors::VendorStockItem,
    synth_id: u64,
    equipped_compare: Option<&LoadoutSlot>,
    equipped_gear: &[Option<crate::inventory::GearItem>; 4],
) -> (VendorCardDetail, Option<VendorThumbItem>) {
    match &stock.kind {
        VendorItemKind::Weapon { slot } => {
            let detail = build_vendor_weapon_card_detail(slot, equipped_compare, true);
            let thumb = VendorThumbItem::Weapon {
                item_id: synth_id,
                slot: (**slot).clone(),
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Ammo { family, amount } => {
            let is_grenade = stock.title.to_ascii_lowercase().contains("grenade");
            let type_icon = if is_grenade {
                "Grenade"
            } else {
                vendor_weapon_type_icon(*family)
            };
            let bullet = if is_grenade {
                format!("Contains {amount} grenades.")
            } else {
                format!("Contains {amount} {} rounds.", vendor_ammo_family_label(*family))
            };
            let spec = crate::gear_visuals::GearVisualSpec::ammo_pickup(*family, is_grenade);
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: if is_grenade {
                    crate::inventory::GearSlotKind::GrenadeMod
                } else {
                    crate::inventory::GearSlotKind::Relic
                },
                spec,
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: Some(type_icon.to_string()),
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Ammunition".to_string()),
                fun_stats: vec![VendorFunStatLine::bullet(bullet)],
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Health { heal_fraction } => {
            let pct = if heal_fraction.is_finite() {
                (heal_fraction.clamp(0.0, 1.0) * 100.0).round() as u32
            } else {
                100
            };
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Shield,
                spec: crate::gear_visuals::GearVisualSpec::health_vial(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: Some("health".to_string()),
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Health".to_string()),
                fun_stats: vec![VendorFunStatLine::bullet(format!("Restores {pct}% Health."))],
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Gear {
            category,
            description,
        } => {
            if let Some(slot_kind) = crate::inventory::GearSlotKind::from_category_hint(category) {
                let gear = crate::inventory::gear_item_from_vendor(
                    synth_id,
                    slot_kind,
                    &stock.title,
                    &stock.rarity_name,
                    stock.item_level.max(1) as u32,
                    stock.monetary_value,
                    description,
                );
                let has_3d = gear.visual.has_3d_asset();
                let eq_gear = equipped_gear[slot_kind.index()].as_ref();
                let detail = build_vendor_gear_card_detail(&gear, eq_gear, has_3d);
                let thumb = has_3d.then(|| VendorThumbItem::Gear {
                    item_id: synth_id,
                    kind: gear.slot,
                    spec: gear.visual.clone(),
                    rarity_color: gear.rarity_color,
                });
                (detail, thumb)
            } else {
                let detail = VendorCardDetail {
                    manufacturer: String::new(),
                    type_icon: None,
                    element: None,
                    level_requirement: (stock.item_level > 1).then_some(stock.item_level as u32),
                    stats: Vec::new(),
                    consumable_subtitle: Some(category.clone()),
                    fun_stats: (!description.trim().is_empty())
                        .then(|| vec![VendorFunStatLine::bullet(description.trim())])
                        .unwrap_or_default(),
                    fun_stats_markup: None,
                    thumbnail_url: None,
                    has_external_thumbnail: false,
                };
                (detail, None)
            }
        }
        VendorItemKind::BackpackSdu {
            extra_slots,
            description,
        } => {
            let mut fun_stats = vec![VendorFunStatLine::bullet(format!(
                "Adds +{extra_slots} Backpack slots."
            ))];
            if !description.trim().is_empty() {
                fun_stats.push(VendorFunStatLine::bullet(description.trim()));
            }
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Relic,
                spec: crate::gear_visuals::GearVisualSpec::eridium_container(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: None,
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Storage Deck Upgrade".to_string()),
                fun_stats,
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::EridiumPreview { description } => {
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Relic,
                spec: crate::gear_visuals::GearVisualSpec::eridium_bar(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: None,
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Black Market".to_string()),
                fun_stats: (!description.trim().is_empty())
                    .then(|| vec![VendorFunStatLine::bullet(description.trim())])
                    .unwrap_or_default(),
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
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

/// Darker vignette/dim backdrop (without cyan ECHO glass) applied behind the native Pause Menu to
/// match BL2's dark scanline pause mood (`03_real_pause_menu.png`; Wave 2, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub const fn pause_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.38,
        desaturation: 0.42,
        vignette_strength: 0.65,
        glass_opacity: 0.0,
        blur_strength: 0.85,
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

/// Strictly lazy in-world 3rd-person Maya skeletal mesh renderer used ONLY during
/// `RespawnStage::ReMaterializing` (`Player_ReRez`), depth-tested inside Sanctuary's rotunda in
/// front of `FastTravelStation_0` (`14_real_rerez_at_station.png` & `14b_real_rerez_late.png`;
/// Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
struct LoadedRerezMaya {
    body_skeleton: Skeleton,
    body_palette: Vec<Mat4>,
    body_gpu: SkinnedMesh,
    head: Option<(Skeleton, Vec<Mat4>, SkinnedMesh)>,
}

enum RerezMayaState {
    Uninitialized,
    Ready(Box<LoadedRerezMaya>),
    Unavailable,
}

/// Material parameters for [`RerezMayaRenderer::load_with_style`] distinguishing the cyan
/// New-U Re-Rez hologram (`hologram == true`) from the natural BL2 cel-shaded `Menumap` Front-End
/// podium Maya (`hologram == false`; lane WE-POLISH; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct MayaRendererStyle {
    emissive_color: [f32; 3],
    ink_strength: f32,
    specular_intensity: f32,
    specular_power: f32,
    metallic: f32,
    rim_strength: f32,
}

fn maya_renderer_style(hologram: bool) -> MayaRendererStyle {
    if hologram {
        MayaRendererStyle {
            emissive_color: [0.06, 0.38, 0.58],
            ink_strength: 0.62,
            specular_intensity: 0.24,
            specular_power: 24.0,
            metallic: 0.12,
            rim_strength: 0.85,
        }
    } else {
        MayaRendererStyle {
            emissive_color: [0.0, 0.0, 0.0],
            ink_strength: 0.72,
            specular_intensity: 0.18,
            specular_power: 24.0,
            metallic: 0.06,
            rim_strength: 0.22,
        }
    }
}

/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn_2.SkeletalMeshComponent.Translation = [0.0, 0.0, -86.0]` (`Location.Z = 24272.836`,
/// `feet_z_from_bounds = 24187.246`).
const MAYA_STANDIN_MESH_OFFSET_Z: f32 = 86.0;

/// Converts a UE3 pawn capsule center (`Pawn.Location`, e.g. New-U re-rez) to grounded
/// world-space feet coordinates by subtracting Maya's 80 UU capsule half-height (`UNVERIFIED`
/// host stand-in; matches `ow-assets/src/movement/mover.rs:90`).
fn maya_grounded_feet_pos(capsule_center: [f32; 3]) -> [f32; 3] {
    [capsule_center[0], capsule_center[1], capsule_center[2] - 80.0]
}

/// Converts a `Menumap` `PlayerStandIn` actor location to grounded `Skel_SirenBody` feet coordinates
/// using the live-confirmed `-86.0 UU` `SkeletalMeshComponent.Translation.Z` offset.
fn maya_standin_feet_pos(stand_in_loc: [f32; 3]) -> [f32; 3] {
    [
        stand_in_loc[0],
        stand_in_loc[1],
        stand_in_loc[2] - MAYA_STANDIN_MESH_OFFSET_Z,
    ]
}

struct RerezMayaRenderer {
    state: RerezMayaState,
    ready_to_draw: bool,
}

impl RerezMayaRenderer {
    fn new() -> Self {
        Self {
            state: RerezMayaState::Uninitialized,
            ready_to_draw: false,
        }
    }

    fn load_with_style(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        cooked: &Path,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        let siren_path = ow_core::install::resolve(cooked, crate::inventory_scene::SIREN_STREAMING_PACKAGE)
            .ok()
            .flatten()
            .ok_or_else(|| "GD_Siren_Streaming_SF.upk not found".to_string())?;
        let siren_pkg = Package::load(&siren_path).map_err(|e| e.to_string())?;
        let find_skel = |pkg: &Package, full_path: &str| -> Option<i32> {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(obj) = pkg.object(exp) else { continue };
                if obj.class == 0 {
                    continue;
                }
                let Ok(cls) = pkg.path_of(obj.class) else { continue };
                if !cls.ends_with("SkeletalMesh") {
                    continue;
                }
                if pkg
                    .path_of(exp)
                    .is_ok_and(|p| p.eq_ignore_ascii_case(full_path))
                {
                    return Some(exp);
                }
            }
            None
        };
        let body_exp = find_skel(&siren_pkg, crate::inventory_scene::MAYA_BODY_MESH_PATH)
            .ok_or_else(|| "Skel_SirenBody export not found".to_string())?;
        let body_native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&siren_pkg, body_exp)
            .map_err(|e| format!("decoding Skel_SirenBody: {e}"))?;
        let body_skeleton = Skeleton::new(&body_native.mesh)
            .map_err(|e| format!("building Skel_SirenBody skeleton: {e}"))?;
        let body_normals = bind_normals(&body_native.mesh);

        let style = maya_renderer_style(hologram);
        let shared = Arc::new(SkinnedSharedPipelines::new(device, scene_format));
        let make_specs = |count: usize, diffuse: Option<ow_assets::texture::GpuTexture>, normal: Option<ow_assets::texture::GpuTexture>| -> Vec<SkinnedMaterialSpec> {
            (0..count.max(1))
                .map(|_| SkinnedMaterialSpec {
                    base: crate::anim::gpu::SkinnedMaterialInput {
                        color_fallback: crate::anim::gpu::SKIN_COLOR,
                        emissive_color: style.emissive_color,
                        ..crate::anim::gpu::SkinnedMaterialInput::default()
                    },
                    gpu_diffuse: diffuse.clone(),
                    gpu_normal: normal.clone(),
                    ink_strength: style.ink_strength,
                    specular_intensity: style.specular_intensity,
                    specular_power: style.specular_power,
                    metallic: style.metallic,
                    rim_strength: style.rim_strength,
                    ..SkinnedMaterialSpec::default()
                })
                .collect()
        };
        let load_tex = |pkg: &Package, needle: &str| -> Option<ow_assets::texture::GpuTexture> {
            let mut found = None;
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(obj) = pkg.object(exp) else { continue };
                if obj.class == 0 {
                    continue;
                }
                let Ok(cls) = pkg.path_of(obj.class) else { continue };
                if !cls.ends_with("Texture2D") {
                    continue;
                }
                if pkg
                    .path_of(exp)
                    .is_ok_and(|p| p.to_ascii_lowercase().contains(needle))
                {
                    found = Some(exp);
                    break;
                }
            }
            let exp_idx = found?;
            ow_assets::texture::read_texture_for_gpu(
                pkg,
                exp_idx,
                4,
                &ow_package::props::NoArrayTypes,
                cooked,
            )
            .ok()
        };

        let body_diff = load_tex(&siren_pkg, "sirenbody_dif");
        let body_nrm = load_tex(&siren_pkg, "sirenbody_nrm");
        let body_specs = make_specs(body_native.mesh.materials.len(), body_diff, body_nrm);
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &body_native.mesh,
            Some(&body_normals),
            &body_specs,
            Some(1024),
        )
        .map_err(|e| format!("uploading rerez Maya body: {e}"))?;
        // For the natural `Menumap` podium (`hologram == false`), sample Maya's relaxed Siren idle
        // pose from `MAYA_INVENTORY_POSE_CANDIDATES` so she stands naturally instead of T-posing,
        // falling back cleanly to bind pose when no clip is available (`UNVERIFIED`).
        let body_pose = if !hologram {
            crate::inventory_scene::MAYA_INVENTORY_POSE_CANDIDATES
                .iter()
                .find_map(|&(set_path, seq_name)| {
                    let anim_set = ow_assets::anim_seq::load_anim_set(&siren_pkg, set_path).ok()?;
                    let seq_idx = anim_set
                        .sequences
                        .iter()
                        .position(|s| s.name.eq_ignore_ascii_case(seq_name))?;
                    let bound = anim_set.bind(seq_idx, &body_native.mesh).ok()?;
                    body_skeleton
                        .sample(&bound, 0.0, crate::anim::pose::Wrap::Loop)
                        .ok()
                })
                .unwrap_or_else(|| body_skeleton.bind_pose())
        } else {
            body_skeleton.bind_pose()
        };
        let body_palette: Vec<Mat4> = skin_matrices(&body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();

        let head = ow_core::install::resolve(cooked, crate::inventory_scene::SIREN_HEAD_DEFAULT_PACKAGE)
            .ok()
            .flatten()
            .and_then(|p| Package::load(&p).ok())
            .and_then(|head_pkg| {
                let exp = find_skel(&head_pkg, crate::inventory_scene::MAYA_HEAD_MESH_PATH)?;
                let head_native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&head_pkg, exp).ok()?;
                let head_skel = Skeleton::new(&head_native.mesh).ok()?;
                let head_normals = bind_normals(&head_native.mesh);
                let head_diff = load_tex(&head_pkg, "sirenhead_dif");
                let head_nrm = load_tex(&head_pkg, "sirenhead_nrm");
                let head_specs = make_specs(head_native.mesh.materials.len(), head_diff, head_nrm);
                let head_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                    device,
                    queue,
                    shared,
                    &head_native.mesh,
                    Some(&head_normals),
                    &head_specs,
                    Some(1024),
                )
                .ok()?;
                let head_pose = if !hologram {
                    let bone_map =
                        crate::inventory_scene::build_master_pose_map(&body_skeleton, &head_skel);
                    crate::inventory_scene::evaluate_master_pose(&head_skel, &bone_map, &body_pose)
                } else {
                    head_skel.bind_pose()
                };
                let head_palette: Vec<Mat4> = skin_matrices(&head_skel, &head_pose)
                    .iter()
                    .map(Affine::to_engine)
                    .collect();
                Some((head_skel, head_palette, head_gpu))
            });

        Ok(LoadedRerezMaya {
            body_skeleton,
            body_palette,
            body_gpu,
            head,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        visual: Option<RerezMayaVisual>,
    ) {
        self.ready_to_draw = false;
        let Some(vis) = visual else {
            return;
        };
        if matches!(self.state, RerezMayaState::Uninitialized) {
            if let Some(dir) = cooked {
                match Self::load_with_style(device, queue, scene_format, dir, true) {
                    Ok(loaded) => self.state = RerezMayaState::Ready(Box::new(loaded)),
                    Err(_) => self.state = RerezMayaState::Unavailable,
                }
            } else {
                self.state = RerezMayaState::Unavailable;
            }
        }
        let RerezMayaState::Ready(loaded) = &mut self.state else {
            return;
        };
        let _ = &loaded.body_skeleton;
        let yaw_ru = frame::normalize_axis(
            (f64::from(vis.yaw_rad) * (65536.0 / std::f64::consts::TAU)).round() as i32,
        );
        // Maya's capsule half-height is 80 uu (`ow-assets/src/movement/mover.rs:90`); `Skel_SirenBody`
        // has feet at local Z = 0 facing +X.
        let feet_pos = maya_grounded_feet_pos(vis.location);
        let Some(world_affine) = Placement::new(
            feet_pos,
            Rotator::new(0, yaw_ru, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine() else {
            return;
        };
        let world_mat = world_affine.to_engine();
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        let mut rerez_lighting = *lighting;
        rerez_lighting.sky_upper = [
            (rerez_lighting.sky_upper[0] * 0.5 + 0.18).min(1.5),
            (rerez_lighting.sky_upper[1] * 0.5 + 0.85).min(1.5),
            (rerez_lighting.sky_upper[2] * 0.5 + 1.10).min(1.5),
        ];
        loaded.body_gpu.set_view(queue, vp, &rerez_lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_view(queue, vp, &rerez_lighting);
        }
        self.ready_to_draw = true;
    }

    /// Skins Maya's 3rd-person body + head at a `PlayerStandIn` actor location `feet_pos` (subtracting
    /// the live-confirmed `86.0 UU` `SkeletalMeshComponent.Translation.Z` offset so her boots ground
    /// cleanly on the Pandora dirt) facing `rotation.yaw` under natural scene `lighting`, used for the
    /// live `Menumap.upk` Front-End podium (`PlayerStandIn`; lane WE-INT / WE3 / WE-POLISH; AI-assisted
    /// (Antigravity / Gemini 4 Neon)).
    #[allow(clippy::too_many_arguments)]
    fn prepare_at_feet(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        feet_pos: [f32; 3],
        rotation: Rotator,
        hologram: bool,
    ) {
        self.ready_to_draw = false;
        if !feet_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        if matches!(self.state, RerezMayaState::Uninitialized) {
            if let Some(dir) = cooked {
                match Self::load_with_style(device, queue, scene_format, dir, hologram) {
                    Ok(loaded) => self.state = RerezMayaState::Ready(Box::new(loaded)),
                    Err(_) => self.state = RerezMayaState::Unavailable,
                }
            } else {
                self.state = RerezMayaState::Unavailable;
            }
        }
        let RerezMayaState::Ready(loaded) = &mut self.state else {
            return;
        };
        let yaw_ru = frame::normalize_axis(rotation.yaw);
        let grounded_pos = maya_standin_feet_pos(feet_pos);
        let Some(world_affine) = Placement::new(
            grounded_pos,
            Rotator::new(0, yaw_ru, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine() else {
            return;
        };
        let world_mat = world_affine.to_engine();
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        loaded.body_gpu.set_view(queue, vp, lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_view(queue, vp, lighting);
        }
        self.ready_to_draw = true;
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.ready_to_draw {
            return;
        }
        if let RerezMayaState::Ready(loaded) = &self.state {
            loaded.body_gpu.draw_in(pass);
            if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                head_gpu.draw_in(pass);
            }
        }
    }
}

/// Renders GPU 3D thumbnails onto visible Vending Machine stock cells & `ITEM OF THE DAY` box
/// reusing [`InventoryThumbLayer::encode_with_tilt`] (`Bl2VendorMovieDriver::visual_layout()`;
/// Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
fn encode_vendor_3d_thumbs(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    vendor_layout: &VendorVisualLayout,
    payload: &VendorThumbPayload,
    cooked: &Option<PathBuf>,
    inventory_thumbs: &mut Option<InventoryThumbLayer>,
    weapon_builder: Option<&mut crate::inventory_thumbs::ThumbWeaponAssembler<'_>>,
    gear_builder: Option<&mut ThumbGearAssembler<'_>>,
) {
    if payload.featured.is_none() && payload.rows.is_empty() {
        return;
    }
    let mut weapon_slots = BTreeMap::new();
    let mut gear_visuals = BTreeMap::new();
    let mut inv_layout = InventoryVisualLayout {
        tilt: vendor_layout.tilt,
        backpack_clip_rect: vendor_layout.list_clip_rect,
        card_occluders: vendor_layout.card_occluders.clone(),
        is_compare_or_inspect: false,
        ..InventoryVisualLayout::default()
    };

    let mut register_cell = |vcell: &crate::vendor_movie::VendorCellVisualSlot,
                             item: &VendorThumbItem|
     -> CellVisualSlot {
        match item {
            VendorThumbItem::Weapon { item_id, slot } => {
                weapon_slots.insert(*item_id, slot.clone());
                CellVisualSlot {
                    screen_rect: vcell.screen_rect,
                    item_id: Some(*item_id),
                    is_weapon: true,
                    weapon_family: Some(slot.weapon_type),
                    gear_slot: None,
                    rarity_color: vcell.rarity_color,
                    selected: vcell.selected,
                    empty: false,
                    locked: false,
                    favorite_rect: None,
                    trash_rect: None,
                }
            }
            VendorThumbItem::Gear {
                item_id,
                kind,
                spec,
                rarity_color,
            } => {
                gear_visuals.insert(*item_id, spec.clone());
                CellVisualSlot {
                    screen_rect: vcell.screen_rect,
                    item_id: Some(*item_id),
                    is_weapon: false,
                    weapon_family: None,
                    gear_slot: Some(*kind),
                    rarity_color: *rarity_color,
                    selected: vcell.selected,
                    empty: false,
                    locked: false,
                    favorite_rect: None,
                    trash_rect: None,
                }
            }
        }
    };

    if let (Some(iotd_slot), Some(feat_item)) = (vendor_layout.iotd_cell.as_ref(), payload.featured.as_ref())
        && !iotd_slot.sold_out
    {
        inv_layout.equipped_cells[0] = Some(register_cell(iotd_slot, feat_item));
    }
    for cell in &vendor_layout.stock_cells {
        if !cell.sold_out
            && let Some(row_idx) = cell.row_index
            && let Some(item) = payload.rows.get(&row_idx)
        {
            inv_layout.backpack_cells.push(register_cell(cell, item));
        }
    }
    if inv_layout.equipped_cells[0].is_none() && inv_layout.backpack_cells.is_empty() {
        return;
    }

    let synth_view = InventoryOverlayView {
        focus: crate::inventory::InventoryPanelFocus::Backpack,
        equipped_cursor: 0,
        backpack_cursor: 0,
        backpack_scroll: 0,
        sort_mode: crate::inventory::InventorySortMode::All,
        compare_active: false,
        pending_swap_label: None,
        backpack_used: 0,
        backpack_capacity: 12,
        money: 0,
        eridium: 0,
        player_level: 8,
        ammo_pools: Vec::new(),
        equipped_weapons: [None, None, None, None],
        equipped_gear: [None, None, None, None],
        backpack_rows: Vec::new(),
        selected_card: None,
        compare_card: None,
        toast: None,
        weapon_slots,
        gear_visuals,
        revision: 1,
        transfer_from_equipped: false,
        slots_unlocked: 4,
        inspect_open: false,
        inspect_yaw_deg: 0.0,
        inspect_pitch_deg: 0.0,
        inspect_zoom: 1.0,
        selected_empty_backpack_slot: false,
    };

    let thumbs = inventory_thumbs
        .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
    thumbs.encode_with_tilt(
        device,
        queue,
        encoder,
        target,
        format,
        size,
        &synth_view,
        &inv_layout,
        Some(vendor_layout.tilt),
        DEFAULT_MAX_THUMBS_PER_FRAME,
        weapon_builder,
        gear_builder,
    );
}

/// Host preview minimum skill points granted when `player_level < SKILL_TRAINING_LEVEL` (level 5)
/// so opening `K` / `Skills` immediately lets the player unlock Phaselock and invest points across
/// `Motion`, `Harmony`, and `Cataclysm` (**UNVERIFIED** host preview default; lane A6).
pub const HOST_PREVIEW_MIN_SKILL_POINTS: u32 = 6;

/// Applies ordered [`StatusMenuAction`] commands emitted by [`PlayWorld`] onto [`WindowedUiLayer`]
/// (tab switching plus Maya Skills Tree navigation, allocation, and respec; lane A6, **UNVERIFIED**).
pub fn apply_status_menu_actions(ui: &mut WindowedUiLayer, actions: &[StatusMenuAction]) {
    for &action in actions {
        match action {
            StatusMenuAction::SetTab(tab) => {
                let _ = ui.set_status_tab(tab);
            }
            StatusMenuAction::SkillCycleTree(delta) => {
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().cycle_tree(delta as isize);
                }
            }
            StatusMenuAction::SkillSelectTree(tree_idx) => {
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().select_tree(usize::from(tree_idx));
                }
            }
            StatusMenuAction::SkillMoveCursor(delta) => {
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().move_cursor(delta as isize);
                }
            }
            StatusMenuAction::SkillSpend => {
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().allocate_selected();
                }
            }
            StatusMenuAction::SkillRespec => {
                let _ = ui.skill_tree_mut().refund_all();
            }
            StatusMenuAction::SkillToggleOverview => {
                let _ = ui.skill_tree_mut().toggle_overview();
            }
            StatusMenuAction::MapPan { dx, dy } => {
                let _ = ui.status_tabs_mut().pan_map_steps(i32::from(dx), i32::from(dy));
            }
            StatusMenuAction::MapZoom(steps) => {
                let _ = ui.status_tabs_mut().zoom_map_steps(i32::from(steps));
            }
            StatusMenuAction::MapToggleLegend => {
                let _ = ui.status_tabs_mut().toggle_map_legend();
            }
            StatusMenuAction::MissionMoveSelection(delta) => {
                let _ = ui.status_tabs_mut().move_mission_selection(delta as isize);
            }
            StatusMenuAction::MissionTrackSelected => {
                let _ = ui.status_tabs_mut().track_selected_mission();
            }
            StatusMenuAction::MissionScrollDescription(lines) => {
                let _ = ui.status_tabs_mut().scroll_mission_description(i32::from(lines));
            }
            StatusMenuAction::BadassToggleBonusStats => {
                let _ = ui.status_tabs_mut().toggle_badass_bonus_stats();
            }
            StatusMenuAction::ChallengesTogglePanel => {
                let _ = ui.status_tabs_mut().toggle_challenges_panel();
            }
            StatusMenuAction::ChallengesMoveSelection(delta) => {
                if ui.status_tabs().challenges_panel() == ChallengesSubPanel::Challenges {
                    let _ = ui.status_tabs_mut().move_challenge_selection(delta as isize);
                }
            }
        }
    }
}

/// Pushes quantized finite player position & compass heading into `MapTabView` (preserving
/// zoom/pan/legend/landmarks cleanly).
fn sync_map_live_pose(ui: &mut WindowedUiLayer, map_name: &str, view: Option<ViewPose>) {
    let quantize_pos = |v: f32| {
        if v.is_finite() {
            (v * 10.0).round() * 0.1
        } else {
            0.0
        }
    };
    let (player_position, compass_heading_deg) = match view {
        Some(v) => {
            let pos = [
                quantize_pos(v.eye[0]),
                quantize_pos(v.eye[1]),
                quantize_pos(v.eye[2]),
            ];
            let raw_deg = (v.rotation.yaw as f32 * (360.0 / 65536.0)).rem_euclid(360.0);
            let heading = if raw_deg.is_finite() {
                (raw_deg * 2.0).round() * 0.5
            } else {
                0.0
            };
            (pos, heading)
        }
        None => ([0.0; 3], 0.0),
    };
    let map_label = if map_name.trim().is_empty() {
        "Sanctuary".to_string()
    } else {
        map_name.trim().to_string()
    };
    let _ = ui
        .status_tabs_mut()
        .set_map_live_pose(map_label, player_position, compass_heading_deg);
}

/// Synchronizes live read-only `MapTabView`, `MissionLogTabView`, and `BadassRankTabView` snapshots
/// plus initial level-based `MayaSkillTreeState` points into `ui.status_tabs_mut()` ONLY while
/// StatusMenu is open, preserving 0-render idle stability via revision-guarded setters (lane A6;
/// **UNVERIFIED**).
pub fn sync_status_menu_views(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
) {
    sync_status_menu_views_with_mission(ui, seeded_skill_level, map_name, view, hud, inv_view, None);
}

fn sync_status_menu_views_with_mission(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
    sanctuary_mission_log: Option<&MissionLogTabView>,
) {
    // 1. Seed MayaSkillTreeState available points once per player level change without clobbering
    //    spent points or pre-configured pools.
    let raw_level = hud
        .and_then(|h| h.exp_level)
        .filter(|&lvl| lvl > 0)
        .map_or(inv_view.player_level.max(1), |lvl| lvl as u32);
    if *seeded_skill_level != Some(raw_level) {
        let earned = earned_points_for_level(raw_level);
        // UNVERIFIED host preview default: grant at least 6 preview points when level < 5 so
        // Phaselock and Maya's 3 trees are immediately interactive on early-level saves/sessions.
        let target_total = if raw_level < SKILL_TRAINING_LEVEL {
            earned.max(HOST_PREVIEW_MIN_SKILL_POINTS)
        } else {
            earned
        };
        let skills = ui.skill_tree_mut();
        let spent = skills.total_points_spent();
        let current_total = spent.saturating_add(skills.available_points());
        if raw_level >= SKILL_TRAINING_LEVEL {
            if current_total <= target_total || seeded_skill_level.is_some() {
                skills.set_player_level(raw_level);
            }
        } else {
            if skills.player_level() != raw_level
                && (current_total <= target_total || seeded_skill_level.is_some())
            {
                skills.set_player_level(raw_level);
            }
            if current_total < target_total || seeded_skill_level.is_some() {
                skills.set_available_points(target_total.saturating_sub(spent));
            }
        }
        *seeded_skill_level = Some(raw_level);
    }

    // 1b. Sync equipped Siren Class Mod title & `+N` skill bonuses into MayaSkillTreeState (revision-guarded, 0 idle churn).
    let _ = ui.skill_tree_mut().sync_class_mod_from_inventory(inv_view);

    // 2. MapTabView (quantized finite coordinates & heading — seeded once on first open, then
    //    updated ONLY while on the Map tab so player pose changes never churn `status_tabs.revision`
    //    or force Ruffle re-renders on other tabs).
    if ui.active_status_tab() == StatusMenuTab::Map || ui.status_tabs().map().map_name.is_empty() {
        sync_map_live_pose(ui, map_name, view);
    }

    // 3. MissionLogTabView (Sanctuary slice view takes priority when attached; otherwise derived from live HudSnapshot).
    if let Some(mission_view) = sanctuary_mission_log {
        let _ = ui.set_mission_log_view(mission_view.clone());
    } else {
        let mission_text = hud
            .and_then(|h| h.mission_status.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (active_mission_title, objectives, tracked_missions) = match mission_text {
            Some(text) => {
                let (title, obj_label) = match text.split_once(':') {
                    Some((t, rest)) if !t.trim().is_empty() && !rest.trim().is_empty() => {
                        (t.trim().to_string(), Some(rest.trim().to_string()))
                    }
                    _ => (text.to_string(), None),
                };
                let objectives = obj_label
                    .into_iter()
                    .map(|label| MissionObjectiveView {
                        label,
                        completed: false,
                        optional: false,
                        progress: None,
                    })
                    .collect();
                let tracked = vec![MissionEntryView {
                    title: title.clone(),
                    level: raw_level,
                    completed: false,
                    tracked: true,
                }];
                (title, objectives, tracked)
            }
            None => (String::new(), Vec::new(), Vec::new()),
        };
        // Preserve custom multi-mission views populated by tests or scripts when live HUD has no mission string.
        let preserve_existing_missions =
            mission_text.is_none() && !ui.status_tabs().mission_log().tracked_missions.is_empty();
        if !preserve_existing_missions {
            let _ = ui.status_tabs_mut().set_mission_log(MissionLogTabView {
                active_mission_title,
                active_mission_summary: String::new(),
                active_mission_level: raw_level,
                objectives,
                tracked_missions,
                player_level: raw_level,
                xp_percent: 0,
                ..Default::default()
            });
        }
    }

    // 4. BadassRankTabView: preserve user `[Q]` bonus-stats toggle and populated stats across frames
    //    (StatusMenuTabState initializes with BadassRankTabView::default(); 0 churn when unchanged).
    let _ = ui.status_tabs().badass_rank();
}

/// Double-click window for Inventory mouse clicks (`<= 350 ms`; lane P5, **UNVERIFIED**).
pub const INVENTORY_DOUBLE_CLICK_MS: u64 = 350;
/// Holographic Inventory open tween duration in seconds (`0.0 -> 1.0` over 200 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_OPEN_TWEEN_SECS: f32 = 0.20;
/// Holographic Inventory close tween duration in seconds (`1.0 -> 0.0` over 140 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_CLOSE_TWEEN_SECS: f32 = 0.14;
/// Maximum horizontal mouse-parallax yaw sway in degrees (`±1.5°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_YAW_DEG: f32 = 1.5;
/// Maximum vertical mouse-parallax pitch sway in degrees (`±0.9°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_PITCH_DEG: f32 = 0.9;
/// Exponential smoothing rate (1/s) for mouse-parallax sway damping (~83 ms time constant; **UNVERIFIED**).
const INVENTORY_SWAY_DAMP_RATE: f32 = 12.0;
/// Minimum closed-inventory presented frames before idle background pre-warm slices begin.
const INVENTORY_PREWARM_START_FRAME: u64 = 5;
/// Pointer drag distance threshold in `1280x720` stage pixels before a press becomes a drag-and-drop.
const INVENTORY_DRAG_THRESHOLD_PX: f32 = 8.0;
/// Centered horizontal/vertical NDC offset for the 3D Inspect item so it clears the top-left `mainCard`
/// (`x <= 362` at `1280x720`) and nudges slightly up away from the bottom hint strip (`UNVERIFIED` host fit).
const INSPECT_WEAPON_CENTER_OFFSET_NDC: [f32; 2] = [0.24, 0.01];
/// Base zoom scale applied to 3D weapons in Inspect mode so long rifles/pistols frame cleanly clear of `mainCard`
/// (`x ≈ 410..1185` at `1280x720`) at `zoom = 1.0` (`UNVERIFIED` host fit).
const INSPECT_WEAPON_BASE_ZOOM: f32 = 0.72;
/// Base zoom scale applied to non-weapon 3D gear (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) in Inspect mode
/// so tall items sit centered with generous vertical margin above the bottom hint strip (`UNVERIFIED` host fit).
const INSPECT_GEAR_BASE_ZOOM: f32 = 0.74;

/// Pure GPU-presentation state machine driving the 200 ms open / 140 ms close holographic tween and
/// smoothly damped `±1.5°` yaw / `±0.9°` pitch mouse-parallax sway on [`PlayDrawer`] (lane T1-WIRE; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryPresentationController {
    transition_t: f32,
    sway_yaw_deg: f32,
    sway_pitch_deg: f32,
    last_backdrop: InventoryBackdropParams,
}

impl Default for InventoryPresentationController {
    fn default() -> Self {
        Self {
            transition_t: 0.0,
            sway_yaw_deg: 0.0,
            sway_pitch_deg: 0.0,
            last_backdrop: InventoryBackdropParams::inventory(),
        }
    }
}

impl InventoryPresentationController {
    /// Current open/close holographic transition progress in `0.0..=1.0`.
    pub fn transition_t(&self) -> f32 {
        self.transition_t
    }

    /// Current damped horizontal mouse-parallax sway in degrees (`[-1.5, +1.5]`).
    pub fn sway_yaw_deg(&self) -> f32 {
        self.sway_yaw_deg
    }

    /// Current damped vertical mouse-parallax sway in degrees (`[-0.9, +0.9]`).
    pub fn sway_pitch_deg(&self) -> f32 {
        self.sway_pitch_deg
    }

    /// True while a closing fade-out (`inventory_ui.is_none() && transition_t > 0.001`) is active.
    pub fn is_closing_fade(&self, open: bool) -> bool {
        !open && self.transition_t > 0.001
    }

    /// Advances `transition_t` (`0.20 s` open / `0.14 s` close) and exponentially damps mouse sway
    /// toward the normalized cursor offset `(nx, ny) ∈ [-1, 1]` (or `0.0` in Inspect / closed / no cursor).
    pub fn step(
        &mut self,
        dt_secs: f32,
        view: Option<&InventoryOverlayView>,
        cursor_stage_pos: Option<(f32, f32)>,
    ) {
        self.step_with_tab(dt_secs, view, true, cursor_stage_pos);
    }

    /// Tab-aware variant of [`Self::step`]: uses [`inventory_backdrop_for_tab`] so non-Inventory
    /// tabs (`Skills`, `Map`, `MissionLog`, `BadassRank`) keep curved ECHO glass + dim/DOF without
    /// Inspect backdrop lingering (lane A6).
    pub fn step_with_tab(
        &mut self,
        dt_secs: f32,
        view: Option<&InventoryOverlayView>,
        wants_inventory_3d_overlay: bool,
        cursor_stage_pos: Option<(f32, f32)>,
    ) {
        let step_dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs.min(0.05)
        } else {
            0.0
        };

        let (target_yaw, target_pitch) = if let Some(inv) = view {
            self.last_backdrop = inventory_backdrop_for_tab(Some(inv), wants_inventory_3d_overlay);
            if step_dt > 0.0 {
                self.transition_t = (self.transition_t + step_dt / INVENTORY_OPEN_TWEEN_SECS).min(1.0);
            }
            let inspect_active = wants_inventory_3d_overlay && inv.inspect_open;
            if !inspect_active
                && let Some((sx, sy)) = cursor_stage_pos
                && sx.is_finite()
                && sy.is_finite()
            {
                let nx = ((sx / STATUS_MENU_STAGE_WIDTH as f32) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let ny = ((sy / STATUS_MENU_STAGE_HEIGHT as f32) * 2.0 - 1.0).clamp(-1.0, 1.0);
                (
                    nx * INVENTORY_SWAY_MAX_YAW_DEG,
                    -ny * INVENTORY_SWAY_MAX_PITCH_DEG,
                )
            } else {
                (0.0, 0.0)
            }
        } else {
            if step_dt > 0.0 && self.transition_t > 0.0 {
                self.transition_t = (self.transition_t - step_dt / INVENTORY_CLOSE_TWEEN_SECS).max(0.0);
            }
            (0.0, 0.0)
        };

        if step_dt > 0.0 {
            let alpha = (1.0 - exp_f64(-f64::from(INVENTORY_SWAY_DAMP_RATE) * f64::from(step_dt))) as f32;
            self.sway_yaw_deg += (target_yaw - self.sway_yaw_deg) * alpha;
            self.sway_pitch_deg += (target_pitch - self.sway_pitch_deg) * alpha;
            if self.sway_yaw_deg.abs() < 1.0e-4 && target_yaw == 0.0 {
                self.sway_yaw_deg = 0.0;
            }
            if self.sway_pitch_deg.abs() < 1.0e-4 && target_pitch == 0.0 {
                self.sway_pitch_deg = 0.0;
            }
        }
        self.sway_yaw_deg = self
            .sway_yaw_deg
            .clamp(-INVENTORY_SWAY_MAX_YAW_DEG, INVENTORY_SWAY_MAX_YAW_DEG);
        self.sway_pitch_deg = self
            .sway_pitch_deg
            .clamp(-INVENTORY_SWAY_MAX_PITCH_DEG, INVENTORY_SWAY_MAX_PITCH_DEG);
    }

    /// Computes the live [`InventoryBackdropParams`] smoothly ramped by `transition_t` (`disabled()` at `t <= 0.001`).
    pub fn backdrop(&self, view: Option<&InventoryOverlayView>) -> InventoryBackdropParams {
        self.backdrop_for_tab(view, true)
    }

    /// Tab-aware variant of [`Self::backdrop`] keeping curved ECHO glass + dim/DOF across all 5 tabs
    /// and forcing [`InventoryBackdropParams::inventory()`] on non-Inventory tabs.
    pub fn backdrop_for_tab(
        &self,
        view: Option<&InventoryOverlayView>,
        wants_inventory_3d_overlay: bool,
    ) -> InventoryBackdropParams {
        if let Some(inv) = view {
            inventory_backdrop_for_tab(Some(inv), wants_inventory_3d_overlay)
                .with_transition(self.transition_t)
        } else if self.transition_t > 0.001 {
            self.last_backdrop.with_transition(self.transition_t)
        } else {
            InventoryBackdropParams::disabled()
        }
    }
}

/// Normalizes physical window pointer coordinates `(px, py)` into `1280x720` `StatusMenu` stage coordinates.
pub fn normalize_pointer_to_stage(pos: (f64, f64), viewport: (u32, u32)) -> Option<(f32, f32)> {
    if viewport.0 == 0 || viewport.1 == 0 || !pos.0.is_finite() || !pos.1.is_finite() {
        return None;
    }
    let sx = (pos.0 as f32 / viewport.0 as f32) * STATUS_MENU_STAGE_WIDTH as f32;
    let sy = (pos.1 as f32 / viewport.1 as f32) * STATUS_MENU_STAGE_HEIGHT as f32;
    if sx.is_finite() && sy.is_finite() {
        Some((sx, sy))
    } else {
        None
    }
}

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    if !rect.iter().all(|c| c.is_finite()) {
        return false;
    }
    let x0 = rect[0].min(rect[2]);
    let y0 = rect[1].min(rect[3]);
    let x1 = rect[0].max(rect[2]);
    let y1 = rect[1].max(rect[3]);
    x >= x0 && x <= x1 && y >= y0 && y <= y1
}

/// Result of hit-testing normalized `1280x720` stage coordinates against [`InventoryVisualLayout`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryHit {
    CloseButton,
    NavTab(usize),
    SortButton,
    ScrollUp,
    ScrollDown,
    EquippedFavorite { slot: usize, item_id: u64 },
    EquippedTrash { slot: usize, item_id: u64 },
    EquippedCell { slot: usize, item_id: Option<u64>, locked: bool },
    BackpackFavorite { visible_idx: usize, row_idx: usize, item_id: u64 },
    BackpackTrash { visible_idx: usize, row_idx: usize, item_id: u64 },
    BackpackCell { visible_idx: usize, row_idx: usize, item_id: Option<u64> },
    BackpackZone,
}

impl InventoryHit {
    fn as_drag_source(self) -> Option<InventoryDragTarget> {
        match self {
            InventoryHit::EquippedCell {
                slot,
                item_id: Some(_),
                locked: false,
            } => {
                if slot < MAX_LOADOUT_SLOTS {
                    Some(InventoryDragTarget::EquippedWeapon(slot))
                } else {
                    GearSlotKind::from_index(slot - MAX_LOADOUT_SLOTS)
                        .map(InventoryDragTarget::EquippedGear)
                }
            }
            InventoryHit::BackpackCell {
                item_id: Some(id), ..
            } => Some(InventoryDragTarget::BackpackItem(id)),
            _ => None,
        }
    }

    fn as_drag_dest(self) -> Option<InventoryDragTarget> {
        match self {
            InventoryHit::EquippedCell {
                slot,
                locked: false,
                ..
            }
            | InventoryHit::EquippedFavorite { slot, .. }
            | InventoryHit::EquippedTrash { slot, .. } => {
                if slot < MAX_LOADOUT_SLOTS {
                    Some(InventoryDragTarget::EquippedWeapon(slot))
                } else {
                    GearSlotKind::from_index(slot - MAX_LOADOUT_SLOTS)
                        .map(InventoryDragTarget::EquippedGear)
                }
            }
            InventoryHit::BackpackCell {
                item_id: Some(id), ..
            }
            | InventoryHit::BackpackFavorite { item_id: id, .. }
            | InventoryHit::BackpackTrash { item_id: id, .. } => {
                Some(InventoryDragTarget::BackpackItem(id))
            }
            InventoryHit::BackpackZone | InventoryHit::BackpackCell { item_id: None, .. } => {
                Some(InventoryDragTarget::BackpackZone)
            }
            _ => None,
        }
    }
}

/// Hit-tests `1280x720` stage coordinates `(sx, sy)` against all exported [`InventoryVisualLayout`] hitboxes.
pub fn hit_test_inventory(
    sx: f32,
    sy: f32,
    layout: &InventoryVisualLayout,
    view: &InventoryOverlayView,
) -> Option<InventoryHit> {
    if !sx.is_finite() || !sy.is_finite() || view.inspect_open {
        return None;
    }
    if layout
        .close_button_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::CloseButton);
    }
    for (idx, rect_opt) in layout.nav_tab_rects.iter().enumerate() {
        if rect_opt.is_some_and(|r| point_in_rect(sx, sy, r)) {
            return Some(InventoryHit::NavTab(idx));
        }
    }
    if layout
        .sort_button_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::SortButton);
    }
    if layout
        .scroll_up_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::ScrollUp);
    }
    if layout
        .scroll_down_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::ScrollDown);
    }

    let occluded_by_card = layout
        .card_occluders
        .iter()
        .any(|&r| point_in_rect(sx, sy, r));

    if !occluded_by_card {
        for (slot, cell_opt) in layout.equipped_cells.iter().enumerate() {
            let Some(cell) = cell_opt.as_ref() else {
                continue;
            };
            if let Some(item_id) = cell.item_id
                && !cell.locked
            {
                if cell
                    .favorite_rect
                    .is_some_and(|r| point_in_rect(sx, sy, r))
                {
                    return Some(InventoryHit::EquippedFavorite { slot, item_id });
                }
                if cell.trash_rect.is_some_and(|r| point_in_rect(sx, sy, r)) {
                    return Some(InventoryHit::EquippedTrash { slot, item_id });
                }
            }
            if point_in_rect(sx, sy, cell.screen_rect) {
                return Some(InventoryHit::EquippedCell {
                    slot,
                    item_id: cell.item_id,
                    locked: cell.locked,
                });
            }
        }
    }

    let in_backpack_clip = layout
        .backpack_clip_rect
        .is_none_or(|r| point_in_rect(sx, sy, r));
    let compare_or_swap = view.compare_active || view.pending_swap_label.is_some();
    if in_backpack_clip && !(compare_or_swap && occluded_by_card) {
        for (visible_idx, cell) in layout.backpack_cells.iter().enumerate() {
            let row_idx = cell
                .item_id
                .and_then(|id| view.backpack_rows.iter().position(|r| r.id == id))
                .unwrap_or_else(|| view.backpack_scroll.saturating_add(visible_idx));
            if let Some(item_id) = cell.item_id {
                if cell
                    .favorite_rect
                    .is_some_and(|r| point_in_rect(sx, sy, r))
                {
                    return Some(InventoryHit::BackpackFavorite {
                        visible_idx,
                        row_idx,
                        item_id,
                    });
                }
                if cell.trash_rect.is_some_and(|r| point_in_rect(sx, sy, r)) {
                    return Some(InventoryHit::BackpackTrash {
                        visible_idx,
                        row_idx,
                        item_id,
                    });
                }
            }
            if point_in_rect(sx, sy, cell.screen_rect) {
                return Some(InventoryHit::BackpackCell {
                    visible_idx,
                    row_idx,
                    item_id: cell.item_id,
                });
            }
        }
    }

    if layout
        .backpack_clip_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::BackpackZone);
    }
    None
}

/// Output produced by [`InventoryPointerState`] for one pointer event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryPointerOutput {
    pub commands: Vec<InventoryMouseCommand>,
    /// Desired Flash hovered cell target (`None` = clear hover) when hover should be updated.
    pub hover_update: Option<(Option<InventoryHoverTarget>, Option<usize>)>,
}

/// Identifies which Flash clip should receive `onRollOver` / `onRollOut` hover feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryHoverTarget {
    EquippedCell(usize),
    BackpackVisible(usize),
}

/// Pure pointer state machine tracking hover, LMB click/double-click (`<= 350ms`), LMB drag-and-drop,
/// RMB compare/cancel, mouse-wheel scroll, and Inspect LMB drag-orbit / wheel-zoom (lane P5; **UNVERIFIED**).
#[derive(Debug, Default)]
pub struct InventoryPointerState {
    last_pos_stage: Option<(f32, f32)>,
    lmb_down: bool,
    lmb_press_pos_stage: Option<(f32, f32)>,
    lmb_press_hit: Option<InventoryHit>,
    dragging: bool,
    last_click: Option<(InventoryHit, Instant)>,
}

impl InventoryPointerState {
    pub fn reset(&mut self) {
        self.last_pos_stage = None;
        self.lmb_down = false;
        self.lmb_press_pos_stage = None;
        self.lmb_press_hit = None;
        self.dragging = false;
        self.last_click = None;
    }

    pub fn last_pos_stage(&self) -> Option<(f32, f32)> {
        self.last_pos_stage
    }

    /// Updates cached stage pointer coordinates without running Inventory cell hit-testing (for non-Inventory tabs).
    pub fn set_last_pos_stage(&mut self, stage_pos: (f32, f32)) {
        self.last_pos_stage = Some(stage_pos);
    }

    /// Clears active drag/press/double-click state while keeping `last_pos_stage` intact for smooth ECHO sway.
    pub fn reset_interaction(&mut self) {
        self.lmb_down = false;
        self.lmb_press_pos_stage = None;
        self.lmb_press_hit = None;
        self.dragging = false;
        self.last_click = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn on_cursor_moved(
        &mut self,
        stage_pos: (f32, f32),
        layout: Option<&InventoryVisualLayout>,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        let prev = self.last_pos_stage.replace(stage_pos);

        if view.inspect_open {
            if self.lmb_down
                && let Some((px, py)) = prev
            {
                let dx = stage_pos.0 - px;
                let dy = stage_pos.1 - py;
                let dyaw_tenths = (dx * 5.0).round() as i32;
                let dpitch_tenths = (dy * 4.0).round() as i32;
                if dyaw_tenths != 0 || dpitch_tenths != 0 {
                    out.commands.push(InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths,
                        dpitch_tenths,
                    });
                }
            }
            out.hover_update = Some((None, None));
            return out;
        }

        if self.lmb_down
            && !self.dragging
            && let (Some((px, py)), Some(press_hit)) = (self.lmb_press_pos_stage, self.lmb_press_hit)
            && press_hit.as_drag_source().is_some()
        {
            let dx = stage_pos.0 - px;
            let dy = stage_pos.1 - py;
            if dx * dx + dy * dy >= INVENTORY_DRAG_THRESHOLD_PX * INVENTORY_DRAG_THRESHOLD_PX {
                self.dragging = true;
            }
        }

        let Some(layout) = layout else {
            return out;
        };
        let hit = hit_test_inventory(stage_pos.0, stage_pos.1, layout, view);
        if !self.dragging {
            let mut hover_cell = None;
            let mut hover_tab = None;
            match hit {
                Some(
                    InventoryHit::EquippedCell {
                        slot,
                        locked: false,
                        ..
                    }
                    | InventoryHit::EquippedFavorite { slot, .. }
                    | InventoryHit::EquippedTrash { slot, .. },
                ) => {
                    hover_cell = Some(InventoryHoverTarget::EquippedCell(slot));
                    out.commands.push(InventoryMouseCommand::HoverEquipped(slot));
                }
                Some(
                    InventoryHit::BackpackCell {
                        visible_idx,
                        row_idx,
                        ..
                    }
                    | InventoryHit::BackpackFavorite {
                        visible_idx,
                        row_idx,
                        ..
                    }
                    | InventoryHit::BackpackTrash {
                        visible_idx,
                        row_idx,
                        ..
                    },
                ) => {
                    hover_cell = Some(InventoryHoverTarget::BackpackVisible(visible_idx));
                    out.commands.push(InventoryMouseCommand::HoverBackpackRow(row_idx));
                }
                Some(InventoryHit::NavTab(idx)) => {
                    hover_tab = Some(idx);
                }
                _ => {}
            }
            out.hover_update = Some((hover_cell, hover_tab));
        }
        out
    }

    pub fn on_left_button(
        &mut self,
        down: bool,
        now: Instant,
        layout: Option<&InventoryVisualLayout>,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if view.inspect_open {
            self.lmb_down = down;
            self.dragging = false;
            self.lmb_press_hit = None;
            self.lmb_press_pos_stage = None;
            return out;
        }
        let hit = self
            .last_pos_stage
            .and_then(|(sx, sy)| layout.and_then(|l| hit_test_inventory(sx, sy, l, view)));

        if down {
            self.lmb_down = true;
            self.dragging = false;
            self.lmb_press_pos_stage = self.last_pos_stage;
            self.lmb_press_hit = hit;
            match hit {
                Some(InventoryHit::CloseButton) => {
                    out.commands.push(InventoryMouseCommand::Close);
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::SortButton) => {
                    out.commands.push(InventoryMouseCommand::SortCycle(1));
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::ScrollUp) => {
                    out.commands.push(InventoryMouseCommand::ScrollBackpack(-1));
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::ScrollDown) => {
                    out.commands.push(InventoryMouseCommand::ScrollBackpack(1));
                    self.lmb_press_hit = None;
                }
                Some(
                    InventoryHit::EquippedFavorite { item_id, .. }
                    | InventoryHit::BackpackFavorite { item_id, .. },
                ) => {
                    out.commands
                        .push(InventoryMouseCommand::ToggleFavorite(item_id));
                    self.lmb_press_hit = None;
                }
                Some(
                    InventoryHit::EquippedTrash { item_id, .. }
                    | InventoryHit::BackpackTrash { item_id, .. },
                ) => {
                    out.commands
                        .push(InventoryMouseCommand::ToggleJunk(item_id));
                    self.lmb_press_hit = None;
                }
                _ => {}
            }
            return out;
        }

        let was_dragging = self.dragging;
        let press_hit = self.lmb_press_hit.take();
        self.lmb_down = false;
        self.dragging = false;
        self.lmb_press_pos_stage = None;

        if was_dragging {
            if let (Some(src), Some(dst)) = (
                press_hit.and_then(InventoryHit::as_drag_source),
                hit.and_then(InventoryHit::as_drag_dest),
            ) && src != dst
            {
                out.commands
                    .push(InventoryMouseCommand::DragDrop { source: src, dest: dst });
            }
            self.last_click = None;
            return out;
        }

        if let Some(target_hit) = hit.filter(|h| press_hit == Some(*h)) {
            let double_click = self.last_click.is_some_and(|(prev, prev_t)| {
                prev == target_hit
                    && now.saturating_duration_since(prev_t)
                        <= Duration::from_millis(INVENTORY_DOUBLE_CLICK_MS)
            });
            self.last_click = if double_click {
                None
            } else {
                Some((target_hit, now))
            };
            match target_hit {
                InventoryHit::EquippedCell {
                    slot,
                    locked: false,
                    ..
                } => {
                    out.commands.push(InventoryMouseCommand::ClickEquipped {
                        slot,
                        double_click,
                    });
                }
                InventoryHit::BackpackCell { row_idx, .. } => {
                    out.commands.push(InventoryMouseCommand::ClickBackpackRow {
                        row_idx,
                        double_click,
                    });
                }
                _ => {}
            }
        }
        out
    }

    pub fn on_right_button(
        &mut self,
        down: bool,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if down && !view.inspect_open {
            out.commands.push(InventoryMouseCommand::RightClick);
        }
        out
    }

    pub fn on_wheel(&mut self, delta_y: f64, view: &InventoryOverlayView) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if !delta_y.is_finite() || delta_y.abs() <= 1e-4 {
            return out;
        }
        if view.inspect_open {
            let delta_thousandths = if delta_y > 0.0 { 120 } else { -120 };
            out.commands
                .push(InventoryMouseCommand::InspectZoom { delta_thousandths });
        } else {
            let delta_rows = if delta_y > 0.0 { -1 } else { 1 };
            out.commands
                .push(InventoryMouseCommand::ScrollBackpack(delta_rows));
        }
        out
    }
}

/// H2's scene renderer seen from the snapshot's view.
pub struct PlayDrawer {
    plan: Option<DrawPlan>,
    lighting: Lighting,
    post_process: Option<PostProcessSettings>,
    post_process_lut: Option<ow_assets::texture::TextureAsset>,
    dynamic_lights: Vec<DynamicLight>,
    terrain_meshes: Vec<TerrainMesh>,
    bsp_batches: Vec<BspSurfaceBatch>,
    bsp_materials: DetMap<String, BspMaterialPaths>,
    textures: TextureSource,
    gpu_textures: Option<GpuTextureSource>,
    renderer: Option<SceneRenderer>,
    /// The placeholder first-person overlay (lane H4-WEAPON) and the last shot it draws.
    overlay: Option<crate::overlay::Overlay>,
    shot: Option<ShotView>,
    hud: Option<HudSnapshot>,
    view: Option<ViewPose>,
    finished: bool,
    size: Option<(u32, u32)>,
    window: Option<(u32, u32)>,
    /// The start screenshot after this many presented frames (or on the last frame, [`start_shot_due`]), and the
    /// end one when the snapshot says finished.
    start_shot: Option<(u64, PathBuf)>,
    end_shot: Option<PathBuf>,
    presented: u64,
    last_present: Option<Instant>,
    report: Rc<RefCell<PlayDrawReport>>,
    /// Maya's first-person arms, drawn over the scene when given (lane H6-SKIN, `crate::anim::arms`).
    arms: Option<crate::anim::arms::ArmsLayer>,
    /// Assembled 3D Gestalt weapon slots synced with the active loadout slot and rendered into Maya's shared
    /// first-person reverse-Z depth buffer (lane G4, `crate::viewmodel::LoadoutVisuals`).
    weapons: Option<LoadoutVisuals>,
    /// Live 3D VFX state & renderer (muzzle flashes, bullet tracers, impact sparks, Phaselock orb; lanes G2/G4).
    vfx_state: VfxState,
    /// Ambient Sanctuary particle emitters + camera-local sunlit Pandora dust motes (lane VP5).
    ambient_vfx: Option<AmbientVfxState>,
    vfx_renderer: Option<VfxRenderer>,
    vfx_sim_time: Duration,
    /// Camera-space first-person weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from the latest snapshot.
    feel_offset: ([f32; 3], [f32; 3]),
    /// Compact first-person loadout + Phaselock HUD data from the latest snapshot (lane G4).
    loadout_hud: Option<LoadoutHudView>,
    /// Third-person skinned pawns drawn in the scene pass (lane H-PAWNS, `crate::anim::pawns`).
    pawns: Option<PawnLayer>,
    /// Optional dynamic spawner for newly appeared enemy pawns (loot markers spawn automatically).
    pawn_spawner: Option<PawnSpawner>,
    /// Optional windowed Ruffle UI + WGSL `UiCompositor` pass (lane H-PLAY-SYNC).
    ui: Option<WindowedUiLayer>,
    /// Optional live-play Wwise audio bridge (default `None` so headless / `--slice-gate` / tests stay silent; lane A3).
    audio: Option<PlayAudioBridge>,
    /// Previous `Snapshot::sim_time` seen by the audio bridge (`None` on first frame so `audio_dt` starts at `0.0`).
    audio_sim_time: Option<Duration>,
    /// Queued dynamic door GPU transform updates buffered from `snapshot()` and flushed in `encode()`.
    pending_door_updates: Vec<DoorTransformUpdate>,
    /// Queued dynamic loot container GPU transform updates buffered from `snapshot()` and flushed in `encode()`.
    pending_loot_updates: Vec<LootTransformUpdate>,
    /// Optional 3D Gestalt weapon slot builder for rebuilding changed loadout slots on loot/vendor buy (lane I2).
    weapon_builder: Option<WeaponSlotBuilder>,
    /// Optional 256px mip-capped 3D weapon thumbnail builder avoiding full 2048² BCn CPU decode for backpack thumbs.
    thumb_weapon_builder: Option<WeaponSlotBuilder>,
    /// Optional 3D non-weapon gear builder reusing Sanctuary's loaded packages/materials (lane T1-WIRE).
    gear_builder: Option<GearSlotBuilder>,
    /// Last synced loadout revision and pending updated slots waiting for GPU upload in `encode()`.
    last_loadout_revision: u64,
    pending_loadout_sync: Option<Vec<LoadoutSlot>>,
    /// Latest requested active weapon slot index (applied again after `sync_slots` expands the slot vector).
    pending_active_slot: Option<usize>,
    /// Active interactive vendor shop overlay view, if open (lane I2).
    vendor_ui: Option<VendorOverlayView>,
    /// Active interactive ECHO inventory & backpack overlay view, if open (zero-clone `Arc`; lanes INV3/P5).
    inventory_ui: Option<Arc<InventoryOverlayView>>,
    /// Optional cooked package directory passed from `main.rs` for lazy 3D weapon thumbnail & Maya assembly
    /// (`None` in headless/synthetic tests; lane VP-INV3).
    cooked: Option<PathBuf>,
    /// Lazy 3D weapon + 4x4 SDF gear thumbnail renderer, LRU cache, and occlusion-aware compositor.
    /// Kept `None` until the first frame `inventory_ui.is_some()` AND `WindowedUiLayer::is_bl2_inventory_ready()`
    /// (or Inspect mode opens) unless opt-in background pre-warm is enabled (lanes VP-INV3/P3/P5/T1-WIRE).
    inventory_thumbs: Option<InventoryThumbLayer>,
    /// Strictly lazy 3rd-person Maya ECHO display actor stage (initialized ONLY on the first visible
    /// non-compare, non-inspect open-inventory frame or via opt-in background pre-warm; lanes P4/P5/T1-WIRE).
    inventory_maya: Option<InventoryMayaStage>,
    /// Framing/shading preset for [`Self::inventory_maya`].
    maya_stage_config: MayaStageConfig,
    /// Optional shared [`ActionBridge`] used by [`PlayDrawer::window_event`] to deliver typed Inventory mouse
    /// commands back to [`PlayWorld::step`] (lane P5).
    action_bridge: Option<ActionBridge>,
    /// Pure Inventory pointer state machine for hover, click/double-click, drag-and-drop, and Inspect orbit/zoom.
    inventory_pointer: InventoryPointerState,
    /// Loaded map display name synced into `StatusMenuTabState::map` while StatusMenu is open (lane A6).
    map_name: String,
    /// Last synchronized `UI_StatusMenu` tab (mirrors `ui.active_status_tab()` when attached; lane A6).
    active_status_tab: StatusMenuTab,
    /// Last player level used to seed `MayaSkillTreeState` points (prevents per-frame revision churn; lane A6).
    seeded_skill_level: Option<u32>,
    /// Last `MayaSkillTreeState::revision()` published over `ActionBridge` to `PlayWorld` (0 idle work; lane SM2).
    last_published_skill_revision: u64,
    /// Latest physical window pointer coordinates `(px, py)` for `WindowedUiLayer::handle_status_tab_click`.
    last_cursor_physical_pos: Option<(f32, f32)>,
    /// Smooth 200 ms open / 140 ms close tween + mouse-parallax sway presentation controller (lane T1-WIRE).
    inv_presentation: InventoryPresentationController,
    /// Opt-in zero-stall background Inventory pre-warm (enabled for windowed `--play`, disabled in unit tests).
    inventory_prewarm_enabled: bool,
    /// Set once all background pre-warm slices finish so closed gameplay runs 0 ns / 0 GPU pre-warm work.
    inventory_prewarm_done: bool,
    /// Non-blocking receiver delivering off-thread decoded Maya CPU assets (`PreparedMayaAssets`).
    prewarm_maya_rx: Option<mpsc::Receiver<Result<PreparedMayaAssets, String>>>,
    /// Non-blocking receiver delivering off-thread pre-parsed `Startup.upk` + 4 base gear meshes.
    prewarm_startup_rx: Option<mpsc::Receiver<Result<PrewarmedStartupContext, String>>>,
    /// Equipped weapon `LoadoutSlot`s primed 1-per-idle-frame from `self.weapons` before first Inventory open.
    prewarm_loadout_slots: Vec<LoadoutSlot>,
    /// Next equipped weapon slot index (`0..4`) to prime during idle closed-inventory frames.
    prewarm_primed_weapons: usize,
    /// Optional starter `InventoryOverlayView` pre-synced once during idle pre-warm so `owRows` + `$WillowBody`
    /// glyphs + Vulkan pipelines are hot before the player ever presses `Tab`/`I` (lane T1-WIRE).
    prewarm_inventory_view: Option<InventoryOverlayView>,
    /// Set once `prewarm_inventory_view` has synced & settled into `StatusMenu.swf`.
    prewarm_ui_synced: bool,
    /// Tracks previous open-inventory state so CPU base-mesh caches can be released once on close.
    last_inventory_open: bool,
    /// True on the very first frame Inventory ever opens so `presented()` records `first_inventory_open_ms`.
    measuring_first_open: bool,
    /// True after the first-open frame has been measured once in this session.
    recorded_first_open: bool,
    /// Encode start instant for measuring exact first-open frame latency even on frame 1.
    first_open_encode_start: Option<Instant>,
    /// Active interaction prompt banner drawn alongside `UI_HUD` (lane I1).
    interact_prompt: Option<String>,
    /// Latest Mission Log view pushed by `SanctuaryFireMissionState` (lane SL3; 0-render idle cache).
    sanctuary_mission_log_view: Option<MissionLogTabView>,
    /// Active top-right HUD mission tracker state from `Snapshot::mission_tracker` (lane SL3).
    mission_tracker: Option<MissionTrackerState>,
    /// Live interactive play down/respawn phase from `Snapshot::down_phase` (lane SL3).
    down_phase: DownPhase,
    /// Remaining FFYL bleed-out fraction in `0.0..=1.0` from `Snapshot::ffyl_remaining_ratio` (lane SL3).
    ffyl_remaining_ratio: Option<f32>,
    /// True while Second Wind banner is active from `Snapshot::second_wind_active` (lane SL3).
    second_wind_active: bool,
    /// Optional top-center status toast text from `Snapshot::status_toast` (lane SL3).
    status_toast: Option<String>,
    /// Optional FFYL sub-prompt override (e.g. Give Up hold progress; Wave 2).
    injured_tip: Option<String>,
    /// Progressive FFYL / Bleed-Out / Death Cam / New-U / Second Wind GPU post-process params (Wave 2).
    down_post_process: DownPostProcessParams,
    /// Camera eye-height / roll / pull-back overlay from `Snapshot::down_camera` (Wave 2).
    down_camera: DownCameraOverlay,
    /// Active interactive Pause Menu state when open (Wave 2).
    pause_menu: Option<PauseMenuState>,
    /// Active interactive Fast Travel menu state when open (Wave 2).
    fast_travel_menu: Option<FastTravelMenuState>,
    /// Rich vendor card/ammo/health details synced from `PlayWorld` over `ActionBridge` (Wave 2).
    vendor_details: Option<VendorMovieDetails>,
    /// 3D thumbnail recipes for visible Vendor stock/sell rows & IOTD (Wave 2).
    vendor_thumb_payload: Option<VendorThumbPayload>,
    /// Active in-world 3rd-person Maya materialization visual pose during `ReMaterializing` (Wave 2).
    rerez_visual: Option<RerezMayaVisual>,
    /// Strictly lazy in-world 3rd-person Maya mesh renderer for `ReMaterializing` (Wave 2; cyan hologram).
    rerez_maya: RerezMayaRenderer,
    /// Strictly lazy natural cel-shaded 3rd-person Maya podium renderer for `Menumap.upk` (lane WE-POLISH).
    podium_maya: RerezMayaRenderer,
    /// Active post-respawn `Reconstruction` cost notice fallback timer when native HUD is absent (Wave 2).
    active_respawn_notice: Option<(RespawnCostNotice, f32)>,
    /// Extracted `Startup.upk` Badass Rank / Challenges view cached for `WindowedUiLayer` sync (Wave 2).
    extracted_badass_rank_view: Option<BadassRankTabView>,
    /// World-space floating damage numbers from the latest snapshot (lane WAB-INT; UNVERIFIED).
    floating_damage: Vec<FloatingDamageView>,
    /// World-space overhead enemy health/shield/status bars from the latest snapshot (lane WAB-INT; UNVERIFIED).
    enemy_health_bars: Vec<OverheadEnemyBarView>,
    /// Active bottom-center NPC dialog subtitle banner from the latest snapshot (lane WAB-INT; UNVERIFIED).
    dialog_subtitle: Option<DialogSubtitleView>,
    /// Active native Front-End Main Menu / Character Select state from the latest snapshot (lane WAB-INT; UNVERIFIED).
    front_end_menu: Option<FrontEndMenuState>,
    /// Live rotating minimap state from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    minimap: Option<MinimapOverlayState>,
    /// Active reticle hitmarker confirmation state from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    hitmarker: Option<HitmarkerOverlayState>,
    /// Directional incoming-damage arcs from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    directional_damage: Vec<DirectionalDamageArc>,
    /// Active floating `+XP` popups from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    xp_popups: Vec<XpPopupEntry>,
    /// Active `"LEVEL UP!"` banner from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    level_up_banner: Option<LevelUpBannerState>,
    /// First-person ADS / melee / grenade combat viewmodel pose from the latest snapshot (lane WD-INT / WD1; UNVERIFIED).
    combat_viewmodel_pose: CombatViewmodelPose,
    /// Native `UI_HUD.HUD` 6-Vault-Hunter class icon, active drain, buff slots, and shield-break pulse (lane WD-INT / WD7; UNVERIFIED).
    hud_skill_class: Option<Bl2HudSkillClassOverlay>,
    /// Smoothly interpolated ADS horizontal FOV in degrees (`None` when hip-firing; lane WD-INT / WD1; UNVERIFIED).
    effective_fov_deg: Option<f32>,
    /// Live player grenade count `(current, max)` for native `UI_HUD.HUD` (lane WD-INT / WD1; UNVERIFIED).
    grenade_counts: Option<(u32, u32)>,
    /// Active full-screen magnifying scope optic overlay state (`None` when hip-firing/iron-sighting; lane WE-INT / WE2).
    scope_overlay: Option<ScopeOverlayState>,
    /// True when the 1st-person arms + weapon viewmodel should be suppressed (Front-End menu or magnifying scope; lane WE-INT / WE1).
    hide_viewmodel_for_scope: bool,
    /// True when the hip-fire crosshair should be suppressed while aiming down sights (lane WE-INT / WE1).
    hide_hip_crosshair: bool,
    /// Live `Menumap.upk` 3rd-person Vault Hunter podium placement `(feet_world_uu, rotation)` (lane WE-INT / WE3).
    menu_podium_avatar: Option<([f32; 3], Rotator)>,
    /// Accumulator pacing periodic elemental status-tick VFX particles on afflicted enemies (lane WAB-INT; UNVERIFIED).
    status_vfx_accum: f32,
    /// Horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; first-person arms and 3D held weapon stay at [`DEFAULT_FOV_DEG`] = 70 deg; lane F2).
    fov_deg: f64,
    /// The target format, for screenshots that draw the arms too.
    format: Option<wgpu::TextureFormat>,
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
        PlayDrawer {
            plan: Some(plan),
            lighting,
            post_process: None,
            post_process_lut: None,
            dynamic_lights: Vec::new(),
            terrain_meshes: Vec::new(),
            bsp_batches: Vec::new(),
            bsp_materials: DetMap::new(),
            textures,
            gpu_textures: None,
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
            fast_travel_menu: None,
            vendor_details: None,
            vendor_thumb_payload: None,
            rerez_visual: None,
            rerez_maya: RerezMayaRenderer::new(),
            podium_maya: RerezMayaRenderer::new(),
            active_respawn_notice: None,
            extracted_badass_rank_view: None,
            floating_damage: Vec::new(),
            enemy_health_bars: Vec::new(),
            dialog_subtitle: None,
            front_end_menu: None,
            minimap: None,
            hitmarker: None,
            directional_damage: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            combat_viewmodel_pose: CombatViewmodelPose::default(),
            hud_skill_class: None,
            effective_fov_deg: None,
            grenade_counts: None,
            scope_overlay: None,
            hide_viewmodel_for_scope: false,
            hide_hip_crosshair: false,
            menu_podium_avatar: None,
            status_vfx_accum: 0.0,
            fov_deg: PLAY_DEFAULT_FOV_DEG,
            format: None,
        }
    }

    /// Configures the horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; first-person arms and 3D held weapon keep [`DEFAULT_FOV_DEG`]; lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> PlayDrawer {
        if fov_deg.is_finite() {
            self.fov_deg = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        }
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
    }

    /// Provides a GPU-native texture source (BC1/BC3 compressed blocks or RGBA8) for [`SceneRenderer`] upload.
    pub fn with_gpu_textures(mut self, gpu_textures: GpuTextureSource) -> PlayDrawer {
        self.gpu_textures = Some(gpu_textures);
        self
    }

    /// Configures decoded level post-process settings and optional 256x16 colour-grading LUT (lane VP1).
    pub fn with_post_process(
        mut self,
        settings: Option<PostProcessSettings>,
        lut: Option<ow_assets::texture::TextureAsset>,
    ) -> PlayDrawer {
        self.post_process = settings;
        self.post_process_lut = lut;
        self
    }

    /// Uploads dynamic point and spot lights into the scene renderer (lane V4).
    pub fn with_dynamic_lights(mut self, lights: Vec<DynamicLight>) -> PlayDrawer {
        self.dynamic_lights = lights;
        self
    }

    /// Uploads decoded terrain meshes into a [`TerrainRenderer`] drawn in the main scene pass (lane V4).
    pub fn with_terrain(mut self, meshes: Vec<TerrainMesh>) -> PlayDrawer {
        self.terrain_meshes = meshes;
        self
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
        self.map_name = map_name.into();
        self
    }

    /// Attaches a windowed Ruffle [`WindowedUiLayer`] (`UiCompositor` over the 3D scene; lane H-PLAY-SYNC).
    pub fn with_ui(mut self, mut ui: WindowedUiLayer) -> PlayDrawer {
        if let Some(view) = self.extracted_badass_rank_view.clone() {
            let _ = ui.set_badass_rank_view(view);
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

    /// Attached ambient VFX state, if any (lane VP5).
    pub fn ambient_vfx(&self) -> Option<&AmbientVfxState> {
        self.ambient_vfx.as_ref()
    }

    /// Attaches a live-play [`PlayAudioBridge`] driven from [`PlayDrawer::snapshot`] (lane A3).
    pub fn with_audio(mut self, audio: PlayAudioBridge) -> PlayDrawer {
        self.report.borrow_mut().audio = Some(audio.stats());
        self.audio = Some(audio);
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
    fn publish_skill_modifiers_if_changed(&mut self) {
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
    fn handle_inventory_window_event(&mut self, event: &winit::event::WindowEvent) {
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
    fn poll_ready_prewarm_receivers(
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
    fn step_inventory_prewarm_slice(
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

    fn shoot(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, path: &PathBuf) -> Result<PathBuf, String> {
        let (view, size) = (self.view.ok_or("no view yet")?, self.size.ok_or("no frame yet")?);
        let active_fov_deg = self
            .effective_fov_deg
            .filter(|f| f.is_finite())
            .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG));
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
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
        if let Some(updated_slots) = self.pending_loadout_sync.take()
            && let (Some(weapons), Some(builder), Some(format)) =
                (&mut self.weapons, &mut self.weapon_builder, self.format)
        {
            weapons.sync_slots(&updated_slots, device, queue, format, &mut **builder);
            if let Some(slot_idx) = self.pending_active_slot {
                weapons.set_active(slot_idx);
                if let Some(arms) = &mut self.arms {
                    arms.set_weapon_family(weapons.active_family());
                }
            }
        }
        let lighting = self.lighting;
        let feel_offset = self.feel_offset;
        let combat_viewmodel_pose = self.combat_viewmodel_pose;
        let has_3d_viewmodel = self.arms.is_some() || self.weapons.is_some();
        let maya_elapsed_secs = self.vfx_sim_time.as_secs_f32();
        let maya_stage_config = self.maya_stage_config;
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
                let mut st = build_bl2_hud_state_from_snapshot(
                    hud,
                    loadout_hud,
                    self.mission_tracker.as_ref(),
                    self.down_phase,
                    self.ffyl_remaining_ratio,
                    self.second_wind_active,
                    self.status_toast.as_deref(),
                    self.injured_tip.as_deref(),
                    self.interact_prompt.as_deref(),
                );
                if let Some((cur, max)) = self.grenade_counts {
                    st.grenades = cur.min(max);
                    st.grenades_max = max;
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
        let rerez_maya = &mut self.rerez_maya;
        let podium_maya = &mut self.podium_maya;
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
            // WD4: transparent TitleMenusClik composites directly over the live 3D Sanctuary/world scene.
            InventoryBackdropParams::disabled()
        } else if pause_menu.is_some() {
            pause_menu_backdrop()
        } else if vendor_ui.is_some() || fast_travel_menu.is_some() {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, true)
        };
        let hide_viewmodel = self.hide_viewmodel_for_scope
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
                    || menu_podium_avatar.is_some() =>
            {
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
                        renderer,
                        arms,
                        weapons,
                        vfx_renderer,
                        vfx_state,
                        ambient_vfx,
                        pawns,
                        rerez_maya,
                        podium_maya,
                        rerez_visual,
                        menu_podium_avatar,
                        cooked.as_deref(),
                    )?;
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
                            bl2_pause_ready = ui_layer.encode_pause(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                pause_state,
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
        let rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
            if bl2_front_end_ready {
                Vec::new()
            } else {
                let heading = fe_state.page.header_title();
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
            if !self.enemy_health_bars.is_empty() {
                r.extend(crate::overlay::rects_enemy_health_bars(
                    size.0,
                    size.1,
                    &vp,
                    &self.enemy_health_bars,
                ));
            }
            if !self.floating_damage.is_empty() {
                r.extend(crate::overlay::rects_floating_damage_numbers(
                    size.0,
                    size.1,
                    &vp,
                    &self.floating_damage,
                ));
            }
            if let Some(ref sub) = self.dialog_subtitle {
                r.extend(crate::overlay::rects_dialog_subtitle(size.0, size.1, sub));
            }
            let mut wd3 = OverlayRenderer::new();
            if let Some(ref scope) = self.scope_overlay {
                wd3.push_scope_overlay(size, scope);
            }
            if let Some(ref mm) = self.minimap {
                wd3.push_minimap(size, mm);
            }
            if let Some(ref hm) = self.hitmarker {
                wd3.push_hitmarker(size, hm);
            }
            if !self.directional_damage.is_empty() {
                wd3.push_directional_damage(size, &self.directional_damage);
            }
            if !self.xp_popups.is_empty() || self.level_up_banner.is_some() {
                wd3.push_xp_and_level_up(size, &self.xp_popups, self.level_up_banner.as_ref());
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
        if !rects.is_empty() {
            crate::overlay::paint(&mut rgba, size.0, size.1, &rects);
        }
        let png = ow_assets::png::encode(size.0, size.1, &rgba).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, png).map_err(|e| e.to_string())?;
        Ok(path.clone())
    }
}

/// Appends down-state fallback banners and non-redundant status toasts for interactive `--play`
/// (shared by live draw and PNG capture; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host presentation gating).
///
/// When native Scaleform `HUDMovie` (`bl2_hud_ready`) is active, `p1.dying1` renders BL2's authentic
/// Fight For Your Life skull + bleed-out bar across `Downed | BleedingOut` and `p1.secondwind`
/// renders BL2's animated Second Wind banner, so we restrict the fallback overlay banner to
/// `DownPhase::Respawning` ("NEW-U RECONSTRUCTION...", where `p1.dying1` is `"off"`) and suppress
/// redundant FFYL / Second Wind / New-U toasts while preserving distinct mission/loot status toasts.
fn append_down_and_toast_overlay_rects(
    rects: &mut Vec<crate::overlay::Rect>,
    width: u32,
    height: u32,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
    status_toast: Option<&str>,
    bl2_hud_ready: bool,
) {
    let draw_down_fallback = if bl2_hud_ready {
        down_phase == DownPhase::Respawning
    } else {
        down_phase != DownPhase::Alive || second_wind_active
    };
    if draw_down_fallback {
        rects.extend(crate::overlay::rects_down_state_overlay(
            width,
            height,
            down_phase,
            ffyl_remaining_ratio,
            second_wind_active,
        ));
    }
    if let Some(toast) = status_toast.map(str::trim).filter(|s| !s.is_empty()) {
        // Always suppress the plain `"SECOND WIND!"` toast box (the dedicated Second Wind banner
        // owns it and outlasts/precedes the 3.5 s toast timer without a stray 1 s pop-in).
        let is_redundant_down_toast = toast.eq_ignore_ascii_case("SECOND WIND!")
            || (matches!(down_phase, DownPhase::Downed | DownPhase::BleedingOut)
                && toast.eq_ignore_ascii_case("FIGHT FOR YOUR LIFE!"))
            || (matches!(down_phase, DownPhase::BleedingOut | DownPhase::Respawning)
                && toast.eq_ignore_ascii_case("NEW-U RECONSTRUCTION..."));
        if !is_redundant_down_toast {
            rects.extend(crate::overlay::rects_status_toast(width, height, toast));
        }
    }
}

/// Feeds live [`ProjectileWorld`] render samples (glowing elemental/normal bullets, rockets, spinning Tediore
/// throws) and [`ExplosionVfxEvent`] flash bursts into [`VfxState`]'s existing 3D quad/billboard VFX pipeline
/// (zero overhead when empty; clean-room host visual approximation, **UNVERIFIED**).
pub fn render_projectile_visual_frame(vfx: &mut VfxState, frame: &ProjectileVisualFrame) {
    if frame.is_empty() {
        return;
    }
    for sample in &frame.samples {
        let pos = [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32];
        if !pos.iter().all(|c| c.is_finite()) {
            continue;
        }
        let color = element_vfx_color(sample.element);
        let delta = [
            sample.pos[0] - sample.prev_pos[0],
            sample.pos[1] - sample.prev_pos[1],
            sample.pos[2] - sample.prev_pos[2],
        ];
        let step_len = length(delta);
        let dir = normalize(sample.vel)
            .or_else(|| normalize(delta))
            .unwrap_or([1.0, 0.0, 0.0]);
        match sample.kind {
            ProjectileKind::LightBullet | ProjectileKind::SplitChild => {
                let tail_len = step_len.clamp(36.0, 140.0);
                let tail = [
                    (sample.pos[0] - dir[0] * tail_len) as f32,
                    (sample.pos[1] - dir[1] * tail_len) as f32,
                    (sample.pos[2] - dir[2] * tail_len) as f32,
                ];
                vfx.spawn_tracer(tail, pos, color);
            }
            ProjectileKind::Rocket => {
                let tail_len = step_len.clamp(72.0, 210.0);
                let tail = [
                    (sample.pos[0] - dir[0] * tail_len) as f32,
                    (sample.pos[1] - dir[1] * tail_len) as f32,
                    (sample.pos[2] - dir[2] * tail_len) as f32,
                ];
                vfx.spawn_tracer(tail, pos, color);
                vfx.spawn_muzzle_flash(pos, 10.5);
            }
            ProjectileKind::ThrownWeapon => {
                let tail_len = step_len.clamp(28.0, 72.0);
                let tail = [
                    (sample.pos[0] - dir[0] * tail_len) as f32,
                    (sample.pos[1] - dir[1] * tail_len) as f32,
                    (sample.pos[2] - dir[2] * tail_len) as f32,
                ];
                vfx.spawn_tracer(tail, pos, color);
                // Spinning cross-beams perpendicular to flight axis representing the tumbling thrown Tediore gun.
                let ref_up = if dir[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
                let u = normalize([
                    ref_up[1] * dir[2] - ref_up[2] * dir[1],
                    ref_up[2] * dir[0] - ref_up[0] * dir[2],
                    ref_up[0] * dir[1] - ref_up[1] * dir[0],
                ])
                .unwrap_or([0.0, 1.0, 0.0]);
                let v = [
                    dir[1] * u[2] - dir[2] * u[1],
                    dir[2] * u[0] - dir[0] * u[2],
                    dir[0] * u[1] - dir[1] * u[0],
                ];
                let ang = sample.age_s * 18.0;
                let (sa, ca) = (sin_f64(ang), cos_f64(ang));
                let arm = 18.0;
                let ax = [
                    (u[0] * ca + v[0] * sa) * arm,
                    (u[1] * ca + v[1] * sa) * arm,
                    (u[2] * ca + v[2] * sa) * arm,
                ];
                let bx = [
                    (-u[0] * sa + v[0] * ca) * arm,
                    (-u[1] * sa + v[1] * ca) * arm,
                    (-u[2] * sa + v[2] * ca) * arm,
                ];
                let a0 = [(sample.pos[0] - ax[0]) as f32, (sample.pos[1] - ax[1]) as f32, (sample.pos[2] - ax[2]) as f32];
                let a1 = [(sample.pos[0] + ax[0]) as f32, (sample.pos[1] + ax[1]) as f32, (sample.pos[2] + ax[2]) as f32];
                let b0 = [(sample.pos[0] - bx[0]) as f32, (sample.pos[1] - bx[1]) as f32, (sample.pos[2] - bx[2]) as f32];
                let b1 = [(sample.pos[0] + bx[0]) as f32, (sample.pos[1] + bx[1]) as f32, (sample.pos[2] + bx[2]) as f32];
                vfx.spawn_tracer(a0, a1, color);
                vfx.spawn_tracer(b0, b1, color);
                vfx.spawn_muzzle_flash(pos, 7.5);
            }
        }
    }
    for exp in &frame.explosions {
        let origin = [exp.origin[0] as f32, exp.origin[1] as f32, exp.origin[2] as f32];
        let normal = [exp.normal[0] as f32, exp.normal[1] as f32, exp.normal[2] as f32];
        if !origin.iter().all(|c| c.is_finite()) {
            continue;
        }
        let color = element_vfx_color(exp.element);
        let flash_size = if exp.radius.is_finite() && exp.radius > 0.0 {
            (exp.radius as f32 * 0.35).clamp(18.0, 96.0)
        } else {
            32.0
        };
        vfx.spawn_muzzle_flash(origin, flash_size);
        let ray_len = if exp.radius.is_finite() && exp.radius > 0.0 {
            (exp.radius * 0.45).clamp(24.0, 120.0)
        } else {
            48.0
        };
        const SPOKES: [[f64; 3]; 8] = [
            [1.0, 0.0, 0.25],
            [-1.0, 0.0, 0.25],
            [0.0, 1.0, 0.25],
            [0.0, -1.0, 0.25],
            [0.707, 0.707, 0.45],
            [-0.707, 0.707, 0.45],
            [0.707, -0.707, 0.45],
            [-0.707, -0.707, 0.45],
        ];
        for spoke in SPOKES {
            if let Some(dir) = normalize(spoke) {
                let tip = [
                    (exp.origin[0] + dir[0] * ray_len) as f32,
                    (exp.origin[1] + dir[1] * ray_len) as f32,
                    (exp.origin[2] + dir[2] * ray_len) as f32,
                ];
                vfx.spawn_tracer(origin, tip, color);
            }
        }
        vfx.spawn_impact(origin, normal);
    }
    for &(pos, normal, _) in &frame.impacts {
        vfx.spawn_impact(pos, normal);
    }
    for &(start, end, elem) in &frame.elemental_tracers {
        vfx.spawn_tracer(start, end, element_vfx_color(elem));
    }
}

fn render_projectile_visual_frame_with_muzzle(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    muzzle: Option<[f32; 3]>,
) {
    if frame.is_empty() {
        return;
    }
    if !frame.elemental_tracers.is_empty()
        && let Some(m) = muzzle
    {
        vfx.spawn_muzzle_flash(m, 10.5);
    }
    let mut adjusted = frame.clone();
    if let Some(m) = muzzle {
        for (start, _, _) in &mut adjusted.elemental_tracers {
            *start = m;
        }
    }
    render_projectile_visual_frame(vfx, &adjusted);
}

/// Primes equipped 3D weapon thumbnails directly from already-loaded [`LoadoutVisuals`] (zero `.upk` re-decode).
fn prime_equipped_weapon_thumbs(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    thumbs: &mut InventoryThumbLayer,
    view: &InventoryOverlayView,
    weapons: Option<&LoadoutVisuals>,
) {
    let Some(weapons) = weapons else {
        return;
    };
    let refs: [Option<&WeaponVisualSlot>; MAX_LOADOUT_SLOTS] =
        std::array::from_fn(|idx| weapons.slot(idx));
    thumbs.prime_from_loadout_visuals(device, queue, view, &refs);
}

/// Builds [`InspectViewParams`] for a weapon or non-weapon gear item in Inspect mode, preserving user
/// `inspect_zoom` scaling on top of the calibrated base zoom and card-clearing NDC center offset (`UNVERIFIED`).
fn inspect_view_params_for_item(
    yaw_deg: f32,
    pitch_deg: f32,
    inspect_zoom: f32,
    is_weapon: bool,
) -> InspectViewParams {
    let base_zoom = if is_weapon {
        INSPECT_WEAPON_BASE_ZOOM
    } else {
        INSPECT_GEAR_BASE_ZOOM
    };
    InspectViewParams::new(yaw_deg, pitch_deg, inspect_zoom * base_zoom)
        .with_center_offset_ndc(INSPECT_WEAPON_CENTER_OFFSET_NDC)
}

/// Renders the inspected 3D weapon or 3D gear item (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) large &
/// centered over the procedural BL2 Vault Arch SDF backdrop before `WindowedUiLayer` overlays the plain blue
/// `mainCard` and Inspect tooltip strip.
#[allow(clippy::too_many_arguments)]
fn render_inspect_weapon_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    view: &InventoryOverlayView,
    cooked: &Option<PathBuf>,
    inventory_thumbs: &mut Option<InventoryThumbLayer>,
    weapons: Option<&LoadoutVisuals>,
    weapon_builder: Option<&mut crate::inventory_thumbs::ThumbWeaponAssembler<'_>>,
    gear_builder: Option<&mut ThumbGearAssembler<'_>>,
) {
    let Some(card) = view.selected_card.as_ref() else {
        return;
    };
    let params = inspect_view_params_for_item(
        view.inspect_yaw_deg,
        view.inspect_pitch_deg,
        view.inspect_zoom,
        card.is_weapon,
    );

    if !card.is_weapon {
        let (Some(gear_kind), Some(spec)) = (card.gear_slot, view.gear_visual(card.id)) else {
            return;
        };
        if !spec.has_3d_asset() {
            return;
        }
        let thumbs = inventory_thumbs
            .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
        let _ = thumbs.render_inspect_gear_with_assembler(
            device,
            queue,
            encoder,
            target,
            format,
            size,
            card.id,
            gear_kind,
            spec,
            card.rarity_color,
            params,
            gear_builder,
        );
        return;
    }

    let Some(slot) = view.weapon_slot(card.id) else {
        return;
    };
    let thumbs = inventory_thumbs
        .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));

    // Zero-decode fast path: if the inspected weapon is currently in Maya's equipped 4-slot loadout,
    // reuse its already-assembled `WeaponVisualSlot` directly!
    if let Some(weapons) = weapons
        && let Some(eq_idx) = view
            .equipped_weapons
            .iter()
            .position(|c| c.as_ref().is_some_and(|w| w.id == card.id))
        && let Some(visual) = weapons.slot(eq_idx)
    {
        let _ = thumbs.render_inspect_weapon_from_visual(
            device, queue, encoder, target, format, size, card.id, slot, visual, params,
        );
        return;
    }

    let _ = thumbs.render_inspect_weapon(
        device,
        queue,
        encoder,
        target,
        format,
        size,
        card.id,
        slot,
        params,
        weapon_builder,
    );
}

/// Strips the 4 fallback 2D hip-fire crosshair ticks centered on the viewport when aiming down
/// sights or looking through a magnifying scope (`hide_hip_crosshair = true`), while keeping any
/// fallback status bars or ammo readout panels intact (lane WE-INT; **UNVERIFIED**).
fn strip_center_hip_crosshair_rects(rects: &mut Vec<crate::overlay::Rect>, width: u32, height: u32) {
    if width == 0 || height == 0 {
        return;
    }
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    rects.retain(|rc| {
        let inside_center = rc.x0 >= cx - 12.0
            && rc.x1 <= cx + 12.0
            && rc.y0 >= cy - 12.0
            && rc.y1 <= cy + 12.0;
        !inside_center
    });
}

/// The scene with pawns and glowing 3D VFX drawn inside its reverse-Z pass, followed by Maya's first-person arms and
/// attached 3D Gestalt weapon sharing Maya's cleared first-person reverse-Z depth buffer (lanes H6-SKIN, H-PAWNS, G4).
/// When `hide_viewmodel` is true (e.g. Inventory open, Front-End menu, or magnifying scope zoom), first-person arms
/// and weapon are suppressed cleanly.
#[allow(clippy::too_many_arguments)]
fn draw_world(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    size: (u32, u32),
    vp: &Mat4,
    view: &ViewPose,
    lighting: &crate::render::Lighting,
    feel_offset: ([f32; 3], [f32; 3]),
    combat_viewmodel_pose: CombatViewmodelPose,
    backdrop: InventoryBackdropParams,
    hide_viewmodel: bool,
    renderer: &mut SceneRenderer,
    arms: &mut Option<crate::anim::arms::ArmsLayer>,
    weapons: &mut Option<LoadoutVisuals>,
    vfx_renderer: &mut Option<VfxRenderer>,
    vfx_state: &VfxState,
    ambient_vfx: Option<&AmbientVfxState>,
    pawns: &mut Option<PawnLayer>,
    rerez_maya: &mut RerezMayaRenderer,
    podium_maya: &mut RerezMayaRenderer,
    rerez_visual: Option<RerezMayaVisual>,
    menu_podium_avatar: Option<([f32; 3], Rotator)>,
    cooked: Option<&Path>,
) -> Result<(), String> {
    let mut draw_vfx = false;
    if let Some(vfx) = vfx_renderer.as_mut() {
        let [_, right_d, up_d] = rotator_axes(view.rotation);
        let right = [right_d[0] as f32, right_d[1] as f32, right_d[2] as f32];
        let up = [up_d[0] as f32, up_d[1] as f32, up_d[2] as f32];
        if let Ok(quads) = vfx.update_with_ambient(queue, vp, view.eye, right, up, vfx_state, ambient_vfx) {
            draw_vfx = quads > 0;
        }
    }
    if let Some(pawns) = pawns.as_mut() {
        pawns.prepare_with_device(device, queue, encoder, vp, lighting)?;
    }
    let scene_fmt = renderer.scene_color_format();
    if rerez_visual.is_some() {
        rerez_maya.prepare(device, queue, encoder, scene_fmt, vp, lighting, cooked, rerez_visual);
        podium_maya.ready_to_draw = false;
    } else if let Some((feet_pos, podium_rot)) = menu_podium_avatar {
        rerez_maya.ready_to_draw = false;
        podium_maya.prepare_at_feet(
            device,
            queue,
            encoder,
            scene_fmt,
            vp,
            lighting,
            cooked,
            feet_pos,
            podium_rot,
            false,
        );
    } else {
        rerez_maya.ready_to_draw = false;
        podium_maya.ready_to_draw = false;
    }
    let draw_rerez = rerez_maya.ready_to_draw;
    let draw_podium = podium_maya.ready_to_draw;
    if pawns.is_some() || draw_vfx || draw_rerez || draw_podium {
        let vfx_ref = vfx_renderer.as_ref();
        let rerez_ref: &RerezMayaRenderer = rerez_maya;
        let podium_ref: &RerezMayaRenderer = podium_maya;
        renderer.encode_with_backdrop(
            device,
            queue,
            encoder,
            target,
            size,
            vp,
            view.eye,
            backdrop,
            &mut |pass| {
                if let Some(p) = pawns.as_ref() {
                    p.draw(pass);
                }
                if draw_rerez {
                    rerez_ref.draw(pass);
                }
                if draw_podium {
                    podium_ref.draw(pass);
                }
                if draw_vfx && let Some(vfx) = vfx_ref {
                    vfx.draw(pass);
                }
            },
        );
    } else {
        renderer.encode_with_backdrop(
            device,
            queue,
            encoder,
            target,
            size,
            vp,
            view.eye,
            backdrop,
            &mut |_| {},
        );
    }
    if !hide_viewmodel {
        let weapon_family = weapons
            .as_ref()
            .map(LoadoutVisuals::active_family)
            .unwrap_or(WeaponFamily::Pistol);
        if let Some(arms) = arms.as_mut() {
            // WE-INT Locked-Rig ADS / Melee / Grenade: compose `ads_rig_camera_offset` into
            // `ArmsLayer`'s camera-space root offset BEFORE skinning and BEFORE extracting
            // `R_Weapon_Bone`, while keeping `LoadoutVisuals::combat_pose` neutral whenever an
            // arms rig drives `R_Weapon_Bone` so Maya's hands AND weapon move rigidly as ONE
            // locked unit with zero hand detachment.
            let pose = combat_viewmodel_pose.sanitized();
            let locked_arms_feel = if pose.is_neutral() {
                feel_offset
            } else {
                let (dpos, drot) = crate::viewmodel::ads_rig_camera_offset(weapon_family, pose);
                let ads_damp = (1.0 - 0.8 * pose.ads_blend).clamp(0.2, 1.0);
                let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
                (
                    [
                        clean(feel_offset.0[0]) * ads_damp + dpos[0],
                        clean(feel_offset.0[1]) * ads_damp + dpos[1],
                        clean(feel_offset.0[2]) * ads_damp + dpos[2],
                    ],
                    [
                        clean(feel_offset.1[0]) * ads_damp + drot[0],
                        clean(feel_offset.1[1]) * ads_damp + drot[1],
                        clean(feel_offset.1[2]) * ads_damp + drot[2],
                    ],
                )
            };
            arms.set_feel_offset(locked_arms_feel);
            arms.encode(device, queue, encoder, target, size, lighting)?;
        }
        if let Some(weapons) = weapons.as_mut() {
            let bone = arms.as_ref().and_then(crate::anim::arms::ArmsLayer::weapon_attachment);
            let native_arms = arms.as_ref().is_some_and(crate::anim::arms::ArmsLayer::has_native_clips);
            // Apply `combat_pose` directly on `LoadoutVisuals` ONLY when no arms rig drives
            // `R_Weapon_Bone` (`bone.is_none()`). When arms are present (native `.upk` or
            // procedural IK), `ArmsLayer` has already moved the entire arms+weapon rig rigidly
            // together, so `weapons` stays neutral (`0.0, 0.0, 0.0`) with zero detached hands.
            if bone.is_none() {
                weapons.set_combat_pose(
                    combat_viewmodel_pose.ads_blend,
                    combat_viewmodel_pose.melee_t,
                    combat_viewmodel_pose.grenade_t,
                );
            } else {
                weapons.set_combat_pose(0.0, 0.0, 0.0);
            }
            let depth = arms.as_ref().and_then(crate::anim::arms::ArmsLayer::depth_texture_view);
            weapons.encode_with_arms_mode(
                device,
                queue,
                encoder,
                target,
                size,
                view,
                lighting,
                bone.as_ref(),
                native_arms,
                depth,
                feel_offset,
            )?;
        }
    }
    Ok(())
}

impl Drawer for PlayDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.window
    }

    fn attach(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Result<(), String> {
        let started = Instant::now();
        let plan = self.plan.take().ok_or("the scene is attached already")?;
        let mut renderer = if let Some(gpu_textures) = &mut self.gpu_textures {
            SceneRenderer::new_with_gpu_textures(
                device,
                queue,
                format,
                &plan,
                self.lighting,
                gpu_textures,
            )?
        } else {
            SceneRenderer::new(device, queue, format, &plan, self.lighting, &mut self.textures)?
        };
        renderer.set_post_process(
            device,
            queue,
            self.post_process.clone().unwrap_or_default(),
            self.post_process_lut.as_ref(),
        );
        if !self.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(queue, &self.dynamic_lights);
        }
        let scene_fmt = renderer.scene_color_format();
        let terrain_meshes = std::mem::take(&mut self.terrain_meshes);
        let (uploaded_terrain_meshes, uploaded_terrain_tris) = if !terrain_meshes.is_empty() {
            let terrain = TerrainRenderer::from_meshes(
                device,
                queue,
                scene_fmt,
                &terrain_meshes,
                &mut self.textures,
            )
            .map_err(|e| format!("uploading terrain: {e}"))?;
            let stats = terrain.stats();
            renderer.set_terrain(Some(terrain));
            (stats.meshes, stats.triangles)
        } else {
            (0, 0)
        };
        let bsp_batches = std::mem::take(&mut self.bsp_batches);
        let bsp_materials = std::mem::take(&mut self.bsp_materials);
        let (uploaded_bsp_batches, uploaded_bsp_tris) = if !bsp_batches.is_empty() {
            let textures = &mut self.textures;
            let bsp = BspRenderer::from_batches(
                device,
                queue,
                scene_fmt,
                &bsp_batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, textures)
                },
            )
            .map_err(|e| format!("uploading BSP: {e}"))?;
            let count = bsp.batch_count();
            let tris = bsp.triangle_count();
            renderer.set_bsp(Some(bsp));
            (count, tris)
        } else {
            (0, 0)
        };
        if let Some(arms) = &mut self.arms {
            arms.attach_with_queue(device, queue, format)?;
        }
        if let Some(weapons) = &mut self.weapons {
            weapons.attach(device, queue, format)?;
        }
        if let Ok(vfx) = VfxRenderer::new(device, scene_fmt) {
            self.vfx_renderer = Some(vfx);
        }
        if let Some(pawns) = &mut self.pawns {
            pawns.attach(device, scene_fmt)?;
        }
        if let Some(ui) = &mut self.ui {
            let initial_size = self.window.unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE);
            ui.attach(device, queue, format, initial_size)?;
        }
        self.format = Some(format);
        let mut report = self.report.borrow_mut();
        report.draw.upload_time = started.elapsed();
        report.draw.upload = renderer.upload;
        report.draw.draw_calls = renderer.draw_calls();
        report.draw.blended_instances = renderer.blended_instances();
        report.draw.terrain_meshes = uploaded_terrain_meshes;
        report.draw.terrain_triangles = uploaded_terrain_tris;
        report.draw.bsp_batches = uploaded_bsp_batches;
        report.draw.bsp_triangles = uploaded_bsp_tris;
        report.draw.dynamic_lights = renderer.dynamic_light_count();
        self.renderer = Some(renderer);
        self.overlay = Some(crate::overlay::Overlay::new(device, format));
        if self.inventory_prewarm_enabled
            && self.prewarm_maya_rx.is_none()
            && self.prewarm_startup_rx.is_none()
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let maya_cfg = self.maya_stage_config;
            let (maya_tx, maya_rx) = mpsc::channel();
            let (startup_tx, startup_rx) = mpsc::channel();
            match std::thread::Builder::new()
                .name("ow-inv-prewarm".to_string())
                .spawn(move || {
                    let _ = maya_tx.send(PreparedMayaAssets::load_cpu(&cooked_dir, &maya_cfg));
                    let _ = startup_tx.send(PrewarmedStartupContext::open_startup(&cooked_dir));
                }) {
                Ok(_) => {
                    self.prewarm_maya_rx = Some(maya_rx);
                    self.prewarm_startup_rx = Some(startup_rx);
                }
                Err(err) => {
                    eprintln!("play: failed to spawn ow-inv-prewarm thread ({err}); using lazy inventory load");
                }
            }
        }
        Ok(())
    }

    /// Routes pointer events into Front-End, Pause Menu, Fast Travel, Vending Machine, or Inventory UI hit-testers
    /// while open (zero cost during closed gameplay; Wave 2 / WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon)).
    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if self.front_end_menu.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.vendor_ui.is_some()
        {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    if position.x.is_finite() && position.y.is_finite() {
                        let px = position.x as f32;
                        let py = position.y as f32;
                        self.last_cursor_physical_pos = Some((px, py));
                        let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                        let in_bounds = viewport.0 > 0
                            && viewport.1 > 0
                            && px >= 0.0
                            && py >= 0.0
                            && px <= viewport.0 as f32
                            && py <= viewport.1 as f32;
                        if in_bounds && let Some(bridge) = self.action_bridge.as_ref() {
                            let norm_x = px / viewport.0 as f32;
                            let norm_y = py / viewport.1 as f32;
                            if let Some(ref mut fe_state) = self.front_end_menu {
                                if let Some(idx) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_pause_ready())
                                    .and_then(|u| u.handle_front_end_hover(norm_x, norm_y, fe_state))
                                {
                                    bridge.set_front_end_hover(idx);
                                }
                            } else if self.pause_menu.is_none()
                                && let Some(ref mut ft_state) = self.fast_travel_menu
                                && let Some(
                                    FastTravelClickTarget::LocationRow(idx)
                                    | FastTravelClickTarget::MapPin(idx),
                                ) = self
                                    .ui
                                    .as_mut()
                                    .filter(|u| u.is_bl2_fast_travel_ready())
                                    .and_then(|u| {
                                        u.handle_fast_travel_hover(norm_x, norm_y, ft_state)
                                    })
                            {
                                bridge.set_fast_travel_hover(idx);
                            }
                        }
                    }
                }
                WindowEvent::Focused(false) => {
                    self.last_cursor_physical_pos = None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                    if viewport.0 > 0
                        && viewport.1 > 0
                        && let Some((px, py)) = self.last_cursor_physical_pos
                        && px.is_finite()
                        && py.is_finite()
                        && px >= 0.0
                        && py >= 0.0
                        && px <= viewport.0 as f32
                        && py <= viewport.1 as f32
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let norm_x = px / viewport.0 as f32;
                        let norm_y = py / viewport.1 as f32;
                        if let Some(ref mut fe_state) = self.front_end_menu {
                            if let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_pause_ready())
                                .and_then(|u| u.handle_front_end_click(norm_x, norm_y, fe_state))
                            {
                                bridge.push_front_end_action(action);
                            }
                        } else if let Some(ref pause_state) = self.pause_menu {
                            // Never fall through to invisible centered fallback hitboxes when native
                            // Scaleform `TitleMenusClik` is rendering the Pause Menu.
                            let bl2_pause_ready =
                                self.ui.as_ref().is_some_and(WindowedUiLayer::is_bl2_pause_ready);
                            let hit = if bl2_pause_ready {
                                self.ui
                                    .as_ref()
                                    .and_then(|u| u.handle_pause_click(norm_x, norm_y, pause_state))
                            } else {
                                crate::overlay::hit_test_pause_menu_overlay(
                                    viewport.0,
                                    viewport.1,
                                    px,
                                    py,
                                    pause_state,
                                )
                            };
                            if let Some(idx) = hit {
                                bridge.push_pause_click(idx);
                            }
                        } else if let Some(ref mut ft_state) = self.fast_travel_menu
                            && let Some(action) = self
                                .ui
                                .as_mut()
                                .filter(|u| u.is_bl2_fast_travel_ready())
                                .and_then(|u| u.handle_fast_travel_click(norm_x, norm_y, ft_state))
                        {
                            bridge.push_fast_travel_action(action);
                        } else if self.vendor_ui.is_some()
                            && let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_vendor_ready())
                                .and_then(|u| u.handle_vendor_click(norm_x, norm_y))
                        {
                            bridge.push_vendor_click(action);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.inventory_ui.is_some() {
            self.handle_inventory_window_event(event);
        }
    }

    fn snapshot(&mut self, snapshot: &Snapshot) {
        if snapshot.view.is_some() {
            self.view = snapshot.view;
        }
        self.feel_offset = snapshot.weapon_feel_offset;
        self.pending_active_slot = snapshot.active_weapon_slot;
        if let Some(slot_idx) = snapshot.active_weapon_slot
            && let Some(weapons) = &mut self.weapons
        {
            weapons.set_active(slot_idx);
        }
        if let Some(arms) = &mut self.arms {
            arms.set_feel_offset(self.feel_offset);
            if let Some(weapons) = &self.weapons {
                arms.set_weapon_family(weapons.active_family());
            }
            arms.snapshot(snapshot.view, snapshot.sim_time);
            if let Some(action) = snapshot.arms_action
                && let Err(err) = arms.trigger_action(action)
            {
                self.report.borrow_mut().arms_action_errors.push(err.to_string());
            }
        }
        let vfx_dt = snapshot.sim_time.saturating_sub(self.vfx_sim_time).as_secs_f32();
        self.vfx_sim_time = snapshot.sim_time;
        let clamped_vfx_dt = if vfx_dt.is_finite() && vfx_dt > 0.0 {
            vfx_dt.min(0.25)
        } else {
            0.0
        };
        if clamped_vfx_dt > 0.0 {
            self.vfx_state.step(clamped_vfx_dt);
            if let Some(ambient) = &mut self.ambient_vfx {
                ambient.step(clamped_vfx_dt);
            }
        }
        let audio_dt = match self.audio_sim_time.replace(snapshot.sim_time) {
            Some(prev) => {
                let raw = snapshot.sim_time.saturating_sub(prev).as_secs_f32();
                if raw.is_finite() && raw > 0.0 { raw.min(0.25) } else { 0.0 }
            }
            None => 0.0,
        };
        if let Some(audio) = &mut self.audio {
            audio.sync_snapshot(snapshot, audio_dt);
            let world_has_chest_open = snapshot.world_audio_cues.contains(&WorldAudioCue::ChestOpen);
            let hud_tracks_level_up = snapshot.hud.as_ref().and_then(|h| h.exp_level).is_some();
            for &cue in &snapshot.extra_audio_cues {
                if cue == PlayAudioCue::ChestOpen && world_has_chest_open {
                    continue;
                }
                if cue == PlayAudioCue::LevelUp && hud_tracks_level_up {
                    continue;
                }
                let _ = audio.trigger_cue(cue);
            }
            self.report.borrow_mut().audio = Some(audio.stats());
        }
        self.vfx_state.set_phaselock_orb(snapshot.phaselock_orb);
        self.vfx_state.set_loot_beams(&snapshot.loot_beams);
        let active_muzzle = self.view.map(|view| {
            self.weapons.as_ref().map_or_else(
                || {
                    let [fwd, right, up] = rotator_axes(view.rotation);
                    [
                        view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                        view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                        view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
                    ]
                },
                |w| w.active_muzzle_world(&view),
            )
        });
        if !snapshot.shot_vfx.is_empty()
            && let Some(muzzle) = active_muzzle
        {
            let vfx_elem = snapshot.vfx_element_hint.unwrap_or(VfxElement::Kinetic);
            for ev in &snapshot.shot_vfx {
                if !self.vfx_state.spawn_elemental_shot_fx(
                    muzzle,
                    ev.end_point,
                    vfx_elem,
                    ev.primary_pellet,
                ) {
                    if ev.primary_pellet {
                        let flash_scale = match ev.weapon_family {
                            WeaponFamily::Shotgun | WeaponFamily::Launcher => 14.0,
                            WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => 11.0,
                            WeaponFamily::Pistol | WeaponFamily::Smg => 9.0,
                        };
                        self.vfx_state.spawn_muzzle_flash(muzzle, flash_scale);
                    }
                    self.vfx_state.spawn_tracer_default(muzzle, ev.end_point);
                    if let Some(normal) = ev.hit_normal {
                        self.vfx_state.spawn_impact(ev.end_point, normal);
                    }
                }
            }
        }
        for &(center, elem, radius) in &snapshot.elemental_bursts {
            let _ = self.vfx_state.spawn_elemental_burst(center, elem, radius);
        }
        for &(pos, elem, _is_child) in &snapshot.active_grenades {
            let _ = self.vfx_state.spawn_status_tick_fx(pos, elem);
        }
        if !snapshot.enemy_health_bars.is_empty() {
            self.status_vfx_accum += clamped_vfx_dt;
            if self.status_vfx_accum >= 0.25 {
                self.status_vfx_accum = 0.0;
                for bar in &snapshot.enemy_health_bars {
                    let center = [
                        bar.world_head_pos[0],
                        bar.world_head_pos[1],
                        bar.world_head_pos[2] - 78.0,
                    ];
                    if bar.burning {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Fire);
                    }
                    if bar.electrocuted {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Shock);
                    }
                    if bar.corroding {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Corrosive);
                    }
                    if bar.slagged {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Slag);
                    }
                }
            }
        } else {
            self.status_vfx_accum = 0.0;
        }
        if let Some(pvf) = self.action_bridge.as_ref().and_then(ActionBridge::take_projectile_visuals) {
            render_projectile_visual_frame_with_muzzle(&mut self.vfx_state, &pvf, active_muzzle);
        }
        self.loadout_hud = snapshot.loadout_hud.clone();
        if let Some(snaps) = &snapshot.pawn_snapshots {
            if self.pawns.is_none()
                && snaps.iter().any(|s| s.role == PawnRole::LootMarker)
                && self.format.is_none()
            {
                self.pawns = Some(PawnLayer::new(Vec::new()));
            }
            if let Some(pawns) = &mut self.pawns {
                pawns.snapshot(snapshot.sim_time);
                let spawner = &mut self.pawn_spawner;
                let sync_report = pawns.sync_snapshots(snaps, |snap, placement| {
                    if snap.role == PawnRole::LootMarker {
                        return loot_marker_pawn(&snap.actor.path, placement);
                    }
                    if let Some(cb) = spawner.as_mut() {
                        cb(snap, placement)
                    } else {
                        Err("no dynamic pawn spawner or --world-pawns folder configured".into())
                    }
                });
                self.report.borrow_mut().pawn_sync = Some(sync_report);
            }
        } else if let Some(pawns) = &mut self.pawns {
            pawns.snapshot(snapshot.sim_time);
            if let Some(actors) = &snapshot.pawns {
                pawns.place_world(actors);
            }
        }
        for u in &snapshot.door_updates {
            if let Some(slot) = self.pending_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_door_updates.push(*u);
            }
        }
        for u in &snapshot.loot_transform_updates {
            if let Some(slot) = self.pending_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_loot_updates.push(*u);
            }
        }
        if snapshot.loadout_revision != self.last_loadout_revision {
            self.last_loadout_revision = snapshot.loadout_revision;
            if let Some(slots) = &snapshot.loadout_slots_sync {
                self.pending_loadout_sync = Some(slots.clone());
                self.prewarm_loadout_slots = slots.clone();
            }
        }
        self.vendor_ui = snapshot.vendor_ui.clone();
        self.inventory_ui = snapshot.inventory_ui.clone();
        self.interact_prompt = snapshot.interact_prompt.clone();
        self.mission_tracker = snapshot.mission_tracker.clone();
        self.down_phase = snapshot.down_phase;
        self.ffyl_remaining_ratio = snapshot.ffyl_remaining_ratio;
        self.second_wind_active = snapshot.second_wind_active;
        self.status_toast = snapshot.status_toast.clone();
        self.injured_tip = snapshot.injured_tip.clone();
        self.down_post_process = snapshot.down_post_process;
        self.down_camera = snapshot.down_camera;
        self.pause_menu = snapshot.pause_menu.clone();
        self.floating_damage = snapshot.floating_damage.clone();
        self.enemy_health_bars = snapshot.enemy_health_bars.clone();
        self.dialog_subtitle = snapshot.dialog_subtitle.clone();
        self.front_end_menu = snapshot.front_end_menu.clone();
        self.minimap = snapshot.minimap.clone();
        self.hitmarker = snapshot.hitmarker;
        self.directional_damage = snapshot.directional_damage.clone();
        self.xp_popups = snapshot.xp_popups.clone();
        self.level_up_banner = snapshot.level_up_banner;
        self.combat_viewmodel_pose = snapshot.combat_viewmodel_pose;
        self.hud_skill_class = snapshot.hud_skill_class.clone();
        self.effective_fov_deg = snapshot.effective_fov_deg;
        self.grenade_counts = snapshot.grenade_counts;
        self.scope_overlay = snapshot.scope_overlay;
        self.hide_viewmodel_for_scope = snapshot.hide_viewmodel_for_scope;
        self.hide_hip_crosshair = snapshot.hide_hip_crosshair;
        self.menu_podium_avatar = snapshot.menu_podium_avatar;
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_skill_class_overlay(self.hud_skill_class.clone());
            ui.set_front_end_open(self.front_end_menu.is_some());
            ui.set_hide_hip_crosshair(self.hide_hip_crosshair);
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            if let Some(hunter) = bridge.take_selected_vault_hunter()
                && let Some(ui) = self.ui.as_mut()
            {
                let _ = ui.switch_vault_hunter_skill_tree(hunter);
            }
            if let Some((saved_level, saved_allocs)) = bridge.take_skill_allocations_to_ui()
                && let Some(ui) = self.ui.as_mut()
            {
                let tree = ui.skill_tree_mut();
                let _ = tree.refund_all();
                tree.set_player_level(saved_level.max(1));
                let action_id = tree.action_skill().id.clone();
                if let Some(act_alloc) = saved_allocs
                    .iter()
                    .find(|a| a.skill_path.eq_ignore_ascii_case(&action_id) && a.grade > 0)
                {
                    for _ in 0..act_alloc.grade {
                        let _ = tree.allocate_action_skill();
                    }
                }
                let mut node_coords: Vec<(usize, usize, usize, u8)> = Vec::new();
                for (bi, branch) in tree.branches().iter().enumerate() {
                    for (ni, node) in branch.nodes.iter().enumerate() {
                        if let Some(a) = saved_allocs
                            .iter()
                            .find(|a| a.skill_path.eq_ignore_ascii_case(&node.id) && a.grade > 0)
                        {
                            node_coords.push((bi, node.tier, ni, a.grade));
                        }
                    }
                }
                node_coords.sort_by_key(|&(bi, tier, ni, _)| (bi, tier, ni));
                for (bi, _tier, ni, grade) in node_coords {
                    for _ in 0..grade {
                        if tree.allocate_node(bi, ni).is_err() {
                            break;
                        }
                    }
                }
                self.seeded_skill_level = Some(saved_level.max(1));
            }
            self.fast_travel_menu = bridge.get_fast_travel_menu();
            self.vendor_details = bridge.get_vendor_details();
            self.vendor_thumb_payload = bridge.get_vendor_thumbs();
            self.rerez_visual = bridge.get_rerez_visual();
            if let Some(notice) = bridge.take_respawn_cost_notice() {
                let dur = if notice.duration_sec.is_finite() && notice.duration_sec > 0.0 {
                    notice.duration_sec
                } else {
                    7.0
                };
                if let Some(ui) = self.ui.as_mut() {
                    let _ = ui.show_hud_training_text(&notice.title, &notice.body, dur);
                    let fee = notice.fee.min(i32::MAX as u32) as i32;
                    if fee > 0 {
                        let _ = ui.show_hud_cash_delta(notice.remaining_cash, -fee);
                    }
                }
                self.active_respawn_notice = Some((notice, dur));
            }
        }
        if let Some(view) = snapshot.badass_rank_view.clone() {
            self.extracted_badass_rank_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_badass_rank_view(view);
            }
        }
        if let Some(view) = snapshot.mission_log_view.clone() {
            self.sanctuary_mission_log_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_mission_log_view(view);
            }
        }
        self.hud = snapshot.hud.clone();
        self.finished = snapshot.finished;
        self.shot = snapshot.shot;

        let prev_tab = self.active_status_tab;
        let status_actions = self
            .action_bridge
            .as_ref()
            .map(ActionBridge::take_status_menu_actions)
            .unwrap_or_default();
        if let Some(ui) = self.ui.as_mut() {
            if let Some(inv_view) = self.inventory_ui.as_deref() {
                sync_status_menu_views_with_mission(
                    ui,
                    &mut self.seeded_skill_level,
                    &self.map_name,
                    self.view,
                    self.hud.as_ref(),
                    inv_view,
                    self.sanctuary_mission_log_view.as_ref(),
                );
            }
            if !status_actions.is_empty() {
                apply_status_menu_actions(ui, &status_actions);
            }
            self.active_status_tab = ui.active_status_tab();
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
                if !self.active_status_tab.is_inventory() {
                    let _ = ui.set_inventory_hover(None, None);
                }
                let _ = ui.clear_non_inventory_hover();
                if self.active_status_tab == StatusMenuTab::Map {
                    sync_map_live_pose(ui, &self.map_name, self.view);
                }
            }
            self.publish_skill_modifiers_if_changed();
        } else {
            for action in &status_actions {
                if let StatusMenuAction::SetTab(tab) = *action {
                    self.active_status_tab = tab;
                }
            }
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
            }
        }
    }

    fn mouse_motion(&mut self, _dx: f64, _dy: f64) {}

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.size = Some(size);
        let view = self.view.ok_or("the simulation gave no view")?;
        let active_fov_deg = self
            .effective_fov_deg
            .filter(|f| f.is_finite())
            .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG));
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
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
        if let Some(updated_slots) = self.pending_loadout_sync.take()
            && let (Some(weapons), Some(builder), Some(format)) =
                (&mut self.weapons, &mut self.weapon_builder, self.format)
        {
            weapons.sync_slots(&updated_slots, device, queue, format, &mut **builder);
            if let Some(slot_idx) = self.pending_active_slot {
                weapons.set_active(slot_idx);
                if let Some(arms) = &mut self.arms {
                    arms.set_weapon_family(weapons.active_family());
                }
            }
        }
        let lighting = self.lighting;
        let feel_offset = self.feel_offset;
        let combat_viewmodel_pose = self.combat_viewmodel_pose;
        let has_3d_viewmodel = self.arms.is_some() || self.weapons.is_some();

        let wants_inv_3d = self.wants_inventory_3d_overlay();
        // Advance smooth 200 ms open / 140 ms close holographic tween + mouse-parallax sway.
        self.inv_presentation.step_with_tab(
            dt.as_secs_f32(),
            self.inventory_ui.as_deref(),
            wants_inv_3d,
            self.inventory_pointer.last_pos_stage(),
        );
        let is_first_open_frame = self.inventory_ui.is_some() && !self.recorded_first_open;
        if is_first_open_frame {
            self.measuring_first_open = true;
            self.first_open_encode_start = Some(Instant::now());
        } else {
            self.measuring_first_open = false;
        }

        // If the player opened Inventory before idle pre-warm finished, claim any ready off-thread results now.
        if self.inventory_ui.is_some()
            && let Some(format) = self.format
        {
            self.poll_ready_prewarm_receivers(device, queue, format);
        }

        // Zero-stall background pre-warm: run AT MOST ONE lightweight slice per closed idle frame once settled.
        if self.inventory_ui.is_none()
            && self.presented >= INVENTORY_PREWARM_START_FRAME
            && self.inventory_prewarm_enabled
            && !self.inventory_prewarm_done
            && !self.inv_presentation.is_closing_fade(false)
            && let Some(format) = self.format
        {
            self.step_inventory_prewarm_slice(device, queue, format, size);
        }

        if let Some((_, rem)) = self.active_respawn_notice.as_mut() {
            let dt_s = dt.as_secs_f32();
            if dt_s.is_finite() && dt_s > 0.0 {
                *rem -= dt_s;
            }
            if !rem.is_finite() || *rem <= 0.0 {
                self.active_respawn_notice = None;
            }
        }
        let in_respawn_cinematic = self.down_phase == DownPhase::Respawning
            || self.rerez_visual.is_some()
            || self.down_post_process.new_u_tunnel_alpha > 0.05;
        let backdrop = if self.inventory_ui.is_some() {
            self.inv_presentation
                .backdrop_for_tab(self.inventory_ui.as_deref(), wants_inv_3d)
        } else if self.front_end_menu.is_some() {
            // WD4: transparent TitleMenusClik composites directly over the live 3D Sanctuary/world scene.
            InventoryBackdropParams::disabled()
        } else if self.pause_menu.is_some() {
            pause_menu_backdrop()
        } else if self.vendor_ui.is_some() || self.fast_travel_menu.is_some() {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, wants_inv_3d)
        };
        let hide_viewmodel = self.hide_viewmodel_for_scope
            || self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || in_respawn_cinematic
            || matches!(self.down_phase, DownPhase::BleedingOut | DownPhase::Respawning);
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        renderer
            .post_process_mut()
            .set_down_post_process(self.down_post_process);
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
            renderer,
            &mut self.arms,
            &mut self.weapons,
            &mut self.vfx_renderer,
            &self.vfx_state,
            self.ambient_vfx.as_ref(),
            &mut self.pawns,
            &mut self.rerez_maya,
            &mut self.podium_maya,
            self.rerez_visual,
            self.menu_podium_avatar,
            self.cooked.as_deref(),
        )?;
        if wants_inv_3d
            && let Some(inv_view) = self.inventory_ui.as_deref()
            && let Some(format) = self.format
        {
            if inv_view.inspect_open {
                render_inspect_weapon_layer(
                    device,
                    queue,
                    encoder,
                    target,
                    format,
                    size,
                    inv_view,
                    &self.cooked,
                    &mut self.inventory_thumbs,
                    self.weapons.as_ref(),
                    self.weapon_builder.as_deref_mut(),
                    self.gear_builder.as_deref_mut(),
                );
            } else if !inv_view.compare_active && inv_view.pending_swap_label.is_none() {
                // Share ONE compiled `SkinnedSharedPipelines` with `InventoryThumbLayer` whenever available
                // (or create `InventoryThumbLayer` right before lazy Maya load when native StatusMenu is active)
                // so the skinned WGSL shader is never compiled twice on cold open.
                let shared_pipelines = if let Some(thumbs) = self.inventory_thumbs.as_ref() {
                    Some(thumbs.shared_skinned_pipelines())
                } else if self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_inventory) {
                    let thumbs = self.inventory_thumbs.get_or_insert_with(|| {
                        InventoryThumbLayer::new(device, format, self.cooked.clone())
                    });
                    Some(thumbs.shared_skinned_pipelines())
                } else {
                    None
                };
                let maya = self.inventory_maya.get_or_insert_with(|| {
                    InventoryMayaStage::new(self.cooked.clone(), format)
                        .with_config(self.maya_stage_config)
                });
                *maya.config_mut() = self.maya_stage_config;
                if !maya.is_initialized() {
                    maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
                }
                maya.encode_into_with_lighting(
                    device,
                    queue,
                    encoder,
                    target,
                    size.0,
                    size.1,
                    self.vfx_sim_time.as_secs_f32(),
                    true,
                    Some(&lighting),
                );
            }
        } else if (self.vendor_ui.is_some() || self.fast_travel_menu.is_some())
            && self.pause_menu.is_none()
            && let Some(format) = self.format
        {
            let shared_pipelines = self
                .inventory_thumbs
                .as_ref()
                .map(InventoryThumbLayer::shared_skinned_pipelines);
            let profile_cfg = profile_maya_stage_config();
            let maya = self.inventory_maya.get_or_insert_with(|| {
                InventoryMayaStage::new(self.cooked.clone(), format).with_config(profile_cfg)
            });
            *maya.config_mut() = profile_cfg;
            if !maya.is_initialized() {
                maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
            }
            maya.encode_into_with_lighting(
                device,
                queue,
                encoder,
                target,
                size.0,
                size.1,
                self.vfx_sim_time.as_secs_f32(),
                true,
                Some(&lighting),
            );
        }
        let mut hud_ui_rendered = false;
        let mut bl2_hud_ready = false;
        let mut bl2_inv_ready = false;
        let mut bl2_vendor_ready = false;
        let mut bl2_front_end_ready = false;
        let mut bl2_pause_ready = false;
        let mut bl2_fast_travel_ready = false;
        if let Some(ui) = &mut self.ui {
            if let Some(ref fe_state) = self.front_end_menu {
                bl2_front_end_ready =
                    ui.encode_front_end(device, queue, encoder, target, size, fe_state)?;
            } else if let Some(ref pause_state) = self.pause_menu {
                bl2_pause_ready =
                    ui.encode_pause(device, queue, encoder, target, size, pause_state)?;
            } else if let Some(ref ft_state) = self.fast_travel_menu {
                bl2_fast_travel_ready =
                    ui.encode_fast_travel(device, queue, encoder, target, size, ft_state)?;
            } else if let Some(ref vendor_view) = self.vendor_ui {
                let tab_override = self.vendor_thumb_payload.as_ref().and_then(|p| p.tab_override);
                ui.set_vendor_details(self.vendor_details.clone());
                if tab_override.is_some() && ui.bl2_vendor_driver().is_none() {
                    let _ = ui.render_vendor(device, queue, size, vendor_view);
                }
                ui.set_vendor_tab_override(tab_override);
                bl2_vendor_ready =
                    ui.encode_vendor(device, queue, encoder, target, size, vendor_view)?;
            } else if !in_respawn_cinematic {
                if self.inventory_ui.is_some() || self.inv_presentation.is_closing_fade(false) {
                    ui.set_inventory_presentation(
                        self.inv_presentation.sway_yaw_deg(),
                        self.inv_presentation.sway_pitch_deg(),
                        self.inv_presentation.transition_t(),
                    );
                }
                let bl2_state = ui
                    .has_bl2_hud()
                    .then(|| {
                        let mut st = build_bl2_hud_state_from_snapshot(
                            self.hud.as_ref(),
                            self.loadout_hud.as_ref(),
                            self.mission_tracker.as_ref(),
                            self.down_phase,
                            self.ffyl_remaining_ratio,
                            self.second_wind_active,
                            self.status_toast.as_deref(),
                            self.injured_tip.as_deref(),
                            self.interact_prompt.as_deref(),
                        );
                        if let Some((cur, max)) = self.grenade_counts {
                            st.grenades = cur.min(max);
                            st.grenades_max = max;
                        }
                        st
                    });
                if let Some(ui_snap) = ui.encode_with_bl2_ui(
                    device,
                    encoder,
                    target,
                    size,
                    dt.as_secs_f32(),
                    self.hud.as_ref(),
                    bl2_state.as_ref(),
                    self.inventory_ui.as_deref(),
                )? {
                    let ui_rendered = !ui_snap.movies.is_empty() && ui_snap.backend_wgpu;
                    hud_ui_rendered = ui_snap.backend_wgpu && ui.has_active_hud_movies();
                    bl2_hud_ready = hud_ui_rendered && ui.is_bl2_hud_ready();
                    bl2_inv_ready = ui_rendered
                        && (ui.is_bl2_inventory_ready() || ui.is_active_native_non_inventory_ready());
                    self.report.borrow_mut().ui = Some(ui_snap);
                }
                if self.inv_presentation.is_closing_fade(self.inventory_ui.is_some()) {
                    ui.encode_inventory_closing_fade(
                        encoder,
                        target,
                        size.0,
                        size.1,
                        self.inv_presentation.transition_t(),
                    );
                }
            }
        }
        if bl2_vendor_ready
            && self.vendor_ui.is_some()
            && let Some(format) = self.format
            && let Some(payload) = self.vendor_thumb_payload.as_ref()
            && let Some(v_layout) = self.ui.as_ref().and_then(WindowedUiLayer::vendor_visual_layout)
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
                &self.cooked,
                &mut self.inventory_thumbs,
                self.thumb_weapon_builder
                    .as_deref_mut()
                    .or_else(|| self.weapon_builder.as_deref_mut()),
                self.gear_builder.as_deref_mut(),
            );
        }
        if let Some(inv_view) = self.inventory_ui.as_deref() {
            if wants_inv_3d
                && bl2_inv_ready
                && !inv_view.inspect_open
                && let Some(format) = self.format
                && let Some(layout) = self.ui.as_ref().and_then(WindowedUiLayer::inventory_visual_layout)
            {
                let active_tilt = self.ui.as_ref().and_then(WindowedUiLayer::active_inventory_tilt);
                let thumbs = self
                    .inventory_thumbs
                    .get_or_insert_with(|| InventoryThumbLayer::new(device, format, self.cooked.clone()));
                prime_equipped_weapon_thumbs(device, queue, thumbs, inv_view, self.weapons.as_ref());
                let thumb_budget = if is_first_open_frame {
                    0
                } else {
                    DEFAULT_MAX_THUMBS_PER_FRAME
                };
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
                    thumb_budget,
                    self.thumb_weapon_builder
                        .as_deref_mut()
                        .or_else(|| self.weapon_builder.as_deref_mut()),
                    self.gear_builder.as_deref_mut(),
                );
            }
            self.last_inventory_open = true;
        } else if self.last_inventory_open {
            if let Some(thumbs) = &mut self.inventory_thumbs {
                thumbs.clear_base_mesh_cache();
            }
            if let Some(ui) = self.ui.as_mut() {
                ui.set_inventory_hover(None, None);
                let _ = ui.clear_non_inventory_hover();
            }
            self.inventory_pointer.reset();
            self.last_cursor_physical_pos = None;
            self.last_inventory_open = false;
        }
        if let Some(overlay) = &self.overlay {
            let rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
                if bl2_front_end_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_interact_prompt(
                        size.0,
                        size.1,
                        fe_state.page.header_title(),
                    )
                }
            } else if let Some(pause_state) = self.pause_menu.as_ref() {
                if bl2_pause_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_pause_menu_overlay(size.0, size.1, pause_state)
                }
            } else if self.fast_travel_menu.is_some() {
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
                    !hud_ui_rendered,
                    !bl2_hud_ready,
                    &vp,
                );
                if self.hide_hip_crosshair {
                    strip_center_hip_crosshair_rects(&mut r, size.0, size.1);
                }
                if !self.enemy_health_bars.is_empty() {
                    r.extend(crate::overlay::rects_enemy_health_bars(
                        size.0,
                        size.1,
                        &vp,
                        &self.enemy_health_bars,
                    ));
                }
                if !self.floating_damage.is_empty() {
                    r.extend(crate::overlay::rects_floating_damage_numbers(
                        size.0,
                        size.1,
                        &vp,
                        &self.floating_damage,
                    ));
                }
                if let Some(ref sub) = self.dialog_subtitle {
                    r.extend(crate::overlay::rects_dialog_subtitle(size.0, size.1, sub));
                }
                let mut wd3 = OverlayRenderer::new();
                if let Some(ref scope) = self.scope_overlay {
                    wd3.push_scope_overlay(size, scope);
                }
                if let Some(ref mm) = self.minimap {
                    wd3.push_minimap(size, mm);
                }
                if let Some(ref hm) = self.hitmarker {
                    wd3.push_hitmarker(size, hm);
                }
                if !self.directional_damage.is_empty() {
                    wd3.push_directional_damage(size, &self.directional_damage);
                }
                if !self.xp_popups.is_empty() || self.level_up_banner.is_some() {
                    wd3.push_xp_and_level_up(size, &self.xp_popups, self.level_up_banner.as_ref());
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
                    && let Some((notice, _)) = self.active_respawn_notice.as_ref()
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
            if !rects.is_empty() {
                overlay.encode(queue, encoder, target, size, &rects);
            }
        }
        Ok(())
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        let now = Instant::now();
        self.presented += 1;
        {
            let mut report = self.report.borrow_mut();
            let interval = self.last_present.map(|last| now.duration_since(last));
            if let Some(iv) = interval {
                report.draw.intervals.push(iv);
            }
            if self.measuring_first_open && !self.recorded_first_open {
                let open_dur = interval.unwrap_or_else(|| {
                    self.first_open_encode_start
                        .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
                });
                report.first_inventory_open_ms = Some(open_dur.as_secs_f64() * 1000.0);
                self.recorded_first_open = true;
                self.measuring_first_open = false;
            } else if self.inventory_ui.is_some()
                && let Some(iv) = interval
            {
                report.inventory_open_intervals.push(iv);
            }
            report.draw.size = self.size;
        }
        self.last_present = Some(now);
        match self.start_shot.take() {
            Some((frame, path)) if start_shot_due(frame, self.presented, self.finished) => {
                let shot = self.shoot(device, queue, &path);
                self.report.borrow_mut().start_shot = Some(shot);
            }
            other => self.start_shot = other,
        }
        if self.finished
            && let Some(path) = self.end_shot.take()
        {
            let shot = self.shoot(device, queue, &path);
            self.report.borrow_mut().end_shot = Some(shot);
        }
        Ok(())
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
        assert_eq!(holo.emissive_color, [0.06, 0.38, 0.58]);
        assert!((holo.rim_strength - 0.85).abs() < 1e-6);

        let natural = maya_renderer_style(false);
        assert_eq!(natural.emissive_color, [0.0, 0.0, 0.0]);
        assert!((natural.rim_strength - 0.22).abs() < 1e-6);
        assert!((natural.ink_strength - 0.72).abs() < 1e-6);
        assert!((natural.specular_intensity - 0.18).abs() < 1e-6);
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
