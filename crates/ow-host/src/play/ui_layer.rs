//! Owner: lane H-PLAY-SYNC. Headless and windowed Ruffle UI layers bridging [`crate::ui::RuffleMoviePlayer`],
//! [`crate::ui::UiCompositor`], and [`ow_ui::movie`] into `PlayWorld` and `PlayDrawer`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Host integration over the clean-room GFx bridge contract
//! (`docs/verification/NATIVE_GFX_BRIDGE.md`); HUD variable names pushed by [`sync_hud_variables`] are
//! host stand-ins (**UNVERIFIED** in the running game).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use ow_assets::mission_log::MissionLogBundle;
use ow_assets::skill_tree::{SkillTreeBundle, VaultHunterId};
use ow_assets::swf_movie::{
    FastTravelSwfBundle, HudSwfBundle, PauseMenuSwfBundle, ScopeSwfBundle, StatusMenuSwfBundle,
    VendingMachineSwfBundle,
};
use ow_assets::tactical_map::TacticalMapBundle;
use ow_core::num::{atan2_f64, sqrt_f64};
use ow_core::{DetMap, ParityMode};
use ow_ui::movie::{
    AsValue, MovieCallback, MovieDescriptor, MovieError, MovieHandle, MoviePlayer, MovieService,
    Pack, install_movie_service,
};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use crate::char_select_movie::QuickChangeTab;
use crate::challenges_movie::{
    Bl2ChallengesDriver, CHALLENGES_PREWARM_FRAMES, ChallengesHitTarget,
};
use crate::down::DownPhase;
use crate::executor::block_on;
use crate::fast_travel_movie::{
    Bl2FastTravelMovieDriver, FAST_TRAVEL_STAGE_HEIGHT, FAST_TRAVEL_STAGE_WIDTH, FastTravelAction,
    FastTravelClickTarget, FastTravelMenuState,
};
use crate::frame::Mat4;
use crate::hud_movie::{
    Bl2HudDriver, Bl2HudSkillClassOverlay, Bl2HudState, EchoCallerHudState, EnemyBarHealthKind,
    EnemyBarThreatKind, GroundLootCardSnapshot, GroundLootStatRow, HUD_MAX_XP_POPUPS,
    HUD_PREWARM_FRAMES, HUD_STAGE_CX, HUD_STAGE_CY, HUD_STAGE_HEIGHT, HUD_STAGE_WIDTH,
    HUD_WAYPOINT_MIN_DISTANCE_M, HUD_WAYPOINT_SCALE_MAX, HUD_WAYPOINT_SCALE_MIN,
    HudBootupHudState, HudGroundLootCardView, HudLootCompareArrow, HudMinimapMetadata,
    HudReloadPromptStrings, HudVaultHunterIcon, MissionFanfareHudState, MissionFanfareKind,
    MissionTrackerState, UsePromptState, WorldDiscoveryHudState, WorldWaypointHudState,
    bar_frame_down, enemy_bar_frame_down, xp_frame,
};
use crate::inventory::{InventoryAmmoView, InventoryOverlayView, InventoryPanelFocus};
use crate::inventory_movie::{
    BadassRankTabView, Bl2InventoryDriver, INVENTORY_PREWARM_FRAMES, InventoryVisualLayout,
    MapTabView, MayaSkillTreeState, MissionLogTabView, STATUS_MENU_STAGE_HEIGHT,
    STATUS_MENU_STAGE_WIDTH, StatusMenuTab, StatusMenuTabState, status_tabs,
};
use crate::loadout::WeaponFamily;
use crate::map_movie::{Bl2MapDriver, MAP_PREWARM_FRAMES, MapHitTarget, MapMovieMetadata};
use crate::missions_movie::{
    Bl2MissionsDriver, MISSION_DESC_SCROLL_STEP, MISSIONS_PREWARM_FRAMES, MissionsHitTarget,
};
use crate::overlay::{Bl2ScopeMovieDriver, Rect, ScopeOverlayState};
use crate::pause_movie::{
    Bl2OptionsMovieDriver, Bl2PauseMovieDriver, DEFAULT_HEADER_SPLIT_Y_RATIO, FrontEndMenuAction,
    FrontEndMenuState, FrontEndPage, OptionsMenuAction, OptionsMenuState, PAUSE_STAGE_HEIGHT,
    PAUSE_STAGE_WIDTH, PauseMenuState, VaultHunterClass, prepare_options_swf_bundle,
};
use crate::sim::{HudSnapshot, LoadoutHudView, MovieStatus, Snapshot, UiSnapshot};
use crate::skills_movie::{
    Bl2SkillsDriver, SKILLS_PREWARM_FRAMES, SkillsHitTarget, SkillsMovieMetadata,
};
use crate::titlecard_textures::TitleCardTextureRenderer;
use crate::ui::{
    CachedLayerRef, DEFAULT_VIEWPORT_SIZE, Hud3dWarp, Menu3dTilt, RuffleMoviePlayer, UiCompositor,
    UiScaleMode, recommended_ui_render_size, rewrite_swf_stage_rect,
};
use crate::vendor_movie::{
    Bl2VendorMovieDriver, VENDOR_STAGE_HEIGHT, VENDOR_STAGE_WIDTH, VendorClickAction,
    VendorMovieDetails, VendorMovieTab, VendorVisualLayout,
};
use crate::vendors::VendorOverlayView;

/// Legacy 60 Hz reference step interval (`1 / 60 s`); gameplay BL2 HUD rendering now uses
/// dirty-cached two-tier pacing ([`HUD_ACTIVE_REFRESH_INTERVAL_SEC`] /
/// [`HUD_IDLE_REFRESH_INTERVAL_SEC`]; **UNVERIFIED** host cadence).
pub const HUD_STEP_INTERVAL_SECS: f32 = 1.0 / 60.0;

/// Active continuous-motion refresh cap for Borderlands 2's Scaleform `UI_HUD.HUD` movie
/// (`1 / 30 s` = 30 Hz, matching `UI_HUD.HUD`'s authored 30 fps timeline; **UNVERIFIED** host
/// frame-pacing stand-in). High-priority discrete changes (health, shield, ammo, reload,
/// Phaselock, hit arrows, prompts, FFYL) still refresh immediately on that exact frame.
pub const HUD_ACTIVE_REFRESH_INTERVAL_SEC: f32 = 1.0 / 30.0;

/// Idle refresh policy for Borderlands 2's Scaleform `UI_HUD.HUD` movie when the pushed
/// [`Bl2HudState`] is unchanged, viewport size is unchanged, and no transient HUD animation is
/// active (`f32::INFINITY` = strictly event-driven with `0` idle Ruffle rasterizations/sec;
/// **UNVERIFIED** host frame-pacing stand-in). Intermediate frames reuse the already-rendered
/// cached `wgpu::Texture` directly via `UiCompositor`.
pub const HUD_IDLE_REFRESH_INTERVAL_SEC: f32 = f32::INFINITY;

/// Upper bound on accumulated `dt` passed into a single Ruffle HUD advance after a frame stall.
const MAX_HUD_ADVANCE_DT_SECS: f32 = 0.25;

/// Smooth 60 Hz slide-in/out tween window (seconds) for `p1.outerequip` whenever the aimed
/// `ground_loot_card` appears, disappears, or changes item identity (**UNVERIFIED** host calibration).
pub const GROUND_LOOT_TWEEN_DURATION_SEC: f32 = 0.35;

/// Normalized horizontal split fraction separating `TitleMenusClik`'s tilted left column
/// (`menu.inner.menuHeader` + `menu.inner.list`, observed `x <= 456` on `1280x720`) from its flat
/// right-hand overlays (`menu.inner.playerList` at `x >= 876` and right-aligned
/// `menu.inner.tooltips` at `x >= 896`, confirmed `_yrotation = 0.0` in live BL2
/// `exact_frontend_after.json` / `docs/verification/WAVE_DE_REALGAME_PARITY.md`).
///
/// Host split-composition calibration (lane POLISH-UI, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED**).
pub const TITLE_MENU_TILT_SPLIT_X_RATIO: f32 = 0.45;

/// Default normalized vertical split separating `menu.inner.menuHeader` (`4.0°`, live-confirmed in
/// `docs/verification/WAVE_DE_REALGAME_PARITY.md`) from `menu.inner.list` (`15.0°`) on the left
/// column of `TitleMenusClik` (`UNVERIFIED` host split calibration).
pub const TITLE_MENU_HEADER_SPLIT_Y_RATIO: f32 = DEFAULT_HEADER_SPLIT_Y_RATIO;

/// Computes the non-overlapping `(left_tilted, right_flat)` target-pixel scissor rectangles
/// `[x, y, width, height]` partitioning `(0..size.0, 0..size.1)` at
/// [`TITLE_MENU_TILT_SPLIT_X_RATIO`] (`576` px on `1280x720`).
///
/// Both regions partition `[0, size.0)` with zero overlap and zero seam (lane POLISH-UI,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host split calibration).
pub fn title_menu_split_scissor_rects(size: (u32, u32)) -> ([u32; 4], [u32; 4]) {
    let (w, h) = size;
    if w == 0 || h == 0 {
        return ([0, 0, 0, 0], [0, 0, 0, 0]);
    }
    let split_x = ((w as f32) * TITLE_MENU_TILT_SPLIT_X_RATIO).round() as u32;
    let split_x = split_x.min(w);
    ([0, 0, split_x, h], [split_x, 0, w.saturating_sub(split_x), h])
}

/// Computes the 3 non-overlapping target-pixel scissor rectangles
/// `(left_header_4deg, left_list_15deg, right_flat)` partitioning `(0..size.0, 0..size.1)` with
/// zero overlap and zero seam:
/// - `left_header_4deg`: `[0, 0, split_x, split_y]` (`menu.inner.menuHeader` at `4.0°`)
/// - `left_list_15deg`: `[0, split_y, split_x, h - split_y]` (`menu.inner.list` + MOTD at `15.0°`)
/// - `right_flat`: `[split_x, 0, w - split_x, h]` (`playerList` + `tooltips` flat at `0.0°`)
///
/// Non-finite or out-of-range `header_y_ratio` clamps cleanly into `[0.06, 0.25]`.
pub fn title_menu_split_scissor_rects_3band(
    size: (u32, u32),
    header_y_ratio: f32,
) -> ([u32; 4], [u32; 4], [u32; 4]) {
    let (w, h) = size;
    if w == 0 || h == 0 {
        return ([0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]);
    }
    let split_x = (((w as f32) * TITLE_MENU_TILT_SPLIT_X_RATIO).round() as u32).min(w);
    let clamped_y = if header_y_ratio.is_finite() {
        header_y_ratio.clamp(0.06, 0.25)
    } else {
        TITLE_MENU_HEADER_SPLIT_Y_RATIO
    };
    let split_y = (((h as f32) * clamped_y).round() as u32).min(h);
    (
        [0, 0, split_x, split_y],
        [0, split_y, split_x, h.saturating_sub(split_y)],
        [split_x, 0, w.saturating_sub(split_x), h],
    )
}

/// Axis-aligned pixel rectangle `[x, y, width, height]` for host front-end layout geometry
/// (**UNVERIFIED** host UI layout calibration).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiLayoutRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl UiLayoutRect {
    pub const ZERO: Self = Self {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Returns `true` iff both rectangles have positive area and strictly share interior pixels.
    pub const fn intersects(self, other: Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// Non-overlapping front-end bottom-left vertical layout bands (`header -> menu_list -> motd ->
/// logo -> footer`) plus the flat right-column `tooltips` band (**UNVERIFIED** host UI layout
/// calibration; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontEndColumnLayout {
    pub header: UiLayoutRect,
    pub menu_list: UiLayoutRect,
    pub motd: UiLayoutRect,
    pub logo: UiLayoutRect,
    pub footer: UiLayoutRect,
    pub tooltips: UiLayoutRect,
}

/// Computes explicit non-overlapping vertical layout bands for the front-end bottom-left column
/// (`menu_list -> motd -> logo -> footer`) and right-aligned `tooltips` band so that
/// `a.bottom() <= b.y` holds strictly across `1280x720`, `1920x1080`, `2560x1440`, and
/// `3840x2160` (**UNVERIFIED** host UI layout constants).
pub fn front_end_column_layout(size: (u32, u32), header_y_ratio: f32) -> FrontEndColumnLayout {
    let (w, h) = size;
    if w == 0 || h == 0 {
        return FrontEndColumnLayout {
            header: UiLayoutRect::ZERO,
            menu_list: UiLayoutRect::ZERO,
            motd: UiLayoutRect::ZERO,
            logo: UiLayoutRect::ZERO,
            footer: UiLayoutRect::ZERO,
            tooltips: UiLayoutRect::ZERO,
        };
    }

    let (hdr_raw, _, right_raw) = title_menu_split_scissor_rects_3band(size, header_y_ratio);
    let split_x = hdr_raw[2];
    let split_y = hdr_raw[3];
    let right_x = right_raw[0];
    let right_w = right_raw[2];

    // Horizontal inner margin for content bands inside the left 45% / right 55% columns.
    let margin_x = ((w as f32) * 0.03).round() as u32;
    let left_x = margin_x.min(split_x);
    let left_w = split_x.saturating_sub(left_x.saturating_mul(2));

    // Vertical gap between adjacent bottom-left bands (1% of viewport height, >= 1 px).
    let gap_y = (((h as f32) * 0.01).round() as u32).max(1);
    let total_gaps = gap_y.saturating_mul(5); // header->list, list->motd, motd->logo, logo->footer, footer->bottom
    let rem_h = h.saturating_sub(split_y);
    let usable_h = rem_h.saturating_sub(total_gaps);

    // Proportional heights inside the left column below the header (`UNVERIFIED` host layout):
    //   menu_list: 52%, motd: 22%, logo: 16%, footer: remainder (~10%).
    let list_h = ((usable_h as f32) * 0.52).floor() as u32;
    let motd_h = ((usable_h as f32) * 0.22).floor() as u32;
    let logo_h = ((usable_h as f32) * 0.16).floor() as u32;
    let footer_h = usable_h.saturating_sub(list_h.saturating_add(motd_h).saturating_add(logo_h));

    let list_y = split_y.saturating_add(gap_y);
    let motd_y = list_y.saturating_add(list_h).saturating_add(gap_y);
    let logo_y = motd_y.saturating_add(motd_h).saturating_add(gap_y);
    let footer_y = logo_y.saturating_add(logo_h).saturating_add(gap_y);

    let tip_x = right_x.saturating_add(margin_x.min(right_w));
    let tip_w = right_w.saturating_sub(margin_x.min(right_w).saturating_mul(2));

    FrontEndColumnLayout {
        header: UiLayoutRect {
            x: hdr_raw[0],
            y: hdr_raw[1],
            width: hdr_raw[2],
            height: hdr_raw[3],
        },
        menu_list: UiLayoutRect {
            x: left_x,
            y: list_y,
            width: left_w,
            height: list_h,
        },
        motd: UiLayoutRect {
            x: left_x,
            y: motd_y,
            width: left_w,
            height: motd_h,
        },
        logo: UiLayoutRect {
            x: left_x,
            y: logo_y,
            width: left_w,
            height: logo_h,
        },
        footer: UiLayoutRect {
            x: left_x,
            y: footer_y,
            width: left_w,
            height: footer_h,
        },
        tooltips: UiLayoutRect {
            x: tip_x,
            y: footer_y,
            width: tip_w,
            height: footer_h,
        },
    }
}

/// Reads an SWF / Scaleform GFX file from disk into a [`MovieDescriptor`] (used by `--ui-swf`).
pub fn load_movie_descriptor(path: &Path) -> Result<MovieDescriptor, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("reading UI SWF {}: {e}", path.display()))?;
    let label = path.to_string_lossy().into_owned();
    let desc = MovieDescriptor::new(label, bytes);
    desc.validate().map_err(|e| format!("invalid UI SWF {}: {e}", path.display()))?;
    Ok(desc)
}

/// Registers `ow_ui::movie::Pack` and installs a headless [`RuffleMoviePlayer`] as the VM's [`MovieService`]
/// in `ParityMode::Off`. Under `ParityMode::Reference`, performs zero mutations and returns `Ok(None)`.
pub fn install_headless_movie_service(
    vm: &mut Vm,
) -> Result<Option<Rc<RefCell<MovieService>>>, VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(None);
    }
    Pack.register(vm)?;
    install_movie_service(vm, Box::new(RuffleMoviePlayer::new_headless()))
}

fn down_phase_label(phase: DownPhase) -> &'static str {
    match phase {
        DownPhase::Alive => "Alive",
        DownPhase::Downed => "Downed",
        DownPhase::BleedingOut => "BleedingOut",
        DownPhase::Respawning => "Respawning",
    }
}

/// Builds a [`Bl2HudState`] from optional [`HudSnapshot`], [`LoadoutHudView`], and the interactive
/// Sanctuary slice / host down-state / in-world interaction prompt fields carried on [`Snapshot`]
/// (lanes SL3, Wave 2 & PP4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
#[allow(clippy::too_many_arguments)]
pub fn build_bl2_hud_state_from_snapshot(
    hud: Option<&HudSnapshot>,
    loadout: Option<&LoadoutHudView>,
    mission_tracker: Option<&MissionTrackerState>,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
    status_toast: Option<&str>,
    injured_tip: Option<&str>,
    interact_prompt: Option<&str>,
) -> Bl2HudState {
    let mut state = Bl2HudState::from_play_snapshots(hud, loadout);
    // `interact_prompt` is authoritative (already folds `hud.target_prompt` when alive/unobstructed
    // and is `None` while downed, flying, or in modal overlays), so always sync `p1.tools` directly.
    state.set_interact_prompt_text(interact_prompt);
    if let Some(tracker) = mission_tracker {
        state.mission_tracker = Some(tracker.clone());
    }
    if down_phase != DownPhase::Alive || hud.is_none() {
        state.down_phase = down_phase;
    }
    if let Some(ratio) = ffyl_remaining_ratio.filter(|r| r.is_finite()) {
        let clamped = ratio.clamp(0.0, 1.0);
        state.ffyl_remaining_ratio = Some(clamped);
        state.bleedout_remaining = clamped;
    } else if state.down_phase == DownPhase::Alive {
        state.ffyl_remaining_ratio = None;
    }
    if matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut) && state.injured_title.is_none() {
        // Populate `p1.dying1.fight` explicitly so Scaleform `HUDMovie` does not display
        // its author-time placeholder text on frame `"fight"` (UNVERIFIED host stand-in).
        state.injured_title = Some("FIGHT FOR YOUR LIFE!".to_string());
    }
    if let Some(tip) = injured_tip.map(str::trim).filter(|s| !s.is_empty()) {
        state.injured_tip = Some(tip.to_string());
    }
    state.second_wind_active = second_wind_active;
    if (second_wind_active || state.second_wind_count > 0) && state.second_wind_text.is_none() {
        state.second_wind_text = Some("SECOND WIND!".to_string());
    }
    state.status_toast = status_toast
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    state
}

/// Applies live [`crate::weapon::ReticleFeedbackState`] (from `gun.reticle_feedback_with_ads(&ads_state)`)
/// onto `state` via [`Bl2HudState::apply_reticle_feedback`] so standard spread bloom and Hyperion
/// reverse-bloom tightening drive the live HUD crosshair (Wave 13C live wire; **UNVERIFIED**).
pub fn apply_live_reticle_feedback_to_hud_state(
    state: &mut Bl2HudState,
    feedback: Option<&crate::weapon::ReticleFeedbackState>,
) {
    if let Some(fb) = feedback {
        state.apply_reticle_feedback(fb);
    }
}

/// Builds a [`Bl2HudState`] from play snapshots and applies live weapon reticle feedback
/// (`gun.reticle_feedback_with_ads(&ads_state)`) via [`Bl2HudState::apply_reticle_feedback`]
/// (Wave 13C live wire; **UNVERIFIED** host stand-in).
#[allow(clippy::too_many_arguments)]
pub fn build_bl2_hud_state_from_snapshot_with_reticle(
    hud: Option<&HudSnapshot>,
    loadout: Option<&LoadoutHudView>,
    mission_tracker: Option<&MissionTrackerState>,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
    status_toast: Option<&str>,
    injured_tip: Option<&str>,
    interact_prompt: Option<&str>,
    reticle_feedback: Option<&crate::weapon::ReticleFeedbackState>,
) -> Bl2HudState {
    let mut state = build_bl2_hud_state_from_snapshot(
        hud,
        loadout,
        mission_tracker,
        down_phase,
        ffyl_remaining_ratio,
        second_wind_active,
        status_toast,
        injured_tip,
        interact_prompt,
    );
    apply_live_reticle_feedback_to_hud_state(&mut state, reticle_feedback);
    state
}

/// Safe screen margin (stage px on `1280x720`) used when clamping off-screen 3D world-space
/// mission waypoints onto `UI_HUD/HUD.swf`'s `"objective clip"` edge arrows (**UNVERIFIED**).
pub const HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX: f32 = 48.0;

/// Vertical delta threshold (UE3 uu) above/below the camera eye that activates `"objective clip"`'s
/// `above` / `below` elevation chevrons (**UNVERIFIED** host calibration matching `overlay.rs`).
pub const HUD_WAYPOINT_ELEVATION_THRESHOLD_UU: f32 = 180.0;

/// UE3 world units per meter used for waypoint distance attenuation and the `< 3 m` hide gate
/// (**UNVERIFIED** host calibration).
const HUD_WAYPOINT_UU_PER_METER: f32 = 100.0;

/// Near and far distance bounds (meters) over which `"objective clip"` scales linearly from
/// `CompassIconScaleMax` (`0.70`) down to `CompassIconScaleMin` (`0.35`; **UNVERIFIED** live).
const HUD_WAYPOINT_SCALE_NEAR_M: f32 = 10.0;
const HUD_WAYPOINT_SCALE_FAR_M: f32 = 100.0;

/// Projects a 3D world-space mission waypoint (`world_pos_uu` in UE3 uu) through the active camera
/// `view_proj` matrix into `UI_HUD/HUD.swf`'s `1280x720` stage coordinates for `"objective clip"`
/// (`_root.WorldSpaceClip.SubPanel.ow_obj0`; lane L7-4, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** live in-game).
///
/// Returns `None` when any coordinate or matrix element is non-finite, or when the target is closer
/// than [`HUD_WAYPOINT_MIN_DISTANCE_M`] (`3.0 m`) so close-up interaction prompts stay unobstructed.
pub fn project_world_waypoint_to_hud(
    world_pos_uu: [f32; 3],
    camera_eye_uu: [f32; 3],
    view_proj: &Mat4,
    is_optional: bool,
) -> Option<WorldWaypointHudState> {
    if !world_pos_uu.iter().all(|v| v.is_finite())
        || !camera_eye_uu.iter().all(|v| v.is_finite())
        || !view_proj.is_finite()
    {
        return None;
    }

    let dx_w = f64::from(world_pos_uu[0]) - f64::from(camera_eye_uu[0]);
    let dy_w = f64::from(world_pos_uu[1]) - f64::from(camera_eye_uu[1]);
    let dz_w = f64::from(world_pos_uu[2]) - f64::from(camera_eye_uu[2]);
    let dist_uu = sqrt_f64(dx_w * dx_w + dy_w * dy_w + dz_w * dz_w) as f32;
    if !dist_uu.is_finite() {
        return None;
    }
    let dist_m = dist_uu / HUD_WAYPOINT_UU_PER_METER;
    if dist_m < HUD_WAYPOINT_MIN_DISTANCE_M {
        return None;
    }

    let elevation_sign = if dz_w > f64::from(HUD_WAYPOINT_ELEVATION_THRESHOLD_UU) {
        1
    } else if dz_w < -f64::from(HUD_WAYPOINT_ELEVATION_THRESHOLD_UU) {
        -1
    } else {
        0
    };

    let t_scale = ((dist_m - HUD_WAYPOINT_SCALE_NEAR_M)
        / (HUD_WAYPOINT_SCALE_FAR_M - HUD_WAYPOINT_SCALE_NEAR_M))
        .clamp(0.0, 1.0);
    let scale = (HUD_WAYPOINT_SCALE_MAX + (HUD_WAYPOINT_SCALE_MIN - HUD_WAYPOINT_SCALE_MAX) * t_scale)
        .clamp(HUD_WAYPOINT_SCALE_MIN, HUD_WAYPOINT_SCALE_MAX);

    let clip = view_proj.apply([world_pos_uu[0], world_pos_uu[1], world_pos_uu[2], 1.0]);
    if !clip.iter().all(|v| v.is_finite()) {
        return None;
    }

    let stage_w = HUD_STAGE_WIDTH as f32;
    let stage_h = HUD_STAGE_HEIGHT as f32;
    let cx = HUD_STAGE_CX as f32;
    let cy = HUD_STAGE_CY as f32;
    let min_x = HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX;
    let max_x = stage_w - HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX;
    let min_y = HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX;
    let max_y = stage_h - HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX;

    let cw = clip[3];
    if cw > 1.0e-4 {
        let nx = clip[0] / cw;
        let ny = clip[1] / cw;
        if nx.is_finite() && ny.is_finite() {
            let raw_x = (nx + 1.0) * 0.5 * stage_w;
            let raw_y = (1.0 - ny) * 0.5 * stage_h;
            if raw_x >= min_x && raw_x <= max_x && raw_y >= min_y && raw_y <= max_y {
                return Some(WorldWaypointHudState {
                    screen_x: raw_x,
                    screen_y: raw_y,
                    on_screen: true,
                    edge_angle_deg: 0.0,
                    elevation_sign,
                    is_optional,
                    scale,
                });
            }
        }
    }

    // Off-screen or behind camera (`cw <= 0`): compute screen-space ray from stage center toward
    // the target direction and clamp to the safe edge box with `edgeArrow._rotation` pointing out.
    let (dir_x, dir_y) = if cw > 1.0e-4 {
        let nx = clip[0] / cw;
        let ny = clip[1] / cw;
        (nx * cx, -ny * cy)
    } else {
        // Behind or on the camera near plane: clip.x is proportional to +right and clip.y to +up,
        // so screen-space direction (+right, +down) is `(clip[0] * cx, -clip[1] * cy)`.
        (clip[0] * cx, -clip[1] * cy)
    };
    let len = sqrt_f64(f64::from(dir_x) * f64::from(dir_x) + f64::from(dir_y) * f64::from(dir_y))
        as f32;
    let (ux, uy) = if len.is_finite() && len > 1.0e-4 {
        (dir_x / len, dir_y / len)
    } else {
        // Directly behind camera center: dock to bottom-center edge pointing down.
        (0.0, 1.0)
    };

    let half_w = (max_x - min_x) * 0.5;
    let half_h = (max_y - min_y) * 0.5;
    let tx = if ux.abs() > 1.0e-5 {
        half_w / ux.abs()
    } else {
        f32::INFINITY
    };
    let ty = if uy.abs() > 1.0e-5 {
        half_h / uy.abs()
    } else {
        f32::INFINITY
    };
    let t_edge = tx.min(ty);
    let clamped_x = if t_edge.is_finite() {
        (cx + ux * t_edge).clamp(min_x, max_x)
    } else {
        cx
    };
    let clamped_y = if t_edge.is_finite() {
        (cy + uy * t_edge).clamp(min_y, max_y)
    } else {
        max_y
    };
    let edge_angle_deg = atan2_f64(f64::from(uy), f64::from(ux)).to_degrees() as f32;

    Some(WorldWaypointHudState {
        screen_x: clamped_x,
        screen_y: clamped_y,
        on_screen: false,
        edge_angle_deg,
        elevation_sign,
        is_optional,
        scale,
    })
}

/// Projects the active mission objective waypoint from `snapshot` (via
/// [`super::snapshot_waypoint_world_uu`]) through `view_proj` (or the snapshot's active camera
/// pose/FOV via [`super::view_projection_fov_render`] when `view_proj` is `None`) into a native
/// Scaleform [`WorldWaypointHudState`].
///
/// Returns `None` while pre-ECHO (`!snapshot.hud_booted`), during boss intro cards or menus, when
/// no active objective waypoint exists, or when the target is closer than `3.0 m`.
pub fn project_snapshot_waypoint_to_hud(
    snapshot: &Snapshot,
    view_proj: Option<&Mat4>,
) -> Option<WorldWaypointHudState> {
    if !snapshot.hud_booted
        || snapshot.boss_intro_card.is_some()
        || snapshot.pause_menu.is_some()
        || snapshot.front_end_menu.is_some()
        || snapshot.vendor_ui.is_some()
        || snapshot.inventory_ui.is_some()
    {
        return None;
    }
    let world_pos = super::snapshot_waypoint_world_uu(snapshot)?;
    let view = snapshot.view.as_ref()?;
    let owned_vp = if view_proj.is_none() {
        let (w, h) = if snapshot.viewport.0 > 0 && snapshot.viewport.1 > 0 {
            snapshot.viewport
        } else {
            DEFAULT_VIEWPORT_SIZE
        };
        let fov_deg = snapshot
            .effective_fov_deg
            .filter(|f| f.is_finite())
            .map(f64::from)
            .unwrap_or(super::PLAY_DEFAULT_FOV_DEG);
        Some(super::view_projection_fov_render(
            view,
            w,
            h,
            super::NEAR,
            fov_deg,
        )?)
    } else {
        None
    };
    let vp = view_proj.or(owned_vp.as_ref())?;
    let is_optional = snapshot.mission_tracker.as_ref().is_some_and(|t| {
        !t.turn_in && !t.lines.is_empty() && t.lines.iter().filter(|l| !l.complete).all(|l| l.optional)
    });
    project_world_waypoint_to_hud(world_pos, view.eye, vp, is_optional)
}

/// Convenience wrapper folding a full [`Snapshot`] into [`Bl2HudState`] for `Bl2HudDriver`
/// (lanes SL3, Wave 2, PP4, WD-INT & L7-4; **UNVERIFIED** host stand-in).
pub fn bl2_hud_state_from_sim_snapshot(snapshot: &Snapshot) -> Bl2HudState {
    let mut state = build_bl2_hud_state_from_snapshot(
        snapshot.hud.as_ref(),
        snapshot.loadout_hud.as_ref(),
        snapshot.mission_tracker.as_ref(),
        snapshot.down_phase,
        snapshot.ffyl_remaining_ratio,
        snapshot.second_wind_active,
        snapshot.status_toast.as_deref(),
        snapshot.injured_tip.as_deref(),
        snapshot.interact_prompt.as_deref(),
    );
    if let Some((cur, max)) = snapshot.grenade_counts {
        state.grenades = cur.min(max);
        state.grenades_max = max;
    }
    // Forward early-campaign native HUD beats (lane STORY-C3 & L5-G5, AI-assisted
    // (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
    state.world_discovery = snapshot.world_discovery.clone();
    state.echo_caller = snapshot.echo_caller.clone();
    state.mission_fanfare = snapshot.mission_fanfare.clone();
    state.hud_bootup = snapshot.hud_bootup;
    state.hud_booted = snapshot.hud_booted;
    state.level_up_count = snapshot.level_up_count;
    // Defensively keep Level 1 / pre-ECHO / live `exp_level` campaign snapshots at empty XP bar
    // (`0.0`, frame 1) instead of leaking `PLAY_FALLBACK_XP_FRACTION` (`0.35`; **UNVERIFIED**).
    if state.level <= 1
        || !snapshot.hud_booted
        || snapshot.hud.as_ref().is_some_and(|h| h.exp_level.is_some())
    {
        state.xp_fraction = 0.0;
    }
    if let Some(ref sub) = snapshot.dialog_subtitle {
        state.dialog_subtitle = Some((sub.speaker.clone(), sub.line.clone()));
        if sub.remaining_sec.is_finite() && sub.remaining_sec > 0.0 {
            state.dialog_subtitle_duration_sec = Some(sub.remaining_sec);
        }
    }
    state.world_waypoint = project_snapshot_waypoint_to_hud(snapshot, None);
    state.xp_popups = snapshot
        .xp_popups
        .iter()
        .filter(|p| {
            p.xp_amount > 0
                && p.age_s.is_finite()
                && p.max_age_s.is_finite()
                && p.max_age_s > 0.0
                && p.age_s >= 0.0
                && p.age_s <= p.max_age_s
        })
        .take(HUD_MAX_XP_POPUPS)
        .map(|p| (p.xp_amount, (p.age_s / p.max_age_s).clamp(0.0, 1.0)))
        .collect();
    state
}

/// Pushes host stand-in gameplay HUD variables into `movie` on `player` (**UNVERIFIED** in the running game).
/// Non-finite floats are skipped cleanly so ActionScript never receives NaN/Inf.
pub fn sync_hud_variables(
    player: &mut RuffleMoviePlayer,
    movie: MovieHandle,
    hud: &HudSnapshot,
) -> Result<(), MovieError> {
    if !player.is_loaded(movie) {
        return Err(MovieError::InvalidMovie(movie));
    }
    let mut set_opt_f32 = |path: &str, val: Option<f32>| -> Result<(), MovieError> {
        let as_val = match val {
            Some(v) if v.is_finite() => AsValue::Number(f64::from(v)),
            _ => AsValue::Null,
        };
        player.set_variable(movie, path, as_val)
    };
    set_opt_f32("ow_hud.health", hud.health)?;
    set_opt_f32("ow_hud.max_health", hud.max_health)?;
    set_opt_f32("ow_hud.shield", hud.shield)?;
    set_opt_f32("ow_hud.max_shield", hud.max_shield)?;

    let mut set_opt_i32 = |path: &str, val: Option<i32>| -> Result<(), MovieError> {
        let as_val = match val {
            Some(v) => AsValue::Number(f64::from(v)),
            None => AsValue::Null,
        };
        player.set_variable(movie, path, as_val)
    };
    set_opt_i32("ow_hud.ammo_in_clip", hud.ammo_in_clip)?;
    set_opt_i32("ow_hud.ammo_clip_size", hud.ammo_clip_size)?;
    set_opt_i32("ow_hud.ammo_total", hud.ammo_total)?;

    player.set_variable(movie, "ow_hud.reloading", AsValue::Bool(hud.reloading))?;
    player.set_variable(
        movie,
        "ow_hud.down_phase",
        AsValue::String(down_phase_label(hud.down_phase).to_string()),
    )?;
    let bleedout = if hud.bleedout_remaining.is_finite() {
        f64::from(hud.bleedout_remaining.max(0.0))
    } else {
        0.0
    };
    player.set_variable(movie, "ow_hud.bleedout_remaining", AsValue::Number(bleedout))?;
    player.set_variable(
        movie,
        "ow_hud.target_prompt",
        match &hud.target_prompt {
            Some(p) => AsValue::String(p.clone()),
            None => AsValue::Null,
        },
    )?;
    player.set_variable(
        movie,
        "ow_hud.mission_status",
        match &hud.mission_status {
            Some(m) => AsValue::String(m.clone()),
            None => AsValue::Null,
        },
    )?;
    let phaselock_lifted = hud.phaselock.as_ref().is_some_and(|p| p.lifted);
    player.set_variable(movie, "ow_hud.phaselock_active", AsValue::Bool(phaselock_lifted))?;
    player.set_variable(
        movie,
        "ow_hud.world_ticks",
        AsValue::Number(hud.world_ticks as f64),
    )?;
    Ok(())
}

/// Captures a [`UiSnapshot`] from `player` across all active handles and `watched_vars`.
fn collect_ui_snapshot(
    player: &mut RuffleMoviePlayer,
    watched_vars: &[(MovieHandle, String)],
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
) -> UiSnapshot {
    let mut movies = Vec::new();
    for handle in player.active_handles() {
        let path = player.movie_path(handle).unwrap_or_default().to_string();
        let paused = player.is_paused(handle).unwrap_or(false);
        let frames_stepped = player.frames_stepped(handle).unwrap_or(0);
        movies.push(MovieStatus {
            handle: handle.raw(),
            path,
            paused,
            frames_stepped,
        });
    }
    let mut variables: DetMap<String, AsValue> = DetMap::new();
    let mut err = last_error;
    for (handle, var_path) in watched_vars {
        if !player.is_loaded(*handle) {
            continue;
        }
        match player.get_variable(*handle, var_path) {
            Ok(val) => {
                variables.insert(var_path.clone(), val);
            }
            Err(e) => {
                err.get_or_insert_with(|| e.to_string());
            }
        }
    }
    UiSnapshot {
        backend_wgpu: player.is_wgpu(),
        movies,
        total_callbacks,
        last_step_callbacks,
        post_widget_init_due,
        variables,
        last_error: err,
    }
}

/// Headless Ruffle movie host owned by `PlayWorld` / `GameplayWorld` for scripted and headless runs.
pub struct HeadlessUiHost {
    player: RuffleMoviePlayer,
    hud_movie: Option<MovieHandle>,
    watched_vars: Vec<(MovieHandle, String)>,
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
}

impl Default for HeadlessUiHost {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessUiHost {
    pub fn new() -> Self {
        Self {
            player: RuffleMoviePlayer::new_headless(),
            hud_movie: None,
            watched_vars: Vec::new(),
            total_callbacks: 0,
            last_step_callbacks: 0,
            post_widget_init_due: false,
            last_error: None,
        }
    }

    pub fn player(&self) -> &RuffleMoviePlayer {
        &self.player
    }

    pub fn player_mut(&mut self) -> &mut RuffleMoviePlayer {
        &mut self.player
    }

    /// Loads `descriptor` into the headless Ruffle player. The first loaded movie becomes the default HUD movie
    /// unless overridden via [`HeadlessUiHost::set_hud_movie`].
    pub fn load_movie(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        let handle = self.player.load(descriptor)?;
        if self.hud_movie.is_none() {
            self.hud_movie = Some(handle);
        }
        Ok(handle)
    }

    pub fn close_movie(&mut self, handle: MovieHandle, unload: bool) -> Result<(), MovieError> {
        self.player.close(handle, unload)?;
        if unload {
            if self.hud_movie == Some(handle) {
                self.hud_movie = self.player.active_handles().first().copied();
            }
            self.watched_vars.retain(|(h, _)| *h != handle);
        }
        Ok(())
    }

    pub fn set_hud_movie(&mut self, handle: Option<MovieHandle>) {
        self.hud_movie = handle;
    }

    pub fn hud_movie(&self) -> Option<MovieHandle> {
        self.hud_movie
    }

    pub fn watch_variable(&mut self, handle: MovieHandle, path: impl Into<String>) {
        let path = path.into();
        if !self.watched_vars.iter().any(|(h, p)| *h == handle && p == &path) {
            self.watched_vars.push((handle, path));
        }
    }

    pub fn set_variable(
        &mut self,
        handle: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        self.player.set_variable(handle, path, value)
    }

    pub fn get_variable(&mut self, handle: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        self.player.get_variable(handle, path)
    }

    pub fn invoke(
        &mut self,
        handle: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.player.invoke(handle, method, args)
    }

    /// Syncs `hud` into the HUD movie (when present), advances every active movie by `dt` seconds,
    /// counts ActionScript callbacks, and returns a `Send` [`UiSnapshot`].
    pub fn step(&mut self, dt: f32, hud: Option<&HudSnapshot>) -> UiSnapshot {
        self.last_error = None;
        if let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && self.player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(&mut self.player, hud_handle, hud)
        {
            self.last_error = Some(e.to_string());
        }
        let step_dt = if dt.is_finite() && dt >= 0.0 { dt } else { 0.0 };
        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        for handle in self.player.active_handles() {
            match self.player.advance(handle, step_dt) {
                Ok(report) => {
                    step_callbacks = step_callbacks.saturating_add(report.callbacks.len() as u64);
                    widget_init |= report.post_widget_init_due;
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        self.last_step_callbacks = step_callbacks;
        self.total_callbacks = self.total_callbacks.saturating_add(step_callbacks);
        self.post_widget_init_due = widget_init;
        self.snapshot()
    }

    pub fn snapshot(&mut self) -> UiSnapshot {
        collect_ui_snapshot(
            &mut self.player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        )
    }
}

/// Queued native BL2 `UI_HUD/HUD.swf` movie + virtual asset table awaiting GPU [`WindowedUiLayer::attach`].
struct PendingBl2Hud {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` movie + virtual asset table kept completely
/// dormant until the player opens Inventory for the first time (zero gameplay FPS overhead when closed).
struct PendingBl2Inventory {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` (`"skills"` frame) movie + merged virtual asset
/// table + lightweight skill tree metadata kept strictly dormant until the player switches to
/// [`StatusMenuTab::Skills`] (zero startup or default `--play` overhead).
struct PendingBl2Skills {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
    metadata: SkillsMovieMetadata,
}

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` (`"map"` frame) movie + merged virtual asset
/// table (`StatusMenu` + tactical map SWFs) + lightweight tactical map metadata kept strictly
/// dormant until the player switches to [`StatusMenuTab::Map`].
struct PendingBl2Map {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
    metadata: MapMovieMetadata,
}

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` (`"missionlog"` frame) movie + virtual assets
/// + extracted [`MissionLogBundle`] kept strictly dormant until the player switches to
/// [`StatusMenuTab::MissionLog`].
struct PendingBl2Missions {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
    bundle: MissionLogBundle,
}

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` (`"challenges"` frame) movie + virtual assets
/// kept strictly dormant until the player switches to [`StatusMenuTab::BadassRank`].
struct PendingBl2Challenges {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Queued native BL2 `UI_VendingMachine/VendingMachineInterface.swf` movie + virtual assets kept
/// strictly dormant until the player opens a vending machine (zero startup/gameplay cost; Wave 2,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
struct PendingBl2Vendor {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Queued native BL2 `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf` Pause Menu movie + virtual
/// assets kept strictly dormant until the player opens the Pause Menu (zero startup/gameplay cost;
/// Wave 2, AI-assisted (Antigravity / Gemini 4 Neon)).
struct PendingBl2Pause {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Queued native BL2 `UI_FastTravelStation/FastTravelStation.swf` Fast Travel movie + virtual
/// assets kept strictly dormant until the player opens a Fast Travel station (zero startup/gameplay
/// cost; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon)).
struct PendingBl2FastTravel {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Secondary Scaleform UI menu slot that can be extracted off the main thread AFTER Frame 1
/// is live (Wave 6 Lane W6-3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackgroundMenuKind {
    StatusMenu,
    Skills,
    Map,
    Missions,
    Vendor,
    Pause,
    FastTravel,
    Scope,
}

/// Extracted SWF/data payload delivered by a background menu extractor for one
/// [`BackgroundMenuKind`] slot.
#[derive(Debug)]
pub enum BackgroundMenuPayload {
    StatusMenu(StatusMenuSwfBundle),
    Skills {
        bundle: SkillTreeBundle,
        player_level: u32,
    },
    Map(TacticalMapBundle),
    Missions(MissionLogBundle),
    Vendor(VendingMachineSwfBundle),
    Pause(PauseMenuSwfBundle),
    FastTravel(FastTravelSwfBundle),
    Scope(ScopeSwfBundle),
}

/// Type-erased `Send + 'static` extractor closure for one secondary menu bundle.
pub type MenuExtractorFn<T> = Box<dyn FnOnce() -> Result<T, String> + Send + 'static>;

/// Pluggable secondary menu extractors handed to
/// [`WindowedUiLayer::queue_background_menu_extractors`].
///
/// Frame 1 only needs `UI_HUD` (in `--play` mode) or `TitleMenusClik` (in `--front-end` mode);
/// every secondary menu extractor in this struct runs in parallel on background worker threads
/// after Frame 1 is live, with instant on-demand synchronous fallback if the player opens a menu
/// before the background worker finishes it.
#[derive(Default)]
pub struct BackgroundMenuExtractors {
    pub status_menu: Option<MenuExtractorFn<StatusMenuSwfBundle>>,
    pub skills: Option<(u32, MenuExtractorFn<SkillTreeBundle>)>,
    pub map: Option<MenuExtractorFn<TacticalMapBundle>>,
    pub missions: Option<MenuExtractorFn<MissionLogBundle>>,
    pub vendor: Option<MenuExtractorFn<VendingMachineSwfBundle>>,
    pub pause: Option<MenuExtractorFn<PauseMenuSwfBundle>>,
    pub fast_travel: Option<MenuExtractorFn<FastTravelSwfBundle>>,
    pub scope: Option<MenuExtractorFn<ScopeSwfBundle>>,
}

impl BackgroundMenuExtractors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_status_menu<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<StatusMenuSwfBundle, String> + Send + 'static,
    {
        self.status_menu = Some(Box::new(f));
        self
    }

    pub fn with_skills<F>(mut self, player_level: u32, f: F) -> Self
    where
        F: FnOnce() -> Result<SkillTreeBundle, String> + Send + 'static,
    {
        self.skills = Some((player_level.max(1), Box::new(f)));
        self
    }

    pub fn with_map<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<TacticalMapBundle, String> + Send + 'static,
    {
        self.map = Some(Box::new(f));
        self
    }

    pub fn with_missions<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<MissionLogBundle, String> + Send + 'static,
    {
        self.missions = Some(Box::new(f));
        self
    }

    pub fn with_vendor<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<VendingMachineSwfBundle, String> + Send + 'static,
    {
        self.vendor = Some(Box::new(f));
        self
    }

    pub fn with_pause<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<PauseMenuSwfBundle, String> + Send + 'static,
    {
        self.pause = Some(Box::new(f));
        self
    }

    pub fn with_fast_travel<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<FastTravelSwfBundle, String> + Send + 'static,
    {
        self.fast_travel = Some(Box::new(f));
        self
    }

    pub fn with_scope<F>(mut self, f: F) -> Self
    where
        F: FnOnce() -> Result<ScopeSwfBundle, String> + Send + 'static,
    {
        self.scope = Some(Box::new(f));
        self
    }

    pub fn len(&self) -> usize {
        usize::from(self.status_menu.is_some())
            + usize::from(self.skills.is_some())
            + usize::from(self.map.is_some())
            + usize::from(self.missions.is_some())
            + usize::from(self.vendor.is_some())
            + usize::from(self.pause.is_some())
            + usize::from(self.fast_travel.is_some())
            + usize::from(self.scope.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Configuration describing installed game directories for parallel background extraction of
/// secondary BL2 Scaleform menus after Frame 1.
#[derive(Debug, Clone)]
pub struct BackgroundMenuExtractConfig {
    pub install_root: PathBuf,
    pub cooked_dir: PathBuf,
    pub loc_dir: Option<PathBuf>,
    pub map_name: String,
    pub map_upk: Option<PathBuf>,
    pub skill_level: u32,
    pub include_status_menu: bool,
    pub include_skills: bool,
    pub include_map: bool,
    pub include_missions: bool,
    pub include_vendor: bool,
    pub include_pause: bool,
    pub include_fast_travel: bool,
    pub include_scope: bool,
}

impl BackgroundMenuExtractConfig {
    /// Builds a config for `--play` mode: Frame 1 only needs `UI_HUD`, while all 8 secondary
    /// menus (`StatusMenu`, `Skills`, `Map`, `Missions`, `Vendor`, `Pause`, `FastTravel`, `Scope`)
    /// extract in parallel on background worker threads.
    pub fn for_play_mode(
        install_root: PathBuf,
        cooked_dir: PathBuf,
        map_name: impl Into<String>,
        map_upk: Option<PathBuf>,
        skill_level: u32,
    ) -> Self {
        let loc_dir = cooked_dir
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());
        let has_map_upk = map_upk.is_some();
        Self {
            install_root,
            cooked_dir,
            loc_dir,
            map_name: map_name.into(),
            map_upk,
            skill_level: skill_level.max(1),
            include_status_menu: true,
            include_skills: true,
            include_map: true,
            include_missions: true,
            include_vendor: true,
            include_pause: true,
            include_fast_travel: has_map_upk,
            include_scope: true,
        }
    }

    /// Builds a config for `--front-end` mode: Frame 1 only needs `TitleMenusClik`, while the
    /// remaining secondary menus extract in the background.
    pub fn for_front_end_mode(
        install_root: PathBuf,
        cooked_dir: PathBuf,
        map_name: impl Into<String>,
        map_upk: Option<PathBuf>,
        skill_level: u32,
    ) -> Self {
        let mut cfg = Self::for_play_mode(install_root, cooked_dir, map_name, map_upk, skill_level);
        cfg.include_pause = false;
        cfg
    }

    pub fn with_loc_dir(mut self, loc_dir: Option<PathBuf>) -> Self {
        self.loc_dir = loc_dir;
        self
    }

    /// Converts this config into pluggable [`BackgroundMenuExtractors`] backed by `ow-assets`'s
    /// disk-cached SWF bundle and metadata loaders.
    pub fn into_extractors(self) -> BackgroundMenuExtractors {
        let mut ex = BackgroundMenuExtractors::new();
        if self.include_status_menu {
            let cooked = self.cooked_dir.clone();
            let loc = self.loc_dir.clone();
            ex = ex.with_status_menu(move || {
                ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc.as_deref())
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_skills {
            let cooked = self.cooked_dir.clone();
            let loc = self.loc_dir.clone();
            let level = self.skill_level.max(1);
            ex = ex.with_skills(level, move || {
                ow_assets::skill_tree::extract_siren_skill_tree_bundle(&cooked, loc.as_deref())
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_map {
            let cooked = self.cooked_dir.clone();
            let map = self.map_name.clone();
            ex = ex.with_map(move || {
                ow_assets::tactical_map::extract_tactical_map_bundle(&cooked, &map)
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_missions {
            let cooked = self.cooked_dir.clone();
            let loc = self.loc_dir.clone();
            ex = ex.with_missions(move || {
                ow_assets::mission_log::extract_mission_log_bundle(&cooked, loc.as_deref())
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_vendor {
            let root = self.install_root.clone();
            let map_upk = self.map_upk.clone();
            ex = ex.with_vendor(move || {
                ow_assets::swf_movie::prepare_vending_machine_swf_bundle(&root, map_upk.as_deref())
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_pause {
            let root = self.install_root.clone();
            ex = ex.with_pause(move || {
                ow_assets::swf_movie::prepare_pause_menu_swf_bundle(&root)
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_fast_travel
            && let Some(map_upk) = self.map_upk.clone()
        {
            let root = self.install_root.clone();
            ex = ex.with_fast_travel(move || {
                ow_assets::swf_movie::prepare_fast_travel_swf_bundle(&root, &map_upk)
                    .map_err(|e| e.to_string())
            });
        }
        if self.include_scope {
            let root = self.install_root;
            ex = ex.with_scope(move || {
                ow_assets::swf_movie::prepare_scope_swf_bundle(&root).map_err(|e| e.to_string())
            });
        }
        ex
    }
}

/// Summary returned by [`WindowedUiLayer::poll_background_menu_loads`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackgroundMenuPollReport {
    /// Secondary menu kinds newly attached to dormant slots during this poll.
    pub attached: Vec<BackgroundMenuKind>,
    /// Secondary menu kinds whose extractor returned an error during this poll.
    pub failed: Vec<(BackgroundMenuKind, String)>,
    /// Number of background menu extractors still pending or in flight.
    pub pending_remaining: usize,
}

type BoxedPayloadExtractor =
    Box<dyn FnOnce() -> Result<BackgroundMenuPayload, String> + Send + 'static>;

enum MenuJobState {
    Pending(BoxedPayloadExtractor),
    InProgress,
    Ready(Result<BackgroundMenuPayload, String>),
    Attached,
}

struct MenuJobSlot {
    state: Mutex<MenuJobState>,
    condvar: Condvar,
}

struct MenuJobPanicGuard<'a> {
    slot: &'a MenuJobSlot,
    completed: bool,
}

impl Drop for MenuJobPanicGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            let mut guard = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*guard, MenuJobState::InProgress) {
                *guard = MenuJobState::Ready(Err("background menu extractor panicked".to_string()));
                self.slot.condvar.notify_all();
            }
        }
    }
}

impl MenuJobSlot {
    fn new(extractor: BoxedPayloadExtractor) -> Self {
        Self {
            state: Mutex::new(MenuJobState::Pending(extractor)),
            condvar: Condvar::new(),
        }
    }

    /// Claims a `Pending` extractor for execution by either a background worker or an on-demand
    /// main-thread fallback. Returns `None` if already claimed, finished, or attached.
    fn try_claim(&self) -> Option<BoxedPayloadExtractor> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*guard, MenuJobState::Pending(_)) {
            let prev = std::mem::replace(&mut *guard, MenuJobState::InProgress);
            if let MenuJobState::Pending(f) = prev {
                return Some(f);
            }
        }
        None
    }

    /// Executes `extractor` outside the slot lock with panic protection, stores the result,
    /// and notifies any on-demand waiter.
    fn run_claimed(&self, extractor: BoxedPayloadExtractor) {
        let mut panic_guard = MenuJobPanicGuard {
            slot: self,
            completed: false,
        };
        let result = extractor();
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *guard = MenuJobState::Ready(result);
        panic_guard.completed = true;
        self.condvar.notify_all();
    }

    /// Non-blocking take of a completed `Ready` result.
    fn try_take_ready(&self) -> Option<Result<BackgroundMenuPayload, String>> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*guard, MenuJobState::Ready(_)) {
            let prev = std::mem::replace(&mut *guard, MenuJobState::Attached);
            if let MenuJobState::Ready(res) = prev {
                return Some(res);
            }
        }
        None
    }

    /// Ensures this single slot has completed:
    /// - If still `Pending`, claims and runs it synchronously right now (zero wait for other slots).
    /// - If `InProgress` on a background worker, waits only on this slot's condvar.
    /// - If `Ready`, takes the result immediately.
    /// - If already `Attached`, returns `None`.
    fn run_or_wait_take(&self) -> Option<Result<BackgroundMenuPayload, String>> {
        if let Some(extractor) = self.try_claim() {
            let mut panic_guard = MenuJobPanicGuard {
                slot: self,
                completed: false,
            };
            let result = extractor();
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            *guard = MenuJobState::Attached;
            panic_guard.completed = true;
            self.condvar.notify_all();
            return Some(result);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*guard, MenuJobState::InProgress) {
            guard = self.condvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        if matches!(*guard, MenuJobState::Ready(_)) {
            let prev = std::mem::replace(&mut *guard, MenuJobState::Attached);
            if let MenuJobState::Ready(res) = prev {
                return Some(res);
            }
        }
        None
    }
}

struct BackgroundMenuState {
    slots: BTreeMap<BackgroundMenuKind, Arc<MenuJobSlot>>,
    ready_rx: mpsc::Receiver<BackgroundMenuKind>,
    pending_kinds: BTreeSet<BackgroundMenuKind>,
    cancelled: Arc<AtomicBool>,
    _worker_handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for BackgroundMenuState {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// Structured outcome returned by [`WindowedUiLayer::handle_status_tab_click_outcome`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTabClickOutcome {
    /// Click did not hit any status tab, skill node, carousel arrow, or close button.
    Ignored,
    /// Click was consumed (tab switch, skill spend, or carousel branch navigation).
    Consumed,
    /// Click hit `header.pcCloseButton` on the native Skills movie; caller should close StatusMenu.
    CloseMenu,
}

fn round_pool_key(value: f32) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.round() as u64
    }
}

const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Deterministic zero-allocation FNV-1a 64-bit hasher with explicit length and presence framing
/// so distinct strings, `None` vs `Some("")`, and multi-string pairs never alias cleanly.
#[derive(Clone, Copy)]
struct Fnv1a64(u64);

impl Fnv1a64 {
    #[inline]
    const fn new() -> Self {
        Self(FNV1A_64_OFFSET_BASIS)
    }

    #[inline]
    fn write_u8(&mut self, byte: u8) {
        self.0 ^= u64::from(byte);
        self.0 = self.0.wrapping_mul(FNV1A_64_PRIME);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u8(b);
        }
    }

    #[inline]
    fn write_bool(&mut self, value: bool) {
        self.write_u8(u8::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.write_bytes(&value.to_le_bytes());
    }

    #[inline]
    fn write_i32(&mut self, value: i32) {
        self.write_bytes(&value.to_le_bytes());
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    /// Length-delimited UTF-8 string hash (`len_u64 || bytes || 0xff`) so adjacent string fields
    /// such as `("ab", "c")` and `("a", "bc")` always produce distinct hashes.
    #[inline]
    fn write_str(&mut self, text: &str) {
        self.write_u64(text.len() as u64);
        self.write_bytes(text.as_bytes());
        self.write_u8(0xff);
    }

    /// Tag- and length-delimited optional string hash (`0` for `None`, `1 || str` for `Some`).
    #[inline]
    fn write_opt_str(&mut self, text: Option<&str>) {
        match text {
            Some(s) => {
                self.write_u8(1);
                self.write_str(s);
            }
            None => self.write_u8(0),
        }
    }

    #[inline]
    const fn finish(self) -> u64 {
        self.0
    }
}

#[inline]
fn hash_str(text: &str) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(text);
    h.finish()
}

#[inline]
fn hash_str_pair(a: &str, b: &str) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(a);
    h.write_str(b);
    h.finish()
}

fn hash_mission_tracker(tracker: &MissionTrackerState) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(&tracker.mission);
    h.write_bool(tracker.turn_in);
    h.write_opt_str(tracker.turn_in_label.as_deref());
    h.write_u64(tracker.lines.len() as u64);
    for line in &tracker.lines {
        h.write_str(&line.text);
        h.write_bool(line.complete);
        h.write_bool(line.optional);
    }
    h.finish()
}

fn hash_use_prompt(prompt: &UsePromptState) -> u64 {
    hash_str_pair(&prompt.frame, &prompt.text)
}

fn hash_world_discovery(wd: &WorldDiscoveryHudState) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(&wd.area_name);
    h.write_opt_str(wd.discovered_label.as_deref());
    h.write_bool(wd.is_first_discovery);
    h.write_u64(wd.sequence_id);
    h.finish()
}

fn hash_echo_caller(ec: &EchoCallerHudState) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(&ec.caller_name);
    h.write_opt_str(ec.portrait_url.as_deref());
    h.write_bool(ec.static_interference);
    h.write_bool(ec.active);
    h.finish()
}

fn hash_mission_fanfare_fields(mf: &MissionFanfareHudState) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(&mf.mission_title);
    h.write_opt_str(mf.detail_text.as_deref());
    h.write_u64(mf.sequence_id);
    h.finish()
}

/// Discrete visibility and primary/optional identity of [`WorldWaypointHudState`]; continuous
/// screen coordinates (`screen_x`, `screen_y`, `edge_angle_deg`, `scale`) are intentionally
/// excluded so camera panning never bypasses [`HUD_ACTIVE_REFRESH_INTERVAL_SEC`] (30 Hz;
/// **UNVERIFIED** host cadence tuning).
#[inline]
fn world_waypoint_discrete_key(wp: Option<WorldWaypointHudState>) -> Option<bool> {
    wp.filter(|w| w.screen_x.is_finite() && w.screen_y.is_finite())
        .map(|w| w.is_optional)
}

/// Quantized continuous motion signature for [`WorldWaypointHudState`] used to route camera-pan
/// waypoint movement into `active_motion` (capped at [`HUD_ACTIVE_REFRESH_INTERVAL_SEC`] = 30 Hz)
/// while keeping a stationary camera or sub-pixel float jitter at 0 Hz idle cache reuse
/// (**UNVERIFIED** host cadence tuning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QuantizedWaypointMotion {
    screen_x: i32,
    screen_y: i32,
    on_screen: bool,
    edge_angle_deg: i32,
    elevation_sign: i8,
    is_optional: bool,
    scale_pct: u16,
}

fn quantize_world_waypoint_motion(
    wp: Option<WorldWaypointHudState>,
) -> Option<QuantizedWaypointMotion> {
    wp.filter(|w| w.screen_x.is_finite() && w.screen_y.is_finite())
        .map(|w| {
            let scale = if w.scale.is_finite() {
                w.scale.clamp(HUD_WAYPOINT_SCALE_MIN, HUD_WAYPOINT_SCALE_MAX)
            } else {
                HUD_WAYPOINT_SCALE_MAX
            };
            let edge_angle_deg = if !w.on_screen && w.edge_angle_deg.is_finite() {
                w.edge_angle_deg.round() as i32
            } else {
                0
            };
            QuantizedWaypointMotion {
                screen_x: w.screen_x.round() as i32,
                screen_y: w.screen_y.round() as i32,
                on_screen: w.on_screen,
                edge_angle_deg,
                elevation_sign: w.elevation_sign.clamp(-1, 1),
                is_optional: w.is_optional,
                scale_pct: (scale * 100.0).round() as u16,
            }
        })
}

/// Zero-allocation (`Copy`) quantized discrete HUD fields whose change triggers an immediate
/// Ruffle HUD re-render instead of waiting for the next [`HUD_ACTIVE_REFRESH_INTERVAL_SEC`] /
/// [`HUD_IDLE_REFRESH_INTERVAL_SEC`] tick (**UNVERIFIED** host cadence tuning).
///
/// Every string/collection payload is hashed via deterministic length-delimited FNV-1a (`u64`)
/// so per-frame cache key checks perform zero heap allocations. Smoothly-varying floats
/// (`crosshair_bloom`, active Phaselock countdown fraction, cooldown drain fraction, FFYL
/// bleed-out fraction, and continuous 3D `world_waypoint` screen coordinates / edge angle / scale)
/// animate at 30 Hz via [`hud_has_active_animation`], while discrete transitions (including
/// `world_waypoint_visible` / `world_waypoint_optional`, HP, shield, ammo, prompts, and
/// objectives) still update immediately on the exact frame they occur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiscreteHudKey {
    health_rounded: u64,
    health_bar_frame: u32,
    shield: Option<(u64, u32)>,
    weapon_out: bool,
    weapon_family: WeaponFamily,
    ammo_in_clip: i32,
    ammo_clip_size: i32,
    ammo_reserve: Option<i32>,
    weapon_title_hash: Option<u64>,
    reloading: bool,
    grenades: u32,
    grenades_max: u32,
    state_class_icon: HudVaultHunterIcon,
    character_frame: u32,
    skill_icon_path_hash: Option<u64>,
    level: u32,
    xp_bar_frame: u32,
    class_mod_text_hash: u64,
    skill_active: bool,
    skill_on_cooldown: bool,
    state_active_buff_count: usize,
    state_shield_breaking_pulse: bool,
    down_phase: DownPhase,
    bleedout_bar_frame: u32,
    injured_title_hash: Option<u64>,
    injured_tip_hash: Option<u64>,
    second_wind_count: u32,
    second_wind_active: bool,
    second_wind_text_hash: Option<u64>,
    status_toast_hash: Option<u64>,
    mission_tracker_hash: Option<u64>,
    use_prompt_hash: Option<u64>,
    hit_count: u32,
    hit_side: Option<char>,
    level_up_count: u32,
    show_minimap: bool,
    skill_class_icon: HudVaultHunterIcon,
    skill_class_active_frame: Option<u32>,
    skill_class_buff_count: usize,
    skill_class_shield_break: bool,
    hide_hip_crosshair: bool,
    ground_loot_card_hash: Option<u64>,
    target_enemy: Option<(u64, u32, u32, Option<u32>, EnemyBarHealthKind, EnemyBarThreatKind, bool)>,
    boss_enemy: Option<(u64, u32, u32, Option<u32>)>,
    world_discovery_hash: Option<u64>,
    echo_caller_hash: Option<u64>,
    mission_fanfare: Option<(MissionFanfareKind, u64)>,
    hud_bootup: Option<HudBootupHudState>,
    dialog_subtitle_hash: Option<u64>,
    hud_booted: bool,
    world_waypoint_visible: bool,
    world_waypoint_optional: bool,
    xp_popups_summary: u64,
    crosshair_spread_frame: Option<u32>,
    active_hud_toast_id: Option<u64>,
}

/// Compact deterministic FNV-1a summary of active `(amount, age)` XP popups (capped at
/// [`HUD_MAX_XP_POPUPS`]), hashing valid count + amounts so popup spawn/stack/expiry trigger an
/// immediate frame-0 re-render while smooth rise/fade ages pace at 30 Hz via
/// [`hud_has_active_animation`].
fn hash_xp_popups_summary(popups: &[(u32, f32)]) -> u64 {
    let mut count = 0u64;
    let mut h = Fnv1a64::new();
    for &(amount, age) in popups {
        if count as usize >= HUD_MAX_XP_POPUPS {
            break;
        }
        if amount == 0 || !age.is_finite() || !(0.0..=1.0).contains(&age) {
            continue;
        }
        count += 1;
        h.write_u32(amount);
    }
    if count == 0 {
        0
    } else {
        h.finish() ^ (count << 56)
    }
}

impl DiscreteHudKey {
    #[cfg(test)]
    fn from_state(state: &Bl2HudState, hud: Option<&HudSnapshot>) -> Self {
        Self::from_state_with_overlay(state, hud, None, false, None)
    }

    fn from_state_with_overlay(
        state: &Bl2HudState,
        hud: Option<&HudSnapshot>,
        overlay: Option<&Bl2HudSkillClassOverlay>,
        hide_hip_crosshair: bool,
        ground_loot_card: Option<&HudGroundLootCardView>,
    ) -> Self {
        let hp_fill = if state.max_health.is_finite() && state.max_health > 0.0 {
            state.health / state.max_health
        } else {
            0.0
        };
        let shield = match (state.shield, state.max_shield) {
            (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => {
                Some((round_pool_key(sh), bar_frame_down(sh / max_sh)))
            }
            _ => None,
        };
        let bleedout_bar_frame =
            if matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut) {
                let ratio = state
                    .ffyl_remaining_ratio
                    .filter(|r| r.is_finite())
                    .unwrap_or(state.bleedout_remaining);
                bar_frame_down(ratio)
            } else {
                0
            };
        let wp_discrete = world_waypoint_discrete_key(state.world_waypoint);
        Self {
            health_rounded: round_pool_key(state.health),
            health_bar_frame: bar_frame_down(hp_fill),
            shield,
            weapon_out: state.weapon_out,
            weapon_family: state.weapon_family,
            ammo_in_clip: state.ammo_in_clip,
            ammo_clip_size: state.ammo_clip_size,
            ammo_reserve: state.ammo_reserve,
            weapon_title_hash: state.weapon_title.as_deref().map(hash_str),
            reloading: state.reloading || hud.is_some_and(|h| h.reloading),
            grenades: state.grenades,
            grenades_max: state.grenades_max,
            state_class_icon: state.class_icon,
            character_frame: state.character_frame,
            skill_icon_path_hash: state.skill_icon_path.as_deref().map(hash_str),
            level: state.level,
            xp_bar_frame: xp_frame(state.xp_fraction),
            class_mod_text_hash: hash_str(&state.class_mod_text),
            skill_active: state.skill_active_remaining.is_some(),
            skill_on_cooldown: state.skill_cooldown_remaining.is_finite()
                && state.skill_cooldown_remaining > 0.0,
            state_active_buff_count: state.active_buffs.len().min(5),
            state_shield_breaking_pulse: state.shield_breaking_pulse,
            down_phase: state.down_phase,
            bleedout_bar_frame,
            injured_title_hash: state.injured_title.as_deref().map(hash_str),
            injured_tip_hash: state.injured_tip.as_deref().map(hash_str),
            second_wind_count: state.second_wind_count,
            second_wind_active: state.second_wind_active,
            second_wind_text_hash: state.second_wind_text.as_deref().map(hash_str),
            status_toast_hash: state.status_toast.as_deref().map(hash_str),
            mission_tracker_hash: state.mission_tracker.as_ref().map(hash_mission_tracker),
            use_prompt_hash: state.use_prompt.as_ref().map(hash_use_prompt),
            hit_count: state.hit_count,
            hit_side: state.hit_side,
            level_up_count: state.level_up_count,
            show_minimap: state.show_minimap,
            skill_class_icon: overlay.map_or(HudVaultHunterIcon::Siren, |o| o.class_icon),
            skill_class_active_frame: overlay
                .and_then(|o| o.action_skill_active_frac)
                .map(bar_frame_down),
            skill_class_buff_count: overlay.map_or(0, |o| o.active_buffs.len().min(5)),
            skill_class_shield_break: overlay.is_some_and(|o| o.shield_breaking_pulse),
            hide_hip_crosshair,
            ground_loot_card_hash: ground_loot_card.map(hash_ground_loot_card_key),
            target_enemy: state.target_enemy.as_ref().map(|t| {
                let shield_f = (t.has_shield && t.shield_frac.is_finite() && t.shield_frac > 0.0)
                    .then(|| enemy_bar_frame_down(t.shield_frac));
                (
                    hash_str(&t.display_name),
                    t.level,
                    enemy_bar_frame_down(t.health_frac),
                    shield_f,
                    t.health_kind,
                    t.threat,
                    state.target_enemy_is_badass,
                )
            }),
            boss_enemy: state.boss_enemy.as_ref().map(|b| {
                let shield_f = (b.has_shield && b.shield_frac.is_finite() && b.shield_frac > 0.0)
                    .then(|| enemy_bar_frame_down(b.shield_frac));
                (
                    hash_str(&b.display_name),
                    b.level,
                    enemy_bar_frame_down(b.health_frac),
                    shield_f,
                )
            }),
            world_discovery_hash: state.world_discovery.as_ref().map(hash_world_discovery),
            echo_caller_hash: state.echo_caller.as_ref().map(hash_echo_caller),
            mission_fanfare: state
                .mission_fanfare
                .as_ref()
                .map(|mf| (mf.kind, hash_mission_fanfare_fields(mf))),
            hud_bootup: state.hud_bootup,
            dialog_subtitle_hash: state
                .dialog_subtitle
                .as_ref()
                .map(|(speaker, line)| hash_str_pair(speaker, line)),
            hud_booted: state.hud_booted,
            world_waypoint_visible: wp_discrete.is_some(),
            world_waypoint_optional: wp_discrete.unwrap_or(false),
            xp_popups_summary: hash_xp_popups_summary(&state.xp_popups),
            crosshair_spread_frame: state.crosshair_spread_frame,
            active_hud_toast_id: state.hud_toasts.active().map(|t| t.id),
        }
    }
}

/// Deterministic length-delimited FNV-1a 64-bit identity hash over a [`HudGroundLootCardView`]
/// used to detect `None <-> Some` and item-to-item transitions for the 60 Hz `p1.outerequip`
/// slide tween and [`DiscreteHudKey`] without heap allocations.
fn hash_ground_loot_card_key(card: &HudGroundLootCardView) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_str(&card.title);
    h.write_str(&card.rarity_name);
    h.write_str(&card.manufacturer);
    h.write_str(&card.item_kind_label);
    h.write_u32(card.level_req);
    h.write_u32(card.value_credits);
    h.write_opt_str(card.element_label.as_deref());
    h.write_opt_str(card.action_prompt.as_deref());
    h.write_u64(card.stat_rows.len() as u64);
    for row in &card.stat_rows {
        h.write_str(&row.label);
        h.write_str(&row.value);
        h.write_u32(row.compare.frame_index());
        h.write_opt_str(row.icon.as_deref());
    }
    h.finish()
}

/// Deterministic length-delimited FNV-1a 64-bit hash over `ammo_pools` (`O(7)` zero-allocation)
/// for [`DiscreteInventoryKey`].
fn hash_ammo_pools(pools: &[InventoryAmmoView]) -> u64 {
    let mut h = Fnv1a64::new();
    h.write_u64(pools.len() as u64);
    for pool in pools {
        h.write_str(&pool.key);
        h.write_i32(pool.current);
        h.write_i32(pool.max);
        h.write_bool(pool.active);
    }
    h.finish()
}

/// Zero-allocation O(1) discrete StatusMenu/Inventory cache key backed by
/// `InventoryOverlayView::revision`, active [`StatusMenuTab`], `StatusMenuTabState` revisions
/// (`status_tabs_revision` + `skills_revision`), and external scalar & selection inputs (`focus`,
/// `equipped_cursor`, `selected_card_id`, `money`, `eridium`, `player_level`, `ammo_hash`,
/// `inspect_open`, `compare_active`, and `hover_gen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiscreteInventoryKey {
    revision: u64,
    focus: InventoryPanelFocus,
    equipped_cursor: usize,
    selected_card_id: Option<u64>,
    money: u32,
    eridium: u32,
    player_level: u32,
    ammo_hash: u64,
    inspect_open: bool,
    compare_active: bool,
    hover_gen: u64,
    active_tab: StatusMenuTab,
    status_tabs_revision: u64,
    skills_revision: u64,
}

impl DiscreteInventoryKey {
    #[cfg(test)]
    fn from_view(view: &InventoryOverlayView, hover_gen: u64) -> Self {
        Self::from_parts(view, hover_gen, StatusMenuTab::Inventory, 1, 1)
    }

    fn from_view_and_tabs(
        view: &InventoryOverlayView,
        hover_gen: u64,
        tabs: &StatusMenuTabState,
    ) -> Self {
        let (tabs_rev, skills_rev) = tabs.combined_revision();
        Self::from_parts(view, hover_gen, tabs.active_tab(), tabs_rev, skills_rev)
    }

    fn from_parts(
        view: &InventoryOverlayView,
        hover_gen: u64,
        active_tab: StatusMenuTab,
        status_tabs_revision: u64,
        skills_revision: u64,
    ) -> Self {
        Self {
            revision: view.revision,
            focus: view.focus,
            equipped_cursor: view.equipped_cursor,
            selected_card_id: view.selected_card.as_ref().map(|c| c.id),
            money: view.money,
            eridium: view.eridium,
            player_level: view.player_level,
            ammo_hash: hash_ammo_pools(&view.ammo_pools),
            inspect_open: view.inspect_open,
            compare_active: view.compare_active,
            hover_gen,
            active_tab,
            status_tabs_revision,
            skills_revision,
        }
    }
}

/// Unified zero-allocation (`Copy`) discrete UI cache key switching cleanly between gameplay HUD
/// and open Inventory modes so open/close transitions always invalidate the cached GPU texture immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscreteUiKey {
    Hud(Option<DiscreteHudKey>),
    Inventory(DiscreteInventoryKey),
}

/// Decision produced by [`HudCadence::decide`] for one [`WindowedUiLayer::encode_with_bl2_ui`] frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum HudFrameAction {
    /// Advance Ruffle movies by `advance_dt`, sync the active driver, rasterize offscreen textures,
    /// and refresh the cached [`UiSnapshot`].
    Render { advance_dt: f32 },
    /// Composite the previously cached offscreen UI texture views directly, skipping Ruffle work.
    ReuseCache,
}

/// Compares continuous and non-waypoint fields between `cur` and `prev` when only
/// `world_waypoint` differs with sub-pixel jitter (same [`QuantizedWaypointMotion`]; **UNVERIFIED**
/// host cadence heuristic).
fn hud_state_non_waypoint_differs(
    cur: &Bl2HudState,
    prev: &Bl2HudState,
    hud: Option<&HudSnapshot>,
    overlay: Option<&Bl2HudSkillClassOverlay>,
) -> bool {
    cur.crosshair_bloom != prev.crosshair_bloom
        || cur.crosshair_spread_frame != prev.crosshair_spread_frame
        || cur.hud_toasts.active() != prev.hud_toasts.active()
        || cur.skill_active_remaining != prev.skill_active_remaining
        || cur.skill_cooldown_remaining != prev.skill_cooldown_remaining
        || cur.bleedout_remaining != prev.bleedout_remaining
        || cur.ffyl_remaining_ratio != prev.ffyl_remaining_ratio
        || cur.active_buffs != prev.active_buffs
        || cur.xp_popups != prev.xp_popups
        || cur.minimap != prev.minimap
        || cur.uncovered_fog_blobs != prev.uncovered_fog_blobs
        || cur.boss_intro_card != prev.boss_intro_card
        || cur.weapon_rarity_color != prev.weapon_rarity_color
        || cur.dialog_subtitle_duration_sec != prev.dialog_subtitle_duration_sec
        || cur.target_enemy != prev.target_enemy
        || cur.boss_enemy != prev.boss_enemy
        || DiscreteHudKey::from_state_with_overlay(cur, hud, overlay, false, None)
            != DiscreteHudKey::from_state_with_overlay(prev, hud, overlay, false, None)
}

/// Returns `true` when `WindowedUiLayer` must bypass [`Hud3dWarp`] and composite the HUD
/// 100% pixel-flat (`Hud3dWarp::identity()`): during Boss Intro Title Cards, pre-ECHO opening
/// frames (`!hud_booted`), or while `p1.init` `"health"` bootup is actively playing so subtitles
/// and bootup bars are never warped or sliced (**UNVERIFIED** host guard).
fn resolve_effective_hud_warp(
    boss_intro_active: bool,
    bl2_state: Option<&Bl2HudState>,
    bl2_hud: Option<&Bl2HudDriver>,
    hud_warp: &Hud3dWarp,
) -> Hud3dWarp {
    if should_use_flat_hud_warp(boss_intro_active, bl2_state, bl2_hud) {
        return Hud3dWarp::identity();
    }
    if let Some(driver) = bl2_hud {
        let training_active = driver.active_training_text().is_some();
        let cash_active = driver.active_cash_delta().is_some();
        if (training_active || cash_active) && *hud_warp == WindowedUiLayer::gameplay_hud_warp() {
            return Hud3dWarp::gameplay_with_popups(training_active, cash_active);
        }
    }
    hud_warp.clone()
}

pub fn should_use_flat_hud_warp(
    boss_intro_active: bool,
    bl2_state: Option<&Bl2HudState>,
    driver: Option<&Bl2HudDriver>,
) -> bool {
    boss_intro_active
        || bl2_state.is_some_and(|s| !s.hud_booted)
        || driver.is_some_and(Bl2HudDriver::is_health_bootup_playing)
}

/// Returns `true` when an active `p1.init` HUD bootup sequence requires [`CadenceMode::EveryFrame`]
/// (never stalling on `HudCache`) so `p1.init` advances smoothly at 24–30 fps from Frame 2
/// through Frame 368 (**UNVERIFIED** host guard).
pub fn hud_bootup_forces_every_frame(
    bl2_state: Option<&Bl2HudState>,
    driver: Option<&Bl2HudDriver>,
) -> bool {
    bl2_state.is_some_and(|s| s.hud_bootup.is_some_and(|b| b.active))
        || driver.is_some_and(Bl2HudDriver::is_hud_bootup_playing)
}

/// Returns `true` when gameplay HUD state has an active transient animation or continuous float
/// delta that warrants `30-60 Hz` pacing instead of zero-churn event-driven idle caching
/// ([`HUD_IDLE_REFRESH_INTERVAL_SEC`]; **UNVERIFIED** host heuristic).
///
/// Continuous 3D `world_waypoint` screen-coordinate panning feeds strictly into this 30 Hz path
/// via [`quantize_world_waypoint_motion`], while a stationary camera (including sub-pixel float
/// jitter below one quantized stage pixel/degree/percent) stays idle (`false` -> 0 Hz Ruffle work).
#[allow(clippy::too_many_arguments)]
pub fn hud_has_active_animation(
    state: Option<&Bl2HudState>,
    last_state: Option<&Bl2HudState>,
    hud: Option<&HudSnapshot>,
    overlay: Option<&Bl2HudSkillClassOverlay>,
    driver: Option<&Bl2HudDriver>,
    boss_intro_active: bool,
    ground_loot_tween_remaining_sec: f32,
) -> bool {
    if boss_intro_active
        || (ground_loot_tween_remaining_sec.is_finite() && ground_loot_tween_remaining_sec > 0.0)
    {
        return true;
    }
    if driver.is_some_and(|d| {
        !d.is_3d_turn_applied()
            || d.active_training_text().is_some()
            || d.active_cash_delta().is_some()
            || d.needs_minimap_fog_tick()
            || d.has_active_subtitle_pagination()
            || d.is_hud_bootup_playing()
            || d.is_echo_closing()
            || d.has_active_transient_animation()
            || d.hud_toast_queue().active().is_some()
    }) {
        return true;
    }
    if hud.is_some_and(|h| h.reloading) || state.is_some_and(|s| s.reloading) {
        return true;
    }
    if overlay.is_some_and(|ov| {
        ov.action_skill_active_frac.is_some()
            || !ov.active_buffs.is_empty()
            || ov.shield_breaking_pulse
    }) {
        return true;
    }
    let state_changed_for_motion = match (state, last_state) {
        (Some(cur), Some(prev)) => {
            if cur.world_waypoint == prev.world_waypoint {
                cur != prev
            } else {
                quantize_world_waypoint_motion(cur.world_waypoint)
                    != quantize_world_waypoint_motion(prev.world_waypoint)
                    || hud_state_non_waypoint_differs(cur, prev, hud, overlay)
            }
        }
        (None, Some(_)) => true,
        _ => false,
    };
    if state_changed_for_motion {
        return true;
    }
    match state {
        Some(cur) => {
            (cur.crosshair_bloom.is_finite() && cur.crosshair_bloom > 0.0)
                || cur.skill_active_remaining.is_some()
                || (cur.skill_cooldown_remaining.is_finite() && cur.skill_cooldown_remaining > 0.0)
                || !cur.active_buffs.is_empty()
                || !cur.xp_popups.is_empty()
                || matches!(cur.down_phase, DownPhase::Downed | DownPhase::BleedingOut)
                || cur.second_wind_active
                || cur.shield_breaking_pulse
                || cur.world_discovery.is_some()
                || cur.echo_caller.as_ref().is_some_and(|e| e.active)
                || cur.mission_fanfare.is_some()
                || cur.hud_bootup.is_some_and(|b| b.active)
                || cur.hud_toasts.active().is_some()
        }
        None => false,
    }
}

/// Extracts the cue name from an ActionScript `ExternalInterface.call("PlaySpecialUISound", "<name>")`
/// callback (e.g., `"BootupLong"`, `"BootupShort"` emitted by `UI_HUD/HUD.swf` `p1.init`; **UNVERIFIED** live).
fn extract_special_ui_sound(cb: &MovieCallback) -> Option<String> {
    if let MovieCallback::ExternalInterface { method, args } = cb
        && method.eq_ignore_ascii_case("PlaySpecialUISound")
        && let Some(AsValue::String(name)) = args.first()
    {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Appends any `PlaySpecialUISound` cues from `callbacks` into `out` (bounded to
/// [`MAX_PENDING_SPECIAL_UI_SOUNDS`]).
fn push_special_ui_sound_callbacks(out: &mut Vec<String>, callbacks: &[MovieCallback]) {
    for cb in callbacks {
        if let Some(sound) = extract_special_ui_sound(cb) {
            if out.len() >= MAX_PENDING_SPECIAL_UI_SOUNDS {
                out.remove(0);
            }
            out.push(sound);
        }
    }
}

/// Cap on buffered `PlaySpecialUISound` cues so callers that do not drain audio cannot grow unbounded.
const MAX_PENDING_SPECIAL_UI_SOUNDS: usize = 32;

/// Scheduling policy for [`HudCadence::decide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CadenceMode {
    /// Non-BL2 synthetic movies (`--ui-swf`, `--slice-gate --windowed`): advance and render every frame.
    EveryFrame,
    /// Gameplay BL2 HUD (`UI_HUD.HUD`): dirty-cached event-driven refresh — immediate on first
    /// frame, deterministic `dt == 0.0` screenshot, resize, or high-priority discrete state change;
    /// capped at 30 Hz ([`HUD_ACTIVE_REFRESH_INTERVAL_SEC`]) during smooth continuous motion /
    /// transient HUD animations and `0` idle rasterizations/sec when idle (`active_motion == false`;
    /// **UNVERIFIED** host frame-pacing stand-in).
    HudThrottled { active_motion: bool },
    /// Gameplay BL2 HUD during active `p1.outerequip` ground-loot card slide-in/out tween:
    /// capped at `60 Hz` ([`HUD_STEP_INTERVAL_SECS`]) for smooth 6-frame card motion (**UNVERIFIED**).
    HudTween60Hz,
    /// Open BL2 Inventory (`UI_StatusMenu.StatusMenu`): strictly event-driven (NO periodic timer);
    /// advances/renders ONLY on dirty, invalid cache, resize, discrete state change, or active settle frames.
    EventDriven { needs_settle: bool },
}

/// Discrete key input passed into [`HudCadence::decide`], allowing the idle gameplay HUD fast path
/// to skip constructing [`DiscreteHudKey`] when the full [`Bl2HudState`] is byte-for-byte equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscreteKeyInput {
    /// Mode does not track discrete keys (`CadenceMode::EveryFrame`).
    Unused,
    /// Caller verified the pushed HUD state is identical to the last rendered frame (zero-alloc).
    Unchanged,
    /// Freshly computed discrete key to diff against `last_discrete_key`.
    Key(DiscreteUiKey),
}

/// Pure, GPU-free cadence and dirty-state tracker for [`WindowedUiLayer`].
#[derive(Debug, Clone, Copy)]
struct HudCadence {
    dt_accum: f32,
    dirty: bool,
    last_discrete_key: Option<DiscreteUiKey>,
}

impl Default for HudCadence {
    fn default() -> Self {
        Self {
            dt_accum: 0.0,
            dirty: true,
            last_discrete_key: None,
        }
    }
}

impl HudCadence {
    fn invalidate(&mut self) {
        self.dirty = true;
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn seed_clean(&mut self, key: DiscreteUiKey) {
        self.dt_accum = 0.0;
        self.dirty = false;
        self.last_discrete_key = Some(key);
    }

    fn has_last_key(&self) -> bool {
        self.last_discrete_key.is_some()
    }

    fn decide(
        &mut self,
        step_dt: f32,
        mode: CadenceMode,
        has_valid_cache: bool,
        size_changed: bool,
        discrete_key: DiscreteKeyInput,
    ) -> HudFrameAction {
        let clean_dt = if step_dt.is_finite() && step_dt >= 0.0 {
            step_dt
        } else {
            0.0
        };
        match mode {
            CadenceMode::EveryFrame => {
                self.dt_accum = 0.0;
                self.dirty = false;
                self.last_discrete_key = match discrete_key {
                    DiscreteKeyInput::Key(k) => Some(k),
                    DiscreteKeyInput::Unused | DiscreteKeyInput::Unchanged => None,
                };
                HudFrameAction::Render { advance_dt: clean_dt }
            }
            CadenceMode::HudThrottled { active_motion } => {
                let clamped_dt = clean_dt.min(MAX_HUD_ADVANCE_DT_SECS);
                self.dt_accum = (self.dt_accum + clamped_dt).min(MAX_HUD_ADVANCE_DT_SECS);
                // Keep headless/scripted screenshots deterministic: an explicit `Duration::ZERO`
                // (`step_dt == 0.0`, excluding NaN and negative dt) always renders immediately.
                let deterministic_zero_dt = step_dt == 0.0;
                let discrete_changed = match &discrete_key {
                    DiscreteKeyInput::Unchanged => self.last_discrete_key.is_none(),
                    DiscreteKeyInput::Unused => self.last_discrete_key.is_some(),
                    DiscreteKeyInput::Key(k) => self.last_discrete_key.as_ref() != Some(k),
                };
                let active_timer_due =
                    active_motion && self.dt_accum >= HUD_ACTIVE_REFRESH_INTERVAL_SEC;
                let needs_render = self.dirty
                    || !has_valid_cache
                    || size_changed
                    || deterministic_zero_dt
                    || discrete_changed
                    || active_timer_due;

                if needs_render {
                    let advance_dt = self.dt_accum;
                    self.dt_accum = 0.0;
                    self.dirty = false;
                    match discrete_key {
                        DiscreteKeyInput::Key(k) => self.last_discrete_key = Some(k),
                        DiscreteKeyInput::Unused => self.last_discrete_key = None,
                        DiscreteKeyInput::Unchanged => {}
                    }
                    HudFrameAction::Render { advance_dt }
                } else {
                    HudFrameAction::ReuseCache
                }
            }
            CadenceMode::HudTween60Hz => {
                let clamped_dt = clean_dt.min(MAX_HUD_ADVANCE_DT_SECS);
                self.dt_accum = (self.dt_accum + clamped_dt).min(MAX_HUD_ADVANCE_DT_SECS);
                let deterministic_zero_dt = step_dt == 0.0;
                let discrete_changed = match &discrete_key {
                    DiscreteKeyInput::Unchanged => self.last_discrete_key.is_none(),
                    DiscreteKeyInput::Unused => self.last_discrete_key.is_some(),
                    DiscreteKeyInput::Key(k) => self.last_discrete_key.as_ref() != Some(k),
                };
                let needs_render = self.dirty
                    || !has_valid_cache
                    || size_changed
                    || deterministic_zero_dt
                    || discrete_changed
                    || self.dt_accum >= HUD_STEP_INTERVAL_SECS;

                if needs_render {
                    let advance_dt = self.dt_accum;
                    self.dt_accum = 0.0;
                    self.dirty = false;
                    match discrete_key {
                        DiscreteKeyInput::Key(k) => self.last_discrete_key = Some(k),
                        DiscreteKeyInput::Unused => self.last_discrete_key = None,
                        DiscreteKeyInput::Unchanged => {}
                    }
                    HudFrameAction::Render { advance_dt }
                } else {
                    HudFrameAction::ReuseCache
                }
            }
            CadenceMode::EventDriven { needs_settle } => {
                let discrete_changed = match &discrete_key {
                    DiscreteKeyInput::Unchanged => self.last_discrete_key.is_none(),
                    DiscreteKeyInput::Unused => self.last_discrete_key.is_some(),
                    DiscreteKeyInput::Key(k) => self.last_discrete_key.as_ref() != Some(k),
                };
                let needs_render = self.dirty
                    || !has_valid_cache
                    || size_changed
                    || discrete_changed
                    || needs_settle;

                if needs_render {
                    let advance_dt = if needs_settle && clean_dt < 1.0 / 30.0 {
                        1.0 / 30.0
                    } else {
                        clean_dt.min(MAX_HUD_ADVANCE_DT_SECS)
                    };
                    self.dt_accum = 0.0;
                    self.dirty = false;
                    match discrete_key {
                        DiscreteKeyInput::Key(k) => self.last_discrete_key = Some(k),
                        DiscreteKeyInput::Unused => self.last_discrete_key = None,
                        DiscreteKeyInput::Unchanged => {}
                    }
                    HudFrameAction::Render { advance_dt }
                } else {
                    self.dt_accum = 0.0;
                    HudFrameAction::ReuseCache
                }
            }
        }
    }
}

/// Cached GPU bind groups and base tilt/fade parameters for one composited UI movie handle.
#[derive(Clone)]
struct CachedLayerEntry {
    handle: MovieHandle,
    texture_gen: u64,
    flat_bind_group: wgpu::BindGroup,
    tilted_bind_group: wgpu::BindGroup,
    hud_warp_bind_group: Option<wgpu::BindGroup>,
    tilt: Option<Menu3dTilt>,
    right_fade: bool,
}

/// Composites cached UI layers over `target` in slice order, routing gameplay BL2 HUD entries with
/// a persistent [`Hud3dWarp`] bind group through [`UiCompositor::encode_hud_warp_bind_group`] (zero
/// per-frame GPU buffer allocations) and batching all flat / 3D-tilted layers through
/// [`UiCompositor::encode_cached_layers`] (lane UI-PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon)).
#[allow(clippy::too_many_arguments)]
fn composite_cached_entries(
    compositor: &mut UiCompositor,
    queue: Option<&wgpu::Queue>,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    entries: &[CachedLayerEntry],
    hud_warp: &Hud3dWarp,
    resolve_entry: &impl Fn(&CachedLayerEntry) -> (Option<Menu3dTilt>, bool),
) {
    if entries.is_empty() {
        return;
    }
    if let [entry] = entries {
        if let Some(ref warp_bg) = entry.hud_warp_bind_group
            && hud_warp.is_active()
            && let Some(q) = queue
        {
            let _ = compositor.update_hud_warp_uniform(q, hud_warp);
            compositor.encode_hud_warp_bind_group(encoder, target, warp_bg);
            return;
        }
        let (effective_tilt, use_tilted) = resolve_entry(entry);
        if use_tilted && let Some(q) = queue {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(q, tilt, entry.right_fade);
        }
        let single_ref = [entry.bind_group_for(use_tilted)];
        compositor.encode_cached_layers(encoder, target, &single_ref);
        return;
    }

    let mut tilt_uniform_updated = false;
    let mut warp_uniform_updated = false;
    let mut pending_batch: Vec<(&wgpu::BindGroup, bool)> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(ref warp_bg) = entry.hud_warp_bind_group
            && hud_warp.is_active()
            && let Some(q) = queue
        {
            if !pending_batch.is_empty() {
                compositor.encode_cached_layers(encoder, target, &pending_batch);
                pending_batch.clear();
            }
            if !warp_uniform_updated {
                let _ = compositor.update_hud_warp_uniform(q, hud_warp);
                warp_uniform_updated = true;
            }
            compositor.encode_hud_warp_bind_group(encoder, target, warp_bg);
            continue;
        }
        let (effective_tilt, use_tilted) = resolve_entry(entry);
        if use_tilted && !tilt_uniform_updated && let Some(q) = queue {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(q, tilt, entry.right_fade);
            tilt_uniform_updated = true;
        }
        pending_batch.push(entry.bind_group_for(use_tilted));
    }
    if !pending_batch.is_empty() {
        compositor.encode_cached_layers(encoder, target, &pending_batch);
    }
}

impl CachedLayerEntry {
    fn resolve_tilt(&self, override_tilt: Option<Menu3dTilt>) -> (Option<Menu3dTilt>, bool) {
        let effective = override_tilt.or(self.tilt).filter(Menu3dTilt::is_active);
        let use_tilted = effective.is_some() || self.right_fade;
        (effective, use_tilted)
    }

    fn bind_group_for(&self, use_tilted: bool) -> (&wgpu::BindGroup, bool) {
        if use_tilted {
            (&self.tilted_bind_group, true)
        } else {
            (&self.flat_bind_group, false)
        }
    }
}

/// GPU-only mouse-parallax sway and open/close transition state applied on top of `StatusMenu`'s
/// base [`Menu3dTilt`] at composite time without invalidating [`HudCadence`] or re-rendering Ruffle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct InventoryPresentation {
    sway_yaw_deg: f32,
    sway_pitch_deg: f32,
    transition_t: f32,
}

impl Default for InventoryPresentation {
    fn default() -> Self {
        Self {
            sway_yaw_deg: 0.0,
            sway_pitch_deg: 0.0,
            transition_t: 1.0,
        }
    }
}

/// Cached GPU bind groups, optional per-layer 3D tilts/fades, last rendered [`Bl2HudState`], and
/// [`UiSnapshot`] for [`WindowedUiLayer`].
#[derive(Default)]
struct HudTextureCache {
    cadence: HudCadence,
    entries: Vec<CachedLayerEntry>,
    last_snapshot: Option<UiSnapshot>,
    last_hud_render_state: Option<Bl2HudState>,
    last_hud_reloading: bool,
}

impl HudTextureCache {
    fn invalidate(&mut self) {
        self.entries.clear();
        self.last_snapshot = None;
        self.last_hud_render_state = None;
        self.last_hud_reloading = false;
        self.cadence.invalidate();
    }

    fn reset(&mut self) {
        self.entries.clear();
        self.last_snapshot = None;
        self.last_hud_render_state = None;
        self.last_hud_reloading = false;
        self.cadence.reset();
    }

    fn has_valid_cache(&self, active_handles: &[MovieHandle]) -> bool {
        !self.entries.is_empty()
            && self.entries.len() == active_handles.len()
            && self
                .entries
                .iter()
                .zip(active_handles)
                .all(|(entry, handle)| entry.handle == *handle)
            && self.last_snapshot.is_some()
    }
}

/// Windowed Ruffle GPU UI layer owned by [`crate::play::PlayDrawer`]: manages [`RuffleMoviePlayer`]
/// (via `new_wgpu`), optional native [`Bl2HudDriver`] (`UI_HUD.HUD`), lazy native
/// [`Bl2InventoryDriver`] (`UI_StatusMenu.StatusMenu`), and [`UiCompositor`]
/// (`LoadOp::Load` premultiplied-alpha pass over the 3D scene).
pub struct WindowedUiLayer {
    compositor: Option<UiCompositor>,
    device: Option<wgpu::Device>,
    queue: Option<wgpu::Queue>,
    wgpu_instance: Option<wgpu::Instance>,
    wgpu_adapter: Option<wgpu::Adapter>,
    target_format: Option<wgpu::TextureFormat>,
    titlecard_renderer: Option<TitleCardTextureRenderer>,
    titlecard_prewarm_rx:
        Option<mpsc::Receiver<Vec<crate::titlecard_textures::CookedBossTitleCardAssets>>>,
    titlecard_prewarm_map: Option<String>,
    last_boss_card_used_cooked: bool,
    player: Option<RuffleMoviePlayer>,
    background_menus: Option<BackgroundMenuState>,
    background_menu_errors: BTreeMap<BackgroundMenuKind, String>,
    stashed_bg_skills: Option<(SkillTreeBundle, u32)>,
    stashed_bg_map: Option<TacticalMapBundle>,
    stashed_bg_missions: Option<MissionLogBundle>,
    pending_movies: Vec<MovieDescriptor>,
    pending_bl2_hud: Option<PendingBl2Hud>,
    pending_hud_minimap: Option<HudMinimapMetadata>,
    bl2_hud: Option<Bl2HudDriver>,
    hud_skill_class_overlay: Option<Bl2HudSkillClassOverlay>,
    hud_ground_loot_card: Option<HudGroundLootCardView>,
    hud_world_waypoint: Option<WorldWaypointHudState>,
    last_ground_loot_card_key: Option<u64>,
    ground_loot_tween_remaining_sec: f32,
    boss_intro_active: bool,
    selected_vault_hunter: VaultHunterId,
    cooked_dir: Option<PathBuf>,
    status_swf_bytes: Option<Vec<u8>>,
    status_base_virtual_assets: Option<BTreeMap<String, Vec<u8>>>,
    pending_bl2_inventory: Option<PendingBl2Inventory>,
    bl2_inventory: Option<Bl2InventoryDriver>,
    inventory_movie: Option<MovieHandle>,
    inventory_boot_failed: bool,
    inventory_prewarm_ticks: u32,
    prewarm_inventory_key: Option<DiscreteInventoryKey>,
    inventory_presentation: InventoryPresentation,
    cached_inventory_layer: Option<CachedLayerEntry>,
    pending_bl2_skills: Option<PendingBl2Skills>,
    bl2_skills: Option<Bl2SkillsDriver>,
    skills_movie: Option<MovieHandle>,
    skills_boot_failed: bool,
    cached_skills_layer: Option<CachedLayerEntry>,
    skills_hover_gen: u64,
    pending_bl2_map: Option<PendingBl2Map>,
    bl2_map: Option<Bl2MapDriver>,
    map_movie: Option<MovieHandle>,
    map_boot_failed: bool,
    cached_map_layer: Option<CachedLayerEntry>,
    map_hover_gen: u64,
    pending_bl2_missions: Option<PendingBl2Missions>,
    bl2_missions: Option<Bl2MissionsDriver>,
    missions_movie: Option<MovieHandle>,
    missions_boot_failed: bool,
    cached_missions_layer: Option<CachedLayerEntry>,
    missions_hover_gen: u64,
    pending_bl2_challenges: Option<PendingBl2Challenges>,
    bl2_challenges: Option<Bl2ChallengesDriver>,
    challenges_movie: Option<MovieHandle>,
    challenges_boot_failed: bool,
    cached_challenges_layer: Option<CachedLayerEntry>,
    challenges_hover_gen: u64,
    pending_bl2_vendor: Option<PendingBl2Vendor>,
    pending_vendor_details: Option<VendorMovieDetails>,
    bl2_vendor: Option<Bl2VendorMovieDriver>,
    vendor_movie: Option<MovieHandle>,
    vendor_boot_failed: bool,
    cached_vendor_layer: Option<CachedLayerEntry>,
    vendor_last_size: (u32, u32),
    pending_bl2_pause: Option<PendingBl2Pause>,
    pause_virtual_assets: Option<BTreeMap<String, Vec<u8>>>,
    bl2_pause: Option<Bl2PauseMovieDriver>,
    pause_movie: Option<MovieHandle>,
    pause_boot_failed: bool,
    cached_pause_layer: Option<CachedLayerEntry>,
    cached_pause_backdrop: Option<((u32, u32), wgpu::Texture, wgpu::BindGroup)>,
    cached_pause_header_bg: Option<(MovieHandle, u64, wgpu::BindGroup)>,
    cached_pause_header_tilt: Option<Menu3dTilt>,
    cached_pause_header_split_y: f32,
    pause_last_size: (u32, u32),
    bl2_options: Option<Bl2OptionsMovieDriver>,
    options_movie: Option<MovieHandle>,
    options_boot_failed: bool,
    cached_options_layer: Option<CachedLayerEntry>,
    options_last_size: (u32, u32),
    options_swf_rx:
        Option<mpsc::Receiver<Result<crate::pause_movie::OptionsMenuSwfBundle, String>>>,
    prewarmed_options_bundle: Option<crate::pause_movie::OptionsMenuSwfBundle>,
    front_end_options_menu: Option<OptionsMenuState>,
    last_front_end_options_hash: Option<u64>,
    load_character_stage: Option<crate::load_character_movie::LoadCharacterMovieStage>,
    load_character_bundle: Option<crate::load_character_movie::LoadCharacterSwfBundle>,
    load_character_boot_failed: bool,
    last_front_end_state: Option<FrontEndMenuState>,
    front_end_open: bool,
    hide_hip_crosshair: bool,
    /// Gates `Bl2HudDriver::set_mission_tracker_unlocked` so pre-ECHO opening suppresses
    /// `p1.MissionNotifications` while non-opening maps keep it unlocked (Wave 7 W7-4/W7-6;
    /// **UNVERIFIED** live).
    mission_tracker_unlocked: bool,
    /// Live ADS blend (`0.0..=1.0`), scoped-optic flag, and sprint flag synced into
    /// [`Bl2HudDriver::set_ads_crosshair_state`] (`ORACLE-LIVE-1` `weapon_ads_rig.json`).
    ads_blend: f32,
    ads_scoped: bool,
    player_sprinting: bool,
    pending_bl2_fast_travel: Option<PendingBl2FastTravel>,
    bl2_fast_travel: Option<Bl2FastTravelMovieDriver>,
    fast_travel_movie: Option<MovieHandle>,
    fast_travel_boot_failed: bool,
    cached_fast_travel_layer: Option<CachedLayerEntry>,
    fast_travel_last_size: (u32, u32),
    pending_bl2_scope: Option<ScopeSwfBundle>,
    bl2_scope: Option<Bl2ScopeMovieDriver>,
    scope_movie: Option<MovieHandle>,
    /// External `UI_Mission.MissionInterface` modal movie handle owned by `PlayDrawer` so
    /// gameplay HUD passes (`encode_with_bl2_ui`) never composite a closed mission turn-in modal
    /// over live gameplay.
    mission_turn_in_movie: Option<MovieHandle>,
    scope_boot_failed: bool,
    cached_scope_layer: Option<CachedLayerEntry>,
    scope_last_size: (u32, u32),
    last_inventory_open: bool,
    inventory_hover_gen: u64,
    status_tabs: StatusMenuTabState,
    hud_movie: Option<MovieHandle>,
    watched_vars: Vec<(MovieHandle, String)>,
    last_size: (u32, u32),
    is_integrated_gpu: bool,
    hud_3d_wrap: bool,
    hud_warp: Hud3dWarp,
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
    ruffle_renders_total: u64,
    hud_cache_hits_total: u64,
    hud_cache_misses_total: u64,
    hud_cache: HudTextureCache,
    pending_marker_motion: bool,
    pending_boss_bar_motion: bool,
    /// Queued `ExternalInterface.call("PlaySpecialUISound", ...)` cue names (e.g. `"BootupLong"`,
    /// `"BootupShort"`) captured from `AdvanceReport.callbacks` for `PlayDrawer` to forward to Wwise.
    pending_special_ui_sounds: Vec<String>,
    /// Wave 37: Live ECHO Map fog-of-war grid, custom waypoint pin, exploration snapshot, and
    /// bounded projected POIs (`#1500` `sync_live_exploration_frame`; `UNVERIFIED`).
    echo_map_fog_grid: crate::map_movie::FogOfWarGrid,
    echo_map_custom_waypoint: Option<crate::map_movie::CustomWaypointPin>,
    echo_map_last_exploration: Option<crate::map_movie::LiveExplorationFrameState>,
    echo_map_active_pois: Vec<crate::map_movie::MapPoiMarker>,
    echo_map_last_centre: [f64; 2],
    echo_map_last_bounds: Option<crate::ui::ClipBounds>,
    echo_map_last_player_pos: [f32; 3],
    echo_map_last_heading_deg: f64,
    /// Wave 37: Live ECHO Missions tab difficulty badges & Main/Optional split (`#1500`; `UNVERIFIED`).
    echo_missions_live_summary: EchoMissionsLiveSummary,
    /// Wave 37: Live ECHO Skills tab Maya `0..=11/5` Class Mod boosts, Phaselock & Respec previews
    /// (`#1500`; `UNVERIFIED`).
    echo_skills_live_summary: EchoSkillsLiveSummary,
}

impl Default for WindowedUiLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowedUiLayer {
    pub fn new() -> Self {
        Self {
            compositor: None,
            device: None,
            queue: None,
            wgpu_instance: None,
            wgpu_adapter: None,
            target_format: None,
            titlecard_renderer: None,
            titlecard_prewarm_rx: None,
            titlecard_prewarm_map: None,
            last_boss_card_used_cooked: false,
            player: None,
            background_menus: None,
            background_menu_errors: BTreeMap::new(),
            stashed_bg_skills: None,
            stashed_bg_map: None,
            stashed_bg_missions: None,
            pending_movies: Vec::new(),
            pending_bl2_hud: None,
            pending_hud_minimap: None,
            bl2_hud: None,
            hud_skill_class_overlay: None,
            hud_ground_loot_card: None,
            hud_world_waypoint: None,
            last_ground_loot_card_key: None,
            ground_loot_tween_remaining_sec: 0.0,
            boss_intro_active: false,
            selected_vault_hunter: VaultHunterId::Siren,
            cooked_dir: None,
            status_swf_bytes: None,
            status_base_virtual_assets: None,
            pending_bl2_inventory: None,
            bl2_inventory: None,
            inventory_movie: None,
            inventory_boot_failed: false,
            inventory_prewarm_ticks: 0,
            prewarm_inventory_key: None,
            inventory_presentation: InventoryPresentation::default(),
            cached_inventory_layer: None,
            pending_bl2_skills: None,
            bl2_skills: None,
            skills_movie: None,
            skills_boot_failed: false,
            cached_skills_layer: None,
            skills_hover_gen: 0,
            pending_bl2_map: None,
            bl2_map: None,
            map_movie: None,
            map_boot_failed: false,
            cached_map_layer: None,
            map_hover_gen: 0,
            pending_bl2_missions: None,
            bl2_missions: None,
            missions_movie: None,
            missions_boot_failed: false,
            cached_missions_layer: None,
            missions_hover_gen: 0,
            pending_bl2_challenges: None,
            bl2_challenges: None,
            challenges_movie: None,
            challenges_boot_failed: false,
            cached_challenges_layer: None,
            challenges_hover_gen: 0,
            pending_bl2_vendor: None,
            pending_vendor_details: None,
            bl2_vendor: None,
            vendor_movie: None,
            vendor_boot_failed: false,
            cached_vendor_layer: None,
            vendor_last_size: DEFAULT_VIEWPORT_SIZE,
            pending_bl2_pause: None,
            pause_virtual_assets: None,
            bl2_pause: None,
            pause_movie: None,
            pause_boot_failed: false,
            cached_pause_layer: None,
            cached_pause_backdrop: None,
            cached_pause_header_bg: None,
            cached_pause_header_tilt: None,
            cached_pause_header_split_y: TITLE_MENU_HEADER_SPLIT_Y_RATIO,
            pause_last_size: DEFAULT_VIEWPORT_SIZE,
            bl2_options: None,
            options_movie: None,
            options_boot_failed: false,
            cached_options_layer: None,
            options_last_size: DEFAULT_VIEWPORT_SIZE,
            options_swf_rx: None,
            prewarmed_options_bundle: None,
            front_end_options_menu: None,
            last_front_end_options_hash: None,
            load_character_stage: None,
            load_character_bundle: None,
            load_character_boot_failed: false,
            last_front_end_state: None,
            front_end_open: false,
            hide_hip_crosshair: false,
            mission_tracker_unlocked: true,
            ads_blend: 0.0,
            ads_scoped: false,
            player_sprinting: false,
            pending_bl2_fast_travel: None,
            bl2_fast_travel: None,
            fast_travel_movie: None,
            fast_travel_boot_failed: false,
            cached_fast_travel_layer: None,
            fast_travel_last_size: DEFAULT_VIEWPORT_SIZE,
            pending_bl2_scope: None,
            bl2_scope: None,
            scope_movie: None,
            mission_turn_in_movie: None,
            scope_boot_failed: false,
            cached_scope_layer: None,
            scope_last_size: DEFAULT_VIEWPORT_SIZE,
            last_inventory_open: false,
            inventory_hover_gen: 0,
            status_tabs: StatusMenuTabState::default(),
            hud_movie: None,
            watched_vars: Vec::new(),
            last_size: DEFAULT_VIEWPORT_SIZE,
            is_integrated_gpu: false,
            hud_3d_wrap: true,
            hud_warp: Self::gameplay_hud_warp(),
            total_callbacks: 0,
            last_step_callbacks: 0,
            post_widget_init_due: false,
            last_error: None,
            ruffle_renders_total: 0,
            hud_cache_hits_total: 0,
            hud_cache_misses_total: 0,
            hud_cache: HudTextureCache::default(),
            pending_marker_motion: false,
            pending_boss_bar_motion: false,
            pending_special_ui_sounds: Vec::new(),
            echo_map_fog_grid: crate::map_movie::FogOfWarGrid::new(
                "",
                crate::map_movie::DEFAULT_FOG_CELL_WORLD_SIZE,
            ),
            echo_map_custom_waypoint: None,
            echo_map_last_exploration: None,
            echo_map_active_pois: Vec::new(),
            echo_map_last_centre: [0.0, 0.0],
            echo_map_last_bounds: None,
            echo_map_last_player_pos: [0.0, 0.0, 0.0],
            echo_map_last_heading_deg: 0.0,
            echo_missions_live_summary: EchoMissionsLiveSummary::default(),
            echo_skills_live_summary: EchoSkillsLiveSummary::build_from_tree(
                &MayaSkillTreeState::default(),
                0,
            ),
        }
    }

    /// Drains any queued `ExternalInterface.call("PlaySpecialUISound", ...)` sound names
    /// (e.g. `"BootupLong"`, `"BootupShort"`) emitted by active Flash HUD/menu timelines so
    /// [`PlayDrawer`] can forward them to the Wwise UI audio bus (**UNVERIFIED** live).
    pub fn drain_special_ui_sounds(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_special_ui_sounds)
    }

    /// Configures whether the active GPU adapter is an integrated or software GPU (`true` -> `1x`
    /// UI render targets for fast iGPU frame times; `false` -> `2x` crisp UI supersampling capped
    /// at `2560x1440` for discrete GPUs; lane UI-PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// Invalidates cached offscreen textures whenever the setting flips so the next rendered frame
    /// resizes Ruffle's backing textures cleanly without stale bind groups.
    pub fn set_integrated_gpu(&mut self, is_integrated: bool) {
        if self.is_integrated_gpu == is_integrated {
            return;
        }
        self.is_integrated_gpu = is_integrated;
        self.hud_cache.invalidate();
        self.cached_inventory_layer = None;
        self.cached_skills_layer = None;
        self.cached_map_layer = None;
        self.cached_missions_layer = None;
        self.cached_challenges_layer = None;
        self.cached_vendor_layer = None;
        self.cached_pause_layer = None;
        self.cached_pause_backdrop = None;
        self.cached_fast_travel_layer = None;
        self.cached_scope_layer = None;
        self.prewarm_inventory_key = None;
    }

    /// True when this UI layer is configured for an integrated/software GPU (`1x` offscreen UI
    /// targets) rather than `2x` crisp UI supersampling (capped at `2560x1440`) on discrete GPUs.
    pub const fn is_integrated_gpu(&self) -> bool {
        self.is_integrated_gpu
    }

    /// Computes the recommended offscreen Ruffle texture render size `(width, height)` for a
    /// logical swapchain `target_size` via [`crate::ui::recommended_ui_render_size`].
    pub fn ui_render_size(&self, target_size: (u32, u32)) -> (u32, u32) {
        recommended_ui_render_size(target_size.0, target_size.1, self.is_integrated_gpu)
    }

    /// Gameplay BL2 HUD 3D perspective warp used by [`WindowedUiLayer`].
    ///
    /// Delegates directly to [`Hud3dWarp::default_bl2_gameplay`] as the single source of truth so
    /// the windowed host and [`crate::ui`] share the exact 5-region seamless layout
    /// (**UNVERIFIED** against Scaleform's internal 3D matrices).
    pub fn gameplay_hud_warp() -> Hud3dWarp {
        Hud3dWarp::default_bl2_gameplay()
    }

    /// Active GPU 3D perspective [`Hud3dWarp`] configured for `UI_HUD/HUD.swf`.
    pub fn hud_warp(&self) -> &Hud3dWarp {
        &self.hud_warp
    }

    /// Effective GPU 3D perspective [`Hud3dWarp`] used at composite time: bypasses `Hud3dWarp`
    /// completely (returning [`Hud3dWarp::identity`]) whenever `boss_intro_active` is `true` or
    /// `p1.init` `"health"` bootup is actively playing so Boss Intro Title Cards and HUD bootup
    /// frames render 100% pixel-flat and un-sheared.
    pub fn effective_hud_warp(&self) -> Hud3dWarp {
        self.effective_hud_warp_for_state(None)
    }

    /// Effective GPU 3D perspective [`Hud3dWarp`] for a given [`Bl2HudState`]: returns
    /// [`Hud3dWarp::identity`] whenever `boss_intro_active` is `true`, `!hud_booted` (pre-ECHO
    /// opening), or `p1.init` `"health"` bootup is actively playing; otherwise extends the default
    /// 5-region gameplay visor warp with transient left/right side-popup regions (`p1.training` at
    /// `+25 deg` and `p1.slotmachine`/`p1.moneyRemoval` at `-22 deg`) while those clips are active
    /// (**UNVERIFIED** host calibration).
    pub fn effective_hud_warp_for_state(&self, bl2_state: Option<&Bl2HudState>) -> Hud3dWarp {
        if !self.hud_3d_wrap {
            return Hud3dWarp::identity();
        }
        resolve_effective_hud_warp(
            self.boss_intro_active,
            bl2_state,
            self.bl2_hud.as_ref(),
            &self.hud_warp,
        )
    }

    /// Enables or disables the curved 3D visor perspective wrap on gameplay HUD (`HostUserOptions::hud_3d_wrap`;
    /// when `false`, `effective_hud_warp_for_state` returns `Hud3dWarp::identity()`).
    pub fn set_hud_3d_wrap(&mut self, enabled: bool) {
        if self.hud_3d_wrap != enabled {
            self.hud_3d_wrap = enabled;
            self.hud_cache.invalidate();
        }
    }

    /// True when the curved 3D visor perspective wrap is enabled on gameplay HUD.
    pub const fn hud_3d_wrap(&self) -> bool {
        self.hud_3d_wrap
    }

    /// Tracks whether a Boss Intro Title Card (`Snapshot::boss_intro_card.is_some()`) is active.
    /// While active, [`WindowedUiLayer`] bypasses [`Hud3dWarp`] (rendering pixel-flat) and forces
    /// high-priority HUD animation pacing (`hud_has_active_animation() == true`).
    pub fn set_boss_intro_active(&mut self, active: bool) {
        if self.boss_intro_active != active {
            self.boss_intro_active = active;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// True when a Boss Intro Title Card is currently active (bypassing `Hud3dWarp`).
    pub const fn is_boss_intro_active(&self) -> bool {
        self.boss_intro_active
    }

    /// Synchronizes per-snapshot HUD flags (`boss_intro_card.is_some()`, `ground_loot_card`,
    /// `hud_skill_class`, `front_end_menu.is_some()`, `hide_hip_crosshair`) directly from a [`Snapshot`].
    pub fn sync_from_play_snapshot(&mut self, snapshot: &Snapshot) {
        self.set_boss_intro_active(snapshot.boss_intro_card.is_some());
        self.set_hud_skill_class_overlay(snapshot.hud_skill_class.clone());
        self.set_hud_ground_loot_card(snapshot.ground_loot_card.clone());
        self.set_front_end_open(snapshot.front_end_menu.is_some());
        self.set_hide_hip_crosshair(snapshot.hide_hip_crosshair);
        self.set_ads_crosshair_state(
            snapshot.active_ads_blend,
            snapshot.scope_overlay.is_some(),
            snapshot.player_sprinting,
        );
    }

    /// Replaces the GPU 3D perspective [`Hud3dWarp`] applied when compositing `UI_HUD/HUD.swf`
    /// and invalidates cached HUD bind groups so the new warp takes effect immediately.
    pub fn set_hud_warp(&mut self, warp: Hud3dWarp) {
        if self.hud_warp != warp {
            self.hud_warp = warp;
            self.hud_cache.invalidate();
        }
    }

    /// Creates a windowed UI layer pre-populated with movie descriptors to load on [`WindowedUiLayer::attach`].
    pub fn with_movies(movies: Vec<MovieDescriptor>) -> Self {
        let mut layer = Self::new();
        layer.pending_movies = movies;
        layer
    }

    /// Creates a windowed UI layer pre-populated with a converted Borderlands 2 `UI_HUD.HUD` bundle
    /// (`ow_assets::swf_movie::convert_hud_bundle`) driven by [`Bl2HudDriver`] on [`WindowedUiLayer::attach`].
    pub fn with_bl2_hud(bundle: HudSwfBundle) -> Self {
        let descriptor = MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf);
        Self::with_bl2_hud_movie(descriptor, bundle.virtual_assets)
    }

    /// Creates a windowed UI layer for a caller-supplied HUD movie descriptor and virtual asset table
    /// driven by [`Bl2HudDriver`] (also usable with synthetic fixtures in unit tests).
    pub fn with_bl2_hud_movie(
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        let mut layer = Self::new();
        layer.pending_bl2_hud = Some(PendingBl2Hud { descriptor, virtual_assets });
        layer
    }

    /// Attaches a converted Borderlands 2 `UI_StatusMenu.StatusMenu` bundle
    /// (`ow_assets::swf_movie::convert_status_menu_bundle`), kept dormant until Inventory is first
    /// opened so normal gameplay pays zero FPS overhead.
    pub fn with_bl2_inventory(mut self, bundle: StatusMenuSwfBundle) -> Self {
        self.set_bl2_inventory(bundle);
        self
    }

    /// Sets or replaces the queued native `UI_StatusMenu.StatusMenu` bundle (loaded lazily on first open).
    pub fn set_bl2_inventory(&mut self, bundle: StatusMenuSwfBundle) {
        self.status_swf_bytes = Some(bundle.status_menu_swf.clone());
        self.status_base_virtual_assets = Some(bundle.virtual_assets.clone());
        let descriptor = MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", bundle.status_menu_swf);
        self.set_bl2_inventory_movie(descriptor, bundle.virtual_assets);
    }

    /// Configures the installed `CookedPCConsole` directory so runtime Vault Hunter class selection can
    /// re-extract the active class's native skill tree on demand (lane WD-INT; **UNVERIFIED**).
    pub fn with_cooked_dir(mut self, cooked: PathBuf) -> Self {
        self.cooked_dir = Some(cooked);
        self
    }

    /// Optional cooked `Prop_TitleCard_02` GPU title-card renderer (lane L6-5; initialized lazily
    /// on the first boss intro card when `cooked_dir` is available).
    pub fn titlecard_renderer(&self) -> Option<&TitleCardTextureRenderer> {
        self.titlecard_renderer.as_ref()
    }

    /// Mutable access to the cooked `Prop_TitleCard_02` GPU title-card renderer (lane L6-5).
    pub fn titlecard_renderer_mut(&mut self) -> Option<&mut TitleCardTextureRenderer> {
        self.titlecard_renderer.as_mut()
    }

    /// Installs a caller-constructed [`TitleCardTextureRenderer`] (used by tests to verify cooked
    /// title-card dispatch without requiring a local game install).
    pub fn set_titlecard_renderer(&mut self, renderer: TitleCardTextureRenderer) {
        self.titlecard_renderer = Some(renderer);
    }

    /// True if the last active boss intro frame rendered via cooked `Prop_TitleCard_02` GPU
    /// textures rather than the `$WillowCompact` vector fallback in `HUD.swf`.
    pub const fn last_boss_card_used_cooked(&self) -> bool {
        self.last_boss_card_used_cooked
    }

/// Converts a live [`HudGroundLootCardView`] aimed in the 3D world into a rich floating
/// [`GroundLootCardSnapshot`] for `_root.__ow_weapon_card` (`Bl2HudDriver::set_ground_loot_card`;
/// **UNVERIFIED** host conversion).
pub(crate) fn ground_loot_card_snapshot_from_view(
    card: &HudGroundLootCardView,
) -> GroundLootCardSnapshot {
    let rarity_lower = card.rarity_name.trim().to_ascii_lowercase();
    let rarity_tier = if rarity_lower.contains("pearl") {
        6u8
    } else if rarity_lower.contains("e-tech")
        || rarity_lower.contains("etech")
        || rarity_lower.contains("seraph")
        || rarity_lower.contains("magenta")
    {
        5u8
    } else if rarity_lower.contains("legend") || rarity_lower.contains("orange") {
        4u8
    } else if rarity_lower.contains("epic")
        || rarity_lower.contains("very rare")
        || rarity_lower.contains("purple")
    {
        3u8
    } else if rarity_lower.contains("rare") || rarity_lower.contains("blue") {
        2u8
    } else if rarity_lower.contains("uncommon") || rarity_lower.contains("green") {
        1u8
    } else {
        0u8
    };
    let stat_rows: Vec<GroundLootStatRow> = card
        .stat_rows
        .iter()
        .take(crate::hud_movie::GROUND_LOOT_CARD_MAX_STAT_ROWS)
        .map(|row| {
            let delta = match row.compare {
                HudLootCompareArrow::Better => 1i8,
                HudLootCompareArrow::Worse => -1i8,
                HudLootCompareArrow::Equal | HudLootCompareArrow::None => 0i8,
            };
            GroundLootStatRow::new(row.label.clone(), row.value.clone(), delta)
        })
        .collect();
    let primary_prompt = card
        .action_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("[E] Pick Up")
        .to_string();
    GroundLootCardSnapshot {
        title: card.title.clone(),
        manufacturer: card.manufacturer.clone(),
        item_type: card.item_kind_label.clone(),
        rarity_tier,
        required_level: u8::try_from(card.level_req.min(99)).unwrap_or(99),
        cash_value: card.value_credits.min(99_999_999),
        stat_rows,
        element_label: card.element_label.clone(),
        element_rgb: None,
        red_flavor_text: None,
        primary_prompt,
        hold_prompt: Some("Hold [E] Equip".to_string()),
        hold_progress_0_to_1: 0.0,
    }
}

    /// Updates the ground-loot comparison item card synchronized onto [`Bl2HudDriver`]
    /// (`UI_HUD.HUD` `p1.outerequip.equipcard` + floating `_root.__ow_weapon_card`; lane WFG-INT /
    /// WF5 / WD-1; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    ///
    /// Whenever `card` transitions `None <-> Some` or changes item identity, arms the `0.35 s`
    /// ([`GROUND_LOOT_TWEEN_DURATION_SEC`]) 60 Hz slide-in/out tween timer.
    pub fn set_hud_ground_loot_card(&mut self, card: Option<HudGroundLootCardView>) {
        let next_key = card.as_ref().map(hash_ground_loot_card_key);
        if next_key != self.last_ground_loot_card_key {
            self.last_ground_loot_card_key = next_key;
            self.ground_loot_tween_remaining_sec = GROUND_LOOT_TWEEN_DURATION_SEC;
        }
        if self.hud_ground_loot_card != card {
            if let Some(driver) = self.bl2_hud.as_mut() {
                driver.sync_ground_loot_card(card.as_ref());
                let weapon_snap = card.as_ref().map(Self::ground_loot_card_snapshot_from_view);
                driver.set_ground_loot_card(weapon_snap.as_ref());
            }
            self.hud_ground_loot_card = card;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Remaining seconds of the 60 Hz `p1.outerequip` ground-loot card slide-in/out tween (`0.0` when settled).
    pub const fn ground_loot_tween_remaining_sec(&self) -> f32 {
        self.ground_loot_tween_remaining_sec
    }

    /// Last observed identity hash of `hud_ground_loot_card` (`None` when no ground loot card is aimed).
    pub const fn last_ground_loot_card_key(&self) -> Option<u64> {
        self.last_ground_loot_card_key
    }

    /// Advances the `p1.outerequip` ground-loot card tween timer by `dt` seconds (ignoring non-finite or `<= 0.0`).
    pub fn step_ground_loot_tween(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 && self.ground_loot_tween_remaining_sec > 0.0 {
            self.ground_loot_tween_remaining_sec =
                (self.ground_loot_tween_remaining_sec - dt).max(0.0);
        }
    }

    /// Updates the projected 3D world-space mission waypoint pushed onto `UI_HUD/HUD.swf`'s
    /// native `"objective clip"` (`_root.WorldSpaceClip.SubPanel.ow_obj0`) whenever `bl2_state`
    /// does not already specify `world_waypoint` directly (lane L7-4, **UNVERIFIED** live).
    ///
    /// Only discrete visibility (`None <-> Some`) or primary/optional changes invalidate
    /// [`HudCadence`] immediately; continuous camera-pan coordinates flow through
    /// [`hud_has_active_animation`] so Ruffle stays strictly capped at
    /// [`HUD_ACTIVE_REFRESH_INTERVAL_SEC`] (`30 Hz`; **UNVERIFIED** host cadence tuning).
    pub fn set_world_waypoint(&mut self, waypoint: Option<WorldWaypointHudState>) {
        let prev_discrete = world_waypoint_discrete_key(self.hud_world_waypoint);
        let next_discrete = world_waypoint_discrete_key(waypoint);
        self.hud_world_waypoint = waypoint;
        if prev_discrete != next_discrete {
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Returns the last 3D world-space mission waypoint set via [`Self::set_world_waypoint`].
    pub const fn world_waypoint(&self) -> Option<WorldWaypointHudState> {
        self.hud_world_waypoint
    }

    /// Queues a native BL2 `UI_Scopes.Scopes` [`ScopeSwfBundle`] for strictly lazy first-ADS load
    /// (zero startup or hip-fire overhead; lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn queue_bl2_scope_bundle(&mut self, bundle: ScopeSwfBundle) {
        self.pending_bl2_scope = Some(bundle);
        self.scope_boot_failed = false;
    }

    /// Builder attaching a native BL2 `UI_Scopes.Scopes` [`ScopeSwfBundle`] for lazy scoped ADS rendering.
    pub fn with_bl2_scope(mut self, bundle: ScopeSwfBundle) -> Self {
        self.queue_bl2_scope_bundle(bundle);
        self
    }

    /// True when a native BL2 `UI_Scopes.Scopes` bundle is queued, extracting in background, or loaded.
    pub fn has_bl2_scope(&self) -> bool {
        self.pending_bl2_scope.is_some()
            || self.bl2_scope.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Scope)
    }

    /// True when the native BL2 `UI_Scopes.Scopes` driver has booted and cached a scope texture.
    pub fn is_bl2_scope_ready(&self) -> bool {
        self.bl2_scope
            .as_ref()
            .is_some_and(Bl2ScopeMovieDriver::is_booted)
            && self.cached_scope_layer.is_some()
    }

    /// Updates the pending [`Bl2HudSkillClassOverlay`] applied onto [`Bl2HudDriver`] (6-Vault-Hunter
    /// class icon, active ability drain, kill-skill/action-skill buff slots, and shield-break pulse;
    /// lane WD-INT / WD7, **UNVERIFIED** live for non-Siren classes).
    pub fn set_hud_skill_class_overlay(&mut self, overlay: Option<Bl2HudSkillClassOverlay>) {
        if self.hud_skill_class_overlay != overlay {
            if let Some(driver) = self.bl2_hud.as_mut() {
                if let Some(ref ov) = overlay {
                    driver.apply_skill_class_state(ov);
                } else {
                    driver.clear_skill_class_state();
                }
            }
            self.hud_skill_class_overlay = overlay;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Tracks whether the Front-End Main Menu (`TitleMenusClik.swf`) is currently open so
    /// `UI_HUD/HUD.swf` (health/shield/ammo/XP) is never rendered behind or over the title screen
    /// (lane WE-INT; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn set_front_end_open(&mut self, open: bool) {
        if self.front_end_open != open {
            self.front_end_open = open;
            self.hud_cache.invalidate();
        }
    }

    /// True when the Front-End Main Menu is open and live in-game HUD movies are suppressed.
    pub const fn is_front_end_open(&self) -> bool {
        self.front_end_open
    }

    /// Updates the live multi-category [`OptionsMenuState`] synced into the real cooked
    /// `UI_Options.Options` SWF (or `TitleMenusClik` interactive fallback when no install is
    /// attached) whenever `FrontEndPage::Options` is open.
    pub fn set_front_end_options_menu(&mut self, options: Option<OptionsMenuState>) {
        self.front_end_options_menu = options;
    }

    /// Returns `true` when the real `UI_Options.Options` SWF is booted and ready.
    pub fn is_bl2_options_ready(&self) -> bool {
        self.bl2_options
            .as_ref()
            .is_some_and(Bl2OptionsMovieDriver::is_booted)
    }

    /// Read-only hover hit-test for the active Options screen without mutating
    /// `options_menu.selected`, preventing drawer-vs-world snap-back flicker (**UNVERIFIED**).
    pub fn hit_test_options_hover(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &OptionsMenuState,
    ) -> Option<usize> {
        if let Some(opt) = self.bl2_options.as_ref().filter(|d| d.is_booted()) {
            return opt.hover_index_at(norm_x, norm_y, options_menu);
        }
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_options_hover_index_at(norm_x, norm_y, options_menu))
    }

    /// Hover hit-test for the active Options screen (prefers real `UI_Options.Options`, falls back
    /// cleanly to `Bl2PauseMovieDriver::front_end_options_hover_at`).
    pub fn handle_options_hover(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<usize> {
        if let Some(opt) = self.bl2_options.as_ref().filter(|d| d.is_booted()) {
            return opt.hover_at(norm_x, norm_y, options_menu);
        }
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_options_hover_at(norm_x, norm_y, options_menu))
    }

    /// Click hit-test for the active Options screen (prefers real `UI_Options.Options`, falls back
    /// cleanly to `Bl2PauseMovieDriver::front_end_options_click_at`).
    pub fn handle_options_click(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<OptionsMenuAction> {
        if let Some(opt) = self.bl2_options.as_ref().filter(|d| d.is_booted()) {
            return opt.click_at(norm_x, norm_y, options_menu);
        }
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_options_click_at(norm_x, norm_y, options_menu))
    }

    /// Controls visibility of the native Scaleform `UI_HUD.HUD` outer hip-fire crosshair
    /// (`p1.crosshairs.outer._visible`) during Aim Down Sights / magnifying scope zoom.
    ///
    /// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live 16 ms zoom trace):
    /// `p1.crosshairs._visible` stays `true` while `p1.crosshairs.outer._visible` flips `false`
    /// once full ADS zoom settles (`ZST_Zoomed`).
    pub fn set_hide_hip_crosshair(&mut self, hide: bool) {
        if self.hide_hip_crosshair != hide {
            self.hide_hip_crosshair = hide;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Forwards top-right mission tracker unlock gating (`p1.MissionNotifications`) into
    /// [`Bl2HudDriver::set_mission_tracker_unlocked`] (Wave 7 W7-4/W7-6; **UNVERIFIED** live).
    pub fn set_mission_tracker_unlocked(&mut self, unlocked: bool) {
        if self.mission_tracker_unlocked != unlocked {
            self.mission_tracker_unlocked = unlocked;
            self.hud_cache.cadence.invalidate();
        }
        if let Some(driver) = self.bl2_hud.as_mut() {
            driver.set_mission_tracker_unlocked(unlocked);
        }
    }

    /// Synchronizes live ADS blend (`0.0..=1.0`), scoped-optic flag, and sprint flag for
    /// [`Bl2HudDriver::set_ads_crosshair_state`] so `p1.crosshairs.outer._visible` hides cleanly
    /// during full ADS (`>= 0.85`), scoped zoom, or sprint and restores on hipfire
    /// (`ORACLE-LIVE-1` `weapon_ads_rig.json`).
    pub fn set_ads_crosshair_state(&mut self, ads_blend: f32, scoped: bool, sprinting: bool) {
        let clean_blend = if ads_blend.is_finite() {
            ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let prev_suppressed = self.is_outer_crosshair_suppressed();
        self.ads_blend = clean_blend;
        self.ads_scoped = scoped;
        self.player_sprinting = sprinting;
        if let Some(driver) = self.bl2_hud.as_mut() {
            driver.set_ads_crosshair_state(clean_blend, scoped, sprinting);
        }
        if prev_suppressed != self.is_outer_crosshair_suppressed() {
            self.hud_cache.cadence.invalidate();
        }
    }

    /// True when `p1.crosshairs.outer._visible` should be suppressed due to explicit hip-crosshair
    /// hide, full ADS (`>= HUD_ADS_CROSSHAIR_HIDE_THRESHOLD`), scoped zoom, or sprinting.
    pub fn is_outer_crosshair_suppressed(&self) -> bool {
        self.hide_hip_crosshair
            || self.ads_scoped
            || self.player_sprinting
            || (self.ads_blend.is_finite()
                && self.ads_blend >= crate::hud_movie::HUD_ADS_CROSSHAIR_HIDE_THRESHOLD)
    }

    /// Current active Vault Hunter class ID tracked for Skills tab extraction (lane WD-INT; **UNVERIFIED**).
    pub const fn selected_vault_hunter(&self) -> VaultHunterId {
        self.selected_vault_hunter
    }

    /// Switches the Skills tab's loaded skill tree when the player selects another Vault Hunter class
    /// (cleanly keeping the existing Siren tree as fallback when installed class packages are absent or
    /// synthetic; lane WD-INT, **UNVERIFIED**).
    pub fn switch_vault_hunter_skill_tree(&mut self, hunter: VaultHunterId) -> bool {
        if hunter == self.selected_vault_hunter {
            return false;
        }
        self.selected_vault_hunter = hunter;
        let Some(cooked) = self.cooked_dir.as_deref() else {
            return false;
        };
        let Ok(bundle) = ow_assets::skill_tree::extract_vault_hunter_skill_tree(cooked, hunter) else {
            return false;
        };
        let level = self.status_tabs.skills.player_level().max(1);
        self.status_tabs.skills = MayaSkillTreeState::from_skill_tree_bundle(&bundle, level);
        if let (Some(swf_bytes), Some(base_assets)) = (
            self.status_swf_bytes.as_ref(),
            self.status_base_virtual_assets.as_ref(),
        ) {
            let mut merged_assets = base_assets.clone();
            merged_assets.extend(bundle.virtual_assets.clone());
            // Unload any previously booted class skills movie so the next Skills open boots the new class cleanly.
            if let (Some(player), Some(old_handle)) = (self.player.as_mut(), self.skills_movie.take()) {
                let _ = player.close(old_handle, true);
            }
            self.bl2_skills = None;
            self.cached_skills_layer = None;
            self.set_bl2_skills_movie(
                MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf_bytes.clone()),
                merged_assets,
                &bundle,
            );
            self.hud_cache.invalidate();
        }
        true
    }

    /// Builder variant of [`Self::set_bl2_inventory_movie`] (usable with synthetic fixtures in tests).
    pub fn with_bl2_inventory_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        self.set_bl2_inventory_movie(descriptor, virtual_assets);
        self
    }

    /// Queues a caller-supplied `StatusMenu` movie descriptor and virtual asset table for lazy first-open load.
    pub fn set_bl2_inventory_movie(
        &mut self,
        descriptor: MovieDescriptor,
        mut virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        if let Some(skills) = self.pending_bl2_skills.as_ref() {
            for (key, bytes) in &skills.virtual_assets {
                if key.to_ascii_lowercase().contains("characterportraits") {
                    virtual_assets
                        .entry(key.clone())
                        .or_insert_with(|| bytes.clone());
                }
            }
        }
        if let Some(base) = self.status_base_virtual_assets.as_mut() {
            for (key, bytes) in &virtual_assets {
                if key.to_ascii_lowercase().contains("characterportraits") {
                    base.entry(key.clone()).or_insert_with(|| bytes.clone());
                }
            }
            for (key, bytes) in base.iter() {
                if key.to_ascii_lowercase().contains("characterportraits") {
                    virtual_assets
                        .entry(key.clone())
                        .or_insert_with(|| bytes.clone());
                }
            }
        }
        self.pending_bl2_inventory = Some(PendingBl2Inventory { descriptor, virtual_assets });
        self.inventory_boot_failed = false;
        self.inventory_prewarm_ticks = 0;
        self.prewarm_inventory_key = None;
    }

    /// Attaches a dedicated native BL2 `UI_StatusMenu.StatusMenu` `"skills"` movie descriptor,
    /// merged virtual assets (`StatusMenu` + skill icons/portrait), and [`SkillTreeBundle`], kept
    /// strictly dormant until the player switches to [`StatusMenuTab::Skills`] (zero startup cost).
    pub fn with_bl2_skills_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: SkillTreeBundle,
    ) -> Self {
        self.set_bl2_skills_movie(descriptor, virtual_assets, &bundle);
        self
    }

    /// Sets or replaces the queued native BL2 `"skills"` movie descriptor and metadata for lazy
    /// load on first switch to [`StatusMenuTab::Skills`].
    pub fn set_bl2_skills_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: &SkillTreeBundle,
    ) {
        // Forward decoded character portrait SWFs (`UI_CharacterPortraits/*` / DLC variants) into
        // `pending_bl2_inventory` and `status_base_virtual_assets` so `inventory.SetPortrait(...)`
        // resolves Maya's portrait beside `EQUIPPED` just like `08_real_status_inventory.png`.
        for (key, bytes) in virtual_assets.iter().chain(bundle.virtual_assets.iter()) {
            if key.to_ascii_lowercase().contains("characterportraits") {
                if let Some(inv) = self.pending_bl2_inventory.as_mut() {
                    inv.virtual_assets
                        .entry(key.clone())
                        .or_insert_with(|| bytes.clone());
                }
                if let Some(base) = self.status_base_virtual_assets.as_mut() {
                    base.entry(key.clone()).or_insert_with(|| bytes.clone());
                }
            }
        }
        self.pending_bl2_skills = Some(PendingBl2Skills {
            descriptor,
            virtual_assets,
            metadata: SkillsMovieMetadata::from_bundle(bundle),
        });
        self.skills_boot_failed = false;
    }

    /// Attaches a dedicated native BL2 `UI_StatusMenu.StatusMenu` `"map"` movie descriptor,
    /// merged virtual assets (`StatusMenu` + tactical map SWFs), and [`TacticalMapBundle`], kept
    /// strictly dormant until the player switches to [`StatusMenuTab::Map`].
    pub fn with_bl2_map_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: &TacticalMapBundle,
    ) -> Self {
        self.set_bl2_map_movie(descriptor, virtual_assets, bundle);
        self
    }

    /// Sets or replaces the queued native BL2 `"map"` movie descriptor and metadata for lazy load
    /// on first switch to [`StatusMenuTab::Map`].
    pub fn set_bl2_map_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: &TacticalMapBundle,
    ) {
        // Also merge the level's tactical map SWF assets and metadata into the native HUD movie
        // so `p1.minimapEcho.minimap` renders BL2's real rotating tactical map floorplan.
        if let Some(pending_hud) = self.pending_bl2_hud.as_mut() {
            for (k, v) in &bundle.virtual_assets {
                pending_hud
                    .virtual_assets
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        let minimap_meta = HudMinimapMetadata::from_bundle(bundle);
        if let Some(driver) = self.bl2_hud.as_mut() {
            driver.set_minimap_metadata(minimap_meta);
        } else {
            self.pending_hud_minimap = Some(minimap_meta);
        }
        self.pending_bl2_map = Some(PendingBl2Map {
            descriptor,
            virtual_assets,
            metadata: MapMovieMetadata::from_bundle(bundle),
        });
        self.map_boot_failed = false;
    }

    /// Attaches a dedicated native BL2 `UI_StatusMenu.StatusMenu` `"missionlog"` movie descriptor,
    /// virtual assets, and [`MissionLogBundle`], kept strictly dormant until the player switches to
    /// [`StatusMenuTab::MissionLog`].
    pub fn with_bl2_missions_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: MissionLogBundle,
    ) -> Self {
        self.set_bl2_missions_movie(descriptor, virtual_assets, bundle);
        self
    }

    /// Sets or replaces the queued native BL2 `"missionlog"` movie descriptor and bundle for lazy
    /// load on first switch to [`StatusMenuTab::MissionLog`].
    pub fn set_bl2_missions_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        bundle: MissionLogBundle,
    ) {
        self.pending_bl2_missions = Some(PendingBl2Missions {
            descriptor,
            virtual_assets,
            bundle,
        });
        self.missions_boot_failed = false;
    }

    /// Attaches a dedicated native BL2 `UI_StatusMenu.StatusMenu` `"challenges"` (Tab 5: Badass
    /// Rank) movie descriptor and virtual assets, kept strictly dormant until the player switches
    /// to [`StatusMenuTab::BadassRank`].
    pub fn with_bl2_challenges_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        self.set_bl2_challenges_movie(descriptor, virtual_assets);
        self
    }

    /// Sets or replaces the queued native BL2 `"challenges"` movie descriptor for lazy load on
    /// first switch to [`StatusMenuTab::BadassRank`].
    pub fn set_bl2_challenges_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        self.pending_bl2_challenges = Some(PendingBl2Challenges {
            descriptor,
            virtual_assets,
        });
        self.challenges_boot_failed = false;
    }

    /// Queues a native BL2 `UI_VendingMachine/VendingMachineInterface.swf` movie descriptor and
    /// virtual asset table for strictly lazy first-open load (zero startup/gameplay cost; Wave 2,
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn queue_bl2_vendor_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        self.pending_bl2_vendor = Some(PendingBl2Vendor {
            descriptor,
            virtual_assets,
        });
        self.vendor_boot_failed = false;
        self.cached_vendor_layer = None;
    }

    /// Builder convenience queueing a [`VendingMachineSwfBundle`] onto this layer.
    pub fn with_bl2_vendor(mut self, bundle: VendingMachineSwfBundle) -> Self {
        let descriptor = MovieDescriptor::new(
            "UI_VendingMachine/VendingMachineInterface.swf",
            bundle.vending_swf,
        );
        self.queue_bl2_vendor_movie(descriptor, bundle.virtual_assets);
        self
    }

    /// Queues a native BL2 `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf` Pause Menu movie
    /// descriptor and virtual asset table for strictly lazy first-open load (zero startup/gameplay
    /// cost; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn queue_bl2_pause_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        self.pending_bl2_pause = Some(PendingBl2Pause {
            descriptor,
            virtual_assets,
        });
        self.pause_boot_failed = false;
        self.cached_pause_layer = None;
        self.cached_pause_backdrop = None;
    }

    /// Builder convenience queueing a [`PauseMenuSwfBundle`] onto this layer.
    pub fn with_bl2_pause(mut self, bundle: PauseMenuSwfBundle) -> Self {
        let descriptor = MovieDescriptor::new(
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
            bundle.pause_swf,
        );
        self.queue_bl2_pause_movie(descriptor, bundle.virtual_assets);
        self
    }

    /// Queues a native BL2 `UI_FastTravelStation/FastTravelStation.swf` Fast Travel movie descriptor
    /// and virtual asset table for strictly lazy first-open load (zero startup/gameplay cost; Wave 2,
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn queue_bl2_fast_travel_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        self.pending_bl2_fast_travel = Some(PendingBl2FastTravel {
            descriptor,
            virtual_assets,
        });
        self.fast_travel_boot_failed = false;
        self.cached_fast_travel_layer = None;
    }

    /// Builder convenience queueing a [`FastTravelSwfBundle`] onto this layer.
    pub fn with_bl2_fast_travel(mut self, bundle: FastTravelSwfBundle) -> Self {
        let descriptor = MovieDescriptor::new(
            "UI_FastTravelStation/FastTravelStation.swf",
            bundle.fast_travel_swf,
        );
        self.queue_bl2_fast_travel_movie(descriptor, bundle.virtual_assets);
        self
    }

    /// Creates a windowed UI layer around a caller-constructed [`RuffleMoviePlayer`] (e.g. from tests or
    /// `SLICE-GATE-HOST` with a shared `wgpu::Instance` / `wgpu::Adapter`).
    pub fn with_player(player: RuffleMoviePlayer) -> Self {
        let hud_movie = player.active_handles().first().copied();
        let mut layer = Self::new();
        layer.player = Some(player);
        layer.hud_movie = hud_movie;
        layer
    }

    pub fn queue_movie(&mut self, descriptor: MovieDescriptor) {
        self.hud_cache.invalidate();
        self.pending_movies.push(descriptor);
    }

    pub fn player(&self) -> Option<&RuffleMoviePlayer> {
        self.player.as_ref()
    }

    pub fn player_mut(&mut self) -> Option<&mut RuffleMoviePlayer> {
        // Direct mutation (load/close/resize) may replace underlying movie textures, so drop cached views first.
        self.hud_cache.invalidate();
        self.cached_inventory_layer = None;
        self.cached_skills_layer = None;
        self.cached_map_layer = None;
        self.cached_missions_layer = None;
        self.cached_challenges_layer = None;
        self.cached_vendor_layer = None;
        self.cached_pause_layer = None;
        self.cached_pause_backdrop = None;
        self.cached_fast_travel_layer = None;
        self.player.as_mut()
    }

    pub fn set_mission_turn_in_movie(&mut self, handle: Option<MovieHandle>) {
        self.mission_turn_in_movie = handle;
    }

    pub fn compositor(&self) -> Option<&UiCompositor> {
        self.compositor.as_ref()
    }

    /// Preferred render-pass texture format used by the attached [`UiCompositor`] for Scaleform
    /// sRGB-space blending (`Bgra8Unorm` / `Rgba8Unorm` when direct non-sRGB blending is available).
    pub fn ui_composite_format(&self) -> Option<wgpu::TextureFormat> {
        self.compositor.as_ref().map(UiCompositor::composite_format)
    }

    /// Returns `true` when the attached [`UiCompositor`] routes Scaleform compositing through the
    /// direct non-sRGB (`fs_srgb_target`) sRGB-space blend path (matching BL2's live-confirmed
    /// `ORACLE-LIVE-3` `WillowHUDGFxMovie_4.bEnableGammaCorrection = False`).
    pub fn uses_direct_srgb_blend(&self) -> bool {
        self.compositor
            .as_ref()
            .is_some_and(UiCompositor::uses_direct_srgb_blend)
    }

    pub fn bl2_hud_driver(&self) -> Option<&Bl2HudDriver> {
        self.bl2_hud.as_ref()
    }

    pub fn bl2_inventory_driver(&self) -> Option<&Bl2InventoryDriver> {
        self.bl2_inventory.as_ref()
    }

    pub fn bl2_skills_driver(&self) -> Option<&Bl2SkillsDriver> {
        self.bl2_skills.as_ref()
    }

    pub fn bl2_map_driver(&self) -> Option<&Bl2MapDriver> {
        self.bl2_map.as_ref()
    }

    pub fn bl2_missions_driver(&self) -> Option<&Bl2MissionsDriver> {
        self.bl2_missions.as_ref()
    }

    pub fn bl2_challenges_driver(&self) -> Option<&Bl2ChallengesDriver> {
        self.bl2_challenges.as_ref()
    }

    pub fn bl2_vendor_driver(&self) -> Option<&Bl2VendorMovieDriver> {
        self.bl2_vendor.as_ref()
    }

    pub fn bl2_pause_driver(&self) -> Option<&Bl2PauseMovieDriver> {
        self.bl2_pause.as_ref()
    }

    pub fn bl2_fast_travel_driver(&self) -> Option<&Bl2FastTravelMovieDriver> {
        self.bl2_fast_travel.as_ref()
    }

    /// Queues parallel background extraction for secondary Scaleform menus (`StatusMenu`,
    /// `Skills`, `Map`, `Missions`, `Vendor`, `Pause`, `FastTravel`, `Scope`) so Frame 1 never
    /// blocks waiting on unopened menus (Wave 6 Lane W6-3, AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// Completed menus attach into their dormant slots via [`Self::poll_background_menu_loads`]
    /// with zero main-thread stutter and zero Ruffle boot overhead until first open. If the player
    /// opens any menu before its background worker finishes, [`Self::ensure_background_menu_ready`]
    /// claims or awaits ONLY that single menu slot synchronously.
    pub fn queue_background_menu_extractors(&mut self, extractors: BackgroundMenuExtractors) {
        if extractors.is_empty() {
            return;
        }
        // Drain any completed menus from an earlier batch before replacing the coordinator.
        let _ = self.poll_background_menu_loads();
        if let Some(prev) = self.background_menus.take() {
            prev.cancelled.store(true, Ordering::Release);
        }

        // Ordered by likelihood of early player open (`StatusMenu` and `Pause` first).
        let mut ordered_jobs: Vec<(BackgroundMenuKind, Arc<MenuJobSlot>)> = Vec::with_capacity(8);
        let mut slots: BTreeMap<BackgroundMenuKind, Arc<MenuJobSlot>> = BTreeMap::new();
        let mut pending_kinds: BTreeSet<BackgroundMenuKind> = BTreeSet::new();

        let mut push_job = |kind: BackgroundMenuKind, f: BoxedPayloadExtractor| {
            let slot = Arc::new(MenuJobSlot::new(f));
            self.background_menu_errors.remove(&kind);
            pending_kinds.insert(kind);
            slots.insert(kind, Arc::clone(&slot));
            ordered_jobs.push((kind, slot));
        };

        if let Some(f) = extractors.status_menu {
            push_job(
                BackgroundMenuKind::StatusMenu,
                Box::new(move || f().map(BackgroundMenuPayload::StatusMenu)),
            );
        }
        if let Some(f) = extractors.pause {
            push_job(
                BackgroundMenuKind::Pause,
                Box::new(move || f().map(BackgroundMenuPayload::Pause)),
            );
        }
        if let Some((player_level, f)) = extractors.skills {
            push_job(
                BackgroundMenuKind::Skills,
                Box::new(move || {
                    f().map(|bundle| BackgroundMenuPayload::Skills {
                        bundle,
                        player_level,
                    })
                }),
            );
        }
        if let Some(f) = extractors.map {
            push_job(
                BackgroundMenuKind::Map,
                Box::new(move || f().map(BackgroundMenuPayload::Map)),
            );
        }
        if let Some(f) = extractors.missions {
            push_job(
                BackgroundMenuKind::Missions,
                Box::new(move || f().map(BackgroundMenuPayload::Missions)),
            );
        }
        if let Some(f) = extractors.vendor {
            push_job(
                BackgroundMenuKind::Vendor,
                Box::new(move || f().map(BackgroundMenuPayload::Vendor)),
            );
        }
        if let Some(f) = extractors.fast_travel {
            push_job(
                BackgroundMenuKind::FastTravel,
                Box::new(move || f().map(BackgroundMenuPayload::FastTravel)),
            );
        }
        if let Some(f) = extractors.scope {
            push_job(
                BackgroundMenuKind::Scope,
                Box::new(move || f().map(BackgroundMenuPayload::Scope)),
            );
        }

        let (ready_tx, ready_rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(ordered_jobs.len());

        let worker_handle = std::thread::Builder::new()
            .name("ow-ui-bg-menus".to_string())
            .spawn(move || {
                let next_idx = AtomicUsize::new(0);
                let jobs_ref = &ordered_jobs;
                let tx_ref = &ready_tx;
                let cancel_ref = &worker_cancelled;
                std::thread::scope(|scope| {
                    for _ in 0..worker_count {
                        let idx_ref = &next_idx;
                        scope.spawn(move || loop {
                            if cancel_ref.load(Ordering::Acquire) {
                                break;
                            }
                            let idx = idx_ref.fetch_add(1, Ordering::Relaxed);
                            if idx >= jobs_ref.len() {
                                break;
                            }
                            let (kind, ref slot) = jobs_ref[idx];
                            if let Some(extractor) = slot.try_claim() {
                                slot.run_claimed(extractor);
                                let _ = tx_ref.send(kind);
                            }
                        });
                    }
                });
            })
            .ok();

        self.background_menus = Some(BackgroundMenuState {
            slots,
            ready_rx,
            pending_kinds,
            cancelled,
            _worker_handle: worker_handle,
        });
    }

    /// Builder variant of [`Self::queue_background_menu_extractors`].
    pub fn with_background_menu_extractors(
        mut self,
        extractors: BackgroundMenuExtractors,
    ) -> Self {
        self.queue_background_menu_extractors(extractors);
        self
    }

    /// Configures `cooked_dir` (when unset) and starts parallel background extraction for the
    /// secondary menus selected by `config`.
    pub fn queue_background_menu_config(&mut self, config: BackgroundMenuExtractConfig) {
        if self.cooked_dir.is_none() {
            self.cooked_dir = Some(config.cooked_dir.clone());
        }
        self.queue_background_menu_extractors(config.into_extractors());
    }

    /// Builder variant of [`Self::queue_background_menu_config`].
    pub fn with_background_menu_config(mut self, config: BackgroundMenuExtractConfig) -> Self {
        self.queue_background_menu_config(config);
        self
    }

    /// Number of background menu extractors still queued or in flight.
    pub fn background_menu_pending_count(&self) -> usize {
        self.background_menus
            .as_ref()
            .map_or(0, |bg| bg.pending_kinds.len())
    }

    /// True when `kind` has an unfinished background extractor queued on this layer.
    pub fn is_background_menu_pending(&self, kind: BackgroundMenuKind) -> bool {
        self.background_menus
            .as_ref()
            .is_some_and(|bg| bg.pending_kinds.contains(&kind))
    }

    /// Last background extraction error recorded for `kind`, if its extractor failed.
    pub fn background_menu_error(&self, kind: BackgroundMenuKind) -> Option<&str> {
        self.background_menu_errors.get(&kind).map(String::as_str)
    }

    /// Applies a completed [`SkillTreeBundle`] into `self.status_tabs.skills` (preserving any
    /// points already allocated by the player if they opened Skills before background delivery)
    /// and queues the native Skills movie whenever `StatusMenu` base bytes are ready.
    fn attach_background_skills(&mut self, bundle: SkillTreeBundle, player_level: u32) {
        let existing_spent = self.status_tabs.skills.total_points_spent();
        if existing_spent == 0 {
            let level = player_level.max(self.status_tabs.skills.player_level()).max(1);
            let prev_avail = self.status_tabs.skills.available_points();
            let mut next = MayaSkillTreeState::from_skill_tree_bundle(&bundle, level);
            if prev_avail > next.available_points() {
                next.set_available_points(prev_avail);
            }
            self.status_tabs.skills = next;
        }
        if let (Some(swf_bytes), Some(base_assets)) = (
            self.status_swf_bytes.as_ref(),
            self.status_base_virtual_assets.as_ref(),
        ) {
            let mut merged = base_assets.clone();
            merged.extend(bundle.virtual_assets.clone());
            self.set_bl2_skills_movie(
                MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf_bytes.clone()),
                merged,
                &bundle,
            );
        } else {
            self.stashed_bg_skills = Some((bundle, player_level));
        }
    }

    fn attach_background_map(&mut self, bundle: TacticalMapBundle) {
        // Immediately hook HUD minimap metadata even if `StatusMenu` hasn't finished yet.
        let minimap_meta = HudMinimapMetadata::from_bundle(&bundle);
        if let Some(pending_hud) = self.pending_bl2_hud.as_mut() {
            for (k, v) in &bundle.virtual_assets {
                pending_hud
                    .virtual_assets
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        if let Some(player) = self.player.as_mut() {
            let _ = player.register_virtual_assets(bundle.virtual_assets.clone());
        }
        if let Some(driver) = self.bl2_hud.as_mut() {
            driver.set_minimap_metadata(minimap_meta);
            self.hud_cache.cadence.invalidate();
        } else {
            self.pending_hud_minimap = Some(minimap_meta);
        }

        if let (Some(swf_bytes), Some(base_assets)) = (
            self.status_swf_bytes.as_ref(),
            self.status_base_virtual_assets.as_ref(),
        ) {
            let mut merged = base_assets.clone();
            merged.extend(bundle.virtual_assets.clone());
            self.set_bl2_map_movie(
                MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf_bytes.clone()),
                merged,
                &bundle,
            );
        } else {
            self.stashed_bg_map = Some(bundle);
        }
    }

    fn attach_background_missions(&mut self, bundle: MissionLogBundle) {
        if let (Some(swf_bytes), Some(base_assets)) = (
            self.status_swf_bytes.as_ref(),
            self.status_base_virtual_assets.as_ref(),
        ) {
            self.set_bl2_missions_movie(
                MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf_bytes.clone()),
                base_assets.clone(),
                bundle,
            );
        } else {
            self.stashed_bg_missions = Some(bundle);
        }
    }

    fn attach_background_payload(&mut self, payload: BackgroundMenuPayload) {
        match payload {
            BackgroundMenuPayload::StatusMenu(bundle) => {
                let swf_bytes = bundle.status_menu_swf.clone();
                let base_assets = bundle.virtual_assets.clone();
                self.set_bl2_inventory(bundle);
                if self.pending_bl2_challenges.is_none() && self.challenges_movie.is_none() {
                    self.set_bl2_challenges_movie(
                        MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf_bytes),
                        base_assets,
                    );
                }
                if let Some((skills_bundle, level)) = self.stashed_bg_skills.take() {
                    self.attach_background_skills(skills_bundle, level);
                }
                if let Some(map_bundle) = self.stashed_bg_map.take() {
                    self.attach_background_map(map_bundle);
                }
                if let Some(mission_bundle) = self.stashed_bg_missions.take() {
                    self.attach_background_missions(mission_bundle);
                }
            }
            BackgroundMenuPayload::Skills {
                bundle,
                player_level,
            } => {
                self.attach_background_skills(bundle, player_level);
            }
            BackgroundMenuPayload::Map(bundle) => {
                self.attach_background_map(bundle);
            }
            BackgroundMenuPayload::Missions(bundle) => {
                self.attach_background_missions(bundle);
            }
            BackgroundMenuPayload::Vendor(bundle) => {
                self.queue_bl2_vendor_movie(
                    MovieDescriptor::new(
                        "UI_VendingMachine/VendingMachineInterface.swf",
                        bundle.vending_swf,
                    ),
                    bundle.virtual_assets,
                );
            }
            BackgroundMenuPayload::Pause(bundle) => {
                self.queue_bl2_pause_movie(
                    MovieDescriptor::new(
                        "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                        bundle.pause_swf,
                    ),
                    bundle.virtual_assets,
                );
            }
            BackgroundMenuPayload::FastTravel(bundle) => {
                self.queue_bl2_fast_travel_movie(
                    MovieDescriptor::new(
                        "UI_FastTravelStation/FastTravelStation.swf",
                        bundle.fast_travel_swf,
                    ),
                    bundle.virtual_assets,
                );
            }
            BackgroundMenuPayload::Scope(bundle) => {
                self.queue_bl2_scope_bundle(bundle);
            }
        }
    }

    /// Strictly non-blocking poll draining any secondary menu bundles finished by the background
    /// worker threads and attaching them into their dormant slots (zero Ruffle boot cost).
    pub fn poll_background_menu_loads(&mut self) -> BackgroundMenuPollReport {
        let _ = self.poll_background_options_prewarm();
        let mut report = BackgroundMenuPollReport::default();
        let mut completed: Vec<(BackgroundMenuKind, Result<BackgroundMenuPayload, String>)> =
            Vec::new();
        let mut all_done = false;

        if let Some(bg) = self.background_menus.as_mut() {
            while let Ok(kind) = bg.ready_rx.try_recv() {
                if let Some(slot) = bg.slots.get(&kind)
                    && let Some(res) = slot.try_take_ready()
                {
                    bg.pending_kinds.remove(&kind);
                    completed.push((kind, res));
                }
            }
            // Also check any slot that transitioned to `Ready` just before channel notification.
            let remaining_snapshot: Vec<BackgroundMenuKind> =
                bg.pending_kinds.iter().copied().collect();
            for kind in remaining_snapshot {
                if let Some(slot) = bg.slots.get(&kind)
                    && let Some(res) = slot.try_take_ready()
                {
                    bg.pending_kinds.remove(&kind);
                    completed.push((kind, res));
                }
            }
            report.pending_remaining = bg.pending_kinds.len();
            all_done = bg.pending_kinds.is_empty();
        }

        if all_done {
            self.background_menus = None;
        }

        for (kind, res) in completed {
            match res {
                Ok(payload) => {
                    self.attach_background_payload(payload);
                    report.attached.push(kind);
                }
                Err(err) => {
                    self.background_menu_errors.insert(kind, err.clone());
                    report.failed.push((kind, err));
                }
            }
        }
        report
    }

    /// On-demand readiness barrier for ONE specific secondary menu (`kind`):
    /// - First drains any already-completed background loads via [`Self::poll_background_menu_loads`].
    /// - If `kind` is still `Pending` in the background queue, claims and executes ONLY `kind`'s
    ///   extractor synchronously right now (zero waiting for unrelated menus).
    /// - If `kind` is already `InProgress` on a background worker, waits for ONLY `kind` to finish.
    /// - Returns `true` when `kind` is now queued or booted on this layer, or `false` if unavailable
    ///   or extraction failed.
    pub fn ensure_background_menu_ready(&mut self, kind: BackgroundMenuKind) -> bool {
        let _ = self.poll_background_menu_loads();
        let slot_opt = self.background_menus.as_ref().and_then(|bg| {
            bg.pending_kinds
                .contains(&kind)
                .then(|| bg.slots.get(&kind).cloned())
                .flatten()
        });
        if let Some(slot) = slot_opt {
            let outcome = slot.run_or_wait_take();
            if let Some(bg) = self.background_menus.as_mut() {
                bg.pending_kinds.remove(&kind);
                if bg.pending_kinds.is_empty() {
                    self.background_menus = None;
                }
            }
            if let Some(res) = outcome {
                match res {
                    Ok(payload) => {
                        self.attach_background_payload(payload);
                    }
                    Err(err) => {
                        self.background_menu_errors.insert(kind, err);
                    }
                }
            }
        }
        match kind {
            BackgroundMenuKind::StatusMenu => {
                self.pending_bl2_inventory.is_some() || self.inventory_movie.is_some()
            }
            BackgroundMenuKind::Skills => {
                self.pending_bl2_skills.is_some()
                    || self.skills_movie.is_some()
                    || self.stashed_bg_skills.is_some()
            }
            BackgroundMenuKind::Map => {
                self.pending_bl2_map.is_some()
                    || self.map_movie.is_some()
                    || self.stashed_bg_map.is_some()
            }
            BackgroundMenuKind::Missions => {
                self.pending_bl2_missions.is_some()
                    || self.missions_movie.is_some()
                    || self.stashed_bg_missions.is_some()
            }
            BackgroundMenuKind::Vendor => {
                self.pending_bl2_vendor.is_some() || self.vendor_movie.is_some()
            }
            BackgroundMenuKind::Pause => {
                self.pending_bl2_pause.is_some() || self.pause_movie.is_some()
            }
            BackgroundMenuKind::FastTravel => {
                self.pending_bl2_fast_travel.is_some() || self.fast_travel_movie.is_some()
            }
            BackgroundMenuKind::Scope => {
                self.pending_bl2_scope.is_some() || self.scope_movie.is_some()
            }
        }
    }

    /// Ensures `StatusMenu` (plus the active sub-tab extractor for `Skills`, `Map`, or
    /// `MissionLog`) is ready before opening or switching StatusMenu tabs.
    pub fn ensure_status_tab_background_ready(&mut self, tab: StatusMenuTab) {
        let _ = self.ensure_background_menu_ready(BackgroundMenuKind::StatusMenu);
        match tab {
            StatusMenuTab::Skills => {
                let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Skills);
            }
            StatusMenuTab::Map => {
                let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Map);
            }
            StatusMenuTab::MissionLog => {
                let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Missions);
            }
            StatusMenuTab::Inventory | StatusMenuTab::BadassRank => {}
        }
    }

    /// Ensures `kind` (plus `StatusMenu` for sub-tabs `Skills`, `Map`, and `Missions`) is ready
    /// immediately when the player opens that menu before background extraction completes.
    /// Returns `true` if the target menu slot is queued or booted.
    pub fn prepare_menu_for_open(&mut self, kind: BackgroundMenuKind) -> bool {
        match kind {
            BackgroundMenuKind::Skills => {
                self.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                self.has_bl2_skills() || self.has_bl2_inventory()
            }
            BackgroundMenuKind::Map => {
                self.ensure_status_tab_background_ready(StatusMenuTab::Map);
                self.has_bl2_map() || self.has_bl2_inventory()
            }
            BackgroundMenuKind::Missions => {
                self.ensure_status_tab_background_ready(StatusMenuTab::MissionLog);
                self.has_bl2_missions() || self.has_bl2_inventory()
            }
            other => self.ensure_background_menu_ready(other),
        }
    }

    pub fn has_bl2_vendor(&self) -> bool {
        self.pending_bl2_vendor.is_some()
            || self.bl2_vendor.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Vendor)
    }

    pub fn has_bl2_pause(&self) -> bool {
        self.pending_bl2_pause.is_some()
            || self.bl2_pause.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Pause)
    }

    pub fn has_bl2_fast_travel(&self) -> bool {
        self.pending_bl2_fast_travel.is_some()
            || self.bl2_fast_travel.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::FastTravel)
    }

    /// Displays Borderlands 2's native blue `p1.training` HUD notice box (e.g. post-respawn
    /// `Reconstruction` fee summary) on the attached [`Bl2HudDriver`] and invalidates the HUD cache
    /// so it appears on the next frame (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn show_hud_training_text(&mut self, title: &str, body: &str, duration_sec: f32) {
        if let Some(driver) = self.bl2_hud.as_mut() {
            driver.show_training_text(title, body, duration_sec);
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Displays Borderlands 2's native rolling cash counter + red `-$<fee>` (`p1.moneyRemoval`) or
    /// green `+$<gain>` readout on the attached [`Bl2HudDriver`] and invalidates the HUD cache
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn show_hud_cash_delta(&mut self, new_balance: u32, delta: i32) {
        if let Some(driver) = self.bl2_hud.as_mut() {
            let bal = new_balance.min(i32::MAX as u32) as i32;
            driver.show_cash_delta(bal, delta);
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Updates player Eridium displayed in `vendingMachine.eridium` when the native Vendor movie is active.
    pub fn set_vendor_eridium(&mut self, eridium: u32) {
        if let Some(details) = self.pending_vendor_details.as_mut() {
            details.player_eridium = eridium;
        }
        if let Some(driver) = self.bl2_vendor.as_mut() {
            driver.set_player_eridium(eridium);
        }
    }

    /// Installs rich [`VendorMovieDetails`] (rolled weapon stats, ammo pools, health/shield bars,
    /// backpack counts, and per-row card/thumbnail metadata) for [`Bl2VendorMovieDriver`],
    /// preserving them across lazy first-open boot (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub fn set_vendor_details(&mut self, details: Option<VendorMovieDetails>) {
        self.pending_vendor_details = details.clone();
        if let Some(driver) = self.bl2_vendor.as_mut() {
            driver.set_movie_details(details);
        }
    }

    /// Projected `1280x720` visual layout (stock cells, `ITEM OF THE DAY`, clip rect, card
    /// occluders, and 3D tilt) exported by the booted [`Bl2VendorMovieDriver`] for GPU 3D item
    /// thumbnail compositing.
    pub fn vendor_visual_layout(&self) -> Option<&VendorVisualLayout> {
        self.bl2_vendor
            .as_ref()
            .filter(|d| d.is_booted())
            .map(Bl2VendorMovieDriver::visual_layout)
    }

    /// Optionally overrides the displayed tab in `Bl2VendorMovieDriver` (e.g. `BuyBack`).
    pub fn set_vendor_tab_override(&mut self, tab: Option<VendorMovieTab>) {
        if let Some(driver) = self.bl2_vendor.as_mut() {
            driver.set_active_tab_override(tab);
        }
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` against the
    /// booted native Scaleform Vending Machine hitboxes (`UNVERIFIED` host layout).
    pub fn handle_vendor_click(&self, norm_x: f32, norm_y: f32) -> Option<VendorClickAction> {
        self.bl2_vendor
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.hit_test_click(norm_x, norm_y))
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` against the
    /// booted native Scaleform Pause Menu entry list for pointer hover (`UNVERIFIED` host layout).
    pub fn handle_pause_hover(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &PauseMenuState,
    ) -> Option<usize> {
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.hit_test_click(norm_x, norm_y, state))
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` against the
    /// booted native Scaleform Pause Menu entry list (`UNVERIFIED` host layout).
    pub fn handle_pause_click(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &PauseMenuState,
    ) -> Option<usize> {
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.hit_test_click(norm_x, norm_y, state))
    }

    /// Read-only hit-test for Front-End Title Menu hover without mutating `state.selected_index`,
    /// preventing drawer-vs-world snap-back flicker (**UNVERIFIED**).
    pub fn hit_test_front_end_hover(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &FrontEndMenuState,
    ) -> Option<usize> {
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_hover_index_at(norm_x, norm_y, state))
    }

    /// Routes normalized viewport pointer hover `(norm_x, norm_y)` in `[0.0, 1.0]` into the booted
    /// native Scaleform Front-End Title Menu (`TitleMenusClik.swf`; lane WAB-INT, **UNVERIFIED**).
    pub fn handle_front_end_hover(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FrontEndMenuState,
    ) -> Option<usize> {
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_hover_at(norm_x, norm_y, state))
    }

    /// Routes a normalized viewport pointer click `(norm_x, norm_y)` in `[0.0, 1.0]` into the
    /// booted native Scaleform Front-End Title Menu (`TitleMenusClik.swf`; lane WAB-INT, **UNVERIFIED**).
    pub fn handle_front_end_click(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FrontEndMenuState,
    ) -> Option<FrontEndMenuAction> {
        self.bl2_pause
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.front_end_click_at(norm_x, norm_y, state))
    }

    /// Routes normalized viewport pointer hover `(norm_x, norm_y)` in `[0.0, 1.0]` into the booted
    /// native Scaleform Fast Travel driver (`UNVERIFIED` host layout).
    pub fn handle_fast_travel_hover(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelClickTarget> {
        self.bl2_fast_travel
            .as_mut()
            .filter(|d| d.is_booted())
            .and_then(|d| d.pointer_move(norm_x, norm_y, state))
    }

    /// Routes a normalized viewport pointer click `(norm_x, norm_y)` in `[0.0, 1.0]` into the
    /// booted native Scaleform Fast Travel driver (`UNVERIFIED` host layout).
    pub fn handle_fast_travel_click(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelAction> {
        self.bl2_fast_travel
            .as_mut()
            .filter(|d| d.is_booted())
            .and_then(|d| d.pointer_click(norm_x, norm_y, state))
    }

    /// Projected `1280x720` visual layout (3D tilt, equipped/backpack cell rects, scroll clip rect,
    /// and card occluders) exported by the booted [`Bl2InventoryDriver`] for thumbnail compositing.
    pub fn inventory_visual_layout(&self) -> Option<&InventoryVisualLayout> {
        self.bl2_inventory
            .as_ref()
            .filter(|d| d.is_booted())
            .map(Bl2InventoryDriver::visual_layout)
    }

    /// Returns the live AVM1 clip path for visible backpack cell `visible_index` when booted.
    pub fn inventory_backpack_cell_path(&self, visible_index: usize) -> Option<&str> {
        self.bl2_inventory
            .as_ref()
            .filter(|d| d.is_booted())
            .and_then(|d| d.backpack_cell_path(visible_index))
    }

    /// Currently active `UI_StatusMenu.StatusMenu` tab (`Inventory` by default).
    pub const fn active_status_tab(&self) -> StatusMenuTab {
        self.status_tabs.active_tab()
    }

    /// Switches the active `UI_StatusMenu.StatusMenu` tab. Invalidates the event-driven cache so
    /// the next open frame re-renders once, then returns to 0 Ruffle renders/frame while idle.
    /// Returns `true` when the active tab changed.
    pub fn set_status_tab(&mut self, tab: StatusMenuTab) -> bool {
        if !self.status_tabs.set_active_tab(tab) {
            return false;
        }
        self.prewarm_inventory_key = None;
        self.hud_cache.cadence.invalidate();
        if let Some(driver) = self.bl2_inventory.as_mut() {
            let _ = driver.set_active_tab(tab);
        }
        true
    }

    /// Cycles the active `UI_StatusMenu.StatusMenu` tab by `delta` with wrap-around across all 5 tabs.
    pub fn cycle_status_tab(&mut self, delta: isize) -> StatusMenuTab {
        let next = self.status_tabs.active_tab().cycle(delta);
        let _ = self.set_status_tab(next);
        next
    }

    /// Read-only access to the full multi-tab StatusMenu state (Skills, Mission Log, Map, Badass Rank).
    pub fn status_tabs(&self) -> &StatusMenuTabState {
        &self.status_tabs
    }

    /// Mutable access to the full multi-tab StatusMenu state. Any revision bump invalidates
    /// [`DiscreteInventoryKey`] automatically on the next frame.
    pub fn status_tabs_mut(&mut self) -> &mut StatusMenuTabState {
        &mut self.status_tabs
    }

    /// Read-only access to the interactive Maya Skills Tree state.
    pub fn skill_tree(&self) -> &MayaSkillTreeState {
        &self.status_tabs.skills
    }

    /// Mutable access to the interactive Maya Skills Tree state (`Motion`, `Harmony`, `Cataclysm` +
    /// `Phaselock`). Every state mutation bumps `skills.revision()`, automatically triggering one
    /// Ruffle re-render on the next frame while keeping idle frames at 0 renders/frame.
    pub fn skill_tree_mut(&mut self) -> &mut MayaSkillTreeState {
        &mut self.status_tabs.skills
    }

    /// Updates the read-only Mission Log tab view snapshot and refreshes the live `#1500`
    /// Main/Optional split and difficulty badges. Returns `true` if changed.
    pub fn set_mission_log_view(&mut self, view: MissionLogTabView) -> bool {
        let changed = self.status_tabs.set_mission_log(view);
        self.echo_missions_live_summary =
            EchoMissionsLiveSummary::build_from_tab_view(self.status_tabs.mission_log());
        changed
    }

    // --------------------------------------------------------------------------------------------
    // Wave 37: Live #1500 ECHO Map Exploration, Mission Difficulty Badges & Maya 0..=11/5 Skills
    // --------------------------------------------------------------------------------------------

    /// Runs `#1500`'s [`crate::map_movie::sync_live_exploration_frame`] live on `WindowedUiLayer`
    /// (and mirrors it onto `bl2_map` when booted), revealing fog-of-war around `player_world_pos`,
    /// updating the directional facing cone, toggling/clearing the custom waypoint pin (cleared
    /// automatically on map change), and projecting up to `MAX_MAP_POIS` (`512`) First-Hour POIs
    /// (`UNVERIFIED` host live wire).
    #[allow(clippy::too_many_arguments)]
    pub fn sync_echo_map_exploration_frame(
        &mut self,
        map_id: &str,
        player_world_pos: [f32; 3],
        player_heading_deg: f64,
        map_centre: [f64; 2],
        map_bounds: Option<crate::ui::ClipBounds>,
        pois: &[crate::map_movie::MapPoiMarker],
        toggle_waypoint_at_world: Option<[f32; 3]>,
        clear_waypoint: bool,
    ) -> crate::map_movie::LiveExplorationFrameState {
        let bounded_pois = &pois[..pois.len().min(crate::map_movie::MAX_MAP_POIS)];
        let scale_percent = if let Some(driver) = self.bl2_map.as_ref() {
            driver.view_scale()
        } else {
            f64::from(self.status_tabs.map().zoom_percent)
        };
        let pan_clip = self
            .bl2_map
            .as_ref()
            .map_or([0.0, 0.0], Bl2MapDriver::view_pan);
        let input = crate::map_movie::LiveExplorationFrameInput {
            map_id,
            map_centre,
            map_bounds,
            player_world_pos,
            player_heading_deg,
            scale_percent,
            pan_clip,
            fog_reveal_radius_cells: crate::map_movie::DEFAULT_FOG_REVEAL_RADIUS_CELLS,
            facing_cone_fov_deg: crate::map_movie::DEFAULT_FACING_CONE_FOV_DEG,
            facing_cone_radius_px: crate::map_movie::DEFAULT_FACING_CONE_RADIUS_PX,
            pois: bounded_pois,
            toggle_waypoint_at_world,
            clear_waypoint,
        };
        let state = crate::map_movie::sync_live_exploration_frame(
            &mut self.echo_map_fog_grid,
            &mut self.echo_map_custom_waypoint,
            &input,
        );
        if let Some(driver) = self.bl2_map.as_mut() {
            let _ = driver.sync_live_exploration_frame(
                map_id,
                player_world_pos,
                player_heading_deg,
                bounded_pois,
                toggle_waypoint_at_world,
                clear_waypoint,
            );
        }
        self.echo_map_active_pois = bounded_pois.to_vec();
        self.echo_map_last_centre = map_centre;
        self.echo_map_last_bounds = map_bounds;
        self.echo_map_last_player_pos = crate::map_movie::sanitize_world_xyz(player_world_pos);
        self.echo_map_last_heading_deg = crate::map_movie::normalize_heading_deg(player_heading_deg);
        self.echo_map_last_exploration = Some(state.clone());
        if state.map_changed || state.waypoint_changed || state.newly_revealed_cells > 0 {
            self.hud_cache.cadence.invalidate();
        }
        state
    }

    /// Lightweight live exploration sync used during continuous player movement on the current
    /// map: preserves `echo_map_active_pois` on the same map while clearing them on map change,
    /// continuously revealing fog-of-war and updating the player facing cone (`UNVERIFIED`).
    pub fn sync_echo_map_pose_and_fog(
        &mut self,
        map_id: &str,
        player_world_pos: [f32; 3],
        player_heading_deg: f64,
    ) -> crate::map_movie::LiveExplorationFrameState {
        let trimmed = map_id.trim();
        let map_switching = !trimmed.is_empty()
            && !self.echo_map_fog_grid.map_id().is_empty()
            && !self.echo_map_fog_grid.map_id().eq_ignore_ascii_case(trimmed);
        let pois = if map_switching {
            Vec::new()
        } else {
            self.echo_map_active_pois.clone()
        };
        let centre = if map_switching {
            [0.0, 0.0]
        } else {
            self.echo_map_last_centre
        };
        let bounds = if map_switching {
            None
        } else {
            self.echo_map_last_bounds
        };
        self.sync_echo_map_exploration_frame(
            map_id,
            player_world_pos,
            player_heading_deg,
            centre,
            bounds,
            &pois,
            None,
            false,
        )
    }

    /// Toggles the player's custom ECHO Map waypoint pin at `world_pos` (clearing an existing pin
    /// when toggled within `DEFAULT_WAYPOINT_CLEAR_RADIUS_UU`, otherwise placing/moving it) and
    /// returns the updated active pin if set (`UNVERIFIED`).
    pub fn toggle_echo_map_custom_waypoint(
        &mut self,
        world_pos: [f32; 3],
    ) -> Option<crate::map_movie::CustomWaypointPin> {
        let map_id = self.echo_map_fog_grid.map_id().to_string();
        let pois = self.echo_map_active_pois.clone();
        let state = self.sync_echo_map_exploration_frame(
            &map_id,
            self.echo_map_last_player_pos,
            self.echo_map_last_heading_deg,
            self.echo_map_last_centre,
            self.echo_map_last_bounds,
            &pois,
            Some(world_pos),
            false,
        );
        state.custom_waypoint
    }

    /// Explicitly clears the active custom ECHO Map waypoint pin, returning `true` if a pin was
    /// removed (`UNVERIFIED`).
    pub fn clear_echo_map_custom_waypoint(&mut self) -> bool {
        if self.echo_map_custom_waypoint.is_none() {
            return false;
        }
        let map_id = self.echo_map_fog_grid.map_id().to_string();
        let pois = self.echo_map_active_pois.clone();
        let state = self.sync_echo_map_exploration_frame(
            &map_id,
            self.echo_map_last_player_pos,
            self.echo_map_last_heading_deg,
            self.echo_map_last_centre,
            self.echo_map_last_bounds,
            &pois,
            None,
            true,
        );
        state.waypoint_changed
    }

    /// Resets ECHO Map fog-of-war, clears any custom waypoint pin, and clears cached POIs on map
    /// travel/reload. Returns `true` if fog or waypoint state was reset (`UNVERIFIED`).
    pub fn reset_echo_map_for_travel(&mut self, next_map_id: &str) -> bool {
        let fog_reset = self.echo_map_fog_grid.reset_for_map(next_map_id);
        let had_cells = self.echo_map_fog_grid.revealed_cell_count() > 0;
        if !fog_reset && had_cells {
            self.echo_map_fog_grid.clear();
        }
        let wp_cleared = self.echo_map_custom_waypoint.take().is_some();
        self.echo_map_active_pois.clear();
        self.echo_map_last_exploration = None;
        self.echo_map_last_centre = [0.0, 0.0];
        self.echo_map_last_bounds = None;
        if let Some(driver) = self.bl2_map.as_mut() {
            driver.reset_for_map_change(MapMovieMetadata {
                display_name: next_map_id.trim().to_string(),
                ..MapMovieMetadata::default()
            });
        }
        let changed = fog_reset || had_cells || wp_cleared;
        if changed {
            self.hud_cache.cadence.invalidate();
        }
        changed
    }

    /// Latest live ECHO Map exploration snapshot (`sync_live_exploration_frame`), if synced.
    pub fn echo_map_exploration_state(&self) -> Option<&crate::map_movie::LiveExplorationFrameState> {
        self.echo_map_last_exploration.as_ref()
    }

    /// Live bounded ECHO Map fog-of-war grid (`64x64`, `MAX_FOG_GRID_CELLS = 4096`).
    pub fn echo_map_fog_grid(&self) -> &crate::map_movie::FogOfWarGrid {
        &self.echo_map_fog_grid
    }

    /// Active player custom ECHO Map waypoint pin, if placed.
    pub fn echo_map_custom_waypoint(&self) -> Option<&crate::map_movie::CustomWaypointPin> {
        self.echo_map_custom_waypoint.as_ref()
    }

    /// Most recently projected First-Hour POI markers (`<= MAX_MAP_POIS`).
    pub fn echo_map_projected_pois(&self) -> &[crate::map_movie::ProjectedPoiMarker] {
        self.echo_map_last_exploration
            .as_ref()
            .map_or(&[], |s| s.projected_pois.as_slice())
    }

    /// Synchronizes `#1500` Mission Difficulty Badges & Main/Optional quest split from explicit
    /// [`crate::missions_movie::MissionRecord`] entries for `player_level` (`UNVERIFIED`).
    pub fn sync_echo_missions_from_records(
        &mut self,
        records: &[crate::missions_movie::MissionRecord],
        player_level: u32,
    ) -> &EchoMissionsLiveSummary {
        let thresholds = ow_assets::mission_log::MissionDifficultyThresholds::default();
        self.echo_missions_live_summary =
            EchoMissionsLiveSummary::build_from_records(records, player_level, &thresholds);
        &self.echo_missions_live_summary
    }

    /// Synchronizes `#1500` Mission Difficulty Badges & Main/Optional quest split from the
    /// currently stored [`MissionLogTabView`] (`UNVERIFIED`).
    pub fn sync_echo_missions_from_tab_view(&mut self) -> &EchoMissionsLiveSummary {
        self.echo_missions_live_summary =
            EchoMissionsLiveSummary::build_from_tab_view(self.status_tabs.mission_log());
        &self.echo_missions_live_summary
    }

    /// Live ECHO Missions tab Main/Optional split & difficulty badge snapshot.
    pub fn echo_missions_live_summary(&self) -> &EchoMissionsLiveSummary {
        &self.echo_missions_live_summary
    }

    /// Synchronizes `#1500` Maya `0..=11/5` Class Mod boosted skill ranks,
    /// [`crate::skills_movie::PhaselockPreviewSummary`], and [`crate::skills_movie::RespecSummary`]
    /// from `self.status_tabs.skills` and `player_cash` (`UNVERIFIED`).
    pub fn sync_echo_skills_live_summary(&mut self, player_cash: u32) -> &EchoSkillsLiveSummary {
        self.echo_skills_live_summary =
            EchoSkillsLiveSummary::build_from_tree(&self.status_tabs.skills, player_cash);
        &self.echo_skills_live_summary
    }

    /// Live ECHO Skills tab Maya `0..=11/5` ranks, Phaselock preview & Respec summary snapshot.
    pub fn echo_skills_live_summary(&self) -> &EchoSkillsLiveSummary {
        &self.echo_skills_live_summary
    }

    /// Updates the read-only Tactical Map tab view snapshot. Returns `true` if changed.
    pub fn set_map_view(&mut self, view: MapTabView) -> bool {
        self.status_tabs.set_map(view)
    }

    /// Updates the read-only Badass Rank tab view snapshot. Returns `true` if changed.
    pub fn set_badass_rank_view(&mut self, view: BadassRankTabView) -> bool {
        self.status_tabs.set_badass_rank(view)
    }

    /// True when the active tab is [`StatusMenuTab::Inventory`] and downstream 3D weapon thumbnails
    /// and Maya backdrop should composite over `StatusMenu.swf` (`false` on `Skills`, `MissionLog`,
    /// `Map`, and `BadassRank` so Inventory 3D overlays never bleed over non-Inventory screens).
    pub const fn wants_inventory_3d_overlay(&self) -> bool {
        self.status_tabs.active_tab().is_inventory()
    }

    /// Hit-tests physical pointer coordinates `(px, py)` inside `viewport` against the 5 top-bar
    /// `UI_StatusMenu` tab buttons (`MissionLog`, `Map`, `Inventory`, `Skills`, `BadassRank`).
    pub fn hit_test_status_tab(
        &self,
        px: f32,
        py: f32,
        viewport: (u32, u32),
    ) -> Option<StatusMenuTab> {
        let (sx, sy) = status_tabs::viewport_to_stage(px, py, viewport)?;
        match self.status_tabs.active_tab() {
            StatusMenuTab::Skills => {
                if let Some(driver) = self.bl2_skills.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    return match driver.hit_test(sx, sy) {
                        Some(SkillsHitTarget::NavTab(tab)) => Some(tab),
                        _ => None,
                    };
                }
            }
            StatusMenuTab::Map => {
                if let Some(driver) = self.bl2_map.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    return match driver.hit_test(sx, sy) {
                        Some(MapHitTarget::NavTab(tab)) => Some(tab),
                        _ => None,
                    };
                }
            }
            StatusMenuTab::MissionLog => {
                if let Some(driver) = self.bl2_missions.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    return match driver.hit_test(sx, sy) {
                        Some(MissionsHitTarget::NavTab(tab)) => Some(tab),
                        _ => None,
                    };
                }
            }
            StatusMenuTab::BadassRank => {
                if let Some(driver) = self.bl2_challenges.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    return match driver.hit_test(sx, sy) {
                        Some(ChallengesHitTarget::NavTab(tab)) => Some(tab),
                        _ => None,
                    };
                }
            }
            StatusMenuTab::Inventory => {}
        }
        if let Some(driver) = self.bl2_inventory.as_ref() {
            driver.hit_test_tab_bar(sx, sy)
        } else {
            status_tabs::hit_test_default_tab_bar(sx, sy)
        }
    }

    /// Handles a left-click at physical pointer coordinates `(px, py)` in `viewport`, returning a
    /// structured [`StatusTabClickOutcome`] so callers can also close StatusMenu cleanly when any
    /// native StatusMenu tab's `header.pcCloseButton` is clicked.
    pub fn handle_status_tab_click_outcome(
        &mut self,
        px: f32,
        py: f32,
        viewport: (u32, u32),
    ) -> StatusTabClickOutcome {
        match self.status_tabs.active_tab() {
            StatusMenuTab::Skills => {
                if let Some(driver) = self.bl2_skills.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
                        return StatusTabClickOutcome::Ignored;
                    };
                    return match driver.hit_test(sx, sy) {
                        Some(SkillsHitTarget::NavTab(tab)) => {
                            let _ = self.set_status_tab(tab);
                            StatusTabClickOutcome::Consumed
                        }
                        Some(SkillsHitTarget::CloseButton) => StatusTabClickOutcome::CloseMenu,
                        Some(SkillsHitTarget::PrevBranch) => {
                            let next = self.status_tabs.skills.selected_tree().saturating_sub(1);
                            if self.status_tabs.skills.focus_tree(next) {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        Some(SkillsHitTarget::NextBranch) => {
                            let next = (self.status_tabs.skills.selected_tree() + 1)
                                .min(status_tabs::MAYA_TREE_COUNT - 1);
                            if self.status_tabs.skills.focus_tree(next) {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        Some(SkillsHitTarget::ActionSkill) => {
                            let rev_before = self.status_tabs.skills.revision();
                            let _ = self.status_tabs.skills.select_action_skill();
                            let _ = self.status_tabs.skills.allocate_selected();
                            if self.status_tabs.skills.revision() != rev_before {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        Some(SkillsHitTarget::SkillNode { tree_idx, node_idx }) => {
                            let rev_before = self.status_tabs.skills.revision();
                            let _ = self.status_tabs.skills.select_node(tree_idx, node_idx);
                            let _ = self.status_tabs.skills.allocate_selected();
                            if self.status_tabs.skills.revision() != rev_before {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        None => StatusTabClickOutcome::Ignored,
                    };
                }
            }
            StatusMenuTab::Map => {
                if let Some(driver) = self.bl2_map.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
                        return StatusTabClickOutcome::Ignored;
                    };
                    return match driver.hit_test(sx, sy) {
                        Some(MapHitTarget::NavTab(tab)) => {
                            let _ = self.set_status_tab(tab);
                            StatusTabClickOutcome::Consumed
                        }
                        Some(MapHitTarget::CloseButton) => StatusTabClickOutcome::CloseMenu,
                        None => StatusTabClickOutcome::Ignored,
                    };
                }
            }
            StatusMenuTab::MissionLog => {
                if let Some(driver) = self.bl2_missions.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
                        return StatusTabClickOutcome::Ignored;
                    };
                    return match driver.hit_test(sx, sy) {
                        Some(MissionsHitTarget::NavTab(tab)) => {
                            let _ = self.set_status_tab(tab);
                            StatusTabClickOutcome::Consumed
                        }
                        Some(MissionsHitTarget::CloseButton) => StatusTabClickOutcome::CloseMenu,
                        Some(MissionsHitTarget::MissionEntry { source_index }) => {
                            let mut changed = self.status_tabs.select_mission_index(source_index);
                            changed |= self.status_tabs.track_selected_mission();
                            if changed {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        None => StatusTabClickOutcome::Ignored,
                    };
                }
            }
            StatusMenuTab::BadassRank => {
                if let Some(driver) = self.bl2_challenges.as_ref()
                    && driver.is_booted()
                    && !driver.hit_rects().is_empty()
                {
                    let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
                        return StatusTabClickOutcome::Ignored;
                    };
                    return match driver.hit_test(sx, sy) {
                        Some(ChallengesHitTarget::NavTab(tab)) => {
                            let _ = self.set_status_tab(tab);
                            StatusTabClickOutcome::Consumed
                        }
                        Some(ChallengesHitTarget::CloseButton) => StatusTabClickOutcome::CloseMenu,
                        Some(ChallengesHitTarget::SelectBadassPanel) => {
                            if self
                                .status_tabs
                                .set_challenges_panel(status_tabs::ChallengesSubPanel::Badass)
                            {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        Some(ChallengesHitTarget::SelectChallengesPanel) => {
                            if self
                                .status_tabs
                                .set_challenges_panel(status_tabs::ChallengesSubPanel::Challenges)
                            {
                                self.hud_cache.cadence.invalidate();
                            }
                            StatusTabClickOutcome::Consumed
                        }
                        None => StatusTabClickOutcome::Ignored,
                    };
                }
            }
            StatusMenuTab::Inventory => {}
        }

        if let Some(tab) = self.hit_test_status_tab(px, py, viewport) {
            let _ = self.set_status_tab(tab);
            return StatusTabClickOutcome::Consumed;
        }
        if self.status_tabs.active_tab() != StatusMenuTab::Skills
            || self.status_tabs.skills.is_overview_mode()
        {
            return StatusTabClickOutcome::Ignored;
        }
        let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
            return StatusTabClickOutcome::Ignored;
        };
        let hit = if let Some(driver) = self.bl2_inventory.as_ref() {
            driver.hit_test_skill_node_for(&self.status_tabs.skills, sx, sy)
        } else {
            self.status_tabs
                .skills
                .hit_test_skill_node_with_tilt(sx, sy, Menu3dTilt::identity())
        };
        let Some((tree_idx, node_idx)) = hit else {
            return StatusTabClickOutcome::Ignored;
        };
        let rev_before = self.status_tabs.skills.revision();
        let _ = self.status_tabs.skills.select_node(tree_idx, node_idx);
        let _ = self.status_tabs.skills.allocate_selected();
        if self.status_tabs.skills.revision() != rev_before {
            self.hud_cache.cadence.invalidate();
        }
        StatusTabClickOutcome::Consumed
    }

    /// Handles a left-click at physical pointer coordinates `(px, py)` in `viewport`:
    /// 1. If the click lands on one of the 5 top-bar tabs, switches to that tab and returns `true`.
    /// 2. Otherwise, when on the `Skills` tab, hit-tests the Maya Skills Tree nodes (including
    ///    `Phaselock`) or native `Bl2SkillsDriver` hit targets and returns `true`.
    /// 3. Returns `false` if the click did not hit any tab button or skill target.
    pub fn handle_status_tab_click(
        &mut self,
        px: f32,
        py: f32,
        viewport: (u32, u32),
    ) -> bool {
        !matches!(
            self.handle_status_tab_click_outcome(px, py, viewport),
            StatusTabClickOutcome::Ignored
        )
    }

    /// Routes live pointer hover over the active native non-Inventory screen (`Skills`, `Map`,
    /// `MissionLog`, `BadassRank`) using its live `getBounds(_root)` hit targets without mutating
    /// state while idle. Returns `true` when selection or header hover changed.
    pub fn handle_status_tab_hover(
        &mut self,
        px: f32,
        py: f32,
        viewport: (u32, u32),
    ) -> bool {
        let Some((sx, sy)) = status_tabs::viewport_to_stage(px, py, viewport) else {
            return false;
        };
        let Some(player) = self.player.as_mut() else {
            return false;
        };
        let mut changed = false;
        match self.status_tabs.active_tab() {
            StatusMenuTab::Skills => {
                let Some(driver) = self.bl2_skills.as_mut() else {
                    return false;
                };
                if !driver.is_booted() || driver.hit_rects().is_empty() {
                    return false;
                }
                let target = driver.hit_test(sx, sy);
                let nav_idx = match target {
                    Some(SkillsHitTarget::NavTab(tab)) => Some(tab.index()),
                    _ => None,
                };
                if driver.set_hovered_nav_tab(player, nav_idx).unwrap_or(false) {
                    self.skills_hover_gen = self.skills_hover_gen.wrapping_add(1);
                    changed = true;
                }
                if !self.status_tabs.skills.is_overview_mode() {
                    match target {
                        Some(SkillsHitTarget::ActionSkill) => {
                            if self.status_tabs.skills.select_action_skill() {
                                changed = true;
                            }
                        }
                        Some(SkillsHitTarget::SkillNode { tree_idx, node_idx }) => {
                            if self.status_tabs.skills.select_node(tree_idx, node_idx) {
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            StatusMenuTab::Map => {
                let Some(driver) = self.bl2_map.as_mut() else {
                    return false;
                };
                if !driver.is_booted() || driver.hit_rects().is_empty() {
                    return false;
                }
                let nav_idx = match driver.hit_test(sx, sy) {
                    Some(MapHitTarget::NavTab(tab)) => Some(tab.index()),
                    _ => None,
                };
                if driver.set_hovered_nav_tab(player, nav_idx).unwrap_or(false) {
                    self.map_hover_gen = self.map_hover_gen.wrapping_add(1);
                    changed = true;
                }
            }
            StatusMenuTab::MissionLog => {
                let Some(driver) = self.bl2_missions.as_mut() else {
                    return false;
                };
                if !driver.is_booted() || driver.hit_rects().is_empty() {
                    return false;
                }
                let target = driver.hit_test(sx, sy);
                let nav_idx = match target {
                    Some(MissionsHitTarget::NavTab(tab)) => Some(tab.index()),
                    _ => None,
                };
                if driver.set_hovered_nav_tab(player, nav_idx).unwrap_or(false) {
                    self.missions_hover_gen = self.missions_hover_gen.wrapping_add(1);
                    changed = true;
                }
                if let Some(MissionsHitTarget::MissionEntry { source_index }) = target
                    && self.status_tabs.select_mission_index(source_index)
                {
                    changed = true;
                }
            }
            StatusMenuTab::BadassRank => {
                let Some(driver) = self.bl2_challenges.as_mut() else {
                    return false;
                };
                if !driver.is_booted() || driver.hit_rects().is_empty() {
                    return false;
                }
                let nav_idx = match driver.hit_test(sx, sy) {
                    Some(ChallengesHitTarget::NavTab(tab)) => Some(tab.index()),
                    _ => None,
                };
                if driver.set_hovered_nav_tab(player, nav_idx).unwrap_or(false) {
                    self.challenges_hover_gen = self.challenges_hover_gen.wrapping_add(1);
                    changed = true;
                }
            }
            StatusMenuTab::Inventory => return false,
        }
        if changed {
            self.hud_cache.cadence.invalidate();
        }
        changed
    }

    /// Routes mouse-wheel scrolling on non-Inventory StatusMenu tabs (`Map` zoom in/out,
    /// `MissionLog` description scroll). Returns `true` if state changed.
    pub fn handle_status_tab_wheel(&mut self, delta_y: f64) -> bool {
        if !delta_y.is_finite() || delta_y.abs() <= 1.0e-4 {
            return false;
        }
        let changed = match self.status_tabs.active_tab() {
            StatusMenuTab::Map => self.status_tabs.zoom_map_steps(if delta_y > 0.0 { 1 } else { -1 }),
            StatusMenuTab::MissionLog => {
                let step = if delta_y > 0.0 {
                    -MISSION_DESC_SCROLL_STEP
                } else {
                    MISSION_DESC_SCROLL_STEP
                };
                self.status_tabs.scroll_mission_description(step)
            }
            _ => false,
        };
        if changed {
            self.hud_cache.cadence.invalidate();
        }
        changed
    }

    /// Clears any hovered top-bar tab highlight on the native `Bl2SkillsDriver` when leaving the
    /// `Skills` tab, closing StatusMenu, or losing window focus. Returns `true` if hover changed.
    pub fn clear_skills_hover(&mut self) -> bool {
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_skills.as_mut()) else {
            return false;
        };
        if !driver.is_booted() {
            return false;
        }
        let changed = driver.set_hovered_nav_tab(player, None).unwrap_or(false);
        if changed {
            self.skills_hover_gen = self.skills_hover_gen.wrapping_add(1);
            self.hud_cache.cadence.invalidate();
        }
        changed
    }

    /// Clears any hovered top-bar tab highlight across all non-Inventory native StatusMenu drivers
    /// (`Skills`, `Map`, `MissionLog`, `BadassRank`) on tab leave, menu close, or `Focused(false)`.
    pub fn clear_non_inventory_hover(&mut self) -> bool {
        let mut changed = self.clear_skills_hover();
        if let Some(player) = self.player.as_mut() {
            if let Some(driver) = self.bl2_map.as_mut()
                && driver.is_booted()
                && driver.set_hovered_nav_tab(player, None).unwrap_or(false)
            {
                self.map_hover_gen = self.map_hover_gen.wrapping_add(1);
                changed = true;
            }
            if let Some(driver) = self.bl2_missions.as_mut()
                && driver.is_booted()
                && driver.set_hovered_nav_tab(player, None).unwrap_or(false)
            {
                self.missions_hover_gen = self.missions_hover_gen.wrapping_add(1);
                changed = true;
            }
            if let Some(driver) = self.bl2_challenges.as_mut()
                && driver.is_booted()
                && driver.set_hovered_nav_tab(player, None).unwrap_or(false)
            {
                self.challenges_hover_gen = self.challenges_hover_gen.wrapping_add(1);
                changed = true;
            }
        }
        if changed {
            self.hud_cache.cadence.invalidate();
        }
        changed
    }

    /// Drives Flash hover feedback (`onRollOver`/`onRollOut` on cells and `over`/`up` on header nav tabs)
    /// and marks the `EventDriven` `StatusMenu` cache dirty immediately whenever hover state changes
    /// (Review P1 Low #2). Returns `true` when hover state changed.
    pub fn set_inventory_hover(
        &mut self,
        cell_path: Option<&str>,
        nav_tab: Option<usize>,
    ) -> bool {
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_inventory.as_mut()) else {
            return false;
        };
        if !driver.is_booted() {
            return false;
        }
        let prev_cell = driver.hovered_cell_path().map(str::to_string);
        let prev_tab = driver.hovered_nav_tab();
        let _ = driver.set_hovered_cell(player, cell_path);
        let _ = driver.set_hovered_nav_tab(player, nav_tab);
        let changed =
            driver.hovered_cell_path() != prev_cell.as_deref() || driver.hovered_nav_tab() != prev_tab;
        if changed {
            self.inventory_hover_gen = self.inventory_hover_gen.wrapping_add(1);
            self.hud_cache.cadence.invalidate();
            driver.bump_settle_frames(2);
        }
        changed
    }

    /// True when this UI layer owns a queued or attached [`Bl2HudDriver`].
    pub fn has_bl2_hud(&self) -> bool {
        self.bl2_hud.is_some() || self.pending_bl2_hud.is_some()
    }

    /// True when this UI layer owns a queued (dormant), background-extracting, or attached [`Bl2InventoryDriver`].
    pub fn has_bl2_inventory(&self) -> bool {
        self.bl2_inventory.is_some()
            || self.pending_bl2_inventory.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::StatusMenu)
    }

    /// True when this UI layer owns a queued (dormant), background-extracting, or attached [`Bl2SkillsDriver`].
    pub fn has_bl2_skills(&self) -> bool {
        self.bl2_skills.is_some()
            || self.pending_bl2_skills.is_some()
            || self.stashed_bg_skills.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Skills)
    }

    /// True when this UI layer owns a queued (dormant), background-extracting, or attached [`Bl2MapDriver`].
    pub fn has_bl2_map(&self) -> bool {
        self.bl2_map.is_some()
            || self.pending_bl2_map.is_some()
            || self.stashed_bg_map.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Map)
    }

    /// True when this UI layer owns a queued (dormant), background-extracting, or attached [`Bl2MissionsDriver`].
    pub fn has_bl2_missions(&self) -> bool {
        self.bl2_missions.is_some()
            || self.pending_bl2_missions.is_some()
            || self.stashed_bg_missions.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::Missions)
    }

    /// True when this UI layer owns a queued (dormant), background-extracting, or attached [`Bl2ChallengesDriver`].
    pub fn has_bl2_challenges(&self) -> bool {
        self.bl2_challenges.is_some()
            || self.pending_bl2_challenges.is_some()
            || self.is_background_menu_pending(BackgroundMenuKind::StatusMenu)
    }

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` `"skills"` movie is lazily loaded on
    /// `wgpu` and [`Bl2SkillsDriver`] has booted cleanly.
    pub fn is_bl2_skills_ready(&self) -> bool {
        self.bl2_skills.as_ref().is_some_and(Bl2SkillsDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.skills_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` `"map"` movie is lazily loaded on
    /// `wgpu` and [`Bl2MapDriver`] has booted cleanly.
    pub fn is_bl2_map_ready(&self) -> bool {
        self.bl2_map.as_ref().is_some_and(Bl2MapDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.map_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` `"missionlog"` movie is lazily loaded on
    /// `wgpu` and [`Bl2MissionsDriver`] has booted cleanly.
    pub fn is_bl2_missions_ready(&self) -> bool {
        self.bl2_missions.as_ref().is_some_and(Bl2MissionsDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.missions_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` `"challenges"` movie is lazily loaded on
    /// `wgpu` and [`Bl2ChallengesDriver`] has booted cleanly.
    pub fn is_bl2_challenges_ready(&self) -> bool {
        self.bl2_challenges.as_ref().is_some_and(Bl2ChallengesDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.challenges_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the currently active non-Inventory `UI_StatusMenu` tab has its dedicated native
    /// Scaleform movie loaded and booted on `wgpu`.
    pub fn is_active_native_non_inventory_ready(&self) -> bool {
        match self.status_tabs.active_tab() {
            StatusMenuTab::Skills => self.is_bl2_skills_ready(),
            StatusMenuTab::Map => self.is_bl2_map_ready(),
            StatusMenuTab::MissionLog => self.is_bl2_missions_ready(),
            StatusMenuTab::BadassRank => self.is_bl2_challenges_ready(),
            StatusMenuTab::Inventory => false,
        }
    }

    /// True when the native BL2 `UI_HUD.HUD` movie is loaded on the `wgpu` backend and [`Bl2HudDriver`]
    /// has booted to `"16_9"` / `p1`, so the legacy `overlay.rs` fallback HUD should be suppressed.
    pub fn is_bl2_hud_ready(&self) -> bool {
        self.bl2_hud.as_ref().is_some_and(Bl2HudDriver::is_booted)
            && self
                .player
                .as_ref()
                .is_some_and(|p| p.is_wgpu() && p.movie_count() > 0)
    }

    /// True when the native BL2 `UI_HUD.HUD` movie is loaded on `wgpu`, [`Bl2HudDriver`] has
    /// booted, AND a per-level tactical map bundle is attached to drive `p1.minimapEcho.minimap`.
    pub fn is_bl2_minimap_ready(&self) -> bool {
        self.is_bl2_hud_ready()
            && self
                .bl2_hud
                .as_ref()
                .is_some_and(Bl2HudDriver::has_minimap_metadata)
    }

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` movie is lazily loaded on `wgpu` and
    /// [`Bl2InventoryDriver`] has booted into `"inventory"`.
    pub fn is_bl2_inventory_ready(&self) -> bool {
        self.bl2_inventory.as_ref().is_some_and(Bl2InventoryDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.inventory_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 Vending Machine Scaleform movie is lazily loaded on `wgpu` and
    /// [`Bl2VendorMovieDriver`] has booted cleanly.
    pub fn is_bl2_vendor_ready(&self) -> bool {
        self.bl2_vendor.as_ref().is_some_and(Bl2VendorMovieDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.vendor_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 Pause Menu Scaleform movie is lazily loaded on `wgpu` and
    /// [`Bl2PauseMovieDriver`] has booted cleanly.
    pub fn is_bl2_pause_ready(&self) -> bool {
        self.bl2_pause.as_ref().is_some_and(Bl2PauseMovieDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.pause_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when the native BL2 Fast Travel Scaleform movie is lazily loaded on `wgpu` and
    /// [`Bl2FastTravelMovieDriver`] has booted cleanly.
    pub fn is_bl2_fast_travel_ready(&self) -> bool {
        self.bl2_fast_travel
            .as_ref()
            .is_some_and(Bl2FastTravelMovieDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.fast_travel_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when `StatusMenu.swf` is loaded in `player`, booted (`driver.is_booted()`), and settled
    /// (`!driver.needs_settle_frames()`) so opening Inventory skips loading and boot ticks.
    pub fn is_inventory_prewarmed(&self) -> bool {
        self.bl2_inventory
            .as_ref()
            .is_some_and(|d| d.is_booted() && !d.needs_settle_frames())
            && self
                .inventory_movie
                .is_some_and(|h| self.player.as_ref().is_some_and(|p| p.is_loaded(h)))
    }

    /// True if loading or booting `StatusMenu.swf` permanently failed (prevents idle pre-warm retries).
    pub fn is_inventory_boot_failed(&self) -> bool {
        self.inventory_boot_failed
    }

    /// Pre-syncs `StatusMenu.swf` with an initial `InventoryOverlayView` during closed-inventory idle
    /// frames (1 lightweight step per call) so `owRows` MovieClips, `ItemCard` glyphs, and Ruffle's
    /// Vulkan shape/text caches are warm before the player ever presses `Tab`/`I` (lane T1-WIRE).
    /// Returns `true` once synced and settled (`!driver.needs_settle_frames()`).
    pub fn prewarm_inventory_sync_step(
        &mut self,
        device: &wgpu::Device,
        view: &InventoryOverlayView,
    ) -> bool {
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_inventory.as_mut()) else {
            return true;
        };
        if !driver.is_booted() {
            return false;
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return true;
        }
        let _ = player.advance(handle, 1.0 / 30.0);
        let _ = driver.sync_after_advance_with_tabs(player, view, &self.status_tabs);
        let settled = !driver.needs_settle_frames();
        if settled && player.is_wgpu() {
            if let Ok((texture, texture_gen)) = player.render_to_texture_with_generation(handle) {
                if let Some(compositor) = self.compositor.as_ref() {
                    let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                    let flat_bind_group = compositor.create_bind_group(device, &tv);
                    let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                    self.cached_inventory_layer = Some(CachedLayerEntry {
                        handle,
                        texture_gen,
                        flat_bind_group,
                        tilted_bind_group,
                        hud_warp_bind_group: None,
                        tilt: Some(driver.menu_tilt()),
                        right_fade: self.status_tabs.active_tab().is_inventory()
                            && !driver.is_compare_or_inspect(),
                    });
                    self.prewarm_inventory_key = Some(DiscreteInventoryKey::from_view_and_tabs(
                        view,
                        self.inventory_hover_gen,
                        &self.status_tabs,
                    ));
                }
            }
        }
        settled
    }

    /// Updates the GPU-only Inventory presentation transform (mouse-parallax sway + open/close
    /// transition progress `transition_t` in `0.0..=1.0`, default `(0.0, 0.0, 1.0)`).
    ///
    /// Applied on BOTH the `ReuseCache` fast path and the `Render` path via
    /// [`Menu3dTilt::with_sway_and_transition`] without invalidating [`HudCadence`] or triggering
    /// any Ruffle advance/re-render (0.0 ms Ruffle cost).
    pub fn set_inventory_presentation(
        &mut self,
        sway_yaw_deg: f32,
        sway_pitch_deg: f32,
        transition_t: f32,
    ) {
        self.inventory_presentation = InventoryPresentation {
            sway_yaw_deg: if sway_yaw_deg.is_finite() { sway_yaw_deg } else { 0.0 },
            sway_pitch_deg: if sway_pitch_deg.is_finite() { sway_pitch_deg } else { 0.0 },
            transition_t: if transition_t.is_finite() {
                transition_t.clamp(0.0, 1.0)
            } else {
                1.0
            },
        };
    }

    fn compose_inventory_tilt(&self, base_tilt: Menu3dTilt) -> Menu3dTilt {
        base_tilt.with_sway_and_transition(
            self.inventory_presentation.sway_yaw_deg,
            self.inventory_presentation.sway_pitch_deg,
            self.inventory_presentation.transition_t,
        )
    }

    /// Returns the final composed [`Menu3dTilt`] (base `StatusMenu` movie tilt + mouse sway +
    /// open/close transition tween) when `Bl2InventoryDriver` is booted, so `PlayDrawer` can pass
    /// the exact same tilt to `InventoryThumbCompositor`.
    pub fn active_inventory_tilt(&self) -> Option<Menu3dTilt> {
        let driver = self.bl2_inventory.as_ref().filter(|d| d.is_booted())?;
        Some(self.compose_inventory_tilt(driver.menu_tilt()))
    }

    /// Cumulative number of Ruffle `render_to_texture_with_generation` rasterizations executed by
    /// this layer (diagnostics / cache-hit verification).
    pub fn ruffle_renders_total(&self) -> u64 {
        self.ruffle_renders_total
    }

    /// Cumulative `(hits, misses)` counts for dirty-cached gameplay HUD frames (`HudThrottled`
    /// cache reuse vs Ruffle re-rasterization), used by opt-in `OW_PERF_LOG=1` diagnostics.
    pub fn hud_cache_stats(&self) -> (u64, u64) {
        (self.hud_cache_hits_total, self.hud_cache_misses_total)
    }

    /// Incrementally loads and boots `StatusMenu.swf` across idle gameplay frames without blocking:
    /// - First call (when `inventory_movie` is `None`): rewrites the SWF stage rect to `1280x720`,
    ///   calls `player.load_with_virtual_assets`, and creates `Bl2InventoryDriver::new` with zero
    ///   blocking boot ticks, returning `false`.
    /// - Subsequent calls: advances `inventory_movie` by at most `max_ticks.max(1)` frames calling
    ///   `driver.try_boot` until booted and settled, while keeping `inventory_movie` excluded from
    ///   gameplay `active_handles` (0.0 ms closed gameplay overhead once warmed).
    /// - Returns `true` once loaded, booted, and settled (`self.is_inventory_prewarmed()`).
    pub fn prewarm_inventory_step(&mut self, viewport_size: (u32, u32), max_ticks: usize) -> bool {
        let _ = self.poll_background_menu_loads();
        if self.is_inventory_prewarmed() {
            return true;
        }
        if self.inventory_boot_failed {
            return false;
        }
        if self.inventory_movie.is_none() && self.pending_bl2_inventory.is_none() {
            return false;
        }
        let render_size = if viewport_size.0 > 0 && viewport_size.1 > 0 {
            self.ui_render_size(viewport_size)
        } else {
            self.last_size
        };
        if !self.ensure_wgpu_player(render_size) {
            return false;
        }
        if self.inventory_movie.is_none() {
            let _ = self.load_inventory_movie_only(render_size);
            return false;
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_inventory.as_mut()) else {
            return false;
        };
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return false;
        }
        if render_size.0 > 0 && render_size.1 > 0 {
            let _ = player.resize(handle, render_size.0, render_size.1);
        }
        if driver.is_booted() {
            return !driver.needs_settle_frames();
        }
        let ticks = max_ticks.max(1);
        for _ in 0..ticks {
            if self.inventory_prewarm_ticks >= INVENTORY_PREWARM_FRAMES {
                break;
            }
            if let Err(e) = player.advance(handle, 1.0 / 30.0) {
                self.last_error = Some(format!("prewarming native BL2 StatusMenu: {e}"));
                break;
            }
            self.inventory_prewarm_ticks = self.inventory_prewarm_ticks.saturating_add(1);
            match driver.try_boot(player) {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => {
                    self.last_error = Some(format!("booting native BL2 StatusMenu: {e}"));
                    break;
                }
            }
        }
        driver.is_booted() && !driver.needs_settle_frames()
    }

    /// Composites the cached `StatusMenu` GPU texture during a close fade-out (`transition_t`
    /// sweeping from `1.0` toward `0.0` over ~140 ms) at 0.0 ms Ruffle cost so player control and
    /// gameplay HUD rendering resume immediately.
    ///
    /// Returns `true` when a fade frame was encoded, or `false` if `transition_t <= 0.0`,
    /// dimensions are zero, or no cached `StatusMenu` texture is available.
    pub fn encode_inventory_closing_fade(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        transition_t: f32,
    ) -> bool {
        if width == 0 || height == 0 || !transition_t.is_finite() || transition_t <= 0.0 {
            return false;
        }
        let cached_entry = match self.status_tabs.active_tab() {
            StatusMenuTab::Skills => self
                .cached_skills_layer
                .as_ref()
                .or(self.cached_inventory_layer.as_ref()),
            StatusMenuTab::Map => self
                .cached_map_layer
                .as_ref()
                .or(self.cached_inventory_layer.as_ref()),
            StatusMenuTab::MissionLog => self
                .cached_missions_layer
                .as_ref()
                .or(self.cached_inventory_layer.as_ref()),
            StatusMenuTab::BadassRank => self
                .cached_challenges_layer
                .as_ref()
                .or(self.cached_inventory_layer.as_ref()),
            StatusMenuTab::Inventory => self.cached_inventory_layer.as_ref(),
        };
        let (Some(compositor), Some(queue), Some(entry)) = (
            self.compositor.as_mut(),
            self.queue.as_ref(),
            cached_entry,
        ) else {
            return false;
        };
        let t = transition_t.clamp(0.0, 1.0);
        let base_tilt = entry.tilt.unwrap_or_else(Menu3dTilt::identity);
        let composed = base_tilt.with_sway_and_transition(
            self.inventory_presentation.sway_yaw_deg,
            self.inventory_presentation.sway_pitch_deg,
            t,
        );
        if composed.alpha <= 1.0e-4 {
            return false;
        }
        let _ = compositor.update_tilt_uniform(queue, composed, entry.right_fade);
        compositor.encode_cached_layers(encoder, target_view, &[(&entry.tilted_bind_group, true)]);
        true
    }

    fn is_status_menu_handle(&self, handle: MovieHandle) -> bool {
        Some(handle) == self.inventory_movie
            || Some(handle) == self.skills_movie
            || Some(handle) == self.map_movie
            || Some(handle) == self.missions_movie
            || Some(handle) == self.challenges_movie
    }

    fn is_modal_menu_handle(&self, handle: MovieHandle) -> bool {
        self.is_status_menu_handle(handle)
            || Some(handle) == self.vendor_movie
            || Some(handle) == self.pause_movie
            || Some(handle) == self.fast_travel_movie
            || Some(handle) == self.scope_movie
            || Some(handle) == self.mission_turn_in_movie
    }

    /// True when any gameplay HUD / non-modal UI movie is loaded or queued (ignoring dormant
    /// or loaded `StatusMenu`, Vendor, and Pause movies so fallback HUD status bars are never
    /// suppressed when `UI_HUD` is absent).
    pub fn has_active_hud_movies(&self) -> bool {
        let loaded_non_modal = self.player.as_ref().is_some_and(|p| {
            p.active_handles()
                .into_iter()
                .any(|h| !self.is_modal_menu_handle(h))
        });
        loaded_non_modal
            || !self.pending_movies.is_empty()
            || self.pending_bl2_hud.is_some()
            || self.bl2_hud.is_some()
    }

    pub fn has_active_movies(&self) -> bool {
        self.has_active_hud_movies()
            || self.pending_bl2_inventory.is_some()
            || self.inventory_movie.is_some()
            || self.pending_bl2_skills.is_some()
            || self.skills_movie.is_some()
            || self.pending_bl2_map.is_some()
            || self.map_movie.is_some()
            || self.pending_bl2_missions.is_some()
            || self.missions_movie.is_some()
            || self.pending_bl2_challenges.is_some()
            || self.challenges_movie.is_some()
            || self.pending_bl2_vendor.is_some()
            || self.vendor_movie.is_some()
            || self.pending_bl2_pause.is_some()
            || self.pause_movie.is_some()
            || self.pending_bl2_fast_travel.is_some()
            || self.fast_travel_movie.is_some()
            || self.pending_bl2_scope.is_some()
            || self.scope_movie.is_some()
            || self.mission_turn_in_movie.is_some()
            || self.background_menu_pending_count() > 0
    }

    pub fn watch_variable(&mut self, handle: MovieHandle, path: impl Into<String>) {
        let path = path.into();
        if !self.watched_vars.iter().any(|(h, p)| *h == handle && p == &path) {
            self.watched_vars.push((handle, path));
            self.hud_cache.last_snapshot = None;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Lazily initializes [`RuffleMoviePlayer::new_wgpu`] using the `device` / `queue` stored
    /// during [`Self::attach`]. Deferred until either an immediate Frame 1 movie (`UI_HUD` or
    /// `--ui-swf`) attaches OR a dormant/background menu opens for the first time, keeping
    /// Frame 1 GPU/CPU startup instantaneous when no immediate HUD movie is active.
    fn ensure_wgpu_player(&mut self, render_size: (u32, u32)) -> bool {
        if self.player.is_some() {
            return true;
        }
        let (Some(device), Some(queue)) = (self.device.as_ref(), self.queue.as_ref()) else {
            return false;
        };
        let target_size = (render_size.0.max(1), render_size.1.max(1));
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            self.last_error =
                Some("no GPU or fallback adapter available for Ruffle wgpu UI".to_string());
            return false;
        };
        match RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            target_size,
        ) {
            Ok(player) => {
                self.player = Some(player);
                true
            }
            Err(e) => {
                self.last_error = Some(format!("creating wgpu Ruffle movie player: {e}"));
                false
            }
        }
    }

    /// Attaches [`UiCompositor`] on `device` for `format`, initializes [`RuffleMoviePlayer::new_wgpu`]
    /// immediately ONLY when Frame 1 movies (`UI_HUD` or explicit `--ui-swf` movies) are queued
    /// (deferring unopened modal menu Ruffle initialization until first open or idle prewarm),
    /// and boots queued Frame 1 descriptors.
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        initial_size: (u32, u32),
    ) -> Result<(), String> {
        self.hud_cache.reset();
        self.cached_inventory_layer = None;
        self.cached_skills_layer = None;
        self.cached_map_layer = None;
        self.cached_missions_layer = None;
        self.cached_challenges_layer = None;
        self.cached_vendor_layer = None;
        self.cached_pause_layer = None;
        self.cached_pause_backdrop = None;
        self.cached_pause_header_bg = None;
        self.cached_options_layer = None;
        self.cached_fast_travel_layer = None;
        self.cached_scope_layer = None;
        self.prewarm_inventory_key = None;
        // `UiCompositor::new(device, format)` compiles direct non-sRGB (`fs_srgb_target`)
        // pipelines for `non_srgb_companion_format(format)` alongside legacy sRGB fallback so
        // live swapchains (with companion `view_formats`) and `COPY_SRC` offscreen captures
        // composite BL2 Scaleform UI directly in sRGB space (`D3DRS_SRGBWRITEENABLE = FALSE`,
        // live-confirmed `ORACLE-LIVE-3` `WillowHUDGFxMovie_4.bEnableGammaCorrection = False`).
        self.compositor = Some(UiCompositor::new(device, format));
        self.device = Some(device.clone());
        self.queue = Some(queue.clone());
        self.target_format = Some(format);
        self.titlecard_renderer = None;
        self.last_boss_card_used_cooked = false;
        let target_size = (initial_size.0.max(1), initial_size.1.max(1));
        let render_size = self.ui_render_size(target_size);
        self.last_size = render_size;
        self.vendor_last_size = render_size;
        self.pause_last_size = render_size;
        self.options_last_size = render_size;
        self.fast_travel_last_size = render_size;
        self.scope_last_size = render_size;

        // Only create `RuffleMoviePlayer::new_wgpu` synchronously before Frame 1 when a Frame 1
        // movie (`UI_HUD` or `--ui-swf`) is actually queued; dormant secondary menus (`StatusMenu`,
        // `Pause`, `Vendor`, `FastTravel`, `Skills`, `Map`, `Missions`, `Scope`) initialize
        // lazily via `ensure_wgpu_player` on first open or idle prewarm.
        let has_immediate_frame1_movies =
            !self.pending_movies.is_empty() || self.pending_bl2_hud.is_some();
        let created_wgpu_player = self.player.is_none() && has_immediate_frame1_movies;
        if created_wgpu_player {
            if !self.ensure_wgpu_player(render_size) {
                return Err(self.last_error.clone().unwrap_or_else(|| {
                    "no GPU or fallback adapter available for Ruffle wgpu UI".to_string()
                }));
            }
        }

        if let Some(player) = self.player.as_mut() {
            if !created_wgpu_player && player.is_wgpu() {
                let _ = player.resize_all(render_size.0, render_size.1);
            }
            if let Some(mut pending) = self.pending_bl2_hud.take() {
                // Lift `HUD.swf`'s small dark outer `blur=2.0` text outline `GlowFilter` tags in
                // memory to compensate for Ruffle 0.7.1's narrower `(blur * scale - 1.0) / 2.0`
                // box-blur radius vs Scaleform's symmetric `FS2_FBox2Shadow` (**UNVERIFIED**).
                if let Ok((lifted_bytes, _)) = crate::ui::lift_swf_small_dark_glow_filters(
                    &pending.descriptor.bytes,
                    crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX,
                ) {
                    pending.descriptor.bytes = lifted_bytes;
                }
                let handle = player
                    .load_with_virtual_assets(&pending.descriptor, pending.virtual_assets)
                    .map_err(|e| format!("loading native BL2 HUD movie {}: {e}", pending.descriptor.path))?;
                let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                let mut driver = Bl2HudDriver::new(handle);
                // Keep turned side clusters flat inside `p1` (scaled only by `HUD_3D_SCALE`) so
                // `UiCompositor::encode_hud_warp_bind_group` performs the true 3x3 GPU perspective
                // warp without double-transforming the HUD (lane UI-PARITY-WIRE).
                driver.set_gpu_hud_warp(true);
                // Screen-space `Part_VoG_Echo` (`AngelVogPass`) handles Angel/Lilith hologram calls,
                // keeping `p1.minimapEcho.echo` idle at Frame 1 with zero procedural portrait
                // (live-confirmed `ORACLE-LIVE-1` `angel_vog.json` & `ref_angel_live.png`).
                driver.set_use_screen_space_vog_overlay(true);
                // Enable 30 fps (`1.25x`) rate-scaled `p1.init` `"health"` playback aligned with
                // Act 2 end (`12.39 s` instead of `15.35 s` at 24 fps; Wave G1-3 / G2-2).
                driver.set_use_scaled_health_bootup(true);
                if let Some(ref cooked) = self.cooked_dir {
                    driver.set_reload_prompt_strings(HudReloadPromptStrings::load_from_game(cooked));
                }
                if let Some(meta) = self.pending_hud_minimap.take() {
                    driver.set_minimap_metadata(meta);
                }
                // Pre-warm `UI_HUD.HUD` past its `"INITIALIZING..."` + `p1.character` boot-in flare so
                // `AA-Siren.swf` loads and `apply_hud_3d_turn` settles `p1` before frame 1.
                let initial_state = Bl2HudState::from_play_snapshots(None, None);
                for _ in 0..HUD_PREWARM_FRAMES {
                    if driver.tick(player, &initial_state, 1.0 / 30.0).is_err() {
                        break;
                    }
                }
                self.bl2_hud = Some(driver);
                if self.hud_movie.is_none() {
                    self.hud_movie = Some(handle);
                }
            }
            let queued = std::mem::take(&mut self.pending_movies);
            for desc in queued {
                let handle = player
                    .load(&desc)
                    .map_err(|e| format!("loading UI movie {}: {e}", desc.path))?;
                if self.hud_movie.is_none() {
                    self.hud_movie = Some(handle);
                }
            }
        }
        // Kick off zero-hitch background `UI_Options.Options` SWF conversion after initial UI attach.
        let _ = self.start_background_options_prewarm();
        Ok(())
    }

    /// Syncs `hud`, advances active Ruffle movies by `dt`, renders each movie into its offscreen `wgpu::Texture`,
    /// and composites them over `target` (`LoadOp::Load`, premultiplied alpha) in ascending handle order.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
    ) -> Result<Option<UiSnapshot>, String> {
        self.encode_with_bl2_hud(device, encoder, target, size, dt, hud, None)
    }

    /// Like [`WindowedUiLayer::encode`], additionally driving an attached [`Bl2HudDriver`] with `bl2_state`
    /// after advancing the movie once per frame.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_bl2_hud(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
        bl2_state: Option<&Bl2HudState>,
    ) -> Result<Option<UiSnapshot>, String> {
        self.encode_with_bl2_ui(device, encoder, target, size, dt, hud, bl2_state, None)
    }

    /// Enqueues a priority notification directly into the live [`Bl2HudDriver`]'s
    /// [`crate::hud_movie::HudToastQueue`] (`_root.__ow_hud_toast`; Wave 13C live wire,
    /// **UNVERIFIED** host stand-in).
    pub fn push_hud_toast(
        &mut self,
        kind: crate::hud_movie::HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Option<u64> {
        let id = self.bl2_hud.as_mut()?.push_hud_toast(kind, title, detail)?;
        self.hud_cache.invalidate();
        Some(id)
    }

    /// Synchronizes `_root.__ow_hud_toast` immediately from the live [`Bl2HudDriver`]'s
    /// [`crate::hud_movie::HudToastQueue`] (Wave 13C live wire; **UNVERIFIED**).
    pub fn sync_hud_toast_queue_now(&mut self, allow_visible: bool) -> Result<(), String> {
        let (Some(driver), Some(player)) = (self.bl2_hud.as_mut(), self.player.as_mut()) else {
            return Ok(());
        };
        driver
            .sync_hud_toast_queue(player, allow_visible)
            .map_err(|e| e.to_string())
    }

    /// Read-only access to the live [`Bl2HudDriver`]'s [`crate::hud_movie::HudToastQueue`], if mounted.
    pub fn hud_toast_queue(&self) -> Option<&crate::hud_movie::HudToastQueue> {
        self.bl2_hud.as_ref().map(Bl2HudDriver::hud_toast_queue)
    }

    /// Synchronizes projected 3D world-space mission markers (`!`, `?`, objective diamonds) into
    /// the live [`Bl2HudDriver`]'s Scaleform `_root.__ow_mission_markers` bridge (Wave 14C live
    /// wire; **UNVERIFIED** host stand-in).
    ///
    /// Routes quantized 2 px changes into [`HudCadence`]'s 30 Hz `active_motion` path instead of
    /// invalidating the HUD cache every frame so stationary markers incur 0 Ruffle re-renders.
    pub fn sync_world_mission_markers(
        &mut self,
        vp: &Mat4,
        size: (u32, u32),
        markers: &[crate::overlay::WorldMissionMarker],
    ) -> Result<crate::overlay::WorldMissionMarkerSync, String> {
        let (Some(driver), Some(player)) = (self.bl2_hud.as_mut(), self.player.as_mut()) else {
            return Ok(Bl2HudDriver::build_world_mission_marker_sync(
                size.0, size.1, vp, markers,
            ));
        };
        let (sync, changed) = driver
            .sync_world_mission_markers_checked(player, size.0, size.1, vp, markers)
            .map_err(|e| e.to_string())?;
        if changed {
            self.pending_marker_motion = true;
        }
        Ok(sync)
    }

    /// Clears `_root.__ow_mission_markers` on the live [`Bl2HudDriver`] (Wave 14C live wire;
    /// **UNVERIFIED**). No-op when already cleared.
    pub fn clear_world_mission_markers(&mut self) -> Result<(), String> {
        let (Some(driver), Some(player)) = (self.bl2_hud.as_mut(), self.player.as_mut()) else {
            return Ok(());
        };
        let changed = driver
            .clear_world_mission_markers_checked(player)
            .map_err(|e| e.to_string())?;
        if changed {
            self.pending_marker_motion = true;
        }
        Ok(())
    }

    /// Synchronizes live dual boss health/shield/status bars into the live [`Bl2HudDriver`]'s
    /// `_root.__ow_boss_bar` Scaleform bridge (Wave 20 #3 / 17C–20C live wire; **UNVERIFIED**).
    ///
    /// Routes quantized boss-bar changes into [`HudCadence`]'s 30 Hz `active_motion` path instead
    /// of unconditionally invalidating the HUD cache every frame.
    pub fn sync_boss_bars(
        &mut self,
        player_level: u32,
        bosses: &[crate::overlay::BossHealthBarView],
    ) -> Result<usize, String> {
        let (Some(driver), Some(player)) = (self.bl2_hud.as_mut(), self.player.as_mut()) else {
            return Ok(
                Bl2HudDriver::sanitize_boss_bars_for_sync(bosses)
                    .len()
                    .min(crate::overlay::MAX_BOSS_HEALTH_BARS),
            );
        };
        let (count, changed) = driver
            .sync_boss_bars_checked(player, player_level, bosses)
            .map_err(|e| e.to_string())?;
        if changed {
            self.pending_boss_bar_motion = true;
        }
        Ok(count)
    }

    /// Clears `_root.__ow_boss_bar` on the live [`Bl2HudDriver`] (Wave 20 #3 / 17C–20C live wire;
    /// **UNVERIFIED**). No-op when already cleared.
    pub fn clear_boss_bars(&mut self) -> Result<(), String> {
        let (Some(driver), Some(player)) = (self.bl2_hud.as_mut(), self.player.as_mut()) else {
            return Ok(());
        };
        let changed = driver
            .clear_boss_bars_checked(player)
            .map_err(|e| e.to_string())?;
        if changed {
            self.pending_boss_bar_motion = true;
        }
        Ok(())
    }

    /// Pushes Wave 24 live combat feedback layers (`DirectionalDamageArcState`,
    /// `HudVitalsAlertState`, and `MilestoneBannerQueue`) onto an [`crate::overlay::OverlayRenderer`]
    /// for `viewport` and returns the number of emitted rects (`#1448`; **UNVERIFIED**).
    pub fn push_wave24_hud_feedback_to_overlay(
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        damage_arcs: &crate::hud_movie::combat_feedback::DirectionalDamageArcState,
        vitals_alerts: &crate::hud_movie::HudVitalsAlertState,
        banner_queue: &crate::hud_movie::MilestoneBannerQueue,
    ) -> usize {
        if viewport.0 == 0 || viewport.1 == 0 {
            return 0;
        }
        let before = overlay.rects().len();
        overlay.push_directional_damage_state(viewport, damage_arcs);
        overlay.push_vitals_alerts(viewport, vitals_alerts);
        overlay.push_milestone_banner(viewport, banner_queue);
        overlay.rects().len().saturating_sub(before)
    }

    /// Synchronizes Wave 24 HUD combat feedback (`DirectionalDamageArcState`,
    /// `HudVitalsAlertState`, `MilestoneBannerQueue`) into `overlay` and invalidates the HUD
    /// composite cache when any feedback rects are active (`#1448`; **UNVERIFIED**).
    pub fn sync_wave24_hud_feedback(
        &mut self,
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        damage_arcs: &crate::hud_movie::combat_feedback::DirectionalDamageArcState,
        vitals_alerts: &crate::hud_movie::HudVitalsAlertState,
        banner_queue: &crate::hud_movie::MilestoneBannerQueue,
    ) -> usize {
        let added = Self::push_wave24_hud_feedback_to_overlay(
            overlay,
            viewport,
            damage_arcs,
            vitals_alerts,
            banner_queue,
        );
        if added > 0 {
            self.hud_cache.invalidate();
        }
        added
    }

    /// Synchronizes the live clean-room Quick-Change Station overlay (`Wave 32`) into `overlay`
    /// for `viewport`, invalidating the HUD composite cache while open (`UNVERIFIED`).
    ///
    /// Returns the number of overlay rects pushed (`0` when closed or zero-sized viewport).
    pub fn sync_quick_change_overlay(
        &mut self,
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        view: Option<&QuickChangeMenuView>,
    ) -> usize {
        let Some(qc_view) = view.filter(|v| v.open) else {
            return 0;
        };
        let added = push_quick_change_overlay_rects(overlay, viewport, qc_view);
        if added > 0 {
            self.hud_cache.invalidate();
        }
        added
    }

    /// Revision-guarded sync pushing a live 14-stat [`BadassRankTabView`] into `status_tabs`
    /// without forcing idle Ruffle churn when unchanged (`Wave 35`; `UNVERIFIED`).
    pub fn sync_badass_rank_tab_view(&mut self, view: BadassRankTabView) -> bool {
        self.status_tabs_mut().set_badass_rank(view)
    }

    /// Formats a `#1486` shield/grenade archetype badge HTML snippet for a live HUD ground-loot
    /// card (`Wave 35`; `UNVERIFIED`).
    pub fn hud_ground_loot_archetype_badge_html(card: &HudGroundLootCardView) -> Option<String> {
        crate::hud_movie::hud_ground_loot_archetype_tag(card)
            .as_ref()
            .map(crate::hud_movie::format_hud_gear_archetype_badge_html)
    }

    /// Synchronizes the live `#1486` Badass Challenge tier-up progress banner into `overlay`,
    /// suppressing cleanly when `modal_suppressed` (e.g. Pause menu or Quick-Change open) and
    /// staying mathematically non-overlapping with Quick-Change & HUD vitals across
    /// `1280x720..3840x2160` (`Wave 35`; `UNVERIFIED`).
    pub fn sync_challenge_progress_banner_overlay(
        &mut self,
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        banner: Option<&crate::overlay::ChallengeBannerOverlayView>,
        modal_suppressed: bool,
    ) -> usize {
        if modal_suppressed {
            return 0;
        }
        let Some(view) = banner else {
            return 0;
        };
        let added = push_challenge_progress_banner_overlay_rects(overlay, viewport, view);
        if added > 0 {
            self.hud_cache.invalidate();
        }
        added
    }

    /// Synchronizes the live 14-stat Badass Token breakdown panel into `overlay`, suppressing
    /// cleanly when `modal_suppressed` (Pause menu open) and staying strictly clear of
    /// Quick-Change, top-right minimap, and bottom HUD vitals across `1280x720..3840x2160`
    /// (`Wave 35`; `UNVERIFIED`).
    pub fn sync_badass_stat_breakdown_overlay(
        &mut self,
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        view: Option<&BadassRankTabView>,
        modal_suppressed: bool,
    ) -> usize {
        if modal_suppressed {
            return 0;
        }
        let Some(bar_view) = view else {
            return 0;
        };
        let added = push_badass_stat_breakdown_overlay_rects(overlay, viewport, bar_view);
        if added > 0 {
            self.hud_cache.invalidate();
        }
        added
    }

    /// Synchronizes `#1486` 4-map First-Hour Fast Travel summary cards into `overlay` while the
    /// Fast Travel menu is open (suppressed while Pause is open; `Wave 35`; `UNVERIFIED`).
    pub fn sync_fast_travel_summary_cards_overlay(
        &mut self,
        overlay: &mut crate::overlay::OverlayRenderer,
        viewport: (u32, u32),
        menu_open: bool,
        snapshot: Option<&super::menus::FirstHourFastTravelCardsSnapshot>,
        pause_open: bool,
    ) -> usize {
        if !menu_open || pause_open {
            return 0;
        }
        let Some(snap) = snapshot else {
            return 0;
        };
        let added = push_fast_travel_summary_cards_overlay_rects(overlay, viewport, snap);
        if added > 0 {
            self.hud_cache.invalidate();
        }
        added
    }

    /// Loads `pending_bl2_inventory` into `self.player` (rewriting its stage rect to `1280x720`)
    /// and initializes [`Bl2InventoryDriver`] without stepping any boot ticks. Shared by both
    /// incremental [`Self::prewarm_inventory_step`] and on-open [`Self::ensure_inventory_loaded`]
    /// so `StatusMenu.swf` is never loaded twice.
    fn load_inventory_movie_only(&mut self, size: (u32, u32)) -> bool {
        if self.inventory_movie.is_some() && self.bl2_inventory.is_some() {
            return true;
        }
        if self.inventory_boot_failed {
            return false;
        }
        if self.pending_bl2_inventory.is_none() {
            return false;
        }
        if !self.ensure_wgpu_player(size) {
            return false;
        }
        let (Some(player), Some(mut pending)) =
            (self.player.as_mut(), self.pending_bl2_inventory.take())
        else {
            return false;
        };
        // Rewrite BL2's `990x665` StatusMenu SWF header stage RECT to native `1280x720`
        // (`0..25600, 0..14400` twips, matching `tools/hud_harness_swf.py:157-169`) so `_root`
        // renders with 1:1 square pixels and zero horizontal aspect distortion.
        if let Ok(rewritten) = rewrite_swf_stage_rect(
            &pending.descriptor.bytes,
            STATUS_MENU_STAGE_WIDTH as u32,
            STATUS_MENU_STAGE_HEIGHT as u32,
        ) {
            pending.descriptor.bytes = rewritten;
        }
        match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
            Ok(handle) => {
                let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                if size.0 > 0 && size.1 > 0 {
                    let _ = player.resize(handle, size.0, size.1);
                }
                self.inventory_movie = Some(handle);
                let mut driver = Bl2InventoryDriver::new(handle);
                driver.set_active_tab(self.status_tabs.active_tab());
                self.bl2_inventory = Some(driver);
                self.inventory_prewarm_ticks = 0;
                true
            }
            Err(e) => {
                self.inventory_boot_failed = true;
                self.last_error = Some(format!(
                    "loading native BL2 StatusMenu {}: {e}",
                    pending.descriptor.path
                ));
                false
            }
        }
    }

    /// Ensures `pending_bl2_inventory` is loaded and booted on open. If incremental
    /// [`Self::prewarm_inventory_step`] already loaded or partially booted the movie, reuses the
    /// existing handle with zero duplicate load and runs ONLY the remaining ticks needed.
    fn ensure_inventory_loaded(
        &mut self,
        view: &InventoryOverlayView,
        size: (u32, u32),
    ) {
        if self.inventory_boot_failed {
            return;
        }
        let freshly_loaded = self.inventory_movie.is_none() && self.bl2_inventory.is_none();
        if freshly_loaded && !self.load_inventory_movie_only(size) {
            return;
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_inventory.as_mut()) else {
            return;
        };
        let handle = driver.movie();
        if size.0 > 0 && size.1 > 0 {
            let _ = player.resize(handle, size.0, size.1);
        }
        if !driver.is_booted() {
            let remaining = INVENTORY_PREWARM_FRAMES.saturating_sub(self.inventory_prewarm_ticks);
            for _ in 0..remaining.max(1) {
                if driver.tick(player, view, 1.0 / 30.0).is_err() {
                    break;
                }
                self.inventory_prewarm_ticks = self.inventory_prewarm_ticks.saturating_add(1);
                if driver.is_booted() && !driver.needs_settle_frames() {
                    break;
                }
            }
            self.hud_cache.invalidate();
        } else if freshly_loaded {
            self.hud_cache.invalidate();
        }
    }

    /// Lazily loads and boots the dedicated `StatusMenu.swf` `"skills"` movie ONLY when the player
    /// switches to [`StatusMenuTab::Skills`]. Zero startup or default `--play` cost when never opened.
    fn ensure_skills_loaded(&mut self, size: (u32, u32)) {
        if self.skills_boot_failed {
            return;
        }
        let freshly_loaded = self.skills_movie.is_none() && self.bl2_skills.is_none();
        if freshly_loaded {
            if self.pending_bl2_skills.is_none() || !self.ensure_wgpu_player(size) {
                return;
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_skills.take())
            else {
                return;
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                STATUS_MENU_STAGE_WIDTH as u32,
                STATUS_MENU_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    if size.0 > 0 && size.1 > 0 {
                        let _ = player.resize(handle, size.0, size.1);
                    }
                    self.skills_movie = Some(handle);
                    self.bl2_skills = Some(Bl2SkillsDriver::from_metadata(handle, pending.metadata));
                }
                Err(e) => {
                    self.skills_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 Skills StatusMenu {}: {e}",
                        pending.descriptor.path
                    ));
                    return;
                }
            }
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_skills.as_mut()) else {
            return;
        };
        let handle = driver.movie();
        if size.0 > 0 && size.1 > 0 {
            let _ = player.resize(handle, size.0, size.1);
        }
        if !driver.is_booted() {
            for _ in 0..SKILLS_PREWARM_FRAMES {
                match driver.tick(player, &self.status_tabs.skills, 1.0 / 30.0) {
                    Ok(true) if !driver.needs_settle_frames() => break,
                    Ok(_) => {}
                    Err(e) => {
                        self.skills_boot_failed = true;
                        self.last_error = Some(format!("booting native BL2 Skills StatusMenu: {e}"));
                        break;
                    }
                }
            }
            if !driver.is_booted() && !self.skills_boot_failed {
                self.skills_boot_failed = true;
                self.last_error = Some(
                    "booting native BL2 Skills StatusMenu exceeded prewarm budget".to_string(),
                );
            }
            if self.skills_boot_failed {
                let _ = player.close(handle, true);
                self.skills_movie = None;
                self.bl2_skills = None;
                self.cached_skills_layer = None;
            }
            self.hud_cache.invalidate();
        } else if freshly_loaded {
            self.hud_cache.invalidate();
        }
    }

    /// Lazily loads and boots the dedicated `StatusMenu.swf` `"map"` movie ONLY when the player
    /// switches to [`StatusMenuTab::Map`]. Zero startup or closed gameplay cost.
    fn ensure_map_loaded(&mut self, size: (u32, u32)) {
        if self.map_boot_failed {
            return;
        }
        let freshly_loaded = self.map_movie.is_none() && self.bl2_map.is_none();
        if freshly_loaded {
            if self.pending_bl2_map.is_none() || !self.ensure_wgpu_player(size) {
                return;
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_map.take())
            else {
                return;
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                STATUS_MENU_STAGE_WIDTH as u32,
                STATUS_MENU_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    if size.0 > 0 && size.1 > 0 {
                        let _ = player.resize(handle, size.0, size.1);
                    }
                    self.map_movie = Some(handle);
                    self.bl2_map = Some(Bl2MapDriver::from_metadata(handle, pending.metadata));
                }
                Err(e) => {
                    self.map_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 Map StatusMenu {}: {e}",
                        pending.descriptor.path
                    ));
                    return;
                }
            }
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_map.as_mut()) else {
            return;
        };
        let handle = driver.movie();
        if size.0 > 0 && size.1 > 0 {
            let _ = player.resize(handle, size.0, size.1);
        }
        if !driver.is_booted() {
            for _ in 0..MAP_PREWARM_FRAMES {
                match driver.tick(player, &self.status_tabs, 1.0 / 30.0) {
                    Ok(true) if !driver.needs_settle_frames() => break,
                    Ok(_) => {}
                    Err(e) => {
                        self.map_boot_failed = true;
                        self.last_error = Some(format!("booting native BL2 Map StatusMenu: {e}"));
                        break;
                    }
                }
            }
            if !driver.is_booted() && !self.map_boot_failed {
                self.map_boot_failed = true;
                self.last_error = Some(
                    "booting native BL2 Map StatusMenu exceeded prewarm budget".to_string(),
                );
            }
            if self.map_boot_failed {
                let _ = player.close(handle, true);
                self.map_movie = None;
                self.bl2_map = None;
                self.cached_map_layer = None;
            }
            self.hud_cache.invalidate();
        } else if freshly_loaded {
            self.hud_cache.invalidate();
        }
    }

    /// Lazily loads and boots the dedicated `StatusMenu.swf` `"missionlog"` movie ONLY when the
    /// player switches to [`StatusMenuTab::MissionLog`]. Zero startup or closed gameplay cost.
    fn ensure_missions_loaded(&mut self, size: (u32, u32)) {
        if self.missions_boot_failed {
            return;
        }
        let freshly_loaded = self.missions_movie.is_none() && self.bl2_missions.is_none();
        if freshly_loaded {
            if self.pending_bl2_missions.is_none() || !self.ensure_wgpu_player(size) {
                return;
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_missions.take())
            else {
                return;
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                STATUS_MENU_STAGE_WIDTH as u32,
                STATUS_MENU_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    if size.0 > 0 && size.1 > 0 {
                        let _ = player.resize(handle, size.0, size.1);
                    }
                    self.missions_movie = Some(handle);
                    self.bl2_missions = Some(Bl2MissionsDriver::new(handle, pending.bundle));
                }
                Err(e) => {
                    self.missions_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 MissionLog StatusMenu {}: {e}",
                        pending.descriptor.path
                    ));
                    return;
                }
            }
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_missions.as_mut()) else {
            return;
        };
        let handle = driver.movie();
        if size.0 > 0 && size.1 > 0 {
            let _ = player.resize(handle, size.0, size.1);
        }
        if !driver.is_booted() {
            for _ in 0..MISSIONS_PREWARM_FRAMES {
                match driver.tick(player, &self.status_tabs, 1.0 / 30.0) {
                    Ok(true) if !driver.needs_settle_frames() => break,
                    Ok(_) => {}
                    Err(e) => {
                        self.missions_boot_failed = true;
                        self.last_error =
                            Some(format!("booting native BL2 MissionLog StatusMenu: {e}"));
                        break;
                    }
                }
            }
            if !driver.is_booted() && !self.missions_boot_failed {
                self.missions_boot_failed = true;
                self.last_error = Some(
                    "booting native BL2 MissionLog StatusMenu exceeded prewarm budget".to_string(),
                );
            }
            if self.missions_boot_failed {
                let _ = player.close(handle, true);
                self.missions_movie = None;
                self.bl2_missions = None;
                self.cached_missions_layer = None;
            }
            self.hud_cache.invalidate();
        } else if freshly_loaded {
            self.hud_cache.invalidate();
        }
    }

    /// Lazily loads and boots the dedicated `StatusMenu.swf` `"challenges"` movie ONLY when the
    /// player switches to [`StatusMenuTab::BadassRank`]. Zero startup or closed gameplay cost.
    fn ensure_challenges_loaded(&mut self, size: (u32, u32)) {
        if self.challenges_boot_failed {
            return;
        }
        let freshly_loaded = self.challenges_movie.is_none() && self.bl2_challenges.is_none();
        if freshly_loaded {
            if self.pending_bl2_challenges.is_none() || !self.ensure_wgpu_player(size) {
                return;
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_challenges.take())
            else {
                return;
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                STATUS_MENU_STAGE_WIDTH as u32,
                STATUS_MENU_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    if size.0 > 0 && size.1 > 0 {
                        let _ = player.resize(handle, size.0, size.1);
                    }
                    self.challenges_movie = Some(handle);
                    self.bl2_challenges = Some(Bl2ChallengesDriver::new(handle));
                }
                Err(e) => {
                    self.challenges_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 Challenges StatusMenu {}: {e}",
                        pending.descriptor.path
                    ));
                    return;
                }
            }
        }
        let (Some(player), Some(driver)) = (self.player.as_mut(), self.bl2_challenges.as_mut())
        else {
            return;
        };
        let handle = driver.movie();
        if size.0 > 0 && size.1 > 0 {
            let _ = player.resize(handle, size.0, size.1);
        }
        if !driver.is_booted() {
            for _ in 0..CHALLENGES_PREWARM_FRAMES {
                match driver.tick(player, &self.status_tabs, 1.0 / 30.0) {
                    Ok(true) if !driver.needs_settle_frames() => break,
                    Ok(_) => {}
                    Err(e) => {
                        self.challenges_boot_failed = true;
                        self.last_error =
                            Some(format!("booting native BL2 Challenges StatusMenu: {e}"));
                        break;
                    }
                }
            }
            if !driver.is_booted() && !self.challenges_boot_failed {
                self.challenges_boot_failed = true;
                self.last_error = Some(
                    "booting native BL2 Challenges StatusMenu exceeded prewarm budget".to_string(),
                );
            }
            if self.challenges_boot_failed {
                let _ = player.close(handle, true);
                self.challenges_movie = None;
                self.bl2_challenges = None;
                self.cached_challenges_layer = None;
            }
            self.hud_cache.invalidate();
        } else if freshly_loaded {
            self.hud_cache.invalidate();
        }
    }

    fn combined_status_hover_gen(&self) -> u64 {
        self.inventory_hover_gen
            .wrapping_add(self.skills_hover_gen)
            .wrapping_add(self.map_hover_gen)
            .wrapping_add(self.missions_hover_gen)
            .wrapping_add(self.challenges_hover_gen)
    }

    /// Drives the windowed Ruffle UI layer with both gameplay HUD (`UI_HUD.HUD`) and optional open
    /// StatusMenu (`UI_StatusMenu.StatusMenu`):
    /// - When `inventory_ui.is_none()`: never loads, advances, renders, or composites any StatusMenu
    ///   tab movie, preserving 100% gameplay FPS and the 60 Hz HUD texture cache.
    /// - When `inventory_ui.is_some()`: lazily boots ONLY the active tab's native `StatusMenu`
    ///   movie on first switch (falling back cleanly to `bl2_inventory` if a bundle is absent or
    ///   fails boot), suppresses `UI_HUD`, and caches settled frames at 0 Ruffle renders/frame.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_bl2_ui(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
        bl2_state: Option<&Bl2HudState>,
        inventory_ui: Option<&InventoryOverlayView>,
    ) -> Result<Option<UiSnapshot>, String> {
        if self.front_end_open {
            let _ = self.poll_background_menu_loads();
            self.hud_cache.invalidate();
            return Ok(None);
        }
        let _ = self.poll_background_menu_loads();
        if let Some(queue) = self.queue.clone() {
            let _ = self.poll_background_titlecard_prewarm(device, &queue);
        }
        let inventory_open = inventory_ui.is_some();
        if inventory_open {
            self.ensure_status_tab_background_ready(self.status_tabs.active_tab());
        }

        // Lane L6-5: When an active boss intro card has cooked `Prop_TitleCard_02` textures
        // available for `card.boss_id`, composite them directly onto the swapchain and keep
        // `HUD.swf` (and its stand-in `$WillowCompact` boss banner) hidden during cinematic mode.
        // Headless/synthetic runs or bosses without cooked textures fall through cleanly to the
        // existing `$WillowCompact` vector fallback.
        if !inventory_open
            && size.0 > 0
            && size.1 > 0
            && let Some(card) = bl2_state.and_then(|s| s.boss_intro_card.as_ref())
        {
            if let (Some(queue), Some(format)) = (self.queue.as_ref(), self.target_format) {
                if self.titlecard_renderer.is_none() && self.cooked_dir.is_some() {
                    self.titlecard_renderer = Some(TitleCardTextureRenderer::new(
                        device,
                        queue,
                        format,
                        self.cooked_dir.clone(),
                    ));
                }
                if let Some(renderer) = self.titlecard_renderer.as_mut() {
                    let map_hint = self.status_tabs.map().map_name.trim();
                    if !map_hint.is_empty() {
                        renderer.set_active_map(Some(map_hint.to_string()));
                    }
                    if renderer.ensure_boss_loaded(device, queue, &card.boss_id)
                        && renderer.encode(queue, encoder, target, size, card)
                    {
                        self.last_boss_card_used_cooked = true;
                        self.hud_cache.invalidate();
                        return Ok(self.player.as_mut().map(|player| {
                            collect_ui_snapshot(
                                player,
                                &self.watched_vars,
                                self.total_callbacks,
                                self.last_step_callbacks,
                                self.post_widget_init_due,
                                self.last_error.clone(),
                            )
                        }));
                    }
                }
            }
            self.last_boss_card_used_cooked = false;
        } else if self.last_boss_card_used_cooked {
            self.last_boss_card_used_cooked = false;
            self.hud_cache.invalidate();
        }

        let active_tab = self.status_tabs.active_tab();
        let wants_native_skills = inventory_open
            && active_tab == StatusMenuTab::Skills
            && (self.pending_bl2_skills.is_some() || self.skills_movie.is_some())
            && !self.skills_boot_failed;
        let wants_native_map = inventory_open
            && active_tab == StatusMenuTab::Map
            && (self.pending_bl2_map.is_some() || self.map_movie.is_some())
            && !self.map_boot_failed;
        let wants_native_missions = inventory_open
            && active_tab == StatusMenuTab::MissionLog
            && (self.pending_bl2_missions.is_some() || self.missions_movie.is_some())
            && !self.missions_boot_failed;
        let wants_native_challenges = inventory_open
            && active_tab == StatusMenuTab::BadassRank
            && (self.pending_bl2_challenges.is_some() || self.challenges_movie.is_some())
            && !self.challenges_boot_failed;
        let wants_dedicated_tab = wants_native_skills
            || wants_native_map
            || wants_native_missions
            || wants_native_challenges;

        let render_size = if size.0 > 0 && size.1 > 0 {
            self.ui_render_size(size)
        } else {
            (0, 0)
        };
        let combined_hover = self.combined_status_hover_gen();
        if inventory_open != self.last_inventory_open {
            self.last_inventory_open = inventory_open;
            let seeded_from_prewarm = if !wants_dedicated_tab
                && active_tab.is_inventory()
                && let Some(inv_view) = inventory_ui
                && render_size == self.last_size
                && let Some(prewarm_key) = self.prewarm_inventory_key
                && DiscreteInventoryKey::from_view_and_tabs(
                    inv_view,
                    combined_hover,
                    &self.status_tabs,
                ) == prewarm_key
                && let Some(cached_entry) = self.cached_inventory_layer.clone()
                && self.inventory_movie == Some(cached_entry.handle)
                && self.bl2_inventory.as_ref().is_some_and(|d| d.is_booted() && !d.needs_settle_frames())
                && let Some(player) = self.player.as_mut()
                && player.is_wgpu()
                && player.is_loaded(cached_entry.handle)
            {
                let snap = collect_ui_snapshot(
                    player,
                    &self.watched_vars,
                    self.total_callbacks,
                    self.last_step_callbacks,
                    self.post_widget_init_due,
                    self.last_error.clone(),
                );
                self.hud_cache.entries = vec![cached_entry];
                self.hud_cache.last_snapshot = Some(snap);
                self.hud_cache.cadence.seed_clean(DiscreteUiKey::Inventory(prewarm_key));
                true
            } else {
                false
            };
            if !seeded_from_prewarm {
                self.hud_cache.invalidate();
            }
        }
        if wants_native_skills {
            self.ensure_skills_loaded(render_size);
        } else if wants_native_map {
            self.ensure_map_loaded(render_size);
        } else if wants_native_missions {
            self.ensure_missions_loaded(render_size);
        } else if wants_native_challenges {
            self.ensure_challenges_loaded(render_size);
        }

        let skills_active = wants_native_skills
            && !self.skills_boot_failed
            && self
                .skills_movie
                .is_some_and(|h| self.player.as_ref().is_some_and(|p| p.is_loaded(h)));
        let map_active = wants_native_map
            && !self.map_boot_failed
            && self
                .map_movie
                .is_some_and(|h| self.player.as_ref().is_some_and(|p| p.is_loaded(h)));
        let missions_active = wants_native_missions
            && !self.missions_boot_failed
            && self
                .missions_movie
                .is_some_and(|h| self.player.as_ref().is_some_and(|p| p.is_loaded(h)));
        let challenges_active = wants_native_challenges
            && !self.challenges_boot_failed
            && self
                .challenges_movie
                .is_some_and(|h| self.player.as_ref().is_some_and(|p| p.is_loaded(h)));
        let dedicated_tab_active =
            skills_active || map_active || missions_active || challenges_active;

        if let Some(inv_view) = inventory_ui
            && !dedicated_tab_active
        {
            self.ensure_inventory_loaded(inv_view, render_size);
        }

        let outer_crosshair_suppressed = self.is_outer_crosshair_suppressed();
        let (Some(compositor), Some(player)) = (self.compositor.as_mut(), self.player.as_mut()) else {
            return Ok(None);
        };
        let queue = self.queue.as_ref();
        if !player.is_wgpu() || size.0 == 0 || size.1 == 0 {
            self.hud_cache.invalidate();
            return Ok(Some(collect_ui_snapshot(
                player,
                &self.watched_vars,
                self.total_callbacks,
                self.last_step_callbacks,
                self.post_widget_init_due,
                self.last_error.clone(),
            )));
        }

        let size_changed = render_size != self.last_size;
        let mut resize_error = None;
        if size_changed {
            // Release cached TextureViews BEFORE resizing Ruffle's offscreen targets.
            self.hud_cache.invalidate();
            self.cached_inventory_layer = None;
            self.cached_skills_layer = None;
            self.cached_map_layer = None;
            self.cached_missions_layer = None;
            self.cached_challenges_layer = None;
            self.cached_vendor_layer = None;
            self.cached_pause_layer = None;
            self.cached_pause_backdrop = None;
            self.cached_fast_travel_layer = None;
            self.cached_scope_layer = None;
            self.prewarm_inventory_key = None;
            if let Err(e) = player.resize_all(render_size.0, render_size.1) {
                resize_error = Some(e.to_string());
            } else {
                self.last_size = render_size;
                self.vendor_last_size = render_size;
                self.pause_last_size = render_size;
                self.fast_travel_last_size = render_size;
                self.scope_last_size = render_size;
            }
        }

        let inventory_movie = self.inventory_movie;
        let skills_movie = self.skills_movie;
        let map_movie = self.map_movie;
        let missions_movie = self.missions_movie;
        let challenges_movie = self.challenges_movie;
        let vendor_movie = self.vendor_movie;
        let pause_movie = self.pause_movie;
        let fast_travel_movie = self.fast_travel_movie;
        let scope_movie = self.scope_movie;
        let mission_turn_in_movie = self.mission_turn_in_movie;
        let is_any_status_movie = |h: MovieHandle| {
            Some(h) == inventory_movie
                || Some(h) == skills_movie
                || Some(h) == map_movie
                || Some(h) == missions_movie
                || Some(h) == challenges_movie
        };
        let is_any_modal_movie = |h: MovieHandle| {
            is_any_status_movie(h)
                || Some(h) == vendor_movie
                || Some(h) == pause_movie
                || Some(h) == fast_travel_movie
                || Some(h) == scope_movie
                || Some(h) == mission_turn_in_movie
        };

        // Select ONLY the handles active for the current screen mode:
        // - Dedicated native tab ready: ONLY that tab's movie handle.
        // - Inventory or fallback tab: ONLY `inventory_movie` (suppress `bl2_hud`).
        // - StatusMenu closed: every movie EXCEPT StatusMenu handles (0 FPS cost!).
        let active_handles: Vec<MovieHandle> = if skills_active {
            skills_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else if map_active {
            map_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else if missions_active {
            missions_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else if challenges_active {
            challenges_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else if inventory_open {
            inventory_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else {
            player
                .active_handles()
                .into_iter()
                .filter(|&h| !is_any_modal_movie(h))
                .collect()
        };

        if active_handles.is_empty() {
            self.hud_cache.invalidate();
            return Ok(Some(collect_ui_snapshot(
                player,
                &self.watched_vars,
                self.total_callbacks,
                self.last_step_callbacks,
                self.post_widget_init_due,
                self.last_error.clone(),
            )));
        }

        let effective_bl2_state: Option<Cow<'_, Bl2HudState>> = bl2_state.map(|s| {
            if s.world_waypoint.is_none() && self.hud_world_waypoint.is_some() {
                let mut owned = s.clone();
                owned.world_waypoint = self.hud_world_waypoint;
                Cow::Owned(owned)
            } else {
                Cow::Borrowed(s)
            }
        });
        let bl2_state = effective_bl2_state.as_deref();

        let hud_reloading = hud.is_some_and(|h| h.reloading) || bl2_state.is_some_and(|s| s.reloading);
        let bl2_hud_booted = self.bl2_hud.as_ref().is_some_and(Bl2HudDriver::is_booted);
        let hud_state_identical = !inventory_open
            && bl2_hud_booted
            && match (bl2_state, self.hud_cache.last_hud_render_state.as_ref()) {
                (Some(cur), Some(prev)) => cur == prev && hud_reloading == self.hud_cache.last_hud_reloading,
                (None, None) => hud_reloading == self.hud_cache.last_hud_reloading,
                _ => false,
            };
        let cadence_mode = if skills_active {
            self.bl2_skills.as_ref().map_or(CadenceMode::EveryFrame, |d| {
                CadenceMode::EventDriven {
                    needs_settle: d.needs_settle_frames(),
                }
            })
        } else if map_active {
            self.bl2_map.as_ref().map_or(CadenceMode::EveryFrame, |d| {
                CadenceMode::EventDriven {
                    needs_settle: d.needs_settle_frames(),
                }
            })
        } else if missions_active {
            self.bl2_missions.as_ref().map_or(CadenceMode::EveryFrame, |d| {
                CadenceMode::EventDriven {
                    needs_settle: d.needs_settle_frames(),
                }
            })
        } else if challenges_active {
            self.bl2_challenges.as_ref().map_or(CadenceMode::EveryFrame, |d| {
                CadenceMode::EventDriven {
                    needs_settle: d.needs_settle_frames(),
                }
            })
        } else if inventory_open {
            self.bl2_inventory.as_ref().map_or(CadenceMode::EveryFrame, |d| {
                CadenceMode::EventDriven {
                    needs_settle: d.needs_settle_frames(),
                }
            })
        } else if bl2_hud_booted {
            if hud_bootup_forces_every_frame(bl2_state, self.bl2_hud.as_ref()) {
                CadenceMode::EveryFrame
            } else {
                let loot_tween_active = self.ground_loot_tween_remaining_sec.is_finite()
                    && self.ground_loot_tween_remaining_sec > 0.0;
                let active_motion = self.pending_marker_motion
                    || self.pending_boss_bar_motion
                    || hud_has_active_animation(
                        bl2_state,
                        self.hud_cache.last_hud_render_state.as_ref(),
                        hud,
                        self.hud_skill_class_overlay.as_ref(),
                        self.bl2_hud.as_ref(),
                        self.boss_intro_active,
                        self.ground_loot_tween_remaining_sec,
                    );
                if loot_tween_active {
                    CadenceMode::HudTween60Hz
                } else {
                    CadenceMode::HudThrottled { active_motion }
                }
            }
        } else {
            CadenceMode::EveryFrame
        };
        if dt.is_finite() && dt > 0.0 && self.ground_loot_tween_remaining_sec > 0.0 {
            self.ground_loot_tween_remaining_sec =
                (self.ground_loot_tween_remaining_sec - dt).max(0.0);
        }
        let is_hud_throttled = matches!(
            cadence_mode,
            CadenceMode::HudThrottled { .. } | CadenceMode::HudTween60Hz
        );
        let active_hud_warp = resolve_effective_hud_warp(
            self.boss_intro_active,
            bl2_state,
            self.bl2_hud.as_ref(),
            &self.hud_warp,
        );
        let cache_enabled = !matches!(cadence_mode, CadenceMode::EveryFrame);
        let has_valid_cache = self.hud_cache.has_valid_cache(&active_handles);
        let discrete_key = if !cache_enabled {
            DiscreteKeyInput::Unused
        } else if let Some(inv_view) = inventory_ui {
            DiscreteKeyInput::Key(DiscreteUiKey::Inventory(
                DiscreteInventoryKey::from_view_and_tabs(inv_view, combined_hover, &self.status_tabs),
            ))
        } else if hud_state_identical
            && has_valid_cache
            && !size_changed
            && !self.hud_cache.cadence.dirty
            && self.hud_cache.cadence.has_last_key()
        {
            DiscreteKeyInput::Unchanged
        } else {
            let skill_ov = self.hud_skill_class_overlay.as_ref();
            let hide_xhair = outer_crosshair_suppressed;
            let loot_card = self.hud_ground_loot_card.as_ref();
            DiscreteKeyInput::Key(DiscreteUiKey::Hud(bl2_state.map(|state| {
                DiscreteHudKey::from_state_with_overlay(state, hud, skill_ov, hide_xhair, loot_card)
            })))
        };

        let presentation = self.inventory_presentation;
        let resolve_entry = |entry: &CachedLayerEntry| -> (Option<Menu3dTilt>, bool) {
            let override_tilt = if is_any_status_movie(entry.handle) {
                let base = entry.tilt.unwrap_or_else(Menu3dTilt::identity);
                Some(base.with_sway_and_transition(
                    presentation.sway_yaw_deg,
                    presentation.sway_pitch_deg,
                    presentation.transition_t,
                ))
            } else {
                None
            };
            entry.resolve_tilt(override_tilt)
        };

        let advance_dt = match self.hud_cache.cadence.decide(
            dt,
            cadence_mode,
            has_valid_cache,
            size_changed,
            discrete_key,
        ) {
            HudFrameAction::ReuseCache => {
                if is_hud_throttled {
                    self.hud_cache_hits_total = self.hud_cache_hits_total.saturating_add(1);
                }
                composite_cached_entries(
                    compositor,
                    queue,
                    encoder,
                    target,
                    &self.hud_cache.entries,
                    &active_hud_warp,
                    &resolve_entry,
                );
                return Ok(self.hud_cache.last_snapshot.clone());
            }
            HudFrameAction::Render { advance_dt } => {
                if is_hud_throttled {
                    self.hud_cache_misses_total = self.hud_cache_misses_total.saturating_add(1);
                }
                self.pending_marker_motion = false;
                self.pending_boss_bar_motion = false;
                advance_dt
            }
        };

        self.last_error = resize_error;
        let bl2_movie = self.bl2_hud.as_ref().map(Bl2HudDriver::movie);
        if !inventory_open
            && let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && bl2_movie != Some(hud_handle)
            && player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(player, hud_handle, hud)
        {
            self.last_error.get_or_insert_with(|| e.to_string());
        }

        let prev_entries = std::mem::take(&mut self.hud_cache.entries);
        let mut prev_by_handle: BTreeMap<MovieHandle, CachedLayerEntry> = prev_entries
            .into_iter()
            .map(|e| (e.handle, e))
            .collect();

        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        let mut next_entries = Vec::with_capacity(active_handles.len());
        for &handle in &active_handles {
            let handle_advance_dt = if !inventory_open
                && let Some(driver) = self.bl2_hud.as_ref()
                && driver.movie() == handle
            {
                driver.effective_swf_advance_dt(advance_dt)
            } else {
                advance_dt
            };
            match player.advance(handle, handle_advance_dt) {
                Ok(report) => {
                    step_callbacks = step_callbacks.saturating_add(report.callbacks.len() as u64);
                    widget_init |= report.post_widget_init_due;
                    push_special_ui_sound_callbacks(
                        &mut self.pending_special_ui_sounds,
                        &report.callbacks,
                    );
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
            let mut layer_tilt = None;
            let mut layer_right_fade = false;
            if skills_active {
                if let Some(driver) = self.bl2_skills.as_mut()
                    && driver.movie() == handle
                {
                    if let Err(e) = driver.sync_after_advance(player, &self.status_tabs.skills) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        layer_tilt = Some(driver.menu_tilt());
                        layer_right_fade = false;
                    }
                }
            } else if map_active {
                if let Some(driver) = self.bl2_map.as_mut()
                    && driver.movie() == handle
                {
                    if let Err(e) = driver.sync_after_advance(player, &self.status_tabs) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        layer_tilt = Some(driver.menu_tilt());
                        layer_right_fade = false;
                    }
                }
            } else if missions_active {
                if let Some(driver) = self.bl2_missions.as_mut()
                    && driver.movie() == handle
                {
                    if let Err(e) = driver.sync_after_advance(player, &self.status_tabs) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        layer_tilt = Some(driver.menu_tilt());
                        layer_right_fade = false;
                    }
                }
            } else if challenges_active {
                if let Some(driver) = self.bl2_challenges.as_mut()
                    && driver.movie() == handle
                {
                    if let Err(e) = driver.sync_after_advance(player, &self.status_tabs) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        layer_tilt = Some(driver.menu_tilt());
                        layer_right_fade = false;
                    }
                }
            } else if inventory_open {
                if let (Some(driver), Some(inv_view)) = (self.bl2_inventory.as_mut(), inventory_ui)
                    && driver.movie() == handle
                {
                    if let Err(e) =
                        driver.sync_after_advance_with_tabs(player, inv_view, &self.status_tabs)
                    {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        layer_tilt = Some(driver.menu_tilt());
                        // Normal Inventory fades out cleanly across `x = 0.73..0.77` (`inventory.html:10-13`)
                        // to reveal 3rd-person Maya on the right; Compare/Inspect and non-Inventory
                        // tabs (`Skills`, `MissionLog`, `Map`, `BadassRank`) disable the right fade.
                        layer_right_fade = self.status_tabs.active_tab().is_inventory()
                            && !driver.is_compare_or_inspect();
                    }
                }
            } else if let Some(driver) = self.bl2_hud.as_mut()
                && driver.movie() == handle
                && let Some(state) = bl2_state
            {
                if let Some(ref ov) = self.hud_skill_class_overlay {
                    driver.apply_skill_class_state(ov);
                }
                driver.sync_ground_loot_card(self.hud_ground_loot_card.as_ref());
                let weapon_snap = self
                    .hud_ground_loot_card
                    .as_ref()
                    .map(Self::ground_loot_card_snapshot_from_view);
                driver.set_ground_loot_card(weapon_snap.as_ref());
                driver.set_use_screen_space_vog_overlay(true);
                driver.set_ads_crosshair_state(
                    self.ads_blend,
                    self.ads_scoped,
                    self.player_sprinting,
                );
                driver.set_hip_crosshair_hidden(self.hide_hip_crosshair);
                driver.set_mission_tracker_unlocked(self.mission_tracker_unlocked);
                if let Err(e) = driver.sync_after_advance(player, state, advance_dt) {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
                if driver.hud_toast_queue().active().is_some() || state.hud_toasts.is_empty() {
                    let allow_toast = state.hud_booted
                        && !self.boss_intro_active
                        && !driver.is_hud_bootup_playing();
                    if let Err(e) = driver.sync_hud_toast_queue(player, allow_toast) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                }
                if let Ok(post_cbs) = player.drain_callbacks(handle) {
                    step_callbacks = step_callbacks.saturating_add(post_cbs.len() as u64);
                    push_special_ui_sound_callbacks(
                        &mut self.pending_special_ui_sounds,
                        &post_cbs,
                    );
                }
            }
            let use_flat_after_sync = should_use_flat_hud_warp(
                self.boss_intro_active,
                bl2_state,
                self.bl2_hud.as_ref(),
            );
            let wants_hud_warp = !inventory_open
                && !use_flat_after_sync
                && self.hud_warp.is_active()
                && self
                    .bl2_hud
                    .as_ref()
                    .is_some_and(|d| d.movie() == handle && d.is_booted() && d.gpu_hud_warp());
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let entry = match prev_by_handle.remove(&handle) {
                        Some(mut existing)
                            if existing.texture_gen == texture_gen
                                && existing.hud_warp_bind_group.is_some() == wants_hud_warp =>
                        {
                            existing.tilt = layer_tilt;
                            existing.right_fade = layer_right_fade;
                            existing
                        }
                        _ => {
                            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &view);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &view);
                            let hud_warp_bind_group = wants_hud_warp
                                .then(|| compositor.create_hud_warp_bind_group(device, &view));
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group,
                                tilt: layer_tilt,
                                right_fade: layer_right_fade,
                            }
                        }
                    };
                    if Some(handle) == inventory_movie {
                        self.cached_inventory_layer = Some(entry.clone());
                    } else if Some(handle) == skills_movie {
                        self.cached_skills_layer = Some(entry.clone());
                    } else if Some(handle) == map_movie {
                        self.cached_map_layer = Some(entry.clone());
                    } else if Some(handle) == missions_movie {
                        self.cached_missions_layer = Some(entry.clone());
                    } else if Some(handle) == challenges_movie {
                        self.cached_challenges_layer = Some(entry.clone());
                    }
                    next_entries.push(entry);
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        self.last_step_callbacks = step_callbacks;
        self.total_callbacks = self.total_callbacks.saturating_add(step_callbacks);
        self.post_widget_init_due = widget_init;

        let post_sync_hud_warp = resolve_effective_hud_warp(
            self.boss_intro_active,
            bl2_state,
            self.bl2_hud.as_ref(),
            &self.hud_warp,
        );
        if !next_entries.is_empty() {
            composite_cached_entries(
                compositor,
                queue,
                encoder,
                target,
                &next_entries,
                &post_sync_hud_warp,
                &resolve_entry,
            );
        }

        let snapshot = collect_ui_snapshot(
            player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        );

        if cache_enabled && next_entries.len() == active_handles.len() && self.last_error.is_none() {
            self.hud_cache.entries = next_entries;
            self.hud_cache.last_snapshot = Some(snapshot.clone());
            if !inventory_open {
                self.hud_cache.last_hud_render_state = bl2_state.cloned();
                self.hud_cache.last_hud_reloading = hud_reloading;
            } else {
                self.hud_cache.last_hud_render_state = None;
                self.hud_cache.last_hud_reloading = false;
            }
        } else {
            self.hud_cache.entries.clear();
            self.hud_cache.last_snapshot = None;
            self.hud_cache.last_hud_render_state = None;
            self.hud_cache.last_hud_reloading = false;
            if cache_enabled {
                self.hud_cache.cadence.invalidate();
            }
        }

        Ok(Some(snapshot))
    }

    /// Lazily loads, boots, diff-syncs, and renders the native BL2 Scaleform Vending Machine movie
    /// (`UI_VendingMachine/VendingMachineInterface.swf`) into a cached offscreen texture.
    ///
    /// Idle frames with unchanged [`VendorOverlayView`] perform **0 Ruffle renders** and reuse the
    /// cached GPU bind group. Returns `Ok(true)` when a rendered layer is ready to composite, or
    /// `Ok(false)` when no vendor bundle is queued or boot failed (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn render_vendor(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        size: (u32, u32),
        view: &VendorOverlayView,
    ) -> Result<bool, String> {
        if self.vendor_boot_failed || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let _ = self.poll_background_menu_loads();
        if self.vendor_movie.is_none()
            && self.bl2_vendor.is_none()
            && self.pending_bl2_vendor.is_none()
        {
            let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Vendor);
        }
        let render_size = self.ui_render_size(size);
        if self.vendor_movie.is_none() && self.bl2_vendor.is_none() {
            if self.pending_bl2_vendor.is_none() || !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_vendor.take())
            else {
                return Ok(false);
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                VENDOR_STAGE_WIDTH as u32,
                VENDOR_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.vendor_movie = Some(handle);
                    let mut driver = Bl2VendorMovieDriver::new(handle);
                    if let Some(details) = self.pending_vendor_details.clone() {
                        driver.set_movie_details(Some(details));
                    }
                    self.bl2_vendor = Some(driver);
                    self.vendor_last_size = render_size;
                }
                Err(e) => {
                    self.vendor_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 VendingMachine {}: {e}",
                        pending.descriptor.path
                    ));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_vendor.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.vendor_last_size != render_size {
            self.cached_vendor_layer = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.vendor_last_size = render_size;
        }
        if !driver.is_booted() {
            if let Err(e) = driver.boot(player) {
                self.vendor_boot_failed = true;
                self.last_error = Some(format!("booting native BL2 VendingMachine: {e}"));
                let _ = player.close(handle, true);
                self.vendor_movie = None;
                self.bl2_vendor = None;
                self.cached_vendor_layer = None;
                return Ok(false);
            }
            self.cached_vendor_layer = None;
        }

        let synced = match driver.sync_view(player, view) {
            Ok(changed) => changed,
            Err(e) => {
                self.last_error = Some(format!("syncing native BL2 VendingMachine: {e}"));
                return Ok(self.cached_vendor_layer.is_some());
            }
        };
        let needs_render =
            synced || driver.needs_settle_frames() || self.cached_vendor_layer.is_none();
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 30.0) {
                self.last_error = Some(e.to_string());
            }
            let _ = driver.sync_view(player, view);
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let layer_tilt = Some(driver.menu_tilt());
                    let entry = match self.cached_vendor_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = layer_tilt;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: layer_tilt,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_vendor_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_vendor_layer.is_some())
    }

    /// Renders (or reuses cached) native Scaleform Vending Machine layer and composites it over
    /// `target` with [`Menu3dTilt`] perspective (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub fn encode_vendor(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: &VendorOverlayView,
    ) -> Result<bool, String> {
        if !self.render_vendor(device, queue, size, view)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) =
            (self.compositor.as_mut(), self.cached_vendor_layer.as_ref())
        else {
            return Ok(false);
        };
        let (effective_tilt, use_tilted) = entry.resolve_tilt(None);
        if use_tilted {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(queue, tilt, false);
        }
        let layer_ref = entry.bind_group_for(use_tilted);
        compositor.encode_cached_layers(encoder, target, &[layer_ref]);
        Ok(true)
    }

    /// Lazily loads, boots, diff-syncs, and renders the native BL2 Scaleform Pause Menu movie
    /// (`UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf`) into a cached offscreen texture.
    ///
    /// Idle frames with unchanged [`PauseMenuState`] perform **0 Ruffle renders** and reuse the
    /// cached GPU bind group. Returns `Ok(true)` when a rendered layer is ready to composite, or
    /// `Ok(false)` when no pause bundle is queued or boot failed (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn render_pause(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        state: &PauseMenuState,
    ) -> Result<bool, String> {
        if self.pause_boot_failed || !state.open || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let _ = self.poll_background_menu_loads();
        if self.pause_movie.is_none()
            && self.bl2_pause.is_none()
            && self.pending_bl2_pause.is_none()
        {
            let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Pause);
        }
        let render_size = self.ui_render_size(size);
        if self.last_front_end_state.take().is_some() {
            self.last_front_end_options_hash = None;
            self.cached_pause_layer = None;
        }
        self.front_end_open = false;
        if self.pause_movie.is_none() && self.bl2_pause.is_none() {
            if self.pending_bl2_pause.is_none() || !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_pause.take())
            else {
                return Ok(false);
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                PAUSE_STAGE_WIDTH as u32,
                PAUSE_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets.clone()) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.pause_virtual_assets = Some(pending.virtual_assets);
                    self.pause_movie = Some(handle);
                    self.bl2_pause = Some(Bl2PauseMovieDriver::new(handle));
                    self.pause_last_size = render_size;
                }
                Err(e) => {
                    self.pause_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 PauseMenu {}: {e}",
                        pending.descriptor.path
                    ));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_pause.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.pause_last_size != render_size {
            self.cached_pause_layer = None;
            self.cached_pause_backdrop = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.pause_last_size = render_size;
        }
        if !driver.is_booted() {
            if let Err(e) = driver.boot(player) {
                self.pause_boot_failed = true;
                self.last_error = Some(format!("booting native BL2 PauseMenu: {e}"));
                let _ = player.close(handle, true);
                self.pause_movie = None;
                self.bl2_pause = None;
                self.cached_pause_layer = None;
                self.cached_pause_backdrop = None;
                return Ok(false);
            }
            self.cached_pause_layer = None;
            self.cached_pause_backdrop = None;
        }

        let synced = match driver.sync_state(player, state) {
            Ok(changed) => changed,
            Err(e) => {
                self.last_error = Some(format!("syncing native BL2 PauseMenu: {e}"));
                return Ok(self.cached_pause_layer.is_some());
            }
        };
        let needs_backdrop = self
            .cached_pause_backdrop
            .as_ref()
            .is_none_or(|(sz, _, _)| *sz != render_size);
        let needs_render =
            synced || driver.needs_settle_frames() || self.cached_pause_layer.is_none() || needs_backdrop;
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 24.0) {
                self.last_error = Some(e.to_string());
            }
            let _ = driver.sync_state(player, state);
            // Separate `menu.pauseMenuDeco` (flat full-screen dark vignette) from `menu.inner`
            // (3D-tilted 4° header / 15° list) so the perspective-tilted left scissor band never
            // lifts the bottom/top edge of the dark backdrop into a diagonal undimmed cutout.
            let has_pause_deco = driver.has_pause_deco();
            if has_pause_deco && (needs_backdrop || driver.needs_settle_frames()) {
                let _ = player.set_variable(handle, "menu.inner._visible", AsValue::Bool(false));
                let _ =
                    player.set_variable(handle, "menu.pauseMenuDeco._visible", AsValue::Bool(true));
                if let Ok((src_tex, _)) = player.render_to_texture_with_generation(handle) {
                    let tex_size = src_tex.size();
                    let backdrop_tex = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("ow-host pause flat backdrop"),
                        size: tex_size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: src_tex.format(),
                        usage: wgpu::TextureUsages::COPY_DST
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    });
                    let mut copy_enc =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("ow-host pause backdrop copy"),
                        });
                    copy_enc.copy_texture_to_texture(
                        src_tex.as_image_copy(),
                        backdrop_tex.as_image_copy(),
                        tex_size,
                    );
                    queue.submit([copy_enc.finish()]);
                    let backdrop_view =
                        backdrop_tex.create_view(&wgpu::TextureViewDescriptor::default());
                    let backdrop_bg = compositor.create_bind_group(device, &backdrop_view);
                    self.cached_pause_backdrop = Some((render_size, backdrop_tex, backdrop_bg));
                }
                let _ = player.set_variable(handle, "menu.inner._visible", AsValue::Bool(true));
            }
            let detached_backdrop = has_pause_deco && self.cached_pause_backdrop.is_some();
            if detached_backdrop {
                let _ = player.set_variable(
                    handle,
                    "menu.pauseMenuDeco._visible",
                    AsValue::Bool(false),
                );
            }
            let render_res = player.render_to_texture_with_generation(handle);
            if detached_backdrop {
                let _ =
                    player.set_variable(handle, "menu.pauseMenuDeco._visible", AsValue::Bool(true));
            }
            match render_res {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let layer_tilt = Some(driver.menu_tilt());
                    self.cached_pause_header_tilt = Some(driver.header_tilt());
                    self.cached_pause_header_split_y = driver.header_split_y_ratio();
                    let entry = match self.cached_pause_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = layer_tilt;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            self.cached_pause_header_bg = Some((
                                handle,
                                texture_gen,
                                compositor.create_secondary_tilted_bind_group(device, &tv),
                            ));
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: layer_tilt,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_pause_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_pause_layer.is_some())
    }

    /// Starts a background thread to extract and convert `UI_Options.Options` SWF from
    /// `Startup.upk` off the render thread so opening Pause -> Options or Front-End -> Options
    /// never hitches the first frame (**UNVERIFIED** host optimization).
    pub fn start_background_options_prewarm(&mut self) -> bool {
        if self.options_movie.is_some()
            || self.options_boot_failed
            || self.prewarmed_options_bundle.is_some()
            || self.options_swf_rx.is_some()
        {
            return false;
        }
        let Some(cooked_dir) = self.cooked_dir.clone() else {
            return false;
        };
        let shared_assets = self.pause_virtual_assets.clone();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("ow-options-swf-prewarm".to_string())
            .spawn(move || {
                let res = prepare_options_swf_bundle(&cooked_dir, shared_assets.as_ref());
                let _ = tx.send(res);
            })
            .is_ok()
        {
            self.options_swf_rx = Some(rx);
            true
        } else {
            false
        }
    }

    /// Non-blockingly polls the background `UI_Options.Options` pre-warm worker. Returns `true`
    /// when a pre-warmed [`crate::pause_movie::OptionsSwfBundle`] is ready in memory.
    pub fn poll_background_options_prewarm(&mut self) -> bool {
        if self.prewarmed_options_bundle.is_some() {
            return true;
        }
        let Some(rx) = self.options_swf_rx.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok(bundle)) => {
                self.prewarmed_options_bundle = Some(bundle);
                self.options_swf_rx = None;
                true
            }
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                self.options_swf_rx = None;
                false
            }
            Err(mpsc::TryRecvError::Empty) => false,
        }
    }

    /// True when a pre-warmed `UI_Options.Options` SWF bundle is cached in memory or mounted.
    pub fn has_prewarmed_options_bundle(&self) -> bool {
        self.prewarmed_options_bundle.is_some() || self.options_movie.is_some()
    }

    /// Spawns a background worker to decode cooked `Prop_TitleCard_02` boss title-card textures
    /// for `map_name` off the render thread so the first boss title card triggers with zero
    /// disk/decode hitch (**UNVERIFIED** host optimization).
    pub fn start_background_titlecard_prewarm(&mut self, map_name: &str) -> bool {
        let trimmed = map_name.trim();
        if trimmed.is_empty()
            || self.titlecard_prewarm_rx.is_some()
            || self
                .titlecard_prewarm_map
                .as_deref()
                .is_some_and(|prev| prev.eq_ignore_ascii_case(trimmed))
        {
            return false;
        }
        let Some(cooked_dir) = self.cooked_dir.clone() else {
            return false;
        };
        let map_owned = trimmed.to_string();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("ow-titlecard-prewarm".to_string())
            .spawn(move || {
                let cards: Vec<crate::titlecard_textures::CookedBossTitleCardAssets> =
                    crate::titlecard_textures::load_titlecards_for_map(&cooked_dir, &map_owned)
                        .into_values()
                        .collect();
                let _ = tx.send(cards);
            })
            .is_ok()
        {
            self.titlecard_prewarm_rx = Some(rx);
            self.titlecard_prewarm_map = Some(trimmed.to_string());
            true
        } else {
            false
        }
    }

    /// Non-blockingly drains any completed background boss title-card texture decodes and uploads
    /// them into [`TitleCardTextureRenderer`]. Returns the number of uploaded boss cards.
    pub fn poll_background_titlecard_prewarm(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> usize {
        let Some(rx) = self.titlecard_prewarm_rx.as_ref() else {
            return 0;
        };
        let cards = match rx.try_recv() {
            Ok(cards) => {
                self.titlecard_prewarm_rx = None;
                cards
            }
            Err(mpsc::TryRecvError::Empty) => return 0,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.titlecard_prewarm_rx = None;
                return 0;
            }
        };
        if cards.is_empty() {
            return 0;
        }
        let Some(format) = self.target_format else {
            return 0;
        };
        if self.titlecard_renderer.is_none() {
            self.titlecard_renderer = Some(TitleCardTextureRenderer::new(
                device,
                queue,
                format,
                self.cooked_dir.clone(),
            ));
        }
        let mut uploaded = 0usize;
        if let Some(renderer) = self.titlecard_renderer.as_mut() {
            if let Some(ref map_name) = self.titlecard_prewarm_map {
                renderer.set_active_map(Some(map_name.clone()));
            }
            for card in cards {
                renderer.upload_boss(device, queue, &card);
                uploaded += 1;
            }
        }
        uploaded
    }

    /// True while a background boss title-card pre-warm worker is in flight.
    pub fn is_titlecard_prewarm_pending(&self) -> bool {
        self.titlecard_prewarm_rx.is_some()
    }

    /// Renders (or reuses cached) native Scaleform Pause Menu layer and composites it over
    /// `target` with split `4.0°` header / `15.0°` list [`Menu3dTilt`] perspective (Wave 2,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn encode_pause(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        state: &PauseMenuState,
    ) -> Result<bool, String> {
        if !self.render_pause(device, queue, size, state)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) =
            (self.compositor.as_mut(), self.cached_pause_layer.as_ref())
        else {
            return Ok(false);
        };
        let (effective_tilt, use_tilted) = entry.resolve_tilt(None);
        if use_tilted {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(queue, tilt, false);
            let mut layers = Vec::with_capacity(4);
            if let Some((_, _, backdrop_bg)) = self.cached_pause_backdrop.as_ref() {
                layers.push(CachedLayerRef::new(backdrop_bg, false));
            }
            if let (Some((_, _, header_bg)), Some(hdr_tilt)) = (
                self.cached_pause_header_bg.as_ref(),
                self.cached_pause_header_tilt,
            ) {
                let (header_scissor, list_scissor, right_scissor) =
                    title_menu_split_scissor_rects_3band(size, self.cached_pause_header_split_y);
                let _ = compositor.update_secondary_tilt_uniform(queue, hdr_tilt, false);
                layers.push(
                    CachedLayerRef::new(header_bg, true).with_scissor_rect(Some(header_scissor)),
                );
                layers.push(
                    CachedLayerRef::new(&entry.tilted_bind_group, true)
                        .with_scissor_rect(Some(list_scissor)),
                );
                layers.push(
                    CachedLayerRef::new(&entry.flat_bind_group, false)
                        .with_scissor_rect(Some(right_scissor)),
                );
            } else {
                let (left_scissor, right_scissor) = title_menu_split_scissor_rects(size);
                layers.push(
                    CachedLayerRef::new(&entry.tilted_bind_group, true)
                        .with_scissor_rect(Some(left_scissor)),
                );
                layers.push(
                    CachedLayerRef::new(&entry.flat_bind_group, false)
                        .with_scissor_rect(Some(right_scissor)),
                );
            }
            compositor.encode_cached_layers_scissored(encoder, target, size, &layers);
        } else {
            let mut layers = Vec::with_capacity(2);
            if let Some((_, _, backdrop_bg)) = self.cached_pause_backdrop.as_ref() {
                layers.push((backdrop_bg, false));
            }
            layers.push(entry.bind_group_for(false));
            compositor.encode_cached_layers(encoder, target, &layers);
        }
        Ok(true)
    }

    /// Lazily loads, boots, diff-syncs, and renders the native BL2 Scaleform Front-End Main Menu /
    /// Character Select movie (`UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf`) on the shared
    /// `TitleMenusClik` slot (`Bl2PauseMovieDriver::sync_front_end`; lane WAB-INT, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn render_front_end(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        size: (u32, u32),
        state: &FrontEndMenuState,
    ) -> Result<bool, String> {
        if self.pause_boot_failed || !state.open || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let _ = self.poll_background_menu_loads();
        if self.pause_movie.is_none()
            && self.bl2_pause.is_none()
            && self.pending_bl2_pause.is_none()
        {
            let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Pause);
        }
        let render_size = self.ui_render_size(size);
        self.front_end_open = true;
        if self.pause_movie.is_none() && self.bl2_pause.is_none() {
            if self.pending_bl2_pause.is_none() || !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_pause.take())
            else {
                return Ok(false);
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                PAUSE_STAGE_WIDTH as u32,
                PAUSE_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets.clone()) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.pause_virtual_assets = Some(pending.virtual_assets);
                    self.pause_movie = Some(handle);
                    self.bl2_pause = Some(Bl2PauseMovieDriver::new(handle));
                    self.pause_last_size = render_size;
                }
                Err(e) => {
                    self.pause_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 FrontEnd TitleMenusClik {}: {e}",
                        pending.descriptor.path
                    ));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_pause.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.pause_last_size != render_size {
            self.cached_pause_layer = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.pause_last_size = render_size;
        }
        if !driver.is_booted() {
            if let Err(e) = driver.boot(player) {
                self.pause_boot_failed = true;
                self.last_error = Some(format!("booting native BL2 FrontEnd TitleMenusClik: {e}"));
                let _ = player.close(handle, true);
                self.pause_movie = None;
                self.bl2_pause = None;
                self.cached_pause_layer = None;
                return Ok(false);
            }
            self.cached_pause_layer = None;
        }

        let fe_opts_hash = if matches!(state.page, FrontEndPage::Options) {
            let opts = self.front_end_options_menu.as_ref();
            Some(opts.map_or_else(
                || crate::pause_movie::options_menu_state_hash(&OptionsMenuState::default()),
                crate::pause_movie::options_menu_state_hash,
            ))
        } else {
            None
        };
        let state_changed = self.last_front_end_state.as_ref() != Some(state)
            || (matches!(state.page, FrontEndPage::Options)
                && self.last_front_end_options_hash != fe_opts_hash);
        if matches!(state.page, FrontEndPage::Options) {
            let opts = self.front_end_options_menu.clone().unwrap_or_default();
            if let Err(e) = driver.sync_front_end_with_options(player, state, &opts, None) {
                self.last_error = Some(format!(
                    "syncing native BL2 FrontEnd Options TitleMenusClik: {e}"
                ));
                return Ok(self.cached_pause_layer.is_some());
            }
        } else if let Err(e) = driver.sync_front_end(player, state) {
            self.last_error = Some(format!("syncing native BL2 FrontEnd TitleMenusClik: {e}"));
            return Ok(self.cached_pause_layer.is_some());
        }
        self.last_front_end_state = Some(state.clone());
        self.last_front_end_options_hash = fe_opts_hash;

        let needs_render =
            state_changed || driver.needs_settle_frames() || self.cached_pause_layer.is_none();
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 24.0) {
                self.last_error = Some(e.to_string());
            }
            if matches!(state.page, FrontEndPage::Options) {
                let opts = self.front_end_options_menu.clone().unwrap_or_default();
                let _ = driver.sync_front_end_with_options(player, state, &opts, None);
            } else {
                let _ = driver.sync_front_end(player, state);
            }
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let layer_tilt = Some(driver.menu_tilt());
                    self.cached_pause_header_tilt = Some(driver.header_tilt());
                    self.cached_pause_header_split_y = driver.header_split_y_ratio();
                    let entry = match self.cached_pause_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = layer_tilt;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            self.cached_pause_header_bg = Some((
                                handle,
                                texture_gen,
                                compositor.create_secondary_tilted_bind_group(device, &tv),
                            ));
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: layer_tilt,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_pause_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_pause_layer.is_some())
    }

    /// Lazily loads, boots, diff-syncs, and renders Borderlands 2's real cooked
    /// `UI_Options.Options` SWF from `Startup.upk` into a cached offscreen texture.
    pub fn render_options(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        size: (u32, u32),
        options_menu: &OptionsMenuState,
    ) -> Result<bool, String> {
        if self.options_boot_failed || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let render_size = self.ui_render_size(size);
        if self.options_movie.is_none() && self.bl2_options.is_none() {
            let Some(cooked_dir) = self.cooked_dir.clone() else {
                return Ok(false);
            };
            if !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let bundle = if let Some(prewarmed) = self
                .poll_background_options_prewarm()
                .then(|| self.prewarmed_options_bundle.take())
                .flatten()
            {
                prewarmed
            } else {
                match prepare_options_swf_bundle(&cooked_dir, self.pause_virtual_assets.as_ref()) {
                    Ok(b) => b,
                    Err(err) => {
                        self.options_boot_failed = true;
                        self.last_error = Some(err);
                        return Ok(false);
                    }
                }
            };
            let Some(player) = self.player.as_mut() else {
                return Ok(false);
            };
            let mut desc = MovieDescriptor::new("UI_Options/Options.swf", bundle.options_swf);
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &desc.bytes,
                PAUSE_STAGE_WIDTH as u32,
                PAUSE_STAGE_HEIGHT as u32,
            ) {
                desc.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&desc, bundle.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.options_movie = Some(handle);
                    self.bl2_options = Some(Bl2OptionsMovieDriver::new(handle));
                    self.options_last_size = render_size;
                }
                Err(e) => {
                    self.options_boot_failed = true;
                    self.last_error = Some(format!("loading native BL2 UI_Options.Options: {e}"));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_options.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.options_last_size != render_size {
            self.cached_options_layer = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.options_last_size = render_size;
        }
        if !driver.is_booted() {
            if let Err(e) = driver.boot(player) {
                self.options_boot_failed = true;
                self.last_error = Some(format!("booting native BL2 UI_Options.Options: {e}"));
                let _ = player.close(handle, true);
                self.options_movie = None;
                self.bl2_options = None;
                self.cached_options_layer = None;
                return Ok(false);
            }
            self.cached_options_layer = None;
        }
        let synced = match driver.sync_options(player, options_menu) {
            Ok(changed) => changed,
            Err(e) => {
                self.last_error = Some(format!("syncing native BL2 UI_Options.Options: {e}"));
                return Ok(self.cached_options_layer.is_some());
            }
        };
        let needs_render =
            synced || driver.needs_settle_frames() || self.cached_options_layer.is_none();
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 24.0) {
                self.last_error = Some(e.to_string());
            }
            let _ = driver.sync_options(player, options_menu);
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let entry = match self.cached_options_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = None;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: None,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_options_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_options_layer.is_some())
    }

    /// Renders and composites Borderlands 2's real cooked `UI_Options.Options` SWF over `target`.
    pub fn encode_options(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        options_menu: &OptionsMenuState,
    ) -> Result<bool, String> {
        if !self.render_options(device, queue, size, options_menu)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) =
            (self.compositor.as_mut(), self.cached_options_layer.as_ref())
        else {
            return Ok(false);
        };
        let layer_ref = entry.bind_group_for(false);
        compositor.encode_cached_layers(encoder, target, &[layer_ref]);
        Ok(true)
    }

    /// Routes live Pause rendering to Borderlands 2's real cooked `UI_Options.Options` SWF when
    /// `pause_options_open` is `true` and `pause_options_menu` is present (falling back cleanly to
    /// `encode_pause` if the Options SWF cannot boot).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_pause_or_options(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        pause_state: &PauseMenuState,
        pause_options_open: bool,
        pause_options_menu: Option<&OptionsMenuState>,
    ) -> Result<bool, String> {
        if pause_options_open
            && let Some(opts) = pause_options_menu
        {
            if let (Some(compositor), Some((_, _, backdrop_bg))) =
                (self.compositor.as_mut(), self.cached_pause_backdrop.as_ref())
            {
                compositor.encode_cached_layers(encoder, target, &[(backdrop_bg, false)]);
            }
            if self.encode_options(device, queue, encoder, target, size, opts)? {
                return Ok(true);
            }
        }
        self.encode_pause(device, queue, encoder, target, size, pause_state)
    }

    /// Stores the live host [`wgpu::Instance`] and [`wgpu::Adapter`] so secondary Scaleform stages
    /// (such as Track 1's `UI_Lobby_LoadCharacter.LoadCharacter`) reuse them directly without
    /// creating a duplicate `wgpu::Instance` or calling `request_adapter`.
    pub fn set_wgpu_context(&mut self, instance: wgpu::Instance, adapter: wgpu::Adapter) {
        self.wgpu_instance = Some(instance);
        self.wgpu_adapter = Some(adapter);
    }

    /// True while Track 1's real `UI_Lobby_LoadCharacter.LoadCharacter` SWF stage is active.
    pub fn is_load_character_open(&self) -> bool {
        self.load_character_stage.is_some()
    }

    /// Closes any open `LoadCharacterMovieStage` instance while keeping its converted SWF bundle
    /// cached for instant re-opening.
    pub fn close_load_character(&mut self) {
        self.load_character_stage = None;
    }

    /// Forwards keyboard/mouse events into the active `LoadCharacterMovieStage`, returning a
    /// [`crate::load_character_movie::LoadCharacterOutcome`] when the user selects a character or
    /// cancels (`Esc`).
    pub fn handle_load_character_window_event(
        &mut self,
        event: &winit::event::WindowEvent,
    ) -> Option<crate::load_character_movie::LoadCharacterOutcome> {
        self.load_character_stage
            .as_mut()
            .and_then(|stage| stage.window_event(event))
    }

    /// Lazily initializes and composites Track 1's cooked `UI_Lobby_LoadCharacter.LoadCharacter`
    /// SWF directly over the live 3D `Menumap` scene (`clear_background = false`), returning
    /// `Ok(false)` when no local BL2 install / GPU adapter is available so callers can fall back
    /// gracefully.
    pub fn encode_load_character(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: std::time::Duration,
    ) -> Result<bool, String> {
        if self.load_character_boot_failed || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        if self.load_character_stage.is_none() {
            let (Some(cooked_dir), Some(format)) =
                (self.cooked_dir.clone(), self.target_format)
            else {
                return Ok(false);
            };
            if self.load_character_bundle.is_none() {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                match crate::load_character_movie::prepare_load_character_swf_bundle_cancellable(
                    &cooked_dir,
                    &cancel,
                ) {
                    Ok(bundle) => {
                        self.load_character_bundle = Some(bundle);
                    }
                    Err(err) => {
                        self.load_character_boot_failed = true;
                        self.last_error = Some(err);
                        return Ok(false);
                    }
                }
            }
            let Some(bundle) = self.load_character_bundle.as_ref() else {
                return Ok(false);
            };
            let owsv_dir = std::env::var_os("OW_SAVE_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("local").join("saves"));
            let entries = crate::load_character_movie::discover_load_character_entries(
                Some(&owsv_dir),
                None,
                &bundle.available_classes,
                &bundle.strings,
            );
            let (Some(instance), Some(adapter)) =
                (self.wgpu_instance.clone(), self.wgpu_adapter.clone())
            else {
                // Never fabricate a duplicate `wgpu::Instance` or call `request_adapter` here:
                // when no live `Gpu` instance/adapter was provided (e.g. headless synthetic tests),
                // fall back gracefully to `TitleMenusClik`.
                return Ok(false);
            };
            match crate::load_character_movie::LoadCharacterMovieStage::from_bundle_with_wgpu(
                instance,
                adapter,
                device,
                queue,
                format,
                bundle,
                entries,
                size,
            ) {
                Ok(stage) => {
                    self.load_character_stage = Some(stage);
                }
                Err(err) => {
                    self.load_character_boot_failed = true;
                    self.last_error = Some(err);
                    return Ok(false);
                }
            }
        }
        let Some(stage) = self.load_character_stage.as_mut() else {
            return Ok(false);
        };
        stage.encode(device, encoder, target, size, dt, false)?;
        Ok(true)
    }

    /// Renders (or reuses cached) native Scaleform Front-End Main Menu / Character Select layer and
    /// composites it over `target` with split `4.0°` header / `15.0°` list [`Menu3dTilt`]
    /// perspective, or renders Borderlands 2's real cooked `UI_Options.Options` SWF when
    /// `FrontEndPage::Options` is open, or Track 1's real `UI_Lobby_LoadCharacter.LoadCharacter`
    /// SWF when `FrontEndPage::SelectCharacter` is open.
    pub fn encode_front_end(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        state: &FrontEndMenuState,
    ) -> Result<bool, String> {
        if !state.open || !matches!(state.page, FrontEndPage::SelectCharacter) {
            self.close_load_character();
        }
        if state.open && matches!(state.page, FrontEndPage::SelectCharacter) {
            if self.encode_load_character(
                device,
                queue,
                encoder,
                target,
                size,
                std::time::Duration::from_millis(16),
            )? {
                return Ok(true);
            }
        }
        if state.open && matches!(state.page, FrontEndPage::Options) {
            let opts = self.front_end_options_menu.clone().unwrap_or_default();
            if self.encode_options(device, queue, encoder, target, size, &opts)? {
                return Ok(true);
            }
        }
        if !self.render_front_end(device, queue, size, state)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) =
            (self.compositor.as_mut(), self.cached_pause_layer.as_ref())
        else {
            return Ok(false);
        };
        let (effective_tilt, use_tilted) = entry.resolve_tilt(None);
        if use_tilted {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(queue, tilt, false);
            if let (Some((_, _, header_bg)), Some(hdr_tilt)) = (
                self.cached_pause_header_bg.as_ref(),
                self.cached_pause_header_tilt,
            ) {
                let (header_scissor, list_scissor, right_scissor) =
                    title_menu_split_scissor_rects_3band(size, self.cached_pause_header_split_y);
                let _ = compositor.update_secondary_tilt_uniform(queue, hdr_tilt, false);
                let layers = [
                    CachedLayerRef::new(header_bg, true).with_scissor_rect(Some(header_scissor)),
                    CachedLayerRef::new(&entry.tilted_bind_group, true)
                        .with_scissor_rect(Some(list_scissor)),
                    CachedLayerRef::new(&entry.flat_bind_group, false)
                        .with_scissor_rect(Some(right_scissor)),
                ];
                compositor.encode_cached_layers_scissored(encoder, target, size, &layers);
            } else {
                let (left_scissor, right_scissor) = title_menu_split_scissor_rects(size);
                let layers = [
                    CachedLayerRef::new(&entry.tilted_bind_group, true)
                        .with_scissor_rect(Some(left_scissor)),
                    CachedLayerRef::new(&entry.flat_bind_group, false)
                        .with_scissor_rect(Some(right_scissor)),
                ];
                compositor.encode_cached_layers_scissored(encoder, target, size, &layers);
            }
        } else {
            let layer_ref = entry.bind_group_for(false);
            compositor.encode_cached_layers(encoder, target, &[layer_ref]);
        }
        Ok(true)
    }

    /// Lazily loads, boots, diff-syncs, and renders the native BL2 Scaleform Fast Travel movie
    /// (`UI_FastTravelStation/FastTravelStation.swf`) into a cached offscreen texture.
    ///
    /// Idle frames with unchanged [`FastTravelMenuState`] perform **0 Ruffle renders** and reuse the
    /// cached GPU bind group. Returns `Ok(true)` when a rendered layer is ready to composite, or
    /// `Ok(false)` when no fast-travel bundle is queued, closed, or boot failed (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn render_fast_travel(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        size: (u32, u32),
        state: &FastTravelMenuState,
    ) -> Result<bool, String> {
        if self.fast_travel_boot_failed || !state.open || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let _ = self.poll_background_menu_loads();
        if self.fast_travel_movie.is_none()
            && self.bl2_fast_travel.is_none()
            && self.pending_bl2_fast_travel.is_none()
        {
            let _ = self.ensure_background_menu_ready(BackgroundMenuKind::FastTravel);
        }
        let render_size = self.ui_render_size(size);
        if self.fast_travel_movie.is_none() && self.bl2_fast_travel.is_none() {
            if self.pending_bl2_fast_travel.is_none() || !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let (Some(player), Some(mut pending)) =
                (self.player.as_mut(), self.pending_bl2_fast_travel.take())
            else {
                return Ok(false);
            };
            if let Ok(rewritten) = rewrite_swf_stage_rect(
                &pending.descriptor.bytes,
                FAST_TRAVEL_STAGE_WIDTH as u32,
                FAST_TRAVEL_STAGE_HEIGHT as u32,
            ) {
                pending.descriptor.bytes = rewritten;
            }
            match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
                Ok(handle) => {
                    let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.fast_travel_movie = Some(handle);
                    self.bl2_fast_travel = Some(Bl2FastTravelMovieDriver::new(handle));
                    self.fast_travel_last_size = render_size;
                }
                Err(e) => {
                    self.fast_travel_boot_failed = true;
                    self.last_error = Some(format!(
                        "loading native BL2 FastTravelStation {}: {e}",
                        pending.descriptor.path
                    ));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_fast_travel.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.fast_travel_last_size != render_size {
            self.cached_fast_travel_layer = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.fast_travel_last_size = render_size;
        }
        if !driver.is_booted() {
            if let Err(e) = driver.boot(player) {
                self.fast_travel_boot_failed = true;
                self.last_error = Some(format!("booting native BL2 FastTravelStation: {e}"));
                let _ = player.close(handle, true);
                self.fast_travel_movie = None;
                self.bl2_fast_travel = None;
                self.cached_fast_travel_layer = None;
                return Ok(false);
            }
            self.cached_fast_travel_layer = None;
        }

        let synced = match driver.sync_state(player, state) {
            Ok(changed) => changed,
            Err(e) => {
                self.last_error = Some(format!("syncing native BL2 FastTravelStation: {e}"));
                return Ok(self.cached_fast_travel_layer.is_some());
            }
        };
        let needs_render =
            synced || driver.needs_settle_frames() || self.cached_fast_travel_layer.is_none();
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 24.0) {
                self.last_error = Some(e.to_string());
            }
            let _ = driver.sync_state(player, state);
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let layer_tilt = Some(driver.menu_tilt());
                    let entry = match self.cached_fast_travel_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = layer_tilt;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: layer_tilt,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_fast_travel_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_fast_travel_layer.is_some())
    }

    /// Renders (or reuses cached) native Scaleform Fast Travel layer and composites it over
    /// `target` with [`Menu3dTilt`] perspective (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub fn encode_fast_travel(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        state: &FastTravelMenuState,
    ) -> Result<bool, String> {
        if !self.render_fast_travel(device, queue, size, state)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) = (
            self.compositor.as_mut(),
            self.cached_fast_travel_layer.as_ref(),
        ) else {
            return Ok(false);
        };
        let (effective_tilt, use_tilted) = entry.resolve_tilt(None);
        if use_tilted {
            let tilt = effective_tilt.unwrap_or_else(Menu3dTilt::identity);
            let _ = compositor.update_tilt_uniform(queue, tilt, false);
        }
        let layer_ref = entry.bind_group_for(use_tilted);
        compositor.encode_cached_layers(encoder, target, &[layer_ref]);
        Ok(true)
    }

    /// Lazily loads, boots, syncs, and renders the native BL2 Scaleform magnifying scope movie
    /// (`UI_Scopes/Scopes.swf`) onto an offscreen GPU texture with transparent center aperture
    /// (lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    pub fn render_scope(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        state: &ScopeOverlayState,
        weapon_family: WeaponFamily,
        manufacturer: Option<&str>,
    ) -> Result<bool, String> {
        if self.scope_boot_failed || !state.alpha.is_finite() || state.alpha <= 0.01 || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let _ = self.poll_background_menu_loads();
        if self.scope_movie.is_none()
            && self.bl2_scope.is_none()
            && self.pending_bl2_scope.is_none()
        {
            let _ = self.ensure_background_menu_ready(BackgroundMenuKind::Scope);
        }
        let render_size = self.ui_render_size(size);
        if self.scope_movie.is_none() && self.bl2_scope.is_none() {
            if self.pending_bl2_scope.is_none() || !self.ensure_wgpu_player(render_size) {
                return Ok(false);
            }
            let (Some(player), Some(bundle)) = (self.player.as_mut(), self.pending_bl2_scope.take()) else {
                return Ok(false);
            };
            match Bl2ScopeMovieDriver::load_bundle(player, &bundle) {
                Ok(driver) => {
                    let handle = driver.movie();
                    let _ = player.resize(handle, render_size.0, render_size.1);
                    self.scope_movie = Some(handle);
                    self.bl2_scope = Some(driver);
                    self.scope_last_size = render_size;
                }
                Err(e) => {
                    self.scope_boot_failed = true;
                    self.last_error = Some(format!("loading native BL2 UI_Scopes.Scopes: {e}"));
                    return Ok(false);
                }
            }
        }
        let (Some(compositor), Some(player), Some(driver)) = (
            self.compositor.as_ref(),
            self.player.as_mut(),
            self.bl2_scope.as_mut(),
        ) else {
            return Ok(false);
        };
        if !player.is_wgpu() {
            return Ok(false);
        }
        let handle = driver.movie();
        if !player.is_loaded(handle) {
            return Ok(false);
        }
        if self.scope_last_size != render_size {
            self.cached_scope_layer = None;
            if let Err(e) = player.resize(handle, render_size.0, render_size.1) {
                self.last_error = Some(e.to_string());
                return Ok(false);
            }
            self.scope_last_size = render_size;
        }
        if !driver.is_booted()
            && let Err(e) = driver.boot(player)
        {
            self.scope_boot_failed = true;
            self.last_error = Some(format!("booting native BL2 UI_Scopes.Scopes: {e}"));
            let _ = player.close(handle, true);
            self.scope_movie = None;
            self.bl2_scope = None;
            self.cached_scope_layer = None;
            return Ok(false);
        }
        let synced = match driver.sync_overlay_state(player, state, weapon_family, manufacturer) {
            Ok(changed) => changed,
            Err(e) => {
                self.last_error = Some(format!("syncing native BL2 UI_Scopes.Scopes: {e}"));
                return Ok(self.cached_scope_layer.is_some());
            }
        };
        let needs_render =
            synced || driver.needs_settle_frames() || self.cached_scope_layer.is_none();
        if needs_render {
            if let Err(e) = player.advance(handle, 1.0 / 24.0) {
                self.last_error = Some(e.to_string());
            }
            let _ = driver.sync_overlay_state(player, state, weapon_family, manufacturer);
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    self.ruffle_renders_total = self.ruffle_renders_total.saturating_add(1);
                    let entry = match self.cached_scope_layer.take() {
                        Some(mut existing)
                            if existing.handle == handle && existing.texture_gen == texture_gen =>
                        {
                            existing.tilt = None;
                            existing.right_fade = false;
                            existing
                        }
                        _ => {
                            let tv = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &tv);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &tv);
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                hud_warp_bind_group: None,
                                tilt: None,
                                right_fade: false,
                            }
                        }
                    };
                    self.cached_scope_layer = Some(entry);
                }
                Err(e) => {
                    self.last_error = Some(e.to_string());
                }
            }
        }
        Ok(self.cached_scope_layer.is_some())
    }

    /// Renders (or reuses cached) native Scaleform `UI_Scopes.Scopes` frame and composites it flat
    /// over the 3D scene `target` (preserving transparent center aperture; lane WFG-INT / WF1;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_scope(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        state: &ScopeOverlayState,
        weapon_family: WeaponFamily,
        manufacturer: Option<&str>,
    ) -> Result<bool, String> {
        if !self.render_scope(device, size, state, weapon_family, manufacturer)? {
            return Ok(false);
        }
        let (Some(compositor), Some(entry)) = (
            self.compositor.as_ref(),
            self.cached_scope_layer.as_ref(),
        ) else {
            return Ok(false);
        };
        let layer_ref = entry.bind_group_for(false);
        compositor.encode_cached_layers(encoder, target, &[layer_ref]);
        Ok(true)
    }
}

/// Alias for [`WindowedUiLayer`] used by callers referencing `PlayUiLayer`.
pub type PlayUiLayer = WindowedUiLayer;

// ------------------------------------------------------------------------------------------------
// Wave 32: Clean-Room In-Game Quick-Change Station UI Contract & Overlay Renderer (`UNVERIFIED`)
//
// AI-assisted (Antigravity / Gemini Helium).
//
// All layout proportions, colors, and level-scaled respec prompts are clean-room host stand-ins
// (`UNVERIFIED` in the running `Borderlands2.exe`).
// ------------------------------------------------------------------------------------------------

/// Resolves a human-readable Quick-Change station name for `map_name` when no explicit station
/// override is provided (`UNVERIFIED` clean-room host labels).
pub fn resolve_quick_change_station_name(map_name: &str, station_hint: Option<&str>) -> String {
    if let Some(hint) = station_hint.map(str::trim).filter(|s| !s.is_empty()) {
        return hint.to_string();
    }
    let lower = map_name.trim().to_ascii_lowercase();
    let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    match stem {
        "southernshelf_p" | "southernshelf" => "Liar's Berg Quick-Change".to_string(),
        "sanctuary_p" | "sanctuary" | "sanctuaryair_p" => "Sanctuary Quick-Change".to_string(),
        "glacial_p" | "glacialintro_p" => "Windshear Waste Quick-Change".to_string(),
        "ice_p" => "Three Horns Quick-Change".to_string(),
        _ => "Quick-Change Station".to_string(),
    }
}

/// Reason a Quick-Change Skill Tree Respec request or confirmation was safely denied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickChangeRespecDenyReason {
    /// Player has zero invested skill points to refund.
    ZeroSpentPoints,
    /// Player cannot afford the level-scaled respec fee.
    InsufficientCash,
}

/// User or script command dispatched into the live Quick-Change Station menu (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickChangeMenuAction {
    SetTab(QuickChangeTab),
    CycleTab(i32),
    CycleHead(i32),
    SelectHead(usize),
    CycleSkin(i32),
    SelectSkin(usize),
    SetName(String),
    PushNameChar(char),
    BackspaceName,
    RequestRespec,
    ConfirmRespec,
    CancelRespec,
    RevertPreview,
    Apply,
    Cancel,
    Escape,
}

/// Outcome returned after executing a [`QuickChangeMenuAction`] on `PlayWorld`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickChangeMenuOutcome {
    Ignored,
    Updated,
    RespecConfirmRequested {
        cost: u32,
        spent_points: u32,
    },
    RespecDenied {
        reason: QuickChangeRespecDenyReason,
        cost: u32,
        player_cash: u32,
    },
    RespecApplied(crate::char_select_movie::SkillRespecOutcome),
    RespecConfirmCancelled,
    Applied(crate::char_select_movie::QuickChangeApplyResult),
    Cancelled,
}

/// Immutable display entry for a single Head or Skin row inside [`QuickChangeMenuView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickChangeOptionView {
    pub index: usize,
    pub display_name: String,
    pub is_default: bool,
    pub unlocked: bool,
    pub selected: bool,
}

/// Immutable snapshot of the open in-game Quick-Change Station menu consumed by overlay rendering,
/// input hit-testing, and E2E tests (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickChangeMenuView {
    pub open: bool,
    pub station_name: String,
    pub class: VaultHunterClass,
    pub active_tab: QuickChangeTab,
    pub preview_head_index: usize,
    pub committed_head_index: usize,
    pub preview_head_name: String,
    pub preview_skin_index: usize,
    pub committed_skin_index: usize,
    pub preview_skin_name: String,
    pub heads: Vec<QuickChangeOptionView>,
    pub skins: Vec<QuickChangeOptionView>,
    pub draft_name: String,
    pub committed_name: String,
    pub player_level: u32,
    pub cash: u32,
    pub spent_skill_points: u32,
    pub available_skill_points: u32,
    pub respec_cost: u32,
    pub can_respec: bool,
    pub respec_confirm_pending: bool,
    pub total_respecs_performed: u32,
    pub has_pending_changes: bool,
    pub status_note: Option<String>,
    pub status_is_error: bool,
    pub modal_locked: bool,
    pub wants_mouse_cursor: bool,
}

/// Non-overlapping viewport-pixel layout for the clean-room Quick-Change Station overlay
/// (`UNVERIFIED` host layout proportions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickChangePanelLayout {
    pub panel: UiLayoutRect,
    pub header: UiLayoutRect,
    pub tabs: [UiLayoutRect; 4],
    pub content: UiLayoutRect,
    pub prev_button: UiLayoutRect,
    pub next_button: UiLayoutRect,
    pub option_rows: [UiLayoutRect; 6],
    pub respec_bar: UiLayoutRect,
    pub respec_button: UiLayoutRect,
    pub status_strip: UiLayoutRect,
    pub apply_button: UiLayoutRect,
    pub cancel_button: UiLayoutRect,
    pub confirm_modal: UiLayoutRect,
    pub confirm_yes_button: UiLayoutRect,
    pub confirm_no_button: UiLayoutRect,
}

/// Hit-test target returned by [`quick_change_hit_test`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickChangeHitTarget {
    Tab(QuickChangeTab),
    PrevOption,
    NextOption,
    OptionRow(usize),
    RespecButton,
    ApplyButton,
    CancelButton,
    ConfirmRespecYes,
    ConfirmRespecNo,
}

impl UiLayoutRect {
    /// Returns `true` when integer pixel coordinates `(x, y)` fall inside `[x, right) x [y, bottom)`.
    #[inline]
    pub const fn contains_point(self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

/// Computes non-overlapping, in-bounds Quick-Change panel regions for `viewport`
/// (`UNVERIFIED` host layout proportions).
pub fn quick_change_panel_layout(viewport: (u32, u32)) -> QuickChangePanelLayout {
    let (w, h) = viewport;
    if w == 0 || h == 0 {
        return QuickChangePanelLayout {
            panel: UiLayoutRect::ZERO,
            header: UiLayoutRect::ZERO,
            tabs: [UiLayoutRect::ZERO; 4],
            content: UiLayoutRect::ZERO,
            prev_button: UiLayoutRect::ZERO,
            next_button: UiLayoutRect::ZERO,
            option_rows: [UiLayoutRect::ZERO; 6],
            respec_bar: UiLayoutRect::ZERO,
            respec_button: UiLayoutRect::ZERO,
            status_strip: UiLayoutRect::ZERO,
            apply_button: UiLayoutRect::ZERO,
            cancel_button: UiLayoutRect::ZERO,
            confirm_modal: UiLayoutRect::ZERO,
            confirm_yes_button: UiLayoutRect::ZERO,
            confirm_no_button: UiLayoutRect::ZERO,
        };
    }

    // Left-anchored holographic panel leaving room on the right for live character inspection.
    let margin_x = ((w as f32) * 0.04).round() as u32;
    let panel_w = ((w as f32) * 0.44).round().clamp(320.0, w as f32) as u32;
    let panel_w = panel_w.min(w.saturating_sub(margin_x));
    let panel_h = ((h as f32) * 0.78).round().clamp(260.0, h as f32) as u32;
    let panel_h = panel_h.min(h);
    let px = margin_x.min(w.saturating_sub(panel_w));
    let py = (h.saturating_sub(panel_h)) / 2;
    let pad = (((w.min(h)) as f32) * 0.015).round().max(4.0) as u32;
    let gap = (((h) as f32) * 0.01).round().max(3.0) as u32;

    let inner_x = px.saturating_add(pad);
    let inner_w = panel_w.saturating_sub(pad.saturating_mul(2));

    let header_h = (((panel_h as f32) * 0.11).round() as u32).max(20);
    let tabs_h = (((panel_h as f32) * 0.08).round() as u32).max(18);
    let respec_h = (((panel_h as f32) * 0.11).round() as u32).max(22);
    let status_h = (((panel_h as f32) * 0.08).round() as u32).max(16);
    let footer_h = (((panel_h as f32) * 0.10).round() as u32).max(22);

    let header_y = py.saturating_add(pad);
    let tabs_y = header_y.saturating_add(header_h).saturating_add(gap);
    let fixed_used = pad
        .saturating_mul(2)
        .saturating_add(header_h)
        .saturating_add(tabs_h)
        .saturating_add(respec_h)
        .saturating_add(status_h)
        .saturating_add(footer_h)
        .saturating_add(gap.saturating_mul(5));
    let content_h = panel_h.saturating_sub(fixed_used);
    let content_y = tabs_y.saturating_add(tabs_h).saturating_add(gap);
    let respec_y = content_y.saturating_add(content_h).saturating_add(gap);
    let status_y = respec_y.saturating_add(respec_h).saturating_add(gap);
    let footer_y = status_y.saturating_add(status_h).saturating_add(gap);

    // 4 equal tab rects separated by `gap`.
    let tab_gaps = gap.saturating_mul(3);
    let tab_w = inner_w.saturating_sub(tab_gaps) / 4;
    let mut tabs = [UiLayoutRect::ZERO; 4];
    let mut tx = inner_x;
    for (i, slot) in tabs.iter_mut().enumerate() {
        let this_w = if i == 3 {
            inner_x.saturating_add(inner_w).saturating_sub(tx)
        } else {
            tab_w
        };
        *slot = UiLayoutRect {
            x: tx,
            y: tabs_y,
            width: this_w,
            height: tabs_h,
        };
        tx = tx.saturating_add(this_w).saturating_add(gap);
    }

    // Content prev/next arrows along top band, 6 option rows below.
    let arrow_h = (((content_h as f32) * 0.16).round() as u32)
        .max(16)
        .min(content_h);
    let arrow_w = (inner_w.saturating_sub(gap) / 2).max(1);
    let prev_button = UiLayoutRect {
        x: inner_x,
        y: content_y,
        width: arrow_w,
        height: arrow_h,
    };
    let next_button = UiLayoutRect {
        x: inner_x.saturating_add(arrow_w).saturating_add(gap),
        y: content_y,
        width: inner_w.saturating_sub(arrow_w.saturating_add(gap)),
        height: arrow_h,
    };

    let rows_y0 = content_y.saturating_add(arrow_h).saturating_add(gap);
    let rows_avail_h = content_y
        .saturating_add(content_h)
        .saturating_sub(rows_y0);
    let row_gaps = gap.saturating_mul(5);
    let row_h = rows_avail_h.saturating_sub(row_gaps) / 6;
    let mut option_rows = [UiLayoutRect::ZERO; 6];
    let mut ry = rows_y0;
    for row in &mut option_rows {
        *row = UiLayoutRect {
            x: inner_x,
            y: ry,
            width: inner_w,
            height: row_h,
        };
        ry = ry.saturating_add(row_h).saturating_add(gap);
    }

    let respec_btn_w = ((inner_w as f32) * 0.36).round().max(64.0) as u32;
    let respec_btn_w = respec_btn_w.min(inner_w);
    let respec_button = UiLayoutRect {
        x: inner_x.saturating_add(inner_w.saturating_sub(respec_btn_w)),
        y: respec_y,
        width: respec_btn_w,
        height: respec_h,
    };

    let footer_btn_w = inner_w.saturating_sub(gap) / 2;
    let apply_button = UiLayoutRect {
        x: inner_x,
        y: footer_y,
        width: footer_btn_w,
        height: footer_h,
    };
    let cancel_button = UiLayoutRect {
        x: inner_x.saturating_add(footer_btn_w).saturating_add(gap),
        y: footer_y,
        width: inner_w.saturating_sub(footer_btn_w.saturating_add(gap)),
        height: footer_h,
    };

    // Centered confirmation modal for 2-step Skill Respec confirmation.
    let cm_w = ((w as f32) * 0.34).round().clamp(260.0, w as f32) as u32;
    let cm_h = ((h as f32) * 0.24).round().clamp(120.0, h as f32) as u32;
    let cm_x = (w.saturating_sub(cm_w)) / 2;
    let cm_y = (h.saturating_sub(cm_h)) / 2;
    let cm_pad = pad.min(cm_w / 4).min(cm_h / 4);
    let cm_btn_h = (((cm_h as f32) * 0.28).round() as u32).max(20).min(cm_h);
    let cm_btn_y = cm_y
        .saturating_add(cm_h)
        .saturating_sub(cm_pad.saturating_add(cm_btn_h));
    let cm_inner_w = cm_w.saturating_sub(cm_pad.saturating_mul(2));
    let cm_btn_w = cm_inner_w.saturating_sub(gap) / 2;
    let confirm_yes_button = UiLayoutRect {
        x: cm_x.saturating_add(cm_pad),
        y: cm_btn_y,
        width: cm_btn_w,
        height: cm_btn_h,
    };
    let confirm_no_button = UiLayoutRect {
        x: cm_x
            .saturating_add(cm_pad)
            .saturating_add(cm_btn_w)
            .saturating_add(gap),
        y: cm_btn_y,
        width: cm_inner_w.saturating_sub(cm_btn_w.saturating_add(gap)),
        height: cm_btn_h,
    };

    QuickChangePanelLayout {
        panel: UiLayoutRect {
            x: px,
            y: py,
            width: panel_w,
            height: panel_h,
        },
        header: UiLayoutRect {
            x: inner_x,
            y: header_y,
            width: inner_w,
            height: header_h,
        },
        tabs,
        content: UiLayoutRect {
            x: inner_x,
            y: content_y,
            width: inner_w,
            height: content_h,
        },
        prev_button,
        next_button,
        option_rows,
        respec_bar: UiLayoutRect {
            x: inner_x,
            y: respec_y,
            width: inner_w,
            height: respec_h,
        },
        respec_button,
        status_strip: UiLayoutRect {
            x: inner_x,
            y: status_y,
            width: inner_w,
            height: status_h,
        },
        apply_button,
        cancel_button,
        confirm_modal: UiLayoutRect {
            x: cm_x,
            y: cm_y,
            width: cm_w,
            height: cm_h,
        },
        confirm_yes_button,
        confirm_no_button,
    }
}

/// Routes a pixel click `(x, y)` inside `layout` to a [`QuickChangeHitTarget`].
///
/// When `respec_confirm_pending` is `true`, only the confirmation modal buttons accept clicks so
/// background controls stay safely locked.
pub fn quick_change_hit_test(
    layout: &QuickChangePanelLayout,
    respec_confirm_pending: bool,
    x: u32,
    y: u32,
) -> Option<QuickChangeHitTarget> {
    if layout.panel.is_empty() {
        return None;
    }
    if respec_confirm_pending {
        if layout.confirm_yes_button.contains_point(x, y) {
            return Some(QuickChangeHitTarget::ConfirmRespecYes);
        }
        if layout.confirm_no_button.contains_point(x, y) {
            return Some(QuickChangeHitTarget::ConfirmRespecNo);
        }
        return None;
    }
    for (idx, tab_rect) in layout.tabs.iter().enumerate() {
        if tab_rect.contains_point(x, y) {
            return Some(QuickChangeHitTarget::Tab(QuickChangeTab::from_index(idx)));
        }
    }
    if layout.respec_button.contains_point(x, y) {
        return Some(QuickChangeHitTarget::RespecButton);
    }
    if layout.apply_button.contains_point(x, y) {
        return Some(QuickChangeHitTarget::ApplyButton);
    }
    if layout.cancel_button.contains_point(x, y) {
        return Some(QuickChangeHitTarget::CancelButton);
    }
    if layout.prev_button.contains_point(x, y) {
        return Some(QuickChangeHitTarget::PrevOption);
    }
    if layout.next_button.contains_point(x, y) {
        return Some(QuickChangeHitTarget::NextOption);
    }
    for (idx, row_rect) in layout.option_rows.iter().enumerate() {
        if row_rect.contains_point(x, y) {
            return Some(QuickChangeHitTarget::OptionRow(idx));
        }
    }
    None
}

fn push_ui_rect_filled(overlay: &mut crate::overlay::OverlayRenderer, r: UiLayoutRect, color: [u8; 4]) {
    if r.is_empty() {
        return;
    }
    overlay.push_rect(Rect::new(
        r.x as f32,
        r.y as f32,
        r.right() as f32,
        r.bottom() as f32,
        color,
    ));
}

fn push_ui_rect_border(
    overlay: &mut crate::overlay::OverlayRenderer,
    r: UiLayoutRect,
    thickness: f32,
    color: [u8; 4],
) {
    if r.is_empty() || thickness <= 0.0 {
        return;
    }
    let x0 = r.x as f32;
    let y0 = r.y as f32;
    let x1 = r.right() as f32;
    let y1 = r.bottom() as f32;
    let t = thickness.min((x1 - x0) * 0.5).min((y1 - y0) * 0.5);
    overlay.push_rect(Rect::new(x0, y0, x1, y0 + t, color));
    overlay.push_rect(Rect::new(x0, y1 - t, x1, y1, color));
    overlay.push_rect(Rect::new(x0, y0 + t, x0 + t, y1 - t, color));
    overlay.push_rect(Rect::new(x1 - t, y0 + t, x1, y1 - t, color));
}

/// Emits clean-room Quick-Change Station overlay rectangles onto `overlay` for `viewport`
/// (`UNVERIFIED` host holographic cyan/magenta styling). Returns the number of rects added.
pub fn push_quick_change_overlay_rects(
    overlay: &mut crate::overlay::OverlayRenderer,
    viewport: (u32, u32),
    view: &QuickChangeMenuView,
) -> usize {
    if !view.open || viewport.0 == 0 || viewport.1 == 0 {
        return 0;
    }
    let before = overlay.rects().len();
    let layout = quick_change_panel_layout(viewport);
    if layout.panel.is_empty() {
        return 0;
    }

    // Palette (`UNVERIFIED` host stand-in: cyan/magenta Quick-Change hologram theme).
    const SCRIM: [u8; 4] = [6, 10, 18, 128];
    const PANEL_BG: [u8; 4] = [12, 20, 32, 232];
    const PANEL_BORDER: [u8; 4] = [74, 224, 244, 240];
    const HEADER_BG: [u8; 4] = [20, 36, 56, 245];
    const TAB_IDLE: [u8; 4] = [24, 34, 48, 225];
    const TAB_ACTIVE: [u8; 4] = [208, 68, 214, 245];
    const TAB_BORDER: [u8; 4] = [88, 230, 248, 220];
    const ROW_IDLE: [u8; 4] = [20, 28, 42, 210];
    const ROW_SELECTED: [u8; 4] = [44, 156, 184, 240];
    const ROW_LOCKED: [u8; 4] = [34, 28, 36, 180];
    const ACCENT_CYAN: [u8; 4] = [82, 234, 250, 255];
    const ACCENT_MAGENTA: [u8; 4] = [232, 96, 238, 255];
    const ACCENT_LOCKED: [u8; 4] = [110, 114, 128, 210];
    const BTN_APPLY: [u8; 4] = [46, 188, 134, 242];
    const BTN_APPLY_PENDING: [u8; 4] = [74, 224, 156, 252];
    const BTN_CANCEL: [u8; 4] = [164, 62, 68, 238];
    const BTN_RESPEC_OK: [u8; 4] = [236, 168, 44, 242];
    const BTN_RESPEC_DENY: [u8; 4] = [90, 56, 60, 220];
    const STATUS_OK: [u8; 4] = [22, 48, 56, 224];
    const STATUS_ERR: [u8; 4] = [128, 30, 36, 236];
    const MODAL_SCRIM: [u8; 4] = [4, 6, 12, 168];
    const MODAL_BG: [u8; 4] = [18, 26, 40, 250];

    // Dimmed full-screen scrim behind the station card.
    overlay.push_rect(Rect::new(0.0, 0.0, viewport.0 as f32, viewport.1 as f32, SCRIM));

    // Main panel shell + top holographic header accent bar.
    push_ui_rect_filled(overlay, layout.panel, PANEL_BG);
    push_ui_rect_border(overlay, layout.panel, 2.0, PANEL_BORDER);
    push_ui_rect_filled(overlay, layout.header, HEADER_BG);
    let accent_h = (layout.header.height / 7).max(2);
    push_ui_rect_filled(
        overlay,
        UiLayoutRect {
            x: layout.header.x,
            y: layout.header.bottom().saturating_sub(accent_h),
            width: layout.header.width,
            height: accent_h,
        },
        ACCENT_CYAN,
    );

    // 4 tab chips (`HEAD`, `SKIN`, `RENAME`, `RESPEC SKILLS`).
    for (idx, rect) in layout.tabs.iter().enumerate() {
        let is_active = view.active_tab.index() == idx;
        push_ui_rect_filled(overlay, *rect, if is_active { TAB_ACTIVE } else { TAB_IDLE });
        if is_active {
            push_ui_rect_border(overlay, *rect, 2.0, TAB_BORDER);
        }
    }

    // Prev / Next cycle buttons.
    push_ui_rect_filled(overlay, layout.prev_button, TAB_IDLE);
    push_ui_rect_border(overlay, layout.prev_button, 1.0, ACCENT_CYAN);
    push_ui_rect_filled(overlay, layout.next_button, TAB_IDLE);
    push_ui_rect_border(overlay, layout.next_button, 1.0, ACCENT_CYAN);

    // Option rows scoped to active tab.
    let active_options = match view.active_tab {
        QuickChangeTab::Head => view.heads.as_slice(),
        QuickChangeTab::Skin => view.skins.as_slice(),
        QuickChangeTab::Rename | QuickChangeTab::RespecSkills => &[],
    };
    for (i, row_rect) in layout.option_rows.iter().enumerate() {
        if let Some(opt) = active_options.get(i) {
            let bg = if opt.selected {
                ROW_SELECTED
            } else if opt.unlocked {
                ROW_IDLE
            } else {
                ROW_LOCKED
            };
            push_ui_rect_filled(overlay, *row_rect, bg);
            let swatch_w = (row_rect.width / 16).max(6).min(row_rect.width);
            let swatch_color = if !opt.unlocked {
                ACCENT_LOCKED
            } else if view.active_tab == QuickChangeTab::Skin {
                ACCENT_MAGENTA
            } else {
                ACCENT_CYAN
            };
            push_ui_rect_filled(
                overlay,
                UiLayoutRect {
                    x: row_rect.x,
                    y: row_rect.y,
                    width: swatch_w,
                    height: row_rect.height,
                },
                swatch_color,
            );
            if opt.selected {
                push_ui_rect_border(overlay, *row_rect, 2.0, ACCENT_CYAN);
            }
        } else if i == 0 && view.active_tab == QuickChangeTab::Rename {
            // Active editable name bar indicator.
            push_ui_rect_filled(overlay, *row_rect, ROW_SELECTED);
            push_ui_rect_border(overlay, *row_rect, 2.0, ACCENT_MAGENTA);
        } else if i == 0 && view.active_tab == QuickChangeTab::RespecSkills {
            // Skill points & level-scaled cost bar.
            push_ui_rect_filled(
                overlay,
                *row_rect,
                if view.can_respec {
                    ROW_SELECTED
                } else {
                    ROW_LOCKED
                },
            );
            let total_pts = view
                .spent_skill_points
                .saturating_add(view.available_skill_points);
            if total_pts > 0 {
                let frac = (view.spent_skill_points as f32 / total_pts as f32).clamp(0.0, 1.0);
                let fill_w = ((row_rect.width as f32) * frac).round() as u32;
                push_ui_rect_filled(
                    overlay,
                    UiLayoutRect {
                        x: row_rect.x,
                        y: row_rect.y,
                        width: fill_w,
                        height: row_rect.height,
                    },
                    if view.can_respec {
                        BTN_RESPEC_OK
                    } else {
                        ACCENT_LOCKED
                    },
                );
            }
        } else {
            push_ui_rect_filled(overlay, *row_rect, [16, 22, 32, 120]);
        }
    }

    // Respec summary strip + CTA button.
    push_ui_rect_filled(overlay, layout.respec_bar, HEADER_BG);
    push_ui_rect_filled(
        overlay,
        layout.respec_button,
        if view.can_respec {
            BTN_RESPEC_OK
        } else {
            BTN_RESPEC_DENY
        },
    );
    push_ui_rect_border(
        overlay,
        layout.respec_button,
        1.5,
        if view.can_respec {
            ACCENT_CYAN
        } else {
            ACCENT_LOCKED
        },
    );

    // Status / toast feedback strip.
    push_ui_rect_filled(
        overlay,
        layout.status_strip,
        if view.status_is_error {
            STATUS_ERR
        } else {
            STATUS_OK
        },
    );

    // Footer Apply / Cancel buttons.
    push_ui_rect_filled(
        overlay,
        layout.apply_button,
        if view.has_pending_changes {
            BTN_APPLY_PENDING
        } else {
            BTN_APPLY
        },
    );
    push_ui_rect_filled(overlay, layout.cancel_button, BTN_CANCEL);

    // Two-step Skill Respec confirmation modal when pending.
    if view.respec_confirm_pending {
        overlay.push_rect(Rect::new(
            0.0,
            0.0,
            viewport.0 as f32,
            viewport.1 as f32,
            MODAL_SCRIM,
        ));
        push_ui_rect_filled(overlay, layout.confirm_modal, MODAL_BG);
        push_ui_rect_border(overlay, layout.confirm_modal, 2.5, BTN_RESPEC_OK);
        push_ui_rect_filled(overlay, layout.confirm_yes_button, BTN_RESPEC_OK);
        push_ui_rect_filled(overlay, layout.confirm_no_button, BTN_CANCEL);
    }

    overlay.rects().len().saturating_sub(before)
}

// ------------------------------------------------------------------------------------------------
// Wave 35: Non-overlapping layouts & overlay renderers for #1486 BAR banner, 14-stat panel & 4-map FT cards
// ------------------------------------------------------------------------------------------------

pub use super::menus::{
    EchoMenuAudioTracker, FirstHourFastTravelCardView, FirstHourFastTravelCardsSnapshot,
    VendorArchetypeCompareSummary, build_badass_stat_bonuses_from_profile,
    build_first_hour_fast_travel_cards_for_menu,
};
pub use super::vendor_cards::{
    format_vendor_compare_archetype_line, format_vendor_row_with_archetype_badge,
    gear_grenade_delivery_from_kind, gear_shield_archetype_from_stats, infer_gear_archetype_badge,
};

/// Computes the top-center bounding rectangle for the live `#1486` Badass Challenge tier progress
/// banner, strictly above [`quick_change_panel_layout`]'s panel top, strictly left of the
/// top-right minimap region, and strictly above bottom HUD vitals across `1280x720..3840x2160`
/// (`UNVERIFIED` host layout proportions).
pub fn badass_challenge_banner_layout(viewport: (u32, u32)) -> UiLayoutRect {
    let (w, h) = viewport;
    if w < 160 || h < 90 {
        return UiLayoutRect::ZERO;
    }
    let qc = quick_change_panel_layout(viewport);
    let banner_w = ((w as f32) * 0.44).round().clamp(148.0_f32.min(w as f32), 460.0_f32.min(w as f32)) as u32;
    let raw_h: u32 = 64;
    let top_pad = (((h as f32) * 0.011).round() as u32).clamp(4, 18);
    let avail_above_qc = qc.panel.y.saturating_sub(top_pad.saturating_add(4));
    let banner_h = if avail_above_qc >= 44 {
        raw_h.min(avail_above_qc)
    } else {
        raw_h.min(h.saturating_sub(top_pad))
    };
    let x = (w.saturating_sub(banner_w)) / 2;
    let y = top_pad.min(h.saturating_sub(banner_h));
    UiLayoutRect {
        x,
        y,
        width: banner_w,
        height: banner_h,
    }
}

/// Computes the right-middle bounding rectangle for the 14-stat Badass Token breakdown panel,
/// strictly right of [`quick_change_panel_layout`], strictly below top-right minimap / banner,
/// and strictly above bottom-right weapon/ammo HUD vitals across `1280x720..3840x2160`
/// (`UNVERIFIED` host layout proportions).
pub fn badass_stat_breakdown_layout(viewport: (u32, u32)) -> UiLayoutRect {
    let (w, h) = viewport;
    if w < 320 || h < 240 {
        return UiLayoutRect::ZERO;
    }
    let qc = quick_change_panel_layout(viewport);
    let margin_r = (((w as f32) * 0.02).round() as u32).clamp(8, 48);
    let min_x = qc.panel.right().saturating_add(16);
    let max_panel_w = w.saturating_sub(min_x.saturating_add(margin_r));
    if max_panel_w < 80 {
        return UiLayoutRect::ZERO;
    }
    let target_w = ((w as f32) * 0.24).round().clamp(240.0, 520.0) as u32;
    let panel_w = target_w.min(max_panel_w);
    let y0 = (((h as f32) * 0.30).round() as u32).min(h);
    let y1 = (((h as f32) * 0.72).round() as u32).min(h);
    let panel_h = y1.saturating_sub(y0);
    if panel_h < 60 {
        return UiLayoutRect::ZERO;
    }
    let x = w.saturating_sub(margin_r.saturating_add(panel_w));
    UiLayoutRect {
        x,
        y: y0,
        width: panel_w,
        height: panel_h,
    }
}

/// Computes 4 stacked, mutually non-overlapping First-Hour Fast Travel summary card rectangles
/// (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`) positioned strictly in the right
/// safe column clear of [`quick_change_panel_layout`] and HUD vitals across `1280x720..3840x2160`
/// (`UNVERIFIED` host layout proportions).
pub fn fast_travel_summary_cards_layout(viewport: (u32, u32)) -> [UiLayoutRect; 4] {
    let container = badass_stat_breakdown_layout(viewport);
    if container.is_empty() {
        return [UiLayoutRect::ZERO; 4];
    }
    let gap = (((container.height as f32) * 0.025).round() as u32).clamp(4, 14);
    let total_gaps = gap.saturating_mul(3);
    let card_h = container.height.saturating_sub(total_gaps) / 4;
    if card_h < 12 {
        return [UiLayoutRect::ZERO; 4];
    }
    let mut cards = [UiLayoutRect::ZERO; 4];
    let mut cy = container.y;
    for slot in &mut cards {
        *slot = UiLayoutRect {
            x: container.x,
            y: cy,
            width: container.width,
            height: card_h,
        };
        cy = cy.saturating_add(card_h).saturating_add(gap);
    }
    cards
}

/// Renders `#1486`'s [`crate::overlay::rects_challenge_progress_banner`] aligned strictly into
/// [`badass_challenge_banner_layout`] so it never overlaps Quick-Change or HUD vitals across
/// `1280x720..3840x2160` (`UNVERIFIED`).
pub fn push_challenge_progress_banner_overlay_rects(
    overlay: &mut crate::overlay::OverlayRenderer,
    viewport: (u32, u32),
    view: &crate::overlay::ChallengeBannerOverlayView,
) -> usize {
    let target = badass_challenge_banner_layout(viewport);
    if target.is_empty() {
        return 0;
    }
    let mut rects = crate::overlay::rects_challenge_progress_banner(viewport.0, viewport.1, view);
    if rects.is_empty() {
        return 0;
    }
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for r in &rects {
        if r.y0.is_finite() {
            min_y = min_y.min(r.y0);
        }
        if r.y1.is_finite() {
            max_y = max_y.max(r.y1);
        }
    }
    if !min_y.is_finite() || !max_y.is_finite() {
        return 0;
    }
    let target_y0 = target.y as f32;
    let target_y1 = target.bottom() as f32;
    let raw_h = (max_y - min_y).max(1.0);
    let target_h = (target_y1 - target_y0).max(1.0);
    let scale_y = if raw_h > target_h {
        target_h / raw_h
    } else {
        1.0
    };
    let vw = viewport.0 as f32;
    let vh = viewport.1 as f32;
    let before = overlay.rects().len();
    for r in rects.drain(..) {
        if !r.x0.is_finite() || !r.y0.is_finite() || !r.x1.is_finite() || !r.y1.is_finite() {
            continue;
        }
        let ny0 = (target_y0 + (r.y0 - min_y) * scale_y).clamp(0.0, vh);
        let ny1 = (target_y0 + (r.y1 - min_y) * scale_y).clamp(ny0, vh);
        let nx0 = r.x0.clamp(0.0, vw);
        let nx1 = r.x1.clamp(nx0, vw);
        if nx1 > nx0 && ny1 > ny0 {
            overlay.push_rect(Rect::new(nx0, ny0, nx1, ny1, r.srgb));
        }
    }
    overlay.rects().len().saturating_sub(before)
}

/// Renders a clean-room 14-stat Badass Token breakdown card inside
/// [`badass_stat_breakdown_layout`] (`UNVERIFIED` host stand-in styling).
pub fn push_badass_stat_breakdown_overlay_rects(
    overlay: &mut crate::overlay::OverlayRenderer,
    viewport: (u32, u32),
    view: &BadassRankTabView,
) -> usize {
    let layout = badass_stat_breakdown_layout(viewport);
    if layout.is_empty() {
        return 0;
    }
    const PANEL_BG: [u8; 4] = [12, 20, 32, 224];
    const BORDER_ACTIVE: [u8; 4] = [84, 212, 240, 232];
    const BORDER_DISABLED: [u8; 4] = [122, 130, 142, 210];
    const HEADER_BG: [u8; 4] = [20, 36, 56, 240];
    const TOKEN_GOLD: [u8; 4] = [255, 209, 0, 255];
    const ROW_BG: [u8; 4] = [20, 30, 44, 185];
    const BAR_ACTIVE: [u8; 4] = [102, 255, 119, 235];
    const BAR_EMPTY: [u8; 4] = [44, 56, 72, 190];
    const BAR_DISABLED: [u8; 4] = [110, 116, 126, 180];

    let before = overlay.rects().len();
    let border_col = if view.bonus_stats_enabled {
        BORDER_ACTIVE
    } else {
        BORDER_DISABLED
    };
    push_ui_rect_filled(overlay, layout, PANEL_BG);
    push_ui_rect_border(overlay, layout, 2.0, border_col);

    let pad = 6u32.min(layout.width / 8).min(layout.height / 8);
    let inner_x = layout.x.saturating_add(pad);
    let inner_w = layout.width.saturating_sub(pad.saturating_mul(2));
    let header_h = (((layout.height as f32) * 0.12).round() as u32).clamp(18, 38);
    let header = UiLayoutRect {
        x: inner_x,
        y: layout.y.saturating_add(pad),
        width: inner_w,
        height: header_h,
    };
    push_ui_rect_filled(overlay, header, HEADER_BG);
    if view.badass_tokens > 0 {
        let chip_w = (inner_w / 4).max(16).min(inner_w);
        push_ui_rect_filled(
            overlay,
            UiLayoutRect {
                x: header.right().saturating_sub(chip_w),
                y: header.y,
                width: chip_w,
                height: header.height,
            },
            TOKEN_GOLD,
        );
    }

    let rows_y0 = header.bottom().saturating_add(4);
    let rows_avail = layout.bottom().saturating_sub(pad).saturating_sub(rows_y0);
    let stat_count = crate::challenges_movie::DEFAULT_BADASS_BONUS_STAT_NAMES.len() as u32;
    let gap = 2u32;
    let total_gaps = gap.saturating_mul(stat_count.saturating_sub(1));
    let row_h = rows_avail.saturating_sub(total_gaps) / stat_count.max(1);
    if row_h >= 2 {
        let max_tenths = crate::challenges_movie::MAX_BADASS_STAT_BONUS_TENTHS.max(1) as f32;
        for (idx, stat_name) in crate::challenges_movie::DEFAULT_BADASS_BONUS_STAT_NAMES
            .iter()
            .enumerate()
        {
            let ry = rows_y0.saturating_add((idx as u32).saturating_mul(row_h.saturating_add(gap)));
            if ry.saturating_add(row_h) > layout.bottom() {
                break;
            }
            let row_rect = UiLayoutRect {
                x: inner_x,
                y: ry,
                width: inner_w,
                height: row_h,
            };
            push_ui_rect_filled(overlay, row_rect, ROW_BG);
            let tenths = view
                .stat_bonuses
                .iter()
                .find(|b| b.stat_name.eq_ignore_ascii_case(stat_name))
                .map_or(0, |b| b.bonus_percent_tenths.max(0));
            let frac = if tenths > 0 {
                // Visual scale saturates at 25.0% (250 tenths) so early +1%..+10% upgrades read clearly.
                ((tenths as f32) / 250.0_f32.min(max_tenths)).clamp(0.08, 1.0)
            } else {
                0.0
            };
            let bar_col = if tenths == 0 {
                BAR_EMPTY
            } else if view.bonus_stats_enabled {
                BAR_ACTIVE
            } else {
                BAR_DISABLED
            };
            let bar_w = if tenths > 0 {
                ((inner_w as f32) * frac).round().max(3.0).min(inner_w as f32) as u32
            } else {
                inner_w.min(4)
            };
            push_ui_rect_filled(
                overlay,
                UiLayoutRect {
                    x: inner_x,
                    y: ry,
                    width: bar_w,
                    height: row_h,
                },
                bar_col,
            );
        }
    }

    overlay.rects().len().saturating_sub(before)
}

/// Renders `#1486` 4-map First-Hour Fast Travel station summary cards inside
/// [`fast_travel_summary_cards_layout`] with status accents for Current, Discovered, Locked,
/// and active Story destination highlights (`UNVERIFIED` host stand-in styling).
pub fn push_fast_travel_summary_cards_overlay_rects(
    overlay: &mut crate::overlay::OverlayRenderer,
    viewport: (u32, u32),
    snapshot: &super::menus::FirstHourFastTravelCardsSnapshot,
) -> usize {
    let slots = fast_travel_summary_cards_layout(viewport);
    if slots[0].is_empty() {
        return 0;
    }
    const CARD_BG_OPEN: [u8; 4] = [14, 24, 38, 228];
    const CARD_BG_CURRENT: [u8; 4] = [18, 44, 62, 238];
    const CARD_BG_LOCKED: [u8; 4] = [24, 24, 30, 198];
    const ACCENT_CURRENT: [u8; 4] = [84, 224, 250, 255];
    const ACCENT_READY: [u8; 4] = [102, 255, 119, 255];
    const ACCENT_LOCKED: [u8; 4] = [120, 126, 138, 220];
    const STORY_GOLD: [u8; 4] = [255, 209, 0, 255];

    let before = overlay.rects().len();
    for (slot_rect, card) in slots.iter().zip(snapshot.cards.iter()) {
        if slot_rect.is_empty() {
            continue;
        }
        let (bg, accent) = match card.status {
            crate::fast_travel_movie::FastTravelDestinationStatus::CurrentLocation => {
                (CARD_BG_CURRENT, ACCENT_CURRENT)
            }
            crate::fast_travel_movie::FastTravelDestinationStatus::Discovered => {
                (CARD_BG_OPEN, ACCENT_READY)
            }
            crate::fast_travel_movie::FastTravelDestinationStatus::Locked => {
                (CARD_BG_LOCKED, ACCENT_LOCKED)
            }
        };
        push_ui_rect_filled(overlay, *slot_rect, bg);
        push_ui_rect_border(
            overlay,
            *slot_rect,
            if card.is_story_destination && !card.is_self_travel_blocked {
                2.5
            } else {
                1.5
            },
            if card.is_story_destination && card.is_discovered {
                STORY_GOLD
            } else {
                accent
            },
        );
        let stripe_w = 5u32.min(slot_rect.width);
        push_ui_rect_filled(
            overlay,
            UiLayoutRect {
                x: slot_rect.x,
                y: slot_rect.y,
                width: stripe_w,
                height: slot_rect.height,
            },
            accent,
        );
    }

    overlay.rects().len().saturating_sub(before)
}

// ------------------------------------------------------------------------------------------------
// Wave 37: Live #1500 ECHO Missions Difficulty Badges & Maya 0..=11/5 Skills/Respec Previews
// ------------------------------------------------------------------------------------------------

/// One ECHO Mission Log row enriched with `#1500` difficulty tier, `#RRGGBB` color token, and
/// Flash HTML level/difficulty/tracking badges (`UNVERIFIED` host live projection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EchoMissionBadgeRow {
    pub id: String,
    pub title: String,
    pub level: u32,
    pub status: crate::missions_movie::MissionStatus,
    pub is_plot: bool,
    pub is_tracked: bool,
    pub is_turn_in: bool,
    pub difficulty_tier: crate::missions_movie::MissionDifficultyTier,
    pub difficulty_tag: &'static str,
    pub difficulty_color_hex: &'static str,
    pub badge_html: String,
    pub tracking_badge_html: String,
}

/// Live ECHO Missions tab summary separating Main Story quests from Optional side quests via
/// `#1500`'s [`crate::missions_movie::partition_main_and_optional_quests`] with difficulty badges
/// (`UNVERIFIED` host live projection).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EchoMissionsLiveSummary {
    pub player_level: u32,
    pub main_quests: Vec<EchoMissionBadgeRow>,
    pub optional_quests: Vec<EchoMissionBadgeRow>,
}

impl EchoMissionsLiveSummary {
    /// Builds the live Main/Optional split & difficulty badges directly from [`MissionRecord`]s
    /// using `#1500`'s `partition_main_and_optional_quests` and `MissionDifficultyTier` helpers
    /// (`UNVERIFIED`).
    pub fn build_from_records(
        records: &[crate::missions_movie::MissionRecord],
        player_level: u32,
        thresholds: &ow_assets::mission_log::MissionDifficultyThresholds,
    ) -> Self {
        let p_lvl = player_level.max(1);
        let (main, optional) = crate::missions_movie::partition_main_and_optional_quests(records);
        let to_row = |m: &crate::missions_movie::MissionRecord| -> EchoMissionBadgeRow {
            let tier =
                crate::missions_movie::MissionDifficultyTier::for_levels(m.level, p_lvl, thresholds);
            let badge_html = crate::missions_movie::format_mission_level_difficulty_badge_html(
                m.level,
                p_lvl,
                m.status,
                thresholds,
            );
            let tracking_badge_html =
                crate::missions_movie::format_mission_tracking_badge_html(m);
            EchoMissionBadgeRow {
                id: m.id.clone(),
                title: m.name.clone(),
                level: m.level.max(1),
                status: m.status,
                is_plot: m.plot,
                is_tracked: m.tracked,
                is_turn_in: m.status == crate::missions_movie::MissionStatus::TurnIn,
                difficulty_tier: tier,
                difficulty_tag: tier.label(),
                difficulty_color_hex: tier.color_hex(),
                badge_html,
                tracking_badge_html,
            }
        };
        Self {
            player_level: p_lvl,
            main_quests: main.into_iter().map(to_row).collect(),
            optional_quests: optional.into_iter().map(to_row).collect(),
        }
    }

    /// Builds a live Main/Optional split & difficulty badge snapshot from a [`MissionLogTabView`]
    /// (`UNVERIFIED`).
    pub fn build_from_tab_view(view: &MissionLogTabView) -> Self {
        let thresholds = ow_assets::mission_log::MissionDifficultyThresholds::default();
        let records: Vec<crate::missions_movie::MissionRecord> = view
            .tracked_missions
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let lower = entry.title.to_ascii_lowercase();
                let is_optional = lower.contains("optional")
                    || lower.contains("side")
                    || lower.contains("rock, paper");
                let is_turn_in = !entry.completed
                    && entry.tracked
                    && !view.objectives.is_empty()
                    && view
                        .objectives
                        .iter()
                        .filter(|o| !o.optional)
                        .all(|o| o.completed);
                let status = if entry.completed {
                    crate::missions_movie::MissionStatus::Complete
                } else if is_turn_in {
                    crate::missions_movie::MissionStatus::TurnIn
                } else {
                    crate::missions_movie::MissionStatus::Active
                };
                crate::missions_movie::MissionRecord {
                    id: format!("mission_{idx}"),
                    source_index: idx,
                    name: entry.title.clone(),
                    status,
                    plot: !is_optional,
                    summary: if entry.tracked {
                        view.active_mission_summary.clone()
                    } else {
                        String::new()
                    },
                    description: String::new(),
                    turn_in_description: None,
                    teaser: None,
                    turn_in: String::new(),
                    level: entry.level.max(1),
                    xp: 0,
                    credits: 0,
                    tracked: entry.tracked,
                    has_sets: false,
                    objectives: Vec::new(),
                }
            })
            .collect();
        Self::build_from_records(&records, view.player_level.max(1), &thresholds)
    }

    /// Total visible quests across both Main Story and Optional lists.
    pub fn total_visible(&self) -> usize {
        self.main_quests.len().saturating_add(self.optional_quests.len())
    }
}

/// One Maya skill node's live `0..=11/5` rank & Class Mod preview row (`#1500`; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EchoSkillRankPreviewRow {
    pub branch_index: usize,
    pub node_index: usize,
    pub skill_id: String,
    pub skill_name: String,
    pub base_rank: u8,
    pub com_bonus: u8,
    pub effective_rank: u8,
    pub max_rank: u8,
    pub is_boosted: bool,
    pub badge_text: String,
    pub com_plain_text: String,
    pub com_tooltip_html: String,
}

/// Live ECHO Skills tab snapshot combining Maya's `0..=11/5` Class Mod boosted skill ranks,
/// [`crate::skills_movie::PhaselockPreviewSummary`], [`crate::skills_movie::PhaselockSummaryCard`],
/// and [`crate::skills_movie::RespecSummary`] (`#1500`; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct EchoSkillsLiveSummary {
    pub phaselock: crate::skills_movie::PhaselockPreviewSummary,
    pub phaselock_card: crate::skills_movie::PhaselockSummaryCard,
    pub respec: crate::skills_movie::RespecSummary,
    pub respec_panel_html: String,
    pub skill_ranks: Vec<EchoSkillRankPreviewRow>,
}

impl EchoSkillsLiveSummary {
    /// Builds a complete live ECHO Skills preview snapshot from `skills` and `player_cash`
    /// (`UNVERIFIED`).
    pub fn build_from_tree(skills: &MayaSkillTreeState, player_cash: u32) -> Self {
        let phaselock = crate::skills_movie::PhaselockPreviewSummary::for_tree(skills);
        let phaselock_card = phaselock.build_card();
        let respec = crate::skills_movie::RespecSummary::for_tree(skills, player_cash);
        let respec_panel_html = respec.format_panel_html();
        let mut skill_ranks = Vec::new();
        for (branch_index, branch) in skills.branches().iter().enumerate() {
            for (node_index, node) in branch.nodes.iter().enumerate() {
                let com_bonus = skills.skill_bonus(&node.id);
                let badge =
                    crate::skills_movie::evaluate_rank_badge(node.rank, com_bonus, node.max_rank);
                let com_plain_text = crate::skills_movie::format_com_boosted_rank_plain(
                    node.rank,
                    com_bonus,
                    node.max_rank,
                );
                let com_tooltip_html = crate::skills_movie::format_com_boosted_rank_tooltip(
                    node.rank,
                    com_bonus,
                    node.max_rank,
                );
                skill_ranks.push(EchoSkillRankPreviewRow {
                    branch_index,
                    node_index,
                    skill_id: node.id.clone(),
                    skill_name: node.name.clone(),
                    base_rank: node.rank,
                    com_bonus,
                    effective_rank: badge.effective_rank,
                    max_rank: badge.max_rank,
                    is_boosted: badge.is_boosted,
                    badge_text: badge.text,
                    com_plain_text,
                    com_tooltip_html,
                });
            }
        }
        Self {
            phaselock,
            phaselock_card,
            respec,
            respec_panel_html,
            skill_ranks,
        }
    }

    /// Finds a skill rank preview row by case-insensitive skill ID or display name.
    pub fn find_skill(&self, id_or_name: &str) -> Option<&EchoSkillRankPreviewRow> {
        let needle = id_or_name.trim();
        if needle.is_empty() {
            return None;
        }
        self.skill_ranks.iter().find(|r| {
            r.skill_id.eq_ignore_ascii_case(needle) || r.skill_name.eq_ignore_ascii_case(needle)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> Bl2HudState {
        Bl2HudState::from_play_snapshots(None, None)
    }

    fn hud_key(state: &Bl2HudState, hud: Option<&HudSnapshot>) -> DiscreteKeyInput {
        DiscreteKeyInput::Key(DiscreteUiKey::Hud(Some(DiscreteHudKey::from_state(
            state, hud,
        ))))
    }

    #[test]
    fn hud_cadence_renders_first_frame_zero_idle_churn_and_active_30hz() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let key0 = hud_key(&state, None);

        // First frame must render immediately even with dt = 0.0.
        assert_eq!(
            cadence.decide(
                0.0,
                CadenceMode::HudThrottled { active_motion: false },
                false,
                false,
                key0.clone()
            ),
            HudFrameAction::Render { advance_dt: 0.0 }
        );

        // Unchanged idle state (`active_motion == false`) must incur ZERO idle Ruffle
        // rasterizations even across 120 frames (~2.0 s) at 60 fps.
        for i in 1..=120 {
            assert_eq!(
                cadence.decide(
                    0.016,
                    CadenceMode::HudThrottled { active_motion: false },
                    true,
                    false,
                    DiscreteKeyInput::Unchanged
                ),
                HudFrameAction::ReuseCache,
                "idle frame {i} ({} ms) must reuse cache with 0 idle Ruffle churn",
                i * 16
            );
        }

        // Transitioning into smooth continuous motion (e.g. decaying crosshair_bloom) renders once
        // accumulated dt >= 1/30 s (consuming clamped accumulated dt), then paces strictly at 30 Hz
        // (16 ms -> cache, 32 ms -> cache, 48 ms -> render).
        state.crosshair_bloom = 0.25;
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None)
            ),
            HudFrameAction::Render { advance_dt: MAX_HUD_ADVANCE_DT_SECS }
        );
        state.crosshair_bloom = 0.20;
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None)
            ),
            HudFrameAction::ReuseCache,
            "16 ms smooth bloom frame must reuse cache below 30 Hz threshold"
        );
        state.crosshair_bloom = 0.15;
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None)
            ),
            HudFrameAction::ReuseCache,
            "32 ms smooth bloom frame must reuse cache below 30 Hz threshold"
        );
        state.crosshair_bloom = 0.05;
        match cadence.decide(
            0.016,
            CadenceMode::HudThrottled { active_motion: true },
            true,
            false,
            hud_key(&state, None),
        ) {
            HudFrameAction::Render { advance_dt } => {
                assert!(
                    (advance_dt - 0.048).abs() < 1e-5,
                    "expected accumulated active advance_dt ~0.048, got {advance_dt:?}"
                );
            }
            HudFrameAction::ReuseCache => panic!("expected Render once active dt >= 1/30 s"),
        }

        // Accumulator reset cleanly: the next 16 ms frame reuses cache again.
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None)
            ),
            HudFrameAction::ReuseCache
        );
    }

    #[test]
    fn hud_cadence_zero_dt_always_renders_immediately_for_screenshot_determinism() {
        let mut cadence = HudCadence::default();
        let state = sample_state();
        let key = hud_key(&state, None);

        assert_eq!(
            cadence.decide(
                0.0,
                CadenceMode::HudThrottled { active_motion: false },
                false,
                false,
                key.clone()
            ),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: false },
                true,
                false,
                DiscreteKeyInput::Unchanged
            ),
            HudFrameAction::ReuseCache
        );
        // Explicit `Duration::ZERO` (dt == 0.0) renders immediately even with a valid idle cache.
        match cadence.decide(
            0.0,
            CadenceMode::HudThrottled { active_motion: false },
            true,
            false,
            DiscreteKeyInput::Unchanged,
        ) {
            HudFrameAction::Render { advance_dt } => {
                assert!((advance_dt - 0.016).abs() < 1e-5);
            }
            HudFrameAction::ReuseCache => {
                panic!("dt == 0.0 must always render immediately for deterministic screenshots")
            }
        }
    }

    #[test]
    fn hud_has_active_animation_distinguishes_idle_from_continuous_motion() {
        let idle = sample_state();
        assert!(!hud_has_active_animation(Some(&idle), Some(&idle), None, None, None, false, 0.0));

        // Any smooth float delta against last rendered state marks active motion (30 Hz).
        let mut bloom = idle.clone();
        bloom.crosshair_bloom = 0.35;
        assert!(hud_has_active_animation(Some(&bloom), Some(&idle), None, None, None, false, 0.0));
        assert!(hud_has_active_animation(Some(&bloom), Some(&bloom), None, None, None, false, 0.0));
        // Returning from bloom > 0 back to 0 still marks active motion until the 0.0 frame is rendered.
        assert!(hud_has_active_animation(Some(&idle), Some(&bloom), None, None, None, false, 0.0));

        // Active Phaselock or cooldown drain marks active motion (30 Hz).
        let mut skill_cd = idle.clone();
        skill_cd.skill_cooldown_remaining = 0.5;
        assert!(hud_has_active_animation(Some(&skill_cd), Some(&skill_cd), None, None, None, false, 0.0));

        // Reloading marks active motion (30 Hz).
        let mut hud = HudSnapshot::default();
        hud.reloading = true;
        assert!(hud_has_active_animation(Some(&idle), Some(&idle), Some(&hud), None, None, false, 0.0));

        // FFYL marks active motion (30 Hz).
        let mut downed = idle.clone();
        downed.down_phase = DownPhase::Downed;
        assert!(hud_has_active_animation(Some(&downed), Some(&downed), None, None, None, false, 0.0));

        // Boss intro title card and active ground-loot slide tween both force active animation pacing.
        assert!(hud_has_active_animation(Some(&idle), Some(&idle), None, None, None, true, 0.0));
        assert!(hud_has_active_animation(Some(&idle), Some(&idle), None, None, None, false, 0.25));
        assert!(!hud_has_active_animation(Some(&idle), Some(&idle), None, None, None, false, f32::NAN));
    }

    #[test]
    fn hud_cadence_rerenders_immediately_on_discrete_hud_changes() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let mut hud = HudSnapshot::default();
        let idle_mode = CadenceMode::HudThrottled { active_motion: false };
        let active_mode = CadenceMode::HudThrottled { active_motion: true };

        // Prime first frame.
        let key0 = hud_key(&state, Some(&hud));
        assert_eq!(
            cadence.decide(0.0, idle_mode, false, false, key0.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        // Unchanged 2 ms frame reuses cache.
        assert_eq!(
            cadence.decide(0.002, idle_mode, true, false, key0),
            HudFrameAction::ReuseCache
        );

        // Firing decrements ammo_in_clip -> immediate re-render consuming accumulated 4 ms.
        state.ammo_in_clip -= 1;
        match cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("ammo change must trigger immediate render"),
        }

        // Taking health damage -> immediate re-render.
        state.health = 150.0;
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Shield change -> immediate re-render.
        state.shield = Some(40.0);
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Hit arrow / damage indicator -> immediate re-render.
        state.hit_count += 1;
        state.hit_side = Some('r');
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Interact prompt change -> immediate re-render.
        state.set_interact_prompt_text(Some("[E] OPEN"));
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Activating Phaselock (None -> Some) -> immediate re-render.
        state.skill_active_remaining = Some(1.0);
        state.skill_cooldown_remaining = 1.0;
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Smooth Phaselock active timer tick (Some(1.0) -> Some(0.99)) within 2 ms stays cached until 30 Hz.
        state.skill_active_remaining = Some(0.99);
        assert_eq!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::ReuseCache
        );

        // Phaselock ending (Some -> None) -> immediate re-render.
        state.skill_active_remaining = None;
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Reloading flag toggle -> immediate re-render.
        hud.reloading = true;
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Entering Fight For Your Life -> immediate re-render.
        state.down_phase = DownPhase::Downed;
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Weapon title swap -> immediate re-render.
        state.weapon_title = Some("Vladof Resolute Dart".to_string());
        assert!(matches!(
            cadence.decide(0.002, active_mode, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn hud_cadence_invalidates_on_resize_and_clamps_stall_dt() {
        let mut cadence = HudCadence::default();
        let state = sample_state();
        let key = hud_key(&state, None);
        let idle_mode = CadenceMode::HudThrottled { active_motion: false };

        assert_eq!(
            cadence.decide(0.0, idle_mode, false, false, key.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, idle_mode, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Resize forces immediate re-render and consumes accumulated 4 ms.
        match cadence.decide(0.002, idle_mode, false, true, key.clone()) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("resize must force immediate render"),
        }

        // Explicit invalidate forces immediate re-render even when cache flag is still true.
        cadence.invalidate();
        assert!(matches!(
            cadence.decide(0.002, idle_mode, true, false, key.clone()),
            HudFrameAction::Render { .. }
        ));

        // Non-finite and negative dt are sanitized cleanly without poisoning accumulator.
        assert_eq!(
            cadence.decide(f32::NAN, idle_mode, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );
        assert_eq!(
            cadence.decide(-1.0, idle_mode, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Large stall dt stays cached while idle (0 idle Ruffle churn) and clamps to
        // MAX_HUD_ADVANCE_DT_SECS as soon as an active animation or discrete change triggers render.
        assert_eq!(
            cadence.decide(2.5, idle_mode, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );
        assert_eq!(
            cadence.decide(
                0.016,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                key
            ),
            HudFrameAction::Render { advance_dt: MAX_HUD_ADVANCE_DT_SECS }
        );
    }

    #[test]
    fn hud_cadence_invalidates_on_inventory_open_close_and_state_changes() {
        use crate::inventory::InventoryState;

        let mut cadence = HudCadence::default();
        let hud_state = sample_state();
        let hud_k = hud_key(&hud_state, None);
        let idle_mode = CadenceMode::HudThrottled { active_motion: false };

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        let view_a = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        let inv_k_a = DiscreteKeyInput::Key(DiscreteUiKey::Inventory(
            DiscreteInventoryKey::from_view(&view_a, 0),
        ));

        // Prime HUD frame, then verify cached reuse.
        assert_eq!(
            cadence.decide(0.0, idle_mode, false, false, hud_k.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, idle_mode, true, false, hud_k.clone()),
            HudFrameAction::ReuseCache
        );

        // Opening Inventory immediately invalidates cache and renders (event-driven mode).
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: true },
                true,
                false,
                inv_k_a.clone()
            ),
            HudFrameAction::Render { .. }
        ));
        // Settle frame renders while needs_settle == true.
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: true },
                true,
                false,
                inv_k_a.clone()
            ),
            HudFrameAction::Render { .. }
        ));
        // Once settled (needs_settle == false), idle Inventory frames MUST return ReuseCache
        // indefinitely even with dt > 16.67ms (periodic timer NEVER fires for StatusMenu!).
        for step in 0..60 {
            assert_eq!(
                cadence.decide(
                    0.050,
                    CadenceMode::EventDriven { needs_settle: false },
                    true,
                    false,
                    inv_k_a.clone()
                ),
                HudFrameAction::ReuseCache,
                "settled idle inventory frame {step} with dt=50ms (>16.67ms) must reuse cache"
            );
        }

        // Moving cursor / switching panel immediately triggers a fresh render.
        inv.switch_panel();
        let view_b = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        let inv_k_b = DiscreteKeyInput::Key(DiscreteUiKey::Inventory(
            DiscreteInventoryKey::from_view(&view_b, 0),
        ));
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: false },
                true,
                false,
                inv_k_b
            ),
            HudFrameAction::Render { .. }
        ));

        // Closing Inventory (back to HUD key) immediately invalidates cache and renders HUD.
        assert!(matches!(
            cadence.decide(0.002, idle_mode, true, false, hud_k),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn discrete_inventory_key_invalidates_on_revision_scalars_inspect_compare_and_hover() {
        use crate::inventory::InventoryState;

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        inv.switch_panel();
        let base = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        assert!(base.selected_card.is_some());
        let k0 = DiscreteInventoryKey::from_view(&base, 0);

        // Revision bump invalidates key immediately (O(1)).
        let mut mod_rev = base.clone();
        mod_rev.revision += 1;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_rev, 0));

        // External scalar changes (money, eridium, player_level, ammo, inspect, compare, hover_gen) invalidate key.
        let mut mod_money = base.clone();
        mod_money.money += 50;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_money, 0));

        let mut mod_eridium = base.clone();
        mod_eridium.eridium += 2;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_eridium, 0));

        let mut mod_lvl = base.clone();
        mod_lvl.player_level += 1;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_lvl, 0));

        let mut mod_ammo = base.clone();
        mod_ammo.ammo_pools[0].current -= 1;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_ammo, 0));

        let mut mod_inspect = base.clone();
        mod_inspect.inspect_open = true;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_inspect, 0));

        let mut mod_cmp = base.clone();
        mod_cmp.compare_active = true;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_cmp, 0));

        assert_ne!(k0, DiscreteInventoryKey::from_view(&base, 1));

        // WindowedUiLayer with only StatusMenu queued must NOT report active gameplay HUD movies.
        let mut layer = WindowedUiLayer::new();
        assert!(!layer.has_active_hud_movies());
        layer.set_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", vec![b'F', b'W', b'S', 9]),
            BTreeMap::new(),
        );
        assert!(layer.has_active_movies());
        assert!(!layer.has_active_hud_movies());
    }

    #[test]
    fn hud_cadence_never_throttles_non_bl2_movies() {
        let mut cadence = HudCadence::default();

        // Synthetic `--ui-swf` / `--slice-gate --windowed` movies (`CadenceMode::EveryFrame`) step every frame.
        assert_eq!(
            cadence.decide(0.0, CadenceMode::EveryFrame, false, false, DiscreteKeyInput::Unused),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::EveryFrame, true, false, DiscreteKeyInput::Unused),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::EveryFrame, true, false, DiscreteKeyInput::Unused),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
    }

    /// Minimal synthetic multi-frame SWF (AGENTS.md rule 9) modeling BL2 `StatusMenu.swf`'s
    /// `"inventory"` frame label and multi-frame child `inventory` sprite (`ready_frame` frames)
    /// so incremental [`WindowedUiLayer::prewarm_inventory_step`] and
    /// [`WindowedUiLayer::set_inventory_presentation`] are verified without any game SWF bytes.
    fn build_synthetic_status_menu_swf(ready_frame: u16) -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, FrameLabel, Header, PlaceObject,
            PlaceObjectAction, Rectangle, Sprite, SwfStr, Tag, Twips,
        };

        const OP_END: u8 = 0x00;
        const OP_STOP: u8 = 0x07;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let init_child = |buf: &mut Vec<u8>, root_var: &str, parent: &[&str], name: &str| {
            push_str(buf, root_var);
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, name);
            push_i32(buf, 0);
            buf.push(OP_INIT_OBJECT);
            buf.push(OP_SET_MEMBER);
        };

        let set_num = |buf: &mut Vec<u8>, root_var: &str, parent: &[&str], field: &str, val: i32| {
            push_str(buf, root_var);
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };

        let mut root_asm = Vec::new();
        init_child(&mut root_asm, "_root", &[], "ring");
        init_child(&mut root_asm, "_root", &[], "scanlines");
        init_child(&mut root_asm, "_root", &[], "header");
        init_child(&mut root_asm, "_root", &[], "tooltips");
        root_asm.push(OP_STOP);
        root_asm.push(OP_END);

        let mut inv_asm = Vec::new();
        init_child(&mut inv_asm, "this", &[], "storagePanel");
        set_num(&mut inv_asm, "this", &["storagePanel"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "equippedPanel");
        init_child(&mut inv_asm, "this", &["equippedPanel"], "cell1");
        set_num(&mut inv_asm, "this", &["equippedPanel", "cell1"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "mainCard");
        set_num(&mut inv_asm, "this", &["mainCard"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "compareCard");
        set_num(&mut inv_asm, "this", &["compareCard"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "ammo");
        set_num(&mut inv_asm, "this", &["ammo"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "storageCount");
        set_num(&mut inv_asm, "this", &["storageCount"], "_totalframes", 1);
        init_child(&mut inv_asm, "this", &[], "currencyPanel");
        set_num(&mut inv_asm, "this", &["currencyPanel"], "_totalframes", 1);
        inv_asm.push(OP_STOP);
        inv_asm.push(OP_END);

        let inv_frames = ready_frame.max(1);
        let mut sprite_tags = Vec::new();
        for frame in 1..=inv_frames {
            if frame == inv_frames {
                sprite_tags.push(Tag::DoAction(&inv_asm));
            }
            sprite_tags.push(Tag::ShowFrame);
        }

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(990.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(665.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 2,
        };
        let inv_label = SwfStr::from_utf8_str("inventory");
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DefineSprite(Sprite {
                id: 1,
                num_frames: inv_frames,
                tags: sprite_tags,
            }),
            // Frame 1: pre-inventory placeholder frame.
            Tag::ShowFrame,
            // Frame 2: `"inventory"` label placing the multi-frame child sprite.
            Tag::FrameLabel(FrameLabel {
                label: inv_label,
                is_anchor: false,
            }),
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(1),
                depth: 1,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: Some(inv_label),
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            })),
            Tag::DoAction(&root_asm),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic StatusMenu SWF must serialize");
        out
    }

    #[test]
    fn prewarm_inventory_step_loads_and_boots_incrementally_without_duplicate_handles() {
        use crate::inventory::InventoryState;

        let swf = build_synthetic_status_menu_swf(4);
        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        let view = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .expect("open inventory overlay view");

        // 1. Full incremental pre-warm across idle frames.
        let mut layer = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        layer.set_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf.clone()),
            BTreeMap::new(),
        );
        assert!(!layer.is_inventory_prewarmed());
        assert_eq!(layer.player().unwrap().movie_count(), 0);

        // First call performs ONLY load + driver init (zero blocking ticks) and returns false.
        assert!(!layer.prewarm_inventory_step((1280, 720), 2));
        assert!(!layer.is_inventory_prewarmed());
        assert!(!layer.has_active_hud_movies());
        assert_eq!(layer.player().unwrap().movie_count(), 1);
        let inv_handle = layer.inventory_movie.expect("inventory handle must exist after step 1");
        assert_eq!(
            layer.player().unwrap().frames_stepped(inv_handle),
            Some(1),
            "first prewarm call must not advance extra frames"
        );
        assert_eq!(
            layer.player().unwrap().movie_stage_size(inv_handle),
            Some((1280, 720)),
            "prewarm load must rewrite 990x665 stage rect to 1280x720"
        );

        // Second call advances by at most 2 ticks (frames 1 -> 3), still before frame 4.
        assert!(!layer.prewarm_inventory_step((1280, 720), 2));
        assert!(!layer.is_inventory_prewarmed());
        assert_eq!(layer.player().unwrap().frames_stepped(inv_handle), Some(3));

        // Third call reaches frame 4, boots cleanly, and returns true.
        assert!(layer.prewarm_inventory_step((1280, 720), 2));
        assert!(layer.is_inventory_prewarmed());
        let frames_warmed = layer.player().unwrap().frames_stepped(inv_handle).unwrap();

        // Subsequent prewarm calls are 0-cost no-ops.
        assert!(layer.prewarm_inventory_step((1280, 720), 2));
        assert_eq!(
            layer.player().unwrap().frames_stepped(inv_handle),
            Some(frames_warmed)
        );

        // Opening Inventory later via ensure_inventory_loaded reuses the warmed handle with 0 ticks.
        layer.ensure_inventory_loaded(&view, (1280, 720));
        assert_eq!(layer.player().unwrap().movie_count(), 1);
        assert_eq!(layer.inventory_movie, Some(inv_handle));
        assert_eq!(
            layer.player().unwrap().frames_stepped(inv_handle),
            Some(frames_warmed)
        );

        // 2. Partial pre-warm followed by early open finishes ONLY the remaining ticks with 0 duplicate loads.
        let mut partial = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        partial.set_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf),
            BTreeMap::new(),
        );
        assert!(!partial.prewarm_inventory_step((1280, 720), 1)); // load only
        let partial_handle = partial.inventory_movie.expect("handle loaded on step 1");
        assert!(!partial.prewarm_inventory_step((1280, 720), 1)); // 1 tick -> frame 2
        assert!(!partial.is_inventory_prewarmed());
        partial.ensure_inventory_loaded(&view, (1280, 720));
        assert_eq!(partial.player().unwrap().movie_count(), 1);
        assert_eq!(partial.inventory_movie, Some(partial_handle));
        assert!(partial.bl2_inventory_driver().unwrap().is_booted());
    }

    #[test]
    fn inventory_presentation_and_closing_fade_reuse_cache_with_zero_ruffle_renders() {
        use crate::inventory::InventoryState;

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui_layer presentation reuse test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (w, h) = (128u32, 72u32);
        let swf = build_synthetic_status_menu_swf(2);
        let mut layer = WindowedUiLayer::new().with_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf),
            BTreeMap::new(),
        );
        layer
            .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, (w, h))
            .expect("attach windowed UI layer");

        // Pre-warm incrementally on the GPU player before Inventory opens.
        assert!(!layer.prewarm_inventory_step((w, h), 2));
        assert!(layer.prewarm_inventory_step((w, h), 2));
        assert!(layer.is_inventory_prewarmed());

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui_layer presentation target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        let view = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .expect("open inventory overlay view");

        // Prime and settle Inventory frames (up to 8 odometer settle frames on first money sync)
        // until EventDriven enters ReuseCache.
        for _ in 0..12 {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("prime inventory pass"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), 1.0 / 30.0, None, None, Some(&view))
                .expect("encode open inventory");
            queue.submit([encoder.finish()]);
            if !layer.bl2_inventory_driver().unwrap().needs_settle_frames() {
                break;
            }
        }
        assert!(
            !layer.bl2_inventory_driver().unwrap().needs_settle_frames(),
            "inventory must settle cleanly"
        );
        let inv_handle = layer.inventory_movie.expect("inventory movie handle");
        let base_tilt = layer.bl2_inventory_driver().unwrap().menu_tilt();
        let renders_before = layer.ruffle_renders_total();
        let frames_before = layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        assert!(renders_before >= 1);

        // Sweep mouse sway and open tween across 10 ReuseCache frames: 0 Ruffle renders/advances!
        for step in 0..10 {
            let t = (step as f32 + 1.0) / 10.0;
            let yaw = -1.5 + 0.3 * (step as f32);
            let pitch = 1.2 - 0.25 * (step as f32);
            layer.set_inventory_presentation(yaw, pitch, t);
            let expected_tilt = base_tilt.with_sway_and_transition(yaw, pitch, t);
            assert_eq!(
                layer.active_inventory_tilt(),
                Some(expected_tilt),
                "active_inventory_tilt must match composed sway+transition on step {step}"
            );
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("reuse cache sway pass"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), 0.016, None, None, Some(&view))
                .expect("encode ReuseCache inventory frame");
            queue.submit([encoder.finish()]);
        }
        assert_eq!(
            layer.ruffle_renders_total(),
            renders_before,
            "set_inventory_presentation on ReuseCache path must trigger 0 Ruffle renders"
        );
        assert_eq!(
            layer.player().unwrap().frames_stepped(inv_handle),
            Some(frames_before),
            "set_inventory_presentation on ReuseCache path must trigger 0 Ruffle advances"
        );

        // Close Inventory and encode closing fade-out at 0.0 ms Ruffle cost.
        let mut close_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("close fade pass"),
        });
        layer
            .encode_with_bl2_ui(&device, &mut close_encoder, &dst_view, (w, h), 0.016, None, None, None)
            .expect("encode closed inventory frame");
        assert!(
            layer.encode_inventory_closing_fade(&mut close_encoder, &dst_view, w, h, 0.5),
            "closing fade with transition_t=0.5 must draw cached StatusMenu texture"
        );
        assert!(
            !layer.encode_inventory_closing_fade(&mut close_encoder, &dst_view, w, h, 0.0),
            "closing fade with transition_t=0.0 must be a no-op"
        );
        assert!(
            !layer.encode_inventory_closing_fade(&mut close_encoder, &dst_view, 0, h, 0.5),
            "closing fade with zero width must be a no-op"
        );
        queue.submit([close_encoder.finish()]);
        assert_eq!(
            layer.ruffle_renders_total(),
            renders_before,
            "closing fade-out must trigger 0 Ruffle renders"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let validation_err = block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
    }

    #[test]
    fn discrete_inventory_key_distinguishes_pre_open_weapon_slot_switch() {
        let mut prewarm_inv = crate::inventory::InventoryState::with_starter_items(8, Vec::new());
        prewarm_inv.open(Some(0));
        let prewarm_view = prewarm_inv
            .build_overlay_view(None, 250, 8, 8, &[0; 6], &[0; 6])
            .expect("slot-0 prewarm view");

        let mut live_inv = crate::inventory::InventoryState::with_starter_items(8, Vec::new());
        live_inv.open(Some(1));
        let live_view = live_inv
            .build_overlay_view(None, 250, 8, 8, &[0; 6], &[0; 6])
            .expect("slot-1 live view");

        assert_eq!(prewarm_view.revision, live_view.revision);
        assert_ne!(
            DiscreteInventoryKey::from_view(&prewarm_view, 0),
            DiscreteInventoryKey::from_view(&live_view, 0),
            "switching active weapon before first open must miss prewarmed cache key"
        );
    }

    #[test]
    fn play_ui_layer_status_tabs_click_routing_and_3d_overlay_flag() {
        let mut layer: PlayUiLayer = WindowedUiLayer::new();
        assert_eq!(layer.active_status_tab(), StatusMenuTab::Inventory);
        assert!(layer.wants_inventory_3d_overlay());

        // Cycle through all 5 tabs and check wants_inventory_3d_overlay().
        assert_eq!(layer.cycle_status_tab(1), StatusMenuTab::Skills);
        assert!(!layer.wants_inventory_3d_overlay());
        assert_eq!(layer.cycle_status_tab(1), StatusMenuTab::BadassRank);
        assert!(!layer.wants_inventory_3d_overlay());
        assert_eq!(layer.cycle_status_tab(1), StatusMenuTab::MissionLog);
        assert!(!layer.wants_inventory_3d_overlay());
        assert_eq!(layer.cycle_status_tab(1), StatusMenuTab::Map);
        assert!(!layer.wants_inventory_3d_overlay());
        assert_eq!(layer.cycle_status_tab(1), StatusMenuTab::Inventory);
        assert!(layer.wants_inventory_3d_overlay());

        // Clicking top-bar Skills tab at 1920x1080 scales cleanly to 1280x720 stage coordinates.
        let skills_rect = status_tabs::default_nav_tab_rect(StatusMenuTab::Skills);
        let sx = (skills_rect[0] + skills_rect[2]) * 0.5;
        let sy = (skills_rect[1] + skills_rect[3]) * 0.5;
        let px_1080 = sx * (1920.0 / 1280.0);
        let py_1080 = sy * (1080.0 / 720.0);
        assert_eq!(
            layer.hit_test_status_tab(px_1080, py_1080, (1920, 1080)),
            Some(StatusMenuTab::Skills)
        );
        assert!(layer.handle_status_tab_click(px_1080, py_1080, (1920, 1080)));
        assert_eq!(layer.active_status_tab(), StatusMenuTab::Skills);
        assert!(!layer.wants_inventory_3d_overlay());

        // Grant 6 skill points and click Phaselock + Motion Tier-0 node via handle_status_tab_click.
        layer.skill_tree_mut().set_available_points(6);
        let action_r = status_tabs::action_skill_movie_rect();
        assert!(layer.handle_status_tab_click(
            (action_r[0] + action_r[2]) * 0.5,
            (action_r[1] + action_r[3]) * 0.5,
            (1280, 720),
        ));
        assert!(layer.skill_tree().action_skill_unlocked());
        assert_eq!(layer.skill_tree().available_points(), 5);

        let motion0_r = status_tabs::skill_node_movie_rect(0, 0, 0);
        assert!(layer.handle_status_tab_click(
            (motion0_r[0] + motion0_r[2]) * 0.5,
            (motion0_r[1] + motion0_r[3]) * 0.5,
            (1280, 720),
        ));
        assert_eq!(layer.skill_tree().points_in_tree(0), 1);
        assert_eq!(layer.skill_tree().available_points(), 4);

        // Clicking empty space returns false without mutating state.
        let rev_before_miss = layer.skill_tree().revision();
        assert!(!layer.handle_status_tab_click(8.0, 8.0, (1280, 720)));
        assert_eq!(layer.skill_tree().revision(), rev_before_miss);
    }

    #[test]
    fn skills_tab_rerenders_once_on_switch_and_spend_then_zero_on_idle_frames() {
        use crate::inventory::InventoryState;

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui_layer skills tab caching test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (w, h) = (128u32, 72u32);
        let swf = build_synthetic_status_menu_swf(2);
        let mut layer = WindowedUiLayer::new().with_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf),
            BTreeMap::new(),
        );
        layer
            .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, (w, h))
            .expect("attach windowed UI layer");

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui_layer skills cache target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        let view = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .expect("open inventory overlay view");

        let encode_one = |layer: &mut WindowedUiLayer, dt: f32| {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("skills tab frame"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), dt, None, None, Some(&view))
                .expect("encode_with_bl2_ui");
            queue.submit([encoder.finish()]);
        };

        // Prime on Inventory tab first.
        for _ in 0..10 {
            encode_one(&mut layer, 1.0 / 30.0);
            if !layer.bl2_inventory_driver().unwrap().needs_settle_frames() {
                break;
            }
        }
        let inv_handle = layer.inventory_movie.expect("inventory handle");
        layer.skill_tree_mut().set_available_points(6);

        // 1. Switch to Skills tab -> renders ONCE, then 0 Ruffle renders/advances across 10 idle frames (dt=50ms).
        let renders_before_switch = layer.ruffle_renders_total();
        assert!(layer.set_status_tab(StatusMenuTab::Skills));
        assert!(!layer.wants_inventory_3d_overlay());
        encode_one(&mut layer, 0.016);
        assert_eq!(
            layer.ruffle_renders_total(),
            renders_before_switch + 1,
            "switching to Skills tab must trigger exactly 1 Ruffle render"
        );
        assert_eq!(
            layer.cached_inventory_layer.as_ref().map(|e| e.right_fade),
            Some(false),
            "Skills tab must disable the Inventory right-edge fade mask"
        );
        let renders_idle_base = layer.ruffle_renders_total();
        let steps_idle_base = layer.player().unwrap().frames_stepped(inv_handle).unwrap();

        for step in 0..10 {
            encode_one(&mut layer, 0.050);
            assert_eq!(
                layer.ruffle_renders_total(),
                renders_idle_base,
                "idle Skills frame {step} (dt=50ms) must trigger 0 Ruffle renders"
            );
            assert_eq!(
                layer.player().unwrap().frames_stepped(inv_handle),
                Some(steps_idle_base),
                "idle Skills frame {step} must trigger 0 Ruffle advances"
            );
        }

        // 2. Spend a skill point (unlock Phaselock) -> immediate single re-render, then 0 renders while idle!
        assert_eq!(layer.skill_tree_mut().allocate_selected(), Ok(1));
        encode_one(&mut layer, 0.016);
        assert_eq!(
            layer.ruffle_renders_total(),
            renders_idle_base + 1,
            "spending a skill point must trigger exactly 1 immediate Ruffle re-render"
        );
        let renders_after_spend = layer.ruffle_renders_total();
        let steps_after_spend = layer.player().unwrap().frames_stepped(inv_handle).unwrap();

        // Clicking an already-selected maxed Phaselock plate is a no-op and must not invalidate cache.
        let action_r = status_tabs::action_skill_movie_rect();
        let action_px = ((action_r[0] + action_r[2]) * 0.5) * (w as f32 / 1280.0);
        let action_py = ((action_r[1] + action_r[3]) * 0.5) * (h as f32 / 720.0);
        assert!(layer.handle_status_tab_click(action_px, action_py, (w, h)));
        for step in 0..10 {
            encode_one(&mut layer, 0.050);
            assert_eq!(
                layer.ruffle_renders_total(),
                renders_after_spend,
                "post-spend idle Skills frame {step} must trigger 0 Ruffle renders"
            );
            assert_eq!(
                layer.player().unwrap().frames_stepped(inv_handle),
                Some(steps_after_spend),
                "post-spend idle Skills frame {step} must trigger 0 Ruffle advances"
            );
        }

        // Prewarm step while on Skills tab keeps Skills active and `right_fade == false`.
        let _ = layer.prewarm_inventory_sync_step(&device, &view);
        assert_eq!(
            layer.bl2_inventory_driver().unwrap().active_tab(),
            StatusMenuTab::Skills
        );
        assert_eq!(
            layer.cached_inventory_layer.as_ref().map(|e| e.right_fade),
            Some(false),
            "prewarm_inventory_sync_step on Skills tab must keep right_fade disabled"
        );

        // 3. Switch to Map tab and back to Inventory -> each transition renders cleanly.
        assert!(layer.set_status_tab(StatusMenuTab::Map));
        encode_one(&mut layer, 0.016);
        assert_eq!(layer.ruffle_renders_total(), renders_after_spend + 1);
        let renders_on_map = layer.ruffle_renders_total();
        encode_one(&mut layer, 0.050);
        assert_eq!(layer.ruffle_renders_total(), renders_on_map, "idle Map frame must reuse cache");

        assert!(layer.set_status_tab(StatusMenuTab::Inventory));
        assert!(layer.wants_inventory_3d_overlay());
        encode_one(&mut layer, 0.016);
        assert!(layer.ruffle_renders_total() > renders_on_map);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let validation_err = block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
    }

    #[test]
    fn native_map_missions_and_challenges_are_strictly_lazy_and_fallback_cleanly() {
        let mut layer = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        let empty_swf = vec![b'F', b'W', b'S', 9, 12, 0, 0, 0, 0, 0, 30, 0];
        let map_bundle = TacticalMapBundle {
            map_name: "Synth_P".to_string(),
            display_name: "Synth".to_string(),
            movie_url: String::new(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
            virtual_assets: BTreeMap::new(),
        };
        let mission_bundle = MissionLogBundle {
            presentation: ow_assets::mission_log::MissionPresentationTable::default(),
            list: ow_assets::mission_log::MissionListConfig::default(),
            difficulty: ow_assets::mission_log::MissionDifficultyThresholds::default(),
            strings: ow_assets::mission_log::MissionLogStrings::default(),
            markup: ow_assets::mission_log::MissionLogMarkup::default(),
        };
        layer.set_bl2_map_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", empty_swf.clone()),
            BTreeMap::new(),
            &map_bundle,
        );
        layer.set_bl2_missions_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", empty_swf.clone()),
            BTreeMap::new(),
            mission_bundle,
        );
        layer.set_bl2_challenges_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", empty_swf),
            BTreeMap::new(),
        );

        // Strictly lazy: zero movies loaded in Ruffle and zero gameplay HUD movies reported!
        assert!(layer.has_bl2_map());
        assert!(layer.has_bl2_missions());
        assert!(layer.has_bl2_challenges());
        assert!(layer.has_active_movies());
        assert!(!layer.has_active_hud_movies());
        assert_eq!(layer.player().unwrap().movie_count(), 0);
        assert!(!layer.is_bl2_map_ready());
        assert!(!layer.is_bl2_missions_ready());
        assert!(!layer.is_bl2_challenges_ready());
        assert!(!layer.is_active_native_non_inventory_ready());

        // Broken SWFs fail cleanly within prewarm budget without panicking or leaking movie handles.
        layer.ensure_map_loaded((1280, 720));
        assert!(layer.map_boot_failed);
        assert!(!layer.is_bl2_map_ready());
        assert!(!layer.has_bl2_map());
        assert_eq!(layer.player().unwrap().movie_count(), 0);

        layer.ensure_missions_loaded((1280, 720));
        assert!(layer.missions_boot_failed);
        assert!(!layer.is_bl2_missions_ready());
        assert!(!layer.has_bl2_missions());
        assert_eq!(layer.player().unwrap().movie_count(), 0);

        layer.ensure_challenges_loaded((1280, 720));
        assert!(layer.challenges_boot_failed);
        assert!(!layer.is_bl2_challenges_ready());
        assert!(!layer.has_bl2_challenges());
        assert_eq!(layer.player().unwrap().movie_count(), 0);
    }

    #[test]
    fn wave2_bleedout_bar_frame_cadence_injured_tip_and_dormant_vendor_pause_slots() {
        let mut cadence = HudCadence::default();
        let mut state = build_bl2_hud_state_from_snapshot(
            None,
            None,
            None,
            DownPhase::Downed,
            Some(0.80),
            false,
            None,
            None,
            None,
        );
        assert_eq!(state.injured_tip, None);
        let k80 = DiscreteHudKey::from_state(&state, None);
        assert_eq!(k80.bleedout_bar_frame, bar_frame_down(0.80));
        assert!(matches!(
            cadence.decide(
                0.0,
                CadenceMode::HudThrottled { active_motion: true },
                false,
                false,
                DiscreteKeyInput::Key(DiscreteUiKey::Hud(Some(k80.clone())))
            ),
            HudFrameAction::Render { .. }
        ));
        assert_eq!(
            cadence.decide(
                0.002,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                DiscreteKeyInput::Key(DiscreteUiKey::Hud(Some(k80)))
            ),
            HudFrameAction::ReuseCache
        );

        // Advancing bleedout ratio by >= 1 bar frame triggers immediate re-render (never frozen!).
        state.ffyl_remaining_ratio = Some(0.75);
        state.bleedout_remaining = 0.75;
        let k75 = DiscreteHudKey::from_state(&state, None);
        assert_ne!(k75.bleedout_bar_frame, bar_frame_down(0.80));
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                DiscreteKeyInput::Key(DiscreteUiKey::Hud(Some(k75)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Optional injured_tip (e.g. Give Up progress) overrides when supplied, None otherwise.
        let tip_state = build_bl2_hud_state_from_snapshot(
            None,
            None,
            None,
            DownPhase::Downed,
            Some(0.50),
            false,
            None,
            Some("HOLD [E] TO GIVE UP [#####-----] 50%"),
            None,
        );
        assert_eq!(
            tip_state.injured_tip.as_deref(),
            Some("HOLD [E] TO GIVE UP [#####-----] 50%")
        );

        // Alive state reports bleedout_bar_frame == 0 and forwards host interact_prompt into p1.tools.
        let alive = build_bl2_hud_state_from_snapshot(
            None,
            None,
            None,
            DownPhase::Alive,
            None,
            false,
            None,
            None,
            Some("[E] TRAVEL"),
        );
        assert_eq!(DiscreteHudKey::from_state(&alive, None).bleedout_bar_frame, 0);
        assert_eq!(
            alive.use_prompt.as_ref().map(|u| (u.frame.as_str(), u.text.as_str())),
            Some(("computer", "[E] TRAVEL"))
        );

        // Dormant Vendor & Pause slots pay zero load cost until first open.
        let mut layer = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        let empty_swf = vec![b'F', b'W', b'S', 9, 12, 0, 0, 0, 0, 0, 30, 0];
        layer.queue_bl2_vendor_movie(
            MovieDescriptor::new("UI_VendingMachine/VendingMachineInterface.swf", empty_swf.clone()),
            BTreeMap::new(),
        );
        layer.queue_bl2_pause_movie(
            MovieDescriptor::new("UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf", empty_swf),
            BTreeMap::new(),
        );
        assert!(layer.has_bl2_vendor());
        assert!(layer.has_bl2_pause());
        assert!(!layer.is_bl2_vendor_ready());
        assert!(!layer.is_bl2_pause_ready());
        assert!(!layer.has_active_hud_movies());
        assert!(layer.has_active_movies());
        assert_eq!(layer.player().unwrap().movie_count(), 0);
        assert_eq!(layer.handle_vendor_click(0.5, 0.5), None);
        assert_eq!(layer.handle_pause_click(0.5, 0.5, &PauseMenuState::default()), None);
    }

    #[test]
    fn title_menu_split_scissor_rects_partitions_target_without_overlap_or_gap() {
        let (left_720, right_720) = title_menu_split_scissor_rects((1280, 720));
        assert_eq!(left_720, [0, 0, 576, 720]);
        assert_eq!(right_720, [576, 0, 704, 720]);

        for size in [(1280, 720), (1920, 1080), (2560, 1440), (1281, 720), (1, 1)] {
            let (left, right) = title_menu_split_scissor_rects(size);
            assert_eq!(left[0], 0);
            assert_eq!(left[1], 0);
            assert_eq!(left[3], size.1);
            assert_eq!(right[0], left[2]);
            assert_eq!(right[1], 0);
            assert_eq!(right[3], size.1);
            assert_eq!(left[2] + right[2], size.0);
        }

        assert_eq!(
            title_menu_split_scissor_rects((0, 720)),
            ([0, 0, 0, 0], [0, 0, 0, 0])
        );
        assert_eq!(
            title_menu_split_scissor_rects((1280, 0)),
            ([0, 0, 0, 0], [0, 0, 0, 0])
        );
    }

    #[test]
    fn discrete_hud_key_tracks_target_enemy_and_boss_bar_transitions_immediately() {
        use crate::hud_movie::{
            BossEnemyHudState, EnemyBarHealthKind, EnemyBarThreatKind, TargetEnemyHudState,
        };

        let mut st = Bl2HudState::default();
        let k_none = DiscreteHudKey::from_state(&st, None);

        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Marauder".to_string(),
            level: 9,
            health_frac: 1.0,
            shield_frac: 1.0,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        let k_aimed = DiscreteHudKey::from_state(&st, None);
        assert_ne!(k_none, k_aimed, "aiming onto enemy must invalidate HUD cache immediately");

        st.target_enemy.as_mut().unwrap().health_frac = 0.5;
        let k_damaged = DiscreteHudKey::from_state(&st, None);
        assert_ne!(k_aimed, k_damaged, "damaging target enemy must invalidate HUD cache immediately");

        st.boss_enemy = Some(BossEnemyHudState {
            display_name: "Synth Boss".to_string(),
            level: 11,
            health_frac: 0.8,
            shield_frac: 0.0,
            has_shield: false,
        });
        let k_boss = DiscreteHudKey::from_state(&st, None);
        assert_ne!(k_damaged, k_boss, "boss bar activation must invalidate HUD cache immediately");

        st.target_enemy = None;
        st.boss_enemy = None;
        assert_eq!(DiscreteHudKey::from_state(&st, None), k_none);
    }

    /// Minimal synthetic 1-frame HUD SWF (`p1` at `(216, 30)` with turned `p1.health` / `p1.bullets`
    /// children carrying real vector fills) for verifying `UI-PARITY-WIRE` GPU HUD warp + 2x sizing.
    fn build_synthetic_hud_swf_for_warp() -> Vec<u8> {
        use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let set_prop = |buf: &mut Vec<u8>, path: &[&str], prop: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, prop);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let call_clip_method = |buf: &mut Vec<u8>, path: &[&str], method: &str, args: &[i32]| {
            for &arg in args.iter().rev() {
                push_i32(buf, arg);
            }
            push_i32(buf, args.len() as i32);
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method);
            buf.push(OP_CALL_METHOD);
            buf.push(OP_POP);
        };

        let mut a = Vec::new();
        push_i32(&mut a, 1);
        push_str(&mut a, "p1");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);
        set_prop(&mut a, &["p1"], "_x", 216);
        set_prop(&mut a, &["p1"], "_y", 30);

        for (depth, name, x, y, yrot) in [
            (1, "health", -120, 560, 25),
            (2, "bullets", 760, 560, -25),
        ] {
            push_i32(&mut a, depth);
            push_str(&mut a, name);
            push_i32(&mut a, 2);
            push_str(&mut a, "_root");
            a.push(OP_GET_VAR);
            push_str(&mut a, "p1");
            a.push(OP_GET_MEMBER);
            push_str(&mut a, "createEmptyMovieClip");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            call_clip_method(&mut a, &["p1", name], "beginFill", &[0x00FF_0000, 100]);
            call_clip_method(&mut a, &["p1", name], "moveTo", &[0, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 40]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[0, 40]);
            call_clip_method(&mut a, &["p1", name], "endFill", &[]);

            set_prop(&mut a, &["p1", name], "_x", x);
            set_prop(&mut a, &["p1", name], "_y", y);
            set_prop(&mut a, &["p1", name], "_yrotation", yrot);
        }
        a.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic HUD SWF must serialize");
        out
    }

    /// Minimal synthetic `TitleMenusClik.swf` (`menu.inner` with `_yrotation = 12`) so both
    /// `encode_front_end` and `encode_pause` exercise the split-scissor tilted + flat 2x path.
    fn build_synthetic_title_menu_swf() -> Vec<u8> {
        use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };

        let mut a = Vec::new();
        // _root.createEmptyMovieClip("menu", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "menu");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);
        // _root.menu.createEmptyMovieClip("inner", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "inner");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "menu");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);
        // _root.menu._yrotation = 12; _root.menu._x = 120; _root.menu._y = 360;
        for (prop, val) in [("_yrotation", 12), ("_x", 120), ("_y", 360)] {
            push_str(&mut a, "_root");
            a.push(OP_GET_VAR);
            push_str(&mut a, "menu");
            a.push(OP_GET_MEMBER);
            push_str(&mut a, prop);
            push_i32(&mut a, val);
            a.push(OP_SET_MEMBER);
        }
        a.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(24.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic TitleMenusClik SWF must serialize");
        out
    }

    #[test]
    fn play_ui_layer_supersampling_size_hud_warp_regions_and_hit_testing_exact_under_2x() {
        let mut layer: PlayUiLayer = WindowedUiLayer::new();

        // Discrete GPU (default): 2x supersampled UI at <1080p, 1x native at >=1080p (capped at 2560x1440).
        assert!(!layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (2560, 1440));
        assert_eq!(layer.ui_render_size((1920, 1080)), (1920, 1080));

        // Integrated GPU: 1x native render size for fast iGPU frame times.
        layer.set_integrated_gpu(true);
        assert!(layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (1280, 720));
        assert_eq!(layer.ui_render_size((1920, 1080)), (1920, 1080));

        // Default BL2 gameplay Hud3dWarp uses the exact 5-region layout from
        // `Hud3dWarp::default_bl2_gameplay()`: bottom-left (`+25 deg` L-shape covering health,
        // shield, and `p1.character` action skill icon), bottom-right (`-25 deg` bullets/grenades),
        // and top-right (`-22 deg` L-shape covering `minimapEcho` + `MissionNotifications`), while
        // keeping center crosshair, `p1.xpbar`, `p1.levelClassMod`, `p1.init`, subtitles,
        // `p1.ring`, `p1.bossModule`, `p1.WorldDiscovery`, and `p1.reload` unturned.
        let warp = layer.hud_warp();
        assert!(warp.is_active());
        assert_eq!(warp, &Hud3dWarp::default_bl2_gameplay());
        assert_eq!(warp.regions().len(), 5);
        let in_any_warp = |sx: f64, sy: f64| -> bool {
            let u = sx / 1280.0;
            let v = sy / 720.0;
            warp.regions().iter().any(|r| r.contains_src_uv(u, v))
        };
        assert!(in_any_warp(160.0, 650.0), "bottom-left health/shield must warp");
        assert!(in_any_warp(60.0, 595.0), "bottom-left p1.character Siren action skill icon must warp");
        assert!(in_any_warp(1120.0, 650.0), "bottom-right ammo/grenades must warp");
        assert!(!in_any_warp(300.0, 600.0), "expanded subtitle left band must stay unturned above y0=618");
        assert!(!in_any_warp(980.0, 600.0), "expanded subtitle right band must stay unturned above y0=618");
        assert!(in_any_warp(1150.0, 110.0), "top-right minimapEcho must warp");
        assert!(in_any_warp(1100.0, 340.0), "mid-right MissionNotifications must warp");
        assert!(!in_any_warp(640.0, 360.0), "center crosshair must stay unturned");
        assert!(!in_any_warp(640.0, 690.0), "bottom center XP bar must stay unturned");
        assert!(!in_any_warp(411.0, 670.0), "p1.levelClassMod left edge must stay unturned");
        assert!(!in_any_warp(858.0, 670.0), "p1.xpbar right edge must stay unturned");
        assert!(!in_any_warp(640.0, 220.0), "p1.ring top-center enemy bar must stay unturned");
        assert!(!in_any_warp(640.0, 70.0), "p1.bossModule top boss bar must stay unturned");
        assert!(
            !in_any_warp(884.0, 482.0) && !in_any_warp(950.0, 500.0),
            "p1.tools interaction prompt text must stay unturned and unclipped above bottom-right ammo warp"
        );

        // Mouse hit-testing in logical 1280x720 window coordinates must remain identical under
        // BOTH 2x discrete supersampling (`is_integrated_gpu = false`) and 1x (`true`).
        let skills_rect = status_tabs::default_nav_tab_rect(StatusMenuTab::Skills);
        let skills_cx = (skills_rect[0] + skills_rect[2]) * 0.5;
        let skills_cy = (skills_rect[1] + skills_rect[3]) * 0.5;
        let inv_rect = status_tabs::default_nav_tab_rect(StatusMenuTab::Inventory);
        let inv_cx = (inv_rect[0] + inv_rect[2]) * 0.5;
        let inv_cy = (inv_rect[1] + inv_rect[3]) * 0.5;

        for is_igpu in [false, true] {
            layer.set_integrated_gpu(is_igpu);
            assert_eq!(
                layer.hit_test_status_tab(skills_cx, skills_cy, (1280, 720)),
                Some(StatusMenuTab::Skills),
                "1280x720 tab hit-test must stay exact with is_integrated_gpu={is_igpu}"
            );
            assert!(layer.handle_status_tab_click(skills_cx, skills_cy, (1280, 720)));
            assert_eq!(layer.active_status_tab(), StatusMenuTab::Skills);
            assert!(layer.handle_status_tab_click(inv_cx, inv_cy, (1280, 720)));
            assert_eq!(layer.active_status_tab(), StatusMenuTab::Inventory);
        }
    }

    #[test]
    fn wgpu_hud_warp_and_2x_supersampling_encode_with_zero_validation_errors() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui_layer hud warp & 2x supersampling test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (w, h) = (128u32, 72u32);
        let hud_swf = build_synthetic_hud_swf_for_warp();
        let pause_swf = build_synthetic_title_menu_swf();

        let mut layer = WindowedUiLayer::with_bl2_hud_movie(
            MovieDescriptor::new("UI_HUD/HUD.swf", hud_swf),
            BTreeMap::new(),
        );
        layer.queue_bl2_pause_movie(
            MovieDescriptor::new("UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf", pause_swf),
            BTreeMap::new(),
        );
        assert!(!layer.is_integrated_gpu(), "default discrete mode uses 2x supersampling");
        layer
            .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, (w, h))
            .expect("attach windowed UI layer");

        // Verify `Bl2HudDriver` enabled GPU warp BEFORE prewarm so `p1` scaled by `HUD_3D_SCALE`
        // while `p1.health` stayed completely flat (no double-transform).
        let hud_driver = layer.bl2_hud_driver().expect("bl2_hud driver must exist");
        assert!(hud_driver.is_booted());
        assert!(hud_driver.gpu_hud_warp());
        assert!(hud_driver.is_3d_turn_applied());
        let hud_handle = hud_driver.movie();
        {
            let player = layer.player_mut().expect("wgpu player");
            let p1_xs = match player.get_variable(hud_handle, "p1._xscale").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number for p1._xscale, got {other:?}"),
            };
            let hp_xs = match player.get_variable(hud_handle, "p1.health._xscale").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number for p1.health._xscale, got {other:?}"),
            };
            assert!(
                (p1_xs - 100.0 * crate::hud_movie::HUD_3D_SCALE).abs() < 0.1,
                "p1._xscale must equal 100 * HUD_3D_SCALE, got {p1_xs}"
            );
            assert!(
                (hp_xs - 100.0).abs() < 0.1,
                "p1.health._xscale must remain flat 100.0 under GPU warp, got {hp_xs}"
            );
            let tex = player.render_to_texture(hud_handle).unwrap();
            assert_eq!(
                (tex.width(), tex.height()),
                (w * 2, h * 2),
                "discrete GPU HUD texture must be 2x supersampled"
            );
        }

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui_layer 2x warp composite target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let hud_state = sample_state();

        // 1. Encode HUD at 2x (Render + ReuseCache) via GPU `Hud3dWarp`.
        for (idx, dt) in [(0, 0.0f32), (1, 0.016f32)] {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hud warp 2x pass"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), dt, None, Some(&hud_state), None)
                .unwrap_or_else(|e| panic!("encode HUD frame {idx} failed: {e}"));
            queue.submit([encoder.finish()]);
        }
        assert!(
            layer
                .hud_cache
                .entries
                .first()
                .is_some_and(|e| e.hud_warp_bind_group.is_some()),
            "cached BL2 HUD layer must carry persistent hud_warp_bind_group"
        );
        assert!(
            layer.hud_cache_stats().0 >= 1,
            "second idle HUD frame must hit ReuseCache via encode_hud_warp_bind_group"
        );

        // 1b. Active Boss Intro Title Card bypasses Hud3dWarp completely (flat bind group, 0 validation errors).
        layer.set_boss_intro_active(true);
        {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hud boss intro flat bypass pass"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), 0.0, None, Some(&hud_state), None)
                .expect("encode HUD boss intro flat bypass");
            queue.submit([encoder.finish()]);
        }
        assert!(
            layer
                .hud_cache
                .entries
                .first()
                .is_some_and(|e| e.hud_warp_bind_group.is_none()),
            "active boss_intro_card must bypass Hud3dWarp and use flat bind group"
        );
        layer.set_boss_intro_active(false);

        // 2. Encode Front-End and Pause menus (`TitleMenusClik`) at 2x (`256x144` -> `128x72` target
        //    with split-scissor rects clamped to logical target `(w, h)`).
        let fe_state = FrontEndMenuState::default();
        {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("front-end 2x pass"),
            });
            assert!(
                layer
                    .encode_front_end(&device, &queue, &mut encoder, &dst_view, (w, h), &fe_state)
                    .expect("encode_front_end 2x")
            );
            queue.submit([encoder.finish()]);
        }
        let pause_handle = layer.pause_movie.expect("pause/front-end movie handle");
        {
            let tex = layer
                .player_mut()
                .unwrap()
                .render_to_texture(pause_handle)
                .unwrap();
            assert_eq!(
                (tex.width(), tex.height()),
                (w * 2, h * 2),
                "discrete GPU TitleMenusClik texture must be 2x supersampled"
            );
        }

        let mut pause_state = PauseMenuState::default();
        pause_state.open = true;
        {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pause 2x pass"),
            });
            assert!(
                layer
                    .encode_pause(&device, &queue, &mut encoder, &dst_view, (w, h), &pause_state)
                    .expect("encode_pause 2x")
            );
            queue.submit([encoder.finish()]);
        }

        // 3. Switch to integrated GPU mode -> offscreen textures resize down to 1x (`128x72`) cleanly.
        layer.set_integrated_gpu(true);
        {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hud + pause 1x igpu pass"),
            });
            layer
                .encode_with_bl2_ui(&device, &mut encoder, &dst_view, (w, h), 0.0, None, Some(&hud_state), None)
                .expect("encode_with_bl2_ui 1x");
            assert!(
                layer
                    .encode_pause(&device, &queue, &mut encoder, &dst_view, (w, h), &pause_state)
                    .expect("encode_pause 1x")
            );
            queue.submit([encoder.finish()]);
        }
        {
            let player = layer.player_mut().unwrap();
            let hud_tex = player.render_to_texture(hud_handle).unwrap();
            let pause_tex = player.render_to_texture(pause_handle).unwrap();
            assert_eq!((hud_tex.width(), hud_tex.height()), (w, h), "iGPU HUD texture must be 1x");
            assert_eq!(
                (pause_tex.width(), pause_tex.height()),
                (w, h),
                "iGPU TitleMenusClik texture must be 1x"
            );
        }

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let validation_err = block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
    }

    #[test]
    fn gameplay_hud_warp_clears_p1_init_band_and_warps_minimap_and_missions() {
        let warp = WindowedUiLayer::gameplay_hud_warp();
        assert!(warp.is_active());
        assert_eq!(warp, Hud3dWarp::default_bl2_gameplay());
        assert_eq!(warp.regions().len(), 5);

        // Verify the exact 5-region seamless layout:
        // - Region 0 (BL main, +25 deg): [0, 618, 390, 720]
        // - Region 1 (BR, -25 deg): [890, 618, 1280, 720]
        // - Region 2 (TR upper, -22 deg): [930, 0, 1280, 132]
        // - Region 3 (TR lower, -22 deg): [720, 132, 1280, 396]
        // - Region 4 (BL upper, +25 deg): [0, 560, 180, 618]
        let bl = &warp.regions()[0].region;
        let br = &warp.regions()[1].region;
        let tr_top = &warp.regions()[2].region;
        let tr_mid = &warp.regions()[3].region;
        let bl_skill = &warp.regions()[4].region;

        assert_eq!(bl.angle_deg, 25.0);
        assert_eq!(bl.stage_rect, [0.0, 618.0, 390.0, 720.0]);
        assert_eq!(br.angle_deg, -25.0);
        assert_eq!(br.stage_rect, [890.0, 618.0, 1280.0, 720.0]);
        assert_eq!(tr_top.angle_deg, -22.0);
        assert_eq!(tr_top.stage_rect, [930.0, 0.0, 1280.0, 132.0]);
        assert_eq!(tr_mid.angle_deg, -22.0);
        assert_eq!(tr_mid.stage_rect, [720.0, 132.0, 1280.0, 396.0]);
        assert_eq!(bl_skill.angle_deg, 25.0);
        assert_eq!(bl_skill.stage_rect, [0.0, 560.0, 180.0, 618.0]);

        let in_any_warp = |sx: f64, sy: f64| -> bool {
            let u = sx / 1280.0;
            let v = sy / 720.0;
            warp.regions().iter().any(|r| r.contains_src_uv(u, v))
        };

        // Sweep across p1.init's vertical band y = 445..=508 on the left/center columns (x <= 910),
        // the expanded top-down subtitle band (x = 230..=1050, y = 532..=615), the full width on
        // y = 465..=555, and x >= 230 on y = 560..=615: zero warp overlap anywhere.
        for y in (445..=508).step_by(10) {
            for x in [40.0, 160.0, 320.0, 440.0, 640.0, 880.0] {
                assert!(
                    !in_any_warp(x, f64::from(y)),
                    "p1.init point ({x}, {y}) must never overlap any Hud3dWarp region"
                );
            }
        }
        for y in [532.0, 558.0, 586.0, 615.0] {
            for x in [230.0, 350.0, 440.0, 640.0, 860.0, 1050.0] {
                assert!(
                    !in_any_warp(x, y),
                    "expanded subtitle point ({x}, {y}) must never overlap any Hud3dWarp region"
                );
            }
        }
        for y in (465..=555).step_by(15) {
            for x in [120.0, 640.0, 1000.0, 1240.0] {
                assert!(
                    !in_any_warp(x, f64::from(y)),
                    "prompt/subtitle/init safe gap ({x}, {y}) must stay unturned"
                );
            }
        }
        for y in (560..=615).step_by(15) {
            for x in [230.0, 640.0, 1000.0, 1240.0] {
                assert!(
                    !in_any_warp(x, f64::from(y)),
                    "subtitle safe gap ({x}, {y}) must stay unturned"
                );
            }
        }
        // `p1.levelClassMod` (411..780, 667..710) & `p1.xpbar` (419..858, 657..688) stay 100% flat.
        for y in [658.0, 672.0, 705.0] {
            for x in [411.0, 419.3, 640.0, 858.4] {
                assert!(
                    !in_any_warp(x, y),
                    "XP bar / levelClassMod point ({x}, {y}) must stay completely flat"
                );
            }
        }
        // Subtitle box (`x = 190..1090, y = 512..596`) has mathematically zero overlap with all 5
        // `Hud3dWarp::default_bl2_gameplay()` regions.
        assert!(
            warp.clears_stage_rect([
                crate::hud_movie::SUBTITLE_BOX_X,
                crate::hud_movie::SUBTITLE_MIN_TOP_Y,
                crate::hud_movie::SUBTITLE_BOX_X + crate::hud_movie::SUBTITLE_BOX_W,
                crate::hud_movie::SUBTITLE_MIN_TOP_Y + crate::hud_movie::SUBTITLE_BOX_H,
            ]),
            "subtitle box must clear every Hud3dWarp::default_bl2_gameplay() region"
        );
        // Bottom HUD bars and `p1.character` (x = 20..102, y = 577..628) warp seamlessly.
        assert!(in_any_warp(140.0, 622.0), "p1.shield must stay inside bottom-left warp");
        assert!(in_any_warp(140.0, 665.0), "p1.health must stay inside bottom-left warp");
        assert!(in_any_warp(1120.0, 655.0), "p1.bullets must stay inside bottom-right warp");
        for y in [577.0, 600.0, 617.5, 618.0, 618.5, 628.0] {
            for x in [20.0, 60.0, 102.0] {
                assert!(
                    in_any_warp(x, y),
                    "p1.character point ({x}, {y}) must warp seamlessly across y=618"
                );
            }
        }
    }

    #[test]
    fn ground_loot_card_transitions_arm_60hz_tween_and_decay_cleanly() {
        let mut layer = WindowedUiLayer::new();
        assert_eq!(layer.last_ground_loot_card_key(), None);
        assert_eq!(layer.ground_loot_tween_remaining_sec(), 0.0);

        let mut card_a = HudGroundLootCardView::default();
        card_a.title = "Synth Repeater".to_string();
        card_a.rarity_name = "Uncommon".to_string();
        card_a.value_credits = 120;

        let mut card_b = card_a.clone();
        card_b.title = "Synth Shotgun".to_string();
        card_b.value_credits = 240;

        // 1. None -> Some(card_a) arms 0.35 s tween.
        layer.set_hud_ground_loot_card(Some(card_a.clone()));
        let key_a = layer.last_ground_loot_card_key().expect("key_a set");
        assert!((layer.ground_loot_tween_remaining_sec() - GROUND_LOOT_TWEEN_DURATION_SEC).abs() < 1e-5);

        // Drives active animation and 60 Hz cadence.
        let idle = sample_state();
        assert!(hud_has_active_animation(
            Some(&idle),
            Some(&idle),
            None,
            None,
            None,
            false,
            layer.ground_loot_tween_remaining_sec(),
        ));
        let mut cadence = HudCadence::default();
        let key = hud_key(&idle, None);
        assert_eq!(
            cadence.decide(0.0, CadenceMode::HudTween60Hz, false, false, key.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        // 1/60 s triggers render under HudTween60Hz (would have been cached under 30 Hz / 15 Hz).
        match cadence.decide(1.0 / 60.0, CadenceMode::HudTween60Hz, true, false, key) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 1.0 / 60.0).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("60 Hz loot tween must render every 1/60 s"),
        }

        // 2. Identical Some(card_a) -> Some(card_a) does NOT reset the decaying tween timer.
        layer.step_ground_loot_tween(0.15);
        assert!((layer.ground_loot_tween_remaining_sec() - 0.20).abs() < 1e-5);
        layer.set_hud_ground_loot_card(Some(card_a));
        assert_eq!(layer.last_ground_loot_card_key(), Some(key_a));
        assert!((layer.ground_loot_tween_remaining_sec() - 0.20).abs() < 1e-5);

        // Decay fully to 0.0 -> no longer forces active animation.
        layer.step_ground_loot_tween(0.25);
        assert_eq!(layer.ground_loot_tween_remaining_sec(), 0.0);
        assert!(!hud_has_active_animation(
            Some(&idle),
            Some(&idle),
            None,
            None,
            None,
            false,
            layer.ground_loot_tween_remaining_sec(),
        ));

        // 3. Item identity change Some(card_a) -> Some(card_b) re-arms 0.35 s tween.
        layer.set_hud_ground_loot_card(Some(card_b));
        let key_b = layer.last_ground_loot_card_key().expect("key_b set");
        assert_ne!(key_a, key_b);
        assert!((layer.ground_loot_tween_remaining_sec() - GROUND_LOOT_TWEEN_DURATION_SEC).abs() < 1e-5);

        // 4. Some(card_b) -> None re-arms 0.35 s slide-out tween.
        layer.step_ground_loot_tween(0.35);
        assert_eq!(layer.ground_loot_tween_remaining_sec(), 0.0);
        layer.set_hud_ground_loot_card(None);
        assert_eq!(layer.last_ground_loot_card_key(), None);
        assert!((layer.ground_loot_tween_remaining_sec() - GROUND_LOOT_TWEEN_DURATION_SEC).abs() < 1e-5);
    }

    #[test]
    fn boss_intro_card_bypasses_hud_warp_and_forces_active_hud_refresh() {
        let mut layer = WindowedUiLayer::new();
        assert!(!layer.is_boss_intro_active());
        assert!(layer.effective_hud_warp().is_active());

        // Sync from a Snapshot carrying an active BossIntroCardView -> bypasses Hud3dWarp to flat identity.
        let mut snap = Snapshot::default();
        snap.boss_intro_card = Some(crate::overlay::BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BOSS".to_string(),
            tagline: "TESTING FLAT CARD".to_string(),
            theme: crate::overlay::BossIntroCardTheme::CrimsonBandit,
            progress: 0.5,
            freeze_alpha: 1.0,
        });
        layer.sync_from_play_snapshot(&snap);
        assert!(layer.is_boss_intro_active());
        assert!(
            !layer.effective_hud_warp().is_active(),
            "boss_intro_card must bypass Hud3dWarp completely (flat identity)"
        );

        let idle = sample_state();
        assert!(
            hud_has_active_animation(
                Some(&idle),
                Some(&idle),
                None,
                None,
                None,
                layer.is_boss_intro_active(),
                0.0,
            ),
            "active boss_intro_card must force high-priority HUD animation refresh"
        );

        // Clearing boss_intro_card restores normal 5-region gameplay Hud3dWarp.
        snap.boss_intro_card = None;
        layer.sync_from_play_snapshot(&snap);
        assert!(!layer.is_boss_intro_active());
        assert!(layer.effective_hud_warp().is_active());
        assert_eq!(layer.effective_hud_warp().regions().len(), 5);
    }

    #[test]
    fn subtitle_pagination_and_boot_state_drive_hud_key_and_active_cadence() {
        // 1. `bl2_hud_state_from_sim_snapshot` forwards `dialog_subtitle`, duration hint, and `hud_booted`.
        let mut snap = Snapshot::default();
        snap.hud_booted = false;
        snap.dialog_subtitle = Some(crate::overlay::DialogSubtitleView::new(
            "SynthGuide",
            "Synthetic opening radio transmission across the frozen valley.",
            5.5,
        ));
        let folded = bl2_hud_state_from_sim_snapshot(&snap);
        assert!(!folded.hud_booted);
        assert_eq!(
            folded.dialog_subtitle,
            Some((
                "SynthGuide".to_string(),
                "Synthetic opening radio transmission across the frozen valley.".to_string()
            ))
        );
        assert_eq!(folded.dialog_subtitle_duration_sec, Some(5.5));

        // 2. `DiscreteHudKey` detects subtitle and `hud_booted` transitions immediately.
        let mut s_a = sample_state();
        let k_empty = DiscreteHudKey::from_state(&s_a, None);
        s_a.dialog_subtitle = Some(("SynthGuide".to_string(), "Synthetic line alpha.".to_string()));
        let k_sub_a = DiscreteHudKey::from_state(&s_a, None);
        assert_ne!(k_empty, k_sub_a, "showing a subtitle must invalidate DiscreteHudKey");
        s_a.dialog_subtitle = Some(("SynthGuide".to_string(), "Synthetic line beta.".to_string()));
        let k_sub_b = DiscreteHudKey::from_state(&s_a, None);
        assert_ne!(k_sub_a, k_sub_b, "changing subtitle text must invalidate DiscreteHudKey");
        s_a.hud_booted = false;
        let k_pre_echo = DiscreteHudKey::from_state(&s_a, None);
        assert_ne!(k_sub_b, k_pre_echo, "hud_booted change must invalidate DiscreteHudKey");

        // 3. `hud_has_active_animation` stays active while `Bl2HudDriver` has pending subtitle pages
        //    and returns to idle once on the final page.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_hud_swf_for_warp(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut state = sample_state();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Short 1-page subtitle: no active pagination needed.
        state.dialog_subtitle = Some(("SynthGuide".to_string(), "Short synthetic sentence.".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.has_active_subtitle_pagination());

        // Long 260-char caption: active pagination keeps `hud_has_active_animation == true` until final page.
        let long_caption = "Synthetic scout log alpha reports calm winds across the northern glacier shelf today. \
            Relay tower two has restored short-range telemetry along the frozen ridge line for travelers. \
            Proceed carefully past the supply locker before daylight fades over the valley.";
        state.dialog_subtitle = Some(("SynthGuide".to_string(), long_caption.to_string()));
        state.dialog_subtitle_duration_sec = Some(4.0);
        assert!(driver.tick(&mut player, &state, 0.0).unwrap());
        assert!(driver.has_active_subtitle_pagination());
        assert!(
            hud_has_active_animation(Some(&state), Some(&state), None, None, Some(&driver), false, 0.0),
            "pending subtitle pagination pages must keep HUD at active animation cadence"
        );

        // Advance past full duration to final page -> pagination settles and returns to idle.
        for _ in 0..20 {
            assert!(driver.tick(&mut player, &state, 0.25).unwrap());
        }
        assert!(!driver.has_active_subtitle_pagination());
    }

    #[test]
    fn cooked_titlecard_renderer_takes_over_boss_card_and_preserves_fallback_for_unknown_boss() {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        );
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut layer = WindowedUiLayer::new();
        layer.attach(&device, &queue, format, (256, 144)).unwrap();

        let mut names_rgba = vec![0u8; 32 * 32 * 4];
        for y in 4..12 {
            for x in 4..28 {
                let i = (y * 32 + x) * 4;
                names_rgba[i..i + 4].copy_from_slice(&[0, 150, 255, 255]);
            }
        }
        let synth = crate::titlecard_textures::CookedBossTitleCardAssets {
            boss_slug: "synth_cooked_boss".to_string(),
            names_texture: crate::titlecard_textures::DecodedRgbaTexture::new(32, 32, names_rgba)
                .unwrap(),
            background_texture: None,
            shared_grunge_texture: None,
            smoke_noise_texture: None,
            title_params: crate::titlecard_textures::TcTextOverlayParams::default(),
            flavor_params: crate::titlecard_textures::TcTextOverlayParams::default_flavor(),
            background_params: crate::titlecard_textures::TcBackgroundParams::default(),
            source_package: "Synth_Dynamic.upk".to_string(),
        };
        let mut renderer = TitleCardTextureRenderer::new(&device, &queue, format, None);
        renderer.upload_boss(&device, &queue, &synth);
        layer.set_titlecard_renderer(renderer);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui_layer cooked titlecard test target"),
            size: wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let mut state = sample_state();
        state.boss_intro_card = Some(crate::overlay::BossIntroCardView {
            boss_id: "synth_cooked_boss".to_string(),
            title: "SYNTH COOKED BOSS".to_string(),
            tagline: String::new(),
            theme: crate::overlay::BossIntroCardTheme::ArcticBeast,
            progress: 0.25,
            freeze_alpha: 1.0,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        layer
            .encode_with_bl2_ui(&device, &mut enc, &view, (256, 144), 1.0 / 60.0, None, Some(&state), None)
            .unwrap();
        queue.submit([enc.finish()]);
        assert!(
            layer.last_boss_card_used_cooked(),
            "loaded cooked boss must render via TitleCardTextureRenderer"
        );
        assert_eq!(
            layer.ruffle_renders_total(),
            0,
            "HUD.swf must not be rendered while cooked title card is active"
        );

        // Unknown boss without cooked textures falls back cleanly (last_boss_card_used_cooked == false).
        state.boss_intro_card = Some(crate::overlay::BossIntroCardView {
            boss_id: "unloaded_boss".to_string(),
            title: "UNLOADED BOSS".to_string(),
            tagline: String::new(),
            theme: crate::overlay::BossIntroCardTheme::CrimsonBandit,
            progress: 0.25,
            freeze_alpha: 1.0,
        });
        let mut enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        layer
            .encode_with_bl2_ui(&device, &mut enc2, &view, (256, 144), 1.0 / 60.0, None, Some(&state), None)
            .unwrap();
        queue.submit([enc2.finish()]);
        assert!(
            !layer.last_boss_card_used_cooked(),
            "boss without cooked textures must fall back cleanly"
        );
    }

    #[test]
    fn world_waypoint_projection_and_snapshot_wiring_cover_on_screen_off_screen_behind_close_and_gates()
    {
        use crate::overlay::{MinimapBlip, MinimapBlipKind, MinimapOverlayState};
        use crate::sim::ViewPose;
        use ow_core::units::Rotator;

        let view = ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator {
                pitch: 0,
                yaw: 0,
                roll: 0,
            },
            fly: false,
        };
        let vp = super::super::view_projection_fov_render(
            &view,
            1280,
            720,
            super::super::NEAR,
            super::super::PLAY_DEFAULT_FOV_DEG,
        )
        .expect("valid view projection");

        // 1. Directly ahead at 20 m (`2000 uu`): centered on 1280x720 stage, on-screen, level.
        let ahead = project_world_waypoint_to_hud([2000.0, 0.0, 100.0], view.eye, &vp, false)
            .expect("target at 20 m ahead must project");
        assert!(ahead.on_screen);
        assert!((ahead.screen_x - 640.0).abs() < 1.0, "got x={}", ahead.screen_x);
        assert!((ahead.screen_y - 360.0).abs() < 1.0, "got y={}", ahead.screen_y);
        assert_eq!(ahead.elevation_sign, 0);
        assert!(!ahead.is_optional);
        assert!(
            ahead.scale >= HUD_WAYPOINT_SCALE_MIN && ahead.scale <= HUD_WAYPOINT_SCALE_MAX,
            "scale {} must respect CompassIconScaleMin..Max",
            ahead.scale
        );

        // 2. Closer than 3.0 m (`250 uu`): hides cleanly.
        assert!(
            project_world_waypoint_to_hud([250.0, 0.0, 100.0], view.eye, &vp, false).is_none(),
            "waypoint closer than 3 m must hide"
        );

        // 3. Elevation chevrons (`+300 uu` -> above, `-300 uu` -> below) and near/far scale clamping.
        let high_near = project_world_waypoint_to_hud([800.0, 0.0, 400.0], view.eye, &vp, true)
            .expect("near elevated target must project");
        assert_eq!(high_near.elevation_sign, 1);
        assert!(high_near.is_optional);
        assert!((high_near.scale - HUD_WAYPOINT_SCALE_MAX).abs() < 1e-4);

        let low_far = project_world_waypoint_to_hud([15_000.0, 0.0, -400.0], view.eye, &vp, false)
            .expect("far lowered target must project");
        assert_eq!(low_far.elevation_sign, -1);
        assert!((low_far.scale - HUD_WAYPOINT_SCALE_MIN).abs() < 1e-4);

        // 4. Off-screen to the right (`+Y` in UE3 when looking along `+X`): clamps to right edge.
        let off_right = project_world_waypoint_to_hud([500.0, 3000.0, 100.0], view.eye, &vp, false)
            .expect("off-screen right target must edge-clamp");
        assert!(!off_right.on_screen);
        assert!(
            (off_right.screen_x - (1280.0 - HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX)).abs() < 1.0,
            "expected right edge clamp, got x={}",
            off_right.screen_x
        );
        assert!(off_right.edge_angle_deg.abs() < 5.0, "expected ~0 deg right arrow, got {}", off_right.edge_angle_deg);

        // 5. Directly behind camera (`-X`): docks to bottom-center pointing down (`~90 deg`).
        let behind = project_world_waypoint_to_hud([-2000.0, 0.0, 100.0], view.eye, &vp, false)
            .expect("behind-camera target must edge-clamp");
        assert!(!behind.on_screen);
        assert!((behind.screen_x - 640.0).abs() < 1.0);
        assert!((behind.screen_y - (720.0 - HUD_WAYPOINT_EDGE_MARGIN_STAGE_PX)).abs() < 1.0);
        assert!((behind.edge_angle_deg - 90.0).abs() < 5.0);

        // 6. `bl2_hud_state_from_sim_snapshot` wires `snapshot_waypoint_world_uu` + camera matrix
        //    and respects pre-ECHO / boss-intro / menu hiding plus `reloading`.
        let mut snap = Snapshot::default();
        snap.viewport = (1280, 720);
        snap.view = Some(view);
        snap.hud_booted = true;
        snap.hud = Some(HudSnapshot {
            reloading: true,
            ..HudSnapshot::default()
        });
        snap.minimap = Some(MinimapOverlayState {
            visible: true,
            player_pos: view.eye,
            player_yaw_rad: 0.0,
            radar_range_uu: 4000.0,
            area_label: String::new(),
            blips: vec![MinimapBlip {
                world_pos: [2000.0, 0.0, 100.0],
                kind: MinimapBlipKind::MissionObjective,
                host_label: Some("Synth Objective".to_string()),
            }],
        });
        let folded = bl2_hud_state_from_sim_snapshot(&snap);
        assert!(folded.reloading, "reloading flag must forward into Bl2HudState");
        let wp = folded
            .world_waypoint
            .expect("booted snapshot with mission objective must populate world_waypoint");
        assert!(wp.on_screen);
        assert!((wp.screen_x - 640.0).abs() < 1.0);

        // Pre-ECHO (`hud_booted == false`) hides waypoint cleanly.
        snap.hud_booted = false;
        assert!(bl2_hud_state_from_sim_snapshot(&snap).world_waypoint.is_none());

        // Boss intro card hides waypoint cleanly.
        snap.hud_booted = true;
        snap.boss_intro_card = Some(crate::overlay::BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BOSS".to_string(),
            tagline: String::new(),
            theme: crate::overlay::BossIntroCardTheme::ArcticBeast,
            progress: 0.3,
            freeze_alpha: 1.0,
        });
        assert!(bl2_hud_state_from_sim_snapshot(&snap).world_waypoint.is_none());
    }

    #[test]
    fn hud_animation_tracks_in_flight_bootup_and_extracts_special_ui_sounds() {
        // 1. `extract_special_ui_sound` + `WindowedUiLayer::drain_special_ui_sounds` capture
        //    `ExternalInterface.call("PlaySpecialUISound", "BootupLong" | "BootupShort")`.
        let callbacks = vec![
            MovieCallback::ExternalInterface {
                method: "PlaySpecialUISound".to_string(),
                args: vec![AsValue::String("BootupLong".to_string())],
            },
            MovieCallback::ExternalInterface {
                method: "UnrelatedMethod".to_string(),
                args: vec![AsValue::String("Ignored".to_string())],
            },
            MovieCallback::ExternalInterface {
                method: "PlaySpecialUISound".to_string(),
                args: vec![AsValue::String("  BootupShort  ".to_string())],
            },
        ];
        let mut layer = WindowedUiLayer::new();
        push_special_ui_sound_callbacks(&mut layer.pending_special_ui_sounds, &callbacks);
        assert_eq!(
            layer.drain_special_ui_sounds(),
            vec!["BootupLong".to_string(), "BootupShort".to_string()]
        );
        assert!(layer.drain_special_ui_sounds().is_empty());

        // 2. `hud_has_active_animation` stays `true` while `Bl2HudDriver::is_hud_bootup_playing()`
        //    even after `Bl2HudState::hud_bootup` becomes `None`, so Ruffle keeps stepping `p1.init`
        //    to F368 `"none"`.
        let mut player = RuffleMoviePlayer::new_headless();
        let swf = crate::hud_movie::build_synthetic_hud_swf_for_bootup_test();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD_bootup_cadence.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        let mut state = sample_state();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        let _ = driver.apply_hud_3d_turn(&mut player).unwrap();
        assert!(driver.is_3d_turn_applied());
        assert!(!hud_has_active_animation(
            Some(&state),
            Some(&state),
            None,
            None,
            Some(&driver),
            false,
            0.0,
        ));
        state.hud_bootup = Some(HudBootupHudState::for_module(
            crate::hud_movie::HudBootupModule::Health,
            1,
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        // Drop `state.hud_bootup` early -> driver keeps playing and cadence MUST stay active!
        state.hud_bootup = None;
        assert!(driver.tick(&mut player, &state, 1.0).unwrap());
        assert!(driver.is_hud_bootup_playing());
        assert!(hud_has_active_animation(
            Some(&state),
            Some(&state),
            None,
            None,
            Some(&driver),
            false,
            0.0,
        ));

        // Finish bootup (`+15.5 s`), then verify ECHO `"out"` close (`0.25 s`) also keeps cadence active.
        assert!(driver.tick(&mut player, &state, 15.5).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "SynthGuide".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        state.echo_caller = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_echo_closing());
        assert!(hud_has_active_animation(
            Some(&state),
            Some(&state),
            None,
            None,
            Some(&driver),
            false,
            0.0,
        ));
        assert!(driver.tick(&mut player, &state, 0.30).unwrap());
        assert!(!driver.is_echo_closing());
        assert!(!hud_has_active_animation(
            Some(&state),
            Some(&state),
            None,
            None,
            Some(&driver),
            false,
            0.0,
        ));
    }

    #[test]
    fn w7_2_xp_popups_wire_snapshot_discrete_key_and_active_animation_while_idle_has_zero_churn() {
        use crate::overlay::XpPopupEntry;

        // 1. `bl2_hud_state_from_sim_snapshot` forwards up to 4 valid XP popups normalized to 0..=1.
        let mut snap = Snapshot::default();
        snap.xp_popups = vec![
            XpPopupEntry { xp_amount: 0, age_s: 0.1, max_age_s: 1.5 }, // ignored
            XpPopupEntry { xp_amount: 150, age_s: 0.0, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 75, age_s: 0.75, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 50, age_s: 1.2, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 25, age_s: 1.5, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 999, age_s: 0.2, max_age_s: 1.5 }, // capped at 4
        ];
        let hud_state = bl2_hud_state_from_sim_snapshot(&snap);
        assert_eq!(hud_state.xp_popups.len(), HUD_MAX_XP_POPUPS);
        assert_eq!(hud_state.xp_popups[0], (150, 0.0));
        assert_eq!(hud_state.xp_popups[1].0, 75);
        assert!((hud_state.xp_popups[1].1 - 0.5).abs() < 1e-5);
        assert_eq!(hud_state.xp_popups[3], (25, 1.0));

        // 2. DiscreteHudKey changes on XP popup spawn/stack/clear and `hud_has_active_animation`
        //    tracks active XP popups so idle HUD stays at 0 churn when popups clear.
        let idle = sample_state();
        let mut with_xp = idle.clone();
        with_xp.xp_popups = vec![(150, 0.0)];
        let mut with_xp_aged = idle.clone();
        with_xp_aged.xp_popups = vec![(150, 0.4)];
        let mut with_two_xp = idle.clone();
        with_two_xp.xp_popups = vec![(150, 0.4), (75, 0.0)];

        let k_idle = DiscreteHudKey::from_state(&idle, None);
        let k_xp = DiscreteHudKey::from_state(&with_xp, None);
        let k_xp_aged = DiscreteHudKey::from_state(&with_xp_aged, None);
        let k_two_xp = DiscreteHudKey::from_state(&with_two_xp, None);
        assert_ne!(k_idle, k_xp, "spawning +XP popup must change DiscreteHudKey immediately");
        assert_eq!(
            k_xp, k_xp_aged,
            "smooth age tick keeps DiscreteHudKey stable so 30 Hz cadence paces the rise"
        );
        assert_ne!(k_xp, k_two_xp, "stacking a second +XP popup must change DiscreteHudKey");

        assert!(hud_has_active_animation(
            Some(&with_xp),
            Some(&with_xp),
            None,
            None,
            None,
            false,
            0.0,
        ));
        assert!(!hud_has_active_animation(
            Some(&idle),
            Some(&idle),
            None,
            None,
            None,
            false,
            0.0,
        ));
    }

    #[test]
    fn wa3_discrete_hud_key_is_copy_and_detects_every_discrete_text_and_value_change() {
        use crate::hud_movie::{
            BossEnemyHudState, HudGroundLootStatRow, HudLootCompareArrow, MissionTrackerLine,
            TargetEnemyHudState,
        };

        fn assert_copy<T: Copy>() {}
        assert_copy::<DiscreteHudKey>();
        assert_copy::<DiscreteUiKey>();
        assert_copy::<DiscreteKeyInput>();
        assert_copy::<HudCadence>();

        // Length-delimited FNV-1a pair hashing prevents boundary collisions.
        assert_ne!(hash_str_pair("ab", "c"), hash_str_pair("a", "bc"));
        assert_ne!(hash_str_pair("", "a"), hash_str_pair("a", ""));

        let base = sample_state();
        let k_base = DiscreteHudKey::from_state(&base, None);
        // Copy semantics: reusing `k_base` by value multiple times compiles without `.clone()`.
        assert_eq!(k_base, k_base);

        // 1. Optional and owned string fields detect `None <-> Some("") <-> Some("A") <-> Some("B")`.
        let mut s = base.clone();
        s.weapon_title = Some(String::new());
        let k_wt_empty = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_wt_empty);
        s.weapon_title = Some("Synth Repeater".to_string());
        let k_wt_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_wt_empty, k_wt_a);
        s.weapon_title = Some("Synth Shotgun".to_string());
        assert_ne!(k_wt_a, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.skill_icon_path = None;
        let k_icon_none = DiscreteHudKey::from_state(&s, None);
        s.skill_icon_path = Some("SynthIcons/Alpha.swf".to_string());
        let k_icon_a = DiscreteHudKey::from_state(&s, None);
        s.skill_icon_path = Some("SynthIcons/Beta.swf".to_string());
        let k_icon_b = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_icon_none, k_icon_a);
        assert_ne!(k_icon_a, k_icon_b);

        let mut s = base.clone();
        s.class_mod_text = "Synth Mod A".to_string();
        let k_cm_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_cm_a);
        s.class_mod_text = "Synth Mod B".to_string();
        assert_ne!(k_cm_a, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.injured_title = Some("SYNTH DOWN".to_string());
        let k_inj = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_inj);
        s.injured_tip = Some("SYNTH TIP".to_string());
        assert_ne!(k_inj, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.second_wind_text = Some("SYNTH WIND".to_string());
        assert_ne!(k_base, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.status_toast = Some("SYNTH TOAST".to_string());
        assert_ne!(k_base, DiscreteHudKey::from_state(&s, None));

        // 2. Mission tracker detects mission title, turn-in flag, turn-in label, and line edits.
        let mut s = base.clone();
        let mut tracker = MissionTrackerState::new(
            "Synth Mission Alpha",
            vec![MissionTrackerLine::new("Reach synth beacon", false, false)],
        );
        s.mission_tracker = Some(tracker.clone());
        let k_mt_0 = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_mt_0);

        tracker.lines[0].complete = true;
        s.mission_tracker = Some(tracker.clone());
        let k_mt_1 = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_mt_0, k_mt_1);

        tracker.lines[0].optional = true;
        s.mission_tracker = Some(tracker.clone());
        let k_mt_2 = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_mt_1, k_mt_2);

        tracker.turn_in = true;
        s.mission_tracker = Some(tracker.clone());
        let k_mt_3 = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_mt_2, k_mt_3);

        tracker.turn_in_label = Some("TURN IN SYNTH".to_string());
        s.mission_tracker = Some(tracker);
        assert_ne!(k_mt_3, DiscreteHudKey::from_state(&s, None));

        // 3. Use prompt detects frame/text pair boundaries without aliasing.
        let mut s = base.clone();
        s.use_prompt = Some(UsePromptState::new("ab", "c"));
        let k_up_a = DiscreteHudKey::from_state(&s, None);
        s.use_prompt = Some(UsePromptState::new("a", "bc"));
        let k_up_b = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_up_a);
        assert_ne!(k_up_a, k_up_b);

        // 4. Ground loot card detects presence, title, rarity/value, and stat row changes.
        let mut card = HudGroundLootCardView::default();
        card.title = "Synth Blaster".to_string();
        let k_loot_a = DiscreteHudKey::from_state_with_overlay(&base, None, None, false, Some(&card));
        assert_ne!(k_base, k_loot_a);
        card.stat_rows.push(HudGroundLootStatRow::new(
            "Damage",
            "42",
            HudLootCompareArrow::Better,
        ));
        let k_loot_b = DiscreteHudKey::from_state_with_overlay(&base, None, None, false, Some(&card));
        assert_ne!(k_loot_a, k_loot_b);

        // 5. Target enemy (name + badass flag) and boss enemy (name).
        let mut s = base.clone();
        s.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Raider A".to_string(),
            level: 5,
            health_frac: 1.0,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        let k_te_a = DiscreteHudKey::from_state(&s, None);
        s.target_enemy.as_mut().unwrap().display_name = "Synth Raider B".to_string();
        let k_te_b = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_te_a, k_te_b);
        s.target_enemy_is_badass = true;
        assert_ne!(k_te_b, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.boss_enemy = Some(BossEnemyHudState {
            display_name: "Synth Warden A".to_string(),
            level: 10,
            health_frac: 1.0,
            shield_frac: 0.0,
            has_shield: false,
        });
        let k_be_a = DiscreteHudKey::from_state(&s, None);
        s.boss_enemy.as_mut().unwrap().display_name = "Synth Warden B".to_string();
        assert_ne!(k_be_a, DiscreteHudKey::from_state(&s, None));

        // 6. Story HUD banners: world discovery, ECHO caller, mission fanfare, dialog subtitle.
        let mut s = base.clone();
        s.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "Synth Ridge".to_string(),
            discovered_label: None,
            is_first_discovery: true,
            sequence_id: 1,
        });
        let k_wd_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_wd_a);
        s.world_discovery.as_mut().unwrap().sequence_id = 2;
        assert_ne!(k_wd_a, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.echo_caller = Some(EchoCallerHudState {
            caller_name: "Synth Voice".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        let k_ec_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_ec_a);
        s.echo_caller.as_mut().unwrap().static_interference = true;
        assert_ne!(k_ec_a, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "Synth Quest".to_string(),
            detail_text: None,
            sequence_id: 1,
        });
        let k_mf_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_mf_a);
        s.mission_fanfare.as_mut().unwrap().kind = MissionFanfareKind::Completed;
        assert_ne!(k_mf_a, DiscreteHudKey::from_state(&s, None));

        let mut s = base.clone();
        s.dialog_subtitle = Some(("ab".to_string(), "c".to_string()));
        let k_sub_a = DiscreteHudKey::from_state(&s, None);
        s.dialog_subtitle = Some(("a".to_string(), "bc".to_string()));
        assert_ne!(k_sub_a, DiscreteHudKey::from_state(&s, None));

        // 7. World waypoint tracks visibility + primary/optional ONLY; continuous pan coords stay out.
        let wp_a = WorldWaypointHudState {
            screen_x: 640.0,
            screen_y: 360.0,
            on_screen: true,
            edge_angle_deg: 0.0,
            elevation_sign: 0,
            is_optional: false,
            scale: 0.65,
        };
        let wp_panned = WorldWaypointHudState {
            screen_x: 1232.0,
            screen_y: 410.0,
            on_screen: false,
            edge_angle_deg: 37.5,
            elevation_sign: 1,
            is_optional: false,
            scale: 0.40,
        };
        let wp_optional = WorldWaypointHudState {
            is_optional: true,
            ..wp_panned
        };
        let wp_nan = WorldWaypointHudState {
            screen_x: f32::NAN,
            ..wp_a
        };

        let mut s = base.clone();
        s.world_waypoint = Some(wp_a);
        let k_wp_a = DiscreteHudKey::from_state(&s, None);
        assert_ne!(k_base, k_wp_a, "showing waypoint must change DiscreteHudKey immediately");
        assert!(k_wp_a.world_waypoint_visible);
        assert!(!k_wp_a.world_waypoint_optional);

        s.world_waypoint = Some(wp_panned);
        let k_wp_panned = DiscreteHudKey::from_state(&s, None);
        assert_eq!(
            k_wp_a, k_wp_panned,
            "continuous world_waypoint pan/edge/scale coords must NOT alter DiscreteHudKey"
        );

        s.world_waypoint = Some(wp_optional);
        let k_wp_opt = DiscreteHudKey::from_state(&s, None);
        assert_ne!(
            k_wp_panned, k_wp_opt,
            "primary <-> optional waypoint switch must change DiscreteHudKey immediately"
        );

        s.world_waypoint = Some(wp_nan);
        assert_eq!(
            DiscreteHudKey::from_state(&s, None),
            k_base,
            "non-finite waypoint coordinates must behave as hidden"
        );
    }

    #[test]
    fn wa3_world_waypoint_camera_pan_stays_capped_at_30hz_while_discrete_changes_render_immediately() {
        use crate::hud_movie::MissionTrackerLine;

        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 640.0,
            screen_y: 360.0,
            on_screen: true,
            edge_angle_deg: 0.0,
            elevation_sign: 0,
            is_optional: false,
            scale: 0.65,
        });

        // Prime frame 0.
        let key0 = hud_key(&state, None);
        assert_eq!(
            cadence.decide(
                0.0,
                CadenceMode::HudThrottled { active_motion: false },
                false,
                false,
                key0,
            ),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        let mut last_rendered = state.clone();

        // Simulate 120 Hz camera pan (dt = 1/120 s = 8.333 ms) shifting waypoint every single frame:
        // frames 1..=3 (< 1/30 s) MUST return ReuseCache (CacheHit); frame 4 (>= 1/30 s) renders.
        let dt_120hz = 1.0_f32 / 120.0;
        for frame in 1..=3 {
            state.world_waypoint.as_mut().unwrap().screen_x += 4.0;
            state.world_waypoint.as_mut().unwrap().screen_y += 1.5;
            let active_motion = hud_has_active_animation(
                Some(&state),
                Some(&last_rendered),
                None,
                None,
                None,
                false,
                0.0,
            );
            assert!(active_motion, "panning waypoint frame {frame} must drive active_motion");
            assert_eq!(
                cadence.decide(
                    dt_120hz,
                    CadenceMode::HudThrottled { active_motion },
                    true,
                    false,
                    hud_key(&state, None),
                ),
                HudFrameAction::ReuseCache,
                "120 Hz pan frame {frame} (< 1/30 s) must NOT bypass 30 Hz Ruffle HUD cap"
            );
        }

        // Frame 4 reaches 4/120 = 1/30 s -> renders once and updates last_rendered.
        state.world_waypoint.as_mut().unwrap().screen_x += 4.0;
        let active_motion = hud_has_active_animation(
            Some(&state),
            Some(&last_rendered),
            None,
            None,
            None,
            false,
            0.0,
        );
        assert!(active_motion);
        match cadence.decide(
            dt_120hz,
            CadenceMode::HudThrottled { active_motion },
            true,
            false,
            hud_key(&state, None),
        ) {
            HudFrameAction::Render { advance_dt } => {
                assert!(
                    (advance_dt - HUD_ACTIVE_REFRESH_INTERVAL_SEC).abs() < 1e-4,
                    "expected ~1/30 s accumulated advance_dt, got {advance_dt}"
                );
            }
            HudFrameAction::ReuseCache => panic!("expected Render once accumulated dt >= 1/30 s"),
        }
        last_rendered = state.clone();

        // Full 1.0 s continuous 120 Hz mouse-pan sweep stays strictly <= 30 Ruffle rasterizations.
        let mut renders_in_1s = 0u32;
        let mut cache_hits_in_1s = 0u32;
        for step in 0..120 {
            let wp = state.world_waypoint.as_mut().unwrap();
            wp.screen_x = 300.0 + (step as f32) * 6.0;
            wp.on_screen = wp.screen_x <= 1232.0;
            wp.edge_angle_deg = if wp.on_screen { 0.0 } else { (step % 90) as f32 };
            let active_motion = hud_has_active_animation(
                Some(&state),
                Some(&last_rendered),
                None,
                None,
                None,
                false,
                0.0,
            );
            match cadence.decide(
                dt_120hz,
                CadenceMode::HudThrottled { active_motion },
                true,
                false,
                hud_key(&state, None),
            ) {
                HudFrameAction::Render { .. } => {
                    renders_in_1s += 1;
                    last_rendered = state.clone();
                }
                HudFrameAction::ReuseCache => {
                    cache_hits_in_1s += 1;
                }
            }
        }
        assert!(
            renders_in_1s <= 30 && renders_in_1s >= 28,
            "1.0 s of 120 Hz camera pan must stay capped at ~30 Hz (got {renders_in_1s} renders, {cache_hits_in_1s} hits)"
        );
        assert!(
            cache_hits_in_1s >= 90,
            "at least 75% of 120 Hz pan frames must reuse cached HUD texture (got {cache_hits_in_1s}/120)"
        );

        // WindowedUiLayer::set_world_waypoint must NOT mark cadence dirty on continuous pan coords,
        // and MUST invalidate on show/hide or primary/optional transitions.
        let mut layer = WindowedUiLayer::new();
        let wp_1 = state.world_waypoint.unwrap();
        layer.set_world_waypoint(Some(wp_1));
        layer.hud_cache.cadence.dirty = false;
        layer.set_world_waypoint(Some(WorldWaypointHudState {
            screen_x: wp_1.screen_x + 25.0,
            screen_y: wp_1.screen_y - 10.0,
            on_screen: !wp_1.on_screen,
            edge_angle_deg: 42.0,
            elevation_sign: -1,
            is_optional: wp_1.is_optional,
            scale: 0.45,
        }));
        assert!(
            !layer.hud_cache.cadence.dirty,
            "continuous set_world_waypoint coordinate pan must not bypass 30 Hz cadence via dirty flag"
        );
        layer.set_world_waypoint(Some(WorldWaypointHudState {
            is_optional: !wp_1.is_optional,
            ..wp_1
        }));
        assert!(
            layer.hud_cache.cadence.dirty,
            "primary <-> optional waypoint switch must invalidate cadence immediately"
        );
        layer.hud_cache.cadence.dirty = false;
        layer.set_world_waypoint(None);
        assert!(
            layer.hud_cache.cadence.dirty,
            "hiding waypoint must invalidate cadence immediately"
        );
        layer.hud_cache.cadence.dirty = false;
        layer.set_world_waypoint(Some(wp_1));
        assert!(
            layer.hud_cache.cadence.dirty,
            "showing waypoint must invalidate cadence immediately"
        );

        // Mid-pan (< 1/30 s), discrete HUD changes (HP, ammo, prompt, objective, waypoint hide/show)
        // STILL trigger immediate rasterization on that exact frame.
        let fast_dt = 0.004;
        state.world_waypoint.as_mut().unwrap().screen_x += 3.0;
        assert_eq!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::ReuseCache
        );

        state.health -= 20.0;
        assert!(matches!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::Render { .. }
        ));

        state.ammo_in_clip -= 1;
        assert!(matches!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::Render { .. }
        ));

        state.set_interact_prompt_text(Some("[E] OPEN"));
        assert!(matches!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::Render { .. }
        ));

        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Objective Updated",
            vec![MissionTrackerLine::new("Locate synth relay", false, false)],
        ));
        assert!(matches!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::Render { .. }
        ));

        state.world_waypoint = None;
        assert!(matches!(
            cadence.decide(
                fast_dt,
                CadenceMode::HudThrottled { active_motion: true },
                true,
                false,
                hud_key(&state, None),
            ),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn wa3_stationary_camera_with_visible_world_waypoint_hits_zero_hz_idle_cache() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 640.0,
            screen_y: 360.0,
            on_screen: true,
            edge_angle_deg: 0.0,
            elevation_sign: 0,
            is_optional: false,
            scale: 0.60,
        });

        let key0 = hud_key(&state, None);
        assert_eq!(
            cadence.decide(
                0.0,
                CadenceMode::HudThrottled { active_motion: false },
                false,
                false,
                key0,
            ),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        let last_rendered = state.clone();

        // Stationary camera with visible waypoint: 0 Hz idle Ruffle work across 180 frames (3.0 s),
        // including tiny sub-pixel float jitter below 1 quantized stage pixel / 1% scale.
        for frame in 1..=180 {
            let jitter = if frame % 2 == 0 { 0.15_f32 } else { -0.15_f32 };
            let mut cur = last_rendered.clone();
            if frame > 60 {
                let wp = cur.world_waypoint.as_mut().unwrap();
                wp.screen_x += jitter;
                wp.screen_y -= jitter;
                wp.scale += 0.001;
            }
            let active_motion = hud_has_active_animation(
                Some(&cur),
                Some(&last_rendered),
                None,
                None,
                None,
                false,
                0.0,
            );
            assert!(
                !active_motion,
                "stationary visible waypoint frame {frame} must stay idle (active_motion == false)"
            );
            assert_eq!(
                cadence.decide(
                    1.0 / 60.0,
                    CadenceMode::HudThrottled { active_motion },
                    true,
                    false,
                    hud_key(&cur, None),
                ),
                HudFrameAction::ReuseCache,
                "stationary visible waypoint frame {frame} must hit 0 Hz idle cache"
            );
        }

        // If a real non-waypoint animation starts on the same frame as sub-pixel jitter,
        // `hud_has_active_animation` still detects it cleanly.
        let mut jitter_plus_bloom = last_rendered.clone();
        jitter_plus_bloom.world_waypoint.as_mut().unwrap().screen_x += 0.1;
        jitter_plus_bloom.crosshair_bloom = 0.25;
        assert!(hud_has_active_animation(
            Some(&jitter_plus_bloom),
            Some(&last_rendered),
            None,
            None,
            None,
            false,
            0.0,
        ));
    }

    fn synthetic_empty_swf() -> Vec<u8> {
        vec![b'F', b'W', b'S', 9, 12, 0, 0, 0, 0, 0, 30, 0]
    }

    fn synthetic_status_bundle() -> StatusMenuSwfBundle {
        let swf = build_synthetic_status_menu_swf(2);
        let mut virtual_assets = BTreeMap::new();
        virtual_assets.insert("UI_StatusMenu/StatusMenu.swf".to_string(), swf.clone());
        StatusMenuSwfBundle::from_parts(swf, virtual_assets, Vec::new(), 0)
    }

    fn synthetic_tactical_map_bundle() -> TacticalMapBundle {
        TacticalMapBundle {
            map_name: "SynthMap_P".to_string(),
            display_name: "Synth Map".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/SynthMap_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
            virtual_assets: BTreeMap::new(),
        }
    }

    fn synthetic_mission_log_bundle() -> MissionLogBundle {
        MissionLogBundle {
            presentation: ow_assets::mission_log::MissionPresentationTable::default(),
            list: ow_assets::mission_log::MissionListConfig::default(),
            difficulty: ow_assets::mission_log::MissionDifficultyThresholds::default(),
            strings: ow_assets::mission_log::MissionLogStrings::default(),
            markup: ow_assets::mission_log::MissionLogMarkup::default(),
        }
    }

    #[test]
    fn background_menu_extractors_attach_seamlessly_and_keep_movies_dormant_until_open() {
        let mut layer = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        let empty = synthetic_empty_swf();
        let vendor_swf = empty.clone();
        let pause_swf = empty.clone();
        let ft_swf = empty.clone();
        let scope_swf = empty.clone();

        let extractors = BackgroundMenuExtractors::new()
            .with_status_menu(|| Ok(synthetic_status_bundle()))
            .with_map(|| Ok(synthetic_tactical_map_bundle()))
            .with_missions(|| Ok(synthetic_mission_log_bundle()))
            .with_vendor(move || {
                let mut virtual_assets = BTreeMap::new();
                virtual_assets.insert(
                    "UI_VendingMachine/VendingMachineInterface.swf".to_string(),
                    vendor_swf.clone(),
                );
                Ok(VendingMachineSwfBundle::from_parts(
                    vendor_swf,
                    virtual_assets,
                    Vec::new(),
                ))
            })
            .with_pause(move || {
                let mut virtual_assets = BTreeMap::new();
                virtual_assets.insert(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
                    pause_swf.clone(),
                );
                Ok(PauseMenuSwfBundle::from_parts(
                    pause_swf,
                    virtual_assets,
                    Vec::new(),
                ))
            })
            .with_fast_travel(move || {
                let mut virtual_assets = BTreeMap::new();
                virtual_assets.insert(
                    "UI_FastTravelStation/FastTravelStation.swf".to_string(),
                    ft_swf.clone(),
                );
                Ok(FastTravelSwfBundle::from_parts(
                    ft_swf,
                    virtual_assets,
                    Vec::new(),
                ))
            })
            .with_scope(move || {
                let mut virtual_assets = BTreeMap::new();
                virtual_assets.insert("UI_Scopes/Scopes.swf".to_string(), scope_swf.clone());
                Ok(ScopeSwfBundle::from_parts(
                    scope_swf,
                    virtual_assets,
                    Vec::new(),
                ))
            });

        assert_eq!(extractors.len(), 7);
        layer.queue_background_menu_extractors(extractors);

        // Immediately after queueing, secondary menus report availability without blocking Frame 1
        // or loading any Ruffle movies yet.
        assert!(!layer.has_active_hud_movies());
        assert!(layer.has_active_movies());
        assert!(layer.has_bl2_inventory());
        assert!(layer.has_bl2_vendor());
        assert!(layer.has_bl2_pause());
        assert!(layer.has_bl2_fast_travel());
        assert!(layer.has_bl2_scope());
        assert_eq!(layer.player().unwrap().movie_count(), 0);

        // Poll until all 7 background extractors attach into dormant slots.
        let mut attached_total = 0usize;
        for _ in 0..200 {
            let report = layer.poll_background_menu_loads();
            attached_total += report.attached.len();
            assert!(report.failed.is_empty(), "unexpected bg error: {:?}", report.failed);
            if report.pending_remaining == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert_eq!(layer.background_menu_pending_count(), 0);
        assert_eq!(attached_total, 7);
        assert!(layer.pending_bl2_inventory.is_some());
        assert!(layer.pending_bl2_challenges.is_some());
        assert!(layer.pending_bl2_map.is_some());
        assert!(layer.pending_bl2_missions.is_some());
        assert!(layer.pending_bl2_vendor.is_some());
        assert!(layer.pending_bl2_pause.is_some());
        assert!(layer.pending_bl2_fast_travel.is_some());
        assert!(layer.pending_bl2_scope.is_some());
        // Still zero movies booted in Ruffle until opened or prewarmed!
        assert_eq!(layer.player().unwrap().movie_count(), 0);
        assert!(!layer.is_bl2_inventory_ready());
        assert!(!layer.is_bl2_pause_ready());
        assert!(!layer.is_bl2_vendor_ready());
        assert!(!layer.is_bl2_fast_travel_ready());
        assert!(!layer.is_bl2_scope_ready());
    }

    #[test]
    fn background_menu_on_demand_fallback_and_early_subtab_stash_and_errors() {
        // Gate StatusMenu behind a barrier so Map finishes FIRST (testing out-of-order stash)
        // and Vendor/Pause can be claimed synchronously on-demand while StatusMenu is in flight!
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let gate_bg = Arc::clone(&gate);
        let pause_runs = Arc::new(AtomicUsize::new(0));
        let pause_runs_bg = Arc::clone(&pause_runs);

        let mut layer = WindowedUiLayer::with_player(RuffleMoviePlayer::new_headless());
        let empty = synthetic_empty_swf();

        let extractors = BackgroundMenuExtractors::new()
            .with_status_menu(move || {
                let (lock, cv) = &*gate_bg;
                let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*open {
                    open = cv.wait(open).unwrap_or_else(|e| e.into_inner());
                }
                Ok(synthetic_status_bundle())
            })
            .with_map(|| Ok(synthetic_tactical_map_bundle()))
            .with_pause(move || {
                pause_runs_bg.fetch_add(1, Ordering::SeqCst);
                let mut virtual_assets = BTreeMap::new();
                virtual_assets.insert(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
                    empty.clone(),
                );
                Ok(PauseMenuSwfBundle::from_parts(
                    empty,
                    virtual_assets,
                    Vec::new(),
                ))
            })
            .with_vendor(|| Err("synthetic vendor unavailable".to_string()));

        layer.queue_background_menu_extractors(extractors);

        // Request Pause on-demand while StatusMenu is still blocked on `gate`: must NOT block on
        // StatusMenu and must execute the Pause extractor exactly once!
        assert!(layer.ensure_background_menu_ready(BackgroundMenuKind::Pause));
        assert!(layer.pending_bl2_pause.is_some());
        assert_eq!(pause_runs.load(Ordering::SeqCst), 1);

        // Failed Vendor extractor records its error cleanly without panicking.
        assert!(!layer.ensure_background_menu_ready(BackgroundMenuKind::Vendor));
        assert_eq!(
            layer.background_menu_error(BackgroundMenuKind::Vendor),
            Some("synthetic vendor unavailable")
        );

        // Ensure Map arrives BEFORE StatusMenu releases -> stashed cleanly until StatusMenu arrives.
        assert!(layer.ensure_background_menu_ready(BackgroundMenuKind::Map));
        assert!(layer.stashed_bg_map.is_some());
        assert!(layer.pending_bl2_map.is_none());

        // Release StatusMenu gate and wait via on-demand readiness -> attaches BOTH StatusMenu
        // AND the stashed Map bundle immediately!
        {
            let (lock, cv) = &*gate;
            let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
            *open = true;
            cv.notify_all();
        }
        layer.ensure_status_tab_background_ready(StatusMenuTab::Map);
        assert!(layer.pending_bl2_inventory.is_some());
        assert!(layer.pending_bl2_challenges.is_some());
        assert!(layer.pending_bl2_map.is_some());
        assert!(layer.stashed_bg_map.is_none());
        assert_eq!(layer.background_menu_pending_count(), 0);
    }

    #[test]
    fn attach_defers_wgpu_player_creation_when_only_dormant_menus_are_queued() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui_layer deferred player test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };

        let mut layer = WindowedUiLayer::new().with_bl2_inventory_movie(
            MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_status_menu_swf(2),
            ),
            BTreeMap::new(),
        );
        layer
            .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, (128, 72))
            .expect("attach with only dormant inventory");

        // No Frame 1 HUD movie -> Ruffle wgpu player creation is deferred!
        assert!(
            layer.player().is_none(),
            "attach() must defer RuffleMoviePlayer::new_wgpu when only unopened menus are queued"
        );
        assert!(layer.has_bl2_inventory());
        assert!(!layer.has_active_hud_movies());

        // Triggering idle prewarm lazily creates the wgpu player and boots StatusMenu cleanly.
        assert!(!layer.prewarm_inventory_step((128, 72), 2));
        assert!(layer.player().is_some());
        assert!(layer.prewarm_inventory_step((128, 72), 2));
        assert!(layer.is_inventory_prewarmed());
    }

    #[test]
    fn ground_loot_card_snapshot_from_view_preserves_rarity_tier_and_compare_deltas() {
        let view = HudGroundLootCardView {
            title: "Synth Blaster".to_string(),
            rarity_name: "Legendary".to_string(),
            rarity_color_rgb: [1.0, 0.56, 0.08],
            manufacturer: "Dahl".to_string(),
            item_kind_label: "SMG".to_string(),
            level_req: 8,
            value_credits: 420,
            stat_rows: vec![
                crate::hud_movie::HudGroundLootStatRow::new(
                    "Damage",
                    "42",
                    HudLootCompareArrow::Better,
                ),
                crate::hud_movie::HudGroundLootStatRow::new(
                    "Reload Speed",
                    "3.1",
                    HudLootCompareArrow::Worse,
                ),
            ],
            element_label: Some("Incendiary".to_string()),
            action_prompt: Some("[E] Pick Up".to_string()),
        };
        let snap = WindowedUiLayer::ground_loot_card_snapshot_from_view(&view);
        assert_eq!(snap.title, "Synth Blaster");
        assert_eq!(snap.rarity_tier, 4);
        assert_eq!(snap.required_level, 8);
        assert_eq!(snap.cash_value, 420);
        assert_eq!(snap.stat_rows.len(), 2);
        assert_eq!(snap.stat_rows[0].compare_delta, 1);
        assert_eq!(snap.stat_rows[1].compare_delta, -1);
        assert_eq!(snap.element_label.as_deref(), Some("Incendiary"));
        assert_eq!(snap.primary_prompt, "[E] Pick Up");
    }

    #[test]
    fn hud_3d_wrap_toggle_switches_effective_hud_warp_between_curved_and_identity() {
        let mut layer = WindowedUiLayer::new();
        assert!(layer.hud_3d_wrap());
        assert_eq!(layer.effective_hud_warp(), WindowedUiLayer::gameplay_hud_warp());

        layer.set_hud_3d_wrap(false);
        assert!(!layer.hud_3d_wrap());
        assert_eq!(layer.effective_hud_warp(), Hud3dWarp::identity());

        layer.set_hud_3d_wrap(true);
        assert!(layer.hud_3d_wrap());
        assert_eq!(layer.effective_hud_warp(), WindowedUiLayer::gameplay_hud_warp());
    }
}
