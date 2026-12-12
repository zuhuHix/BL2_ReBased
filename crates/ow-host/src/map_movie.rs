//! Owner: lane SM3-NATIVE-STATUS-TABS (`lane/sm3-native-map-missions-and-challenges-tabs`).
//! Native Borderlands 2 Scaleform `UI_StatusMenu.StatusMenu` `"map"` frame driver for
//! `ow-host --play` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::tactical_map::TacticalMapBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room Rust port built from:
//! - `tools/hud_overlay/map.js` (`UU_PER_MOVIE_UNIT = 128`, `MIN_SCALE = 135`, `MAX_SCALE = 395`,
//!   `ZOOM_FACTOR = 1.2`, `PAN_INCREMENT = 0.05`, `PAN_ZOOM_FACTOR = 0.25`, `moviePoint`,
//!   `clampPan`, `setMapMovie`, `setMapScale`, `addLandmark`, `updateLandmark`, `removeLandmark`,
//!   `toggleFogOfWarBlob`, `toggleLegend`, and `header.nav1..nav5` / `header.pcCloseButton` hits)
//! - `docs/verification/MAP_SCREEN.md` (`StatusMenuMapGFxObject` clip paths and landmark frames)
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - **Verified in live `Borderlands2.exe`** (`bl-sdk`, Maya Level 8 `Save0008.sav` in `Sanctuary_P`, 2026-12-11 / 2026-12-12 `tabs_live.json` & `07_real_status_map.png`):
//!   - `StatusMenuMapGFxObject` defaults: `MinScale = 135.0`, `MaxScale = 395.0`, `PanIncrement = 0.05`,
//!     `PanZoomFactor = 0.25`, `ZoomSpeedFactor = 0.05`, `MapYawOffset = 0`.
//!   - Sanctuary `mapPlaceholder` projection (`movie_x = (y - cy)/128`, `movie_y = -(x - cx)/128`, centred on
//!     Maya at scale `135.0`) matched live `MapPlaceholderClip = (-138.95, +117.90)` within `0.05 px`
//!     (confirming `docs/verification/HUD_MINIMAP.md` on the StatusMenu Map tab as well).
//!   - `map.header.mapName.text = "Sanctuary"` (Title Case in `Compacta Bd BT` / `$WillowCompact`),
//!     `map._xscale = 100.0, map._yscale = 100.0`, `map._yrotation ~ 5.75 deg`, `map.crosshairs` hidden
//!     so the bright yellow directional player arrow renders unobstructed above map landmarks, and
//!     footer `tooltips.tooltips.htmlText` uses `COLOR="#A4E8F3"` at `SIZE="15"` (`FACE="$WillowBody"`,
//!     `LEADING="-2"`).
//! - **Remaining `UNVERIFIED`**: player arrow rotation sign/offset, per-step zoom (`1.2x`),
//!   `mapRect` pan clamping, fog-blob toggle value, landmark icon frame mapping, fallback 3D tilt (`7.24 deg`),
//!   and stage centering offsets remain **UNVERIFIED** host choices.
//! - Per `AGENTS.md` rule 1, no game-derived map geometry, coordinates, or strings are embedded
//!   in this module; all map SWFs, landmarks, and fog blob names come at runtime from the player's
//!   installed Borderlands 2 packages via `ow_assets::tactical_map`.

use std::collections::{BTreeMap, BTreeSet};

use ow_assets::tactical_map::{MapLandmark, TacticalMapBundle};
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::{
    MapTabView, StatusMenuTab, StatusMenuTabState, point_in_rect,
};
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification records cited by this module.
pub const MAP_MOVIE_RECORD: &str =
    "tools/hud_overlay/map.js; docs/verification/MAP_SCREEN.md; docs/verification/HUD_MINIMAP.md";

/// Maximum pre-warm frames stepped at 30 fps while booting `StatusMenu.swf` into `"map"` and
/// loading the per-level tactical map SWF (`UNVERIFIED` host bound).
pub const MAP_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or map state changes before returning to 0-render
/// idle caching (`UNVERIFIED` host choice).
pub const MAP_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees when a synthetic mock omits `map._yrotation` (`UNVERIFIED`).
pub const DEFAULT_MAP_Y_ROTATION_DEG: f64 = 7.24;

/// Unreal units per tactical map movie unit (`docs/verification/HUD_MINIMAP.md`).
pub const UU_PER_MOVIE_UNIT: f64 = 128.0;

/// Minimum / default Sanctuary tactical map scale percent (`placeholder_xs = 135.0,
/// placeholder_ys = 135.0` confirmed live on `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 6,
/// 2026-12-11).
pub const MAP_MIN_SCALE: f64 = 135.0;

/// Maximum map movie scale percent (`StatusMenuMapGFxObject.MaxScale`; `UNVERIFIED`).
pub const MAP_MAX_SCALE: f64 = 395.0;

/// Per-step zoom multiplier (`tools/hud_overlay/map.js`; `UNVERIFIED`).
pub const MAP_ZOOM_FACTOR: f64 = 1.2;

/// Base pan step as a fraction of the map movie's current size (`StatusMenuMapGFxObject.PanIncrement`; `UNVERIFIED`).
pub const MAP_PAN_INCREMENT: f64 = 0.05;

/// Pan zoom-scaling blend factor (`StatusMenuMapGFxObject.PanZoomFactor`; `UNVERIFIED`).
pub const MAP_PAN_ZOOM_FACTOR: f64 = 0.25;

/// Stage centering offsets and live `100%` Map clip scale (`_xscale = 100.0, _yscale = 100.0`
/// confirmed in live `Borderlands2.exe` `tabs_live.json` & `07_real_status_map.png`, 2026-12-12)
/// moving BL2's authored `990x665` StatusMenu Map frame cleanly into `1280x720` with the top
/// `header` nav bar and bottom `tooltips` bar 100% unobstructed (`STAGE_CENTER_DX` / `*_DY` remain
/// `UNVERIFIED` host placement).
const STAGE_CENTER_DX: f64 = 145.0;
const HEADER_CENTER_DY: f64 = -4.0;
const MAP_CENTER_DY: f64 = 24.0;
pub const MAP_STAGE_SCALE_PCT: f64 = 100.0;
const TOOLTIPS_CENTER_DY: f64 = 52.0;

/// Resolves a Scaleform `"/ package/<Pkg>/<Movie>"` URL into a relative path from
/// `UI_StatusMenu/StatusMenu.swf` inside Ruffle's staged virtual asset directory.
pub fn resolve_map_movie_url(raw_url: &str) -> String {
    if let Ok(key) = crate::ui::resolve_virtual_asset_path("UI_StatusMenu/StatusMenu.swf", raw_url) {
        return crate::ui::VirtualAssetTable::relative_url_from("UI_StatusMenu/StatusMenu.swf", &key);
    }
    raw_url.to_string()
}

/// Live PC tooltip hint string observed on `Borderlands2.exe` `StatusMenuExGFxMovie` `"map"`
/// frame (2026-12-11), replacing unresolved `$<StringAliasMap:map_bar>`.
pub const MAP_FALLBACK_TOOLTIP_HINT: &str =
    "[Enter] Waypoint   [+/-] Zoom   [Q] Legend   [Escape] Close";

/// Default tooltip text colour when the movie's tooltips field has no readable `COLOR`
/// (confirmed `#A4E8F3` at `SIZE="15"`, `LEADING="-2"` in live `Borderlands2.exe`
/// `StatusMenuExGFxMovie`, 2026-12-11).
const MAP_TOOLTIP_DEFAULT_HEX: &str = "#A4E8F3";
const MAP_TOOLTIP_LEADING: i32 = -2;

// ------------------------------------------------------------------------------------------------ pure projection & clamping helpers

/// Projects world XY `(x, y)` relative to the tactical map volume `centre` into unscaled map
/// movie units (`movie_x = (y - cy) / 128`, `movie_y = -(x - cx) / 128`). Non-finite inputs
/// sanitize cleanly to `0.0`.
pub fn movie_point(x: f64, y: f64, centre: [f64; 2]) -> [f64; 2] {
    let sx = if x.is_finite() { x } else { 0.0 };
    let sy = if y.is_finite() { y } else { 0.0 };
    let cx = if centre[0].is_finite() { centre[0] } else { 0.0 };
    let cy = if centre[1].is_finite() { centre[1] } else { 0.0 };
    [(sy - cy) / UU_PER_MOVIE_UNIT, -(sx - cx) / UU_PER_MOVIE_UNIT]
}

/// Clamps map scale percentage into `[MAP_MIN_SCALE, MAP_MAX_SCALE]` (non-finite -> `MAP_MIN_SCALE`).
pub fn clamp_map_scale(scale: f64) -> f64 {
    if !scale.is_finite() {
        MAP_MIN_SCALE
    } else {
        scale.clamp(MAP_MIN_SCALE, MAP_MAX_SCALE)
    }
}

/// Computes one pan step as a fraction of the map's current pixel size
/// (`PAN_INCREMENT * (1 + (scale / MIN_SCALE - 1) * PAN_ZOOM_FACTOR)`; `UNVERIFIED`).
pub fn pan_fraction(scale_percent: f64) -> f64 {
    let s = clamp_map_scale(scale_percent);
    MAP_PAN_INCREMENT * (1.0 + (s / MAP_MIN_SCALE - 1.0) * MAP_PAN_ZOOM_FACTOR)
}

/// Clamps `pan` (in map-clip pixel offsets) so the map point under `map.crosshairs` stays inside
/// the map movie's own unscaled `rect` at `scale_percent` (`tools/hud_overlay/map.js::clampPan`;
/// `UNVERIFIED`). Non-finite inputs sanitize safely.
pub fn clamp_pan(
    pan: [f64; 2],
    player_movie: [f64; 2],
    rect: Option<ClipBounds>,
    scale_percent: f64,
) -> [f64; 2] {
    let px = if pan[0].is_finite() { pan[0] } else { 0.0 };
    let py = if pan[1].is_finite() { pan[1] } else { 0.0 };
    let Some(r) = rect else {
        return [px, py];
    };
    if !(r.x_min.is_finite()
        && r.x_max.is_finite()
        && r.y_min.is_finite()
        && r.y_max.is_finite()
        && r.x_max > r.x_min
        && r.y_max > r.y_min)
    {
        return [px, py];
    }
    let pmx = if player_movie[0].is_finite() { player_movie[0] } else { 0.0 };
    let pmy = if player_movie[1].is_finite() { player_movie[1] } else { 0.0 };
    let s = clamp_map_scale(scale_percent) / 100.0;
    let lo_x = (pmx - r.x_max) * s;
    let hi_x = (pmx - r.x_min) * s;
    let lo_y = (pmy - r.y_max) * s;
    let hi_y = (pmy - r.y_min) * s;
    [px.clamp(lo_x, hi_x), py.clamp(lo_y, hi_y)]
}

/// Maps a lowercase minimap/map landmark kind string to its `StatusMenuMap` landmark sprite frame
/// (`tools/hud_overlay/map.js::LANDMARK_FRAMES`; `UNVERIFIED`).
pub fn landmark_frame_for_kind(kind: &str) -> Option<&'static str> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "shop" => Some("shop"),
        "health" => Some("health"),
        "fasttravel" => Some("rstation"),
        "customize" => Some("customization"),
        "leveltravel" => Some("transition"),
        "eligible" => Some("missionNew"),
        "turnin" => Some("missionComplete"),
        "objective" => Some("objective"),
        _ => None,
    }
}

/// Replaces unresolved `$<StringAliasMap:map_bar>` and `FACE="WillowBody"` inside the movie's
/// `tooltips.tooltips.htmlText` with escaped `$WillowBody` PC hint text (`#A4E8F3`, `SIZE="15"`,
/// `LEADING="-2"` confirmed live on `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 6, 2026-12-11).
pub fn format_map_tooltip_html(existing_html: &str, hint_text: &str) -> String {
    let escaped = escape_flash_html(hint_text);
    if existing_html.contains("StringAliasMap:map_bar") {
        let mut out = existing_html
            .replace("FACE=\"WillowBody\"", "FACE=\"$WillowBody\"")
            .replace("face=\"WillowBody\"", "face=\"$WillowBody\"")
            .replace("FACE='WillowBody'", "FACE='$WillowBody'");
        out = out
            .replace("$&lt;StringAliasMap:map_bar&gt;", &escaped)
            .replace("$<StringAliasMap:map_bar>", &escaped);
        if !out.to_ascii_uppercase().contains("LEADING=") {
            out = format!("<textformat leading=\"{MAP_TOOLTIP_LEADING}\">{out}</textformat>");
        }
        return out;
    }
    format!(
        "<textformat leading=\"{MAP_TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"{MAP_TOOLTIP_DEFAULT_HEX}\">{escaped}</font></p></textformat>"
    )
}

// ------------------------------------------------------------------------------------------------ public metadata & hit types

/// Lightweight tactical map metadata extracted from [`TacticalMapBundle`] (without cloning SWF bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct MapMovieMetadata {
    pub display_name: String,
    pub movie_url: String,
    pub centre: [f32; 2],
    pub fog_blobs: Vec<String>,
    pub landmarks: Vec<MapLandmark>,
}

impl Default for MapMovieMetadata {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            movie_url: String::new(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        }
    }
}

impl MapMovieMetadata {
    /// Extracts lightweight display name, movie URL, bounds centre, fog blobs, and landmarks from `bundle`.
    pub fn from_bundle(bundle: &TacticalMapBundle) -> Self {
        Self {
            display_name: bundle.display_name.clone(),
            movie_url: bundle.movie_url.clone(),
            centre: bundle.centre,
            fog_blobs: bundle.fog_blobs.clone(),
            landmarks: bundle.landmarks.clone(),
        }
    }
}

/// Interactive hit-test targets sampled via `getBounds(_root)` on the native `"map"` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapHitTarget {
    /// Top-bar ECHO navigation tab (`header.nav1..nav5`).
    NavTab(StatusMenuTab),
    /// Header close button (`header.pcCloseButton`).
    CloseButton,
}

/// One projected `1280x720` stage-space hitbox sampled from the live `StatusMenu` `"map"` frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapHitRect {
    pub target: MapHitTarget,
    pub screen_rect: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MapSyncKey {
    player_x_tenths: i64,
    player_y_tenths: i64,
    yaw_halves: i32,
    scale_tenths: i32,
    pan_steps: [i32; 2],
    legend_visible: bool,
    extra_landmarks_hash: u64,
    name_hash: u64,
}

fn fnv1a_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hash_extra_landmarks(view: &MapTabView) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for lm in &view.landmarks {
        mix(&mut h, lm.kind.as_bytes());
        mix(&mut h, &[0xff]);
        for c in lm.position {
            let q = if c.is_finite() { (c * 10.0).round() as i64 } else { 0 };
            mix(&mut h, &q.to_le_bytes());
        }
    }
    h
}

fn quantize_tenths(v: f32) -> i64 {
    if v.is_finite() {
        (f64::from(v) * 10.0).round() as i64
    } else {
        0
    }
}

// ------------------------------------------------------------------------------------------------ Bl2MapDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_StatusMenu.StatusMenu`
/// `"map"` frame running inside [`RuffleMoviePlayer`].
pub struct Bl2MapDriver {
    movie: MovieHandle,
    meta: MapMovieMetadata,
    booted: bool,
    entered_map: bool,
    movie_requested: bool,
    map_loaded: bool,
    boot_ticks: u32,
    tilt: Menu3dTilt,
    view_centre: [f64; 2],
    map_rect: Option<ClipBounds>,
    view_scale: f64,
    view_pan: [f64; 2],
    last_pan_steps: [i32; 2],
    displayed_legend: bool,
    displayed_name: Option<String>,
    placed_landmarks: BTreeMap<String, String>,
    hovered_nav_tab: Option<usize>,
    hit_rects: Vec<MapHitRect>,
    last_sync_key: Option<MapSyncKey>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2MapDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`] and
    /// extracted [`TacticalMapBundle`] metadata.
    pub fn new(movie: MovieHandle, bundle: &TacticalMapBundle) -> Self {
        Self::from_metadata(movie, MapMovieMetadata::from_bundle(bundle))
    }

    /// Creates a new driver from explicit [`MapMovieMetadata`] (useful for synthetic tests).
    pub fn from_metadata(movie: MovieHandle, meta: MapMovieMetadata) -> Self {
        Self {
            movie,
            meta,
            booted: false,
            entered_map: false,
            movie_requested: false,
            map_loaded: false,
            boot_ticks: 0,
            tilt: Menu3dTilt::from_movie_pose(DEFAULT_MAP_Y_ROTATION_DEG, 640.0, 360.0),
            view_centre: [0.0, 0.0],
            map_rect: None,
            view_scale: MAP_MIN_SCALE,
            view_pan: [0.0, 0.0],
            last_pan_steps: [0, 0],
            displayed_legend: false,
            displayed_name: None,
            placed_landmarks: BTreeMap::new(),
            hovered_nav_tab: None,
            hit_rects: Vec::new(),
            last_sync_key: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Map driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_root.gotoAndStop("map")` and the per-level tactical map SWF have initialized.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Current stage-space 3D ECHO perspective tilt (`map._yrotation`, `_x`, `_y`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Measured unscaled map rectangle in map-movie units (when available from the loaded SWF).
    pub const fn map_rect(&self) -> Option<ClipBounds> {
        self.map_rect
    }

    /// Current map zoom scale percent (`135.0..=395.0`).
    pub const fn view_scale(&self) -> f64 {
        self.view_scale
    }

    /// Current map pan offset `[dx, dy]` in map-clip pixels.
    pub const fn view_pan(&self) -> [f64; 2] {
        self.view_pan
    }

    /// Number of landmark clips currently placed in `map.landmarkContainer` (including Maya's arrow).
    pub fn placed_landmark_count(&self) -> usize {
        self.placed_landmarks.len()
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or while settle frames remain before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Forces at least `frames` additional settle renders (e.g. after header hover change).
    pub fn bump_settle_frames(&mut self, frames: u8) {
        self.settle_frames_remaining = self.settle_frames_remaining.max(frames);
    }

    /// Currently projected `1280x720` stage-space hit targets sampled from `getBounds(_root)`.
    pub fn hit_rects(&self) -> &[MapHitRect] {
        &self.hit_rects
    }

    /// Currently hovered header navigation tab index (`0..5`), if any.
    pub const fn hovered_nav_tab(&self) -> Option<usize> {
        self.hovered_nav_tab
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against live projected `getBounds`
    /// targets (`header.nav1..nav5` and `header.pcCloseButton`).
    pub fn hit_test(&self, stage_x: f32, stage_y: f32) -> Option<MapHitTarget> {
        if !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        for hit in self.hit_rects.iter().rev() {
            if point_in_rect(stage_x, stage_y, hit.screen_rect) {
                return Some(hit.target);
            }
        }
        None
    }

    /// Drives header tab hover frames (`header.nav1..nav5`, skipping `Map` = `nav2` which stays
    /// `"selected"`). Returns `true` if hover state changed.
    pub fn set_hovered_nav_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab_index: Option<usize>,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            return Ok(false);
        }
        let next = tab_index.filter(|&i| i < 5 && i != StatusMenuTab::Map.index());
        if self.hovered_nav_tab == next {
            return Ok(false);
        }
        if let Some(prev) = self.hovered_nav_tab.take() {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", prev + 1)), "up");
        }
        if let Some(idx) = next {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", idx + 1)), "over");
            self.hovered_nav_tab = Some(idx);
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(true)
    }

    /// Directly invokes `map.toggleLegend()` on the booted movie (kept in sync with `StatusMenuTabState`).
    pub fn toggle_legend(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if !self.booted {
            return Ok(self.displayed_legend);
        }
        let _ = self.invoke_raw(player, "map.toggleLegend", &[]);
        self.displayed_legend = !self.displayed_legend;
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(self.displayed_legend)
    }

    /// Advances the `StatusMenu` movie by `delta_seconds`, completes boot if needed, and diff-pushes
    /// `tabs`. Returns `Ok(true)` once booted and synced.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync_after_advance(player, tabs)
    }

    /// Completes boot if needed and diff-pushes `tabs` after the caller has already advanced the
    /// movie once (used by [`crate::play::ui_layer::WindowedUiLayer`]).
    ///
    /// When already booted, settled (`settle_frames_remaining == 0`), and the quantized map state
    /// key is unchanged, issues **0 AVM1 calls**.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }

        let map_view = tabs.map();
        let display_name = self.effective_display_name(map_view);
        let sync_key = MapSyncKey {
            player_x_tenths: quantize_tenths(map_view.player_position[0]),
            player_y_tenths: quantize_tenths(map_view.player_position[1]),
            yaw_halves: if map_view.compass_heading_deg.is_finite() {
                (f64::from(map_view.compass_heading_deg) * 2.0).round() as i32
            } else {
                0
            },
            scale_tenths: (clamp_map_scale(f64::from(map_view.zoom_percent)) * 10.0).round() as i32,
            pan_steps: tabs.map_pan_steps(),
            legend_visible: tabs.map_legend_visible(),
            extra_landmarks_hash: hash_extra_landmarks(map_view),
            name_hash: fnv1a_str(&display_name),
        };

        let state_changed = self.last_sync_key != Some(sync_key);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(true);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if state_changed {
            self.sync_state_inner(player, tabs, &display_name)?;
            self.last_sync_key = Some(sync_key);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
            return Ok(true);
        }

        if frame_advanced {
            self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
            if self.settle_frames_remaining == 0 {
                self.update_3d_tilt(player)?;
                self.refresh_hit_targets(player)?;
            }
        }
        Ok(true)
    }

    /// Runs the bounded boot sequence for `UI_StatusMenu.StatusMenu` `"map"` frame (enforcing
    /// [`MAP_PREWARM_FRAMES`] so broken movies fail cleanly instead of retrying forever):
    /// 1. Waits until `_framesloaded >= _totalframes > 0`.
    /// 2. Calls `_root.gotoAndStop("map")` and waits until `map.mapPlaceholder._name` is defined.
    /// 3. Hides `ring`, highlights `header.nav2`, reads 3D tilt and `map.crosshairs` centre, sets
    ///    header map title and `$WillowBody` tooltips bar.
    /// 4. Calls `map.setMapMovie(movie_url)` and waits until `map.mapPlaceholder` finishes loading,
    ///    reads unscaled `mapRect` at `setMapScale(100.0)`, toggles fog blobs, sets initial scale
    ///    `135.0`, and samples live `getBounds(_root)` hit targets.
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        self.boot_ticks = self.boot_ticks.saturating_add(1);

        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu map movie did not finish loading frames within boot budget".to_string(),
            ));
        }

        if !self.entered_map {
            // Enable `header.icon4` (Missions diamond) before entering `"map"` so `header` Frame 2
            // (`"map"`) keeps Missions enabled instead of dimming it to `"gray"`.
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "map")?;
            self.entered_map = true;
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
        }

        let placeholder_name = self.get_string_opt(player, "map.mapPlaceholder._name")?;
        if placeholder_name.is_none() {
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu map frame did not initialize map.mapPlaceholder within boot budget"
                    .to_string(),
            ));
        }

        if !self.movie_requested {
            self.setup_map_chrome(player)?;
            if !self.meta.movie_url.is_empty() {
                let movie_arg = resolve_map_movie_url(&self.meta.movie_url);
                self.invoke_raw(
                    player,
                    "map.setMapMovie",
                    &[AsValue::String(movie_arg)],
                )?;
                self.movie_requested = true;
                // Step at least one frame so Ruffle's MovieClipLoader finishes loading the virtual SWF.
                if self.boot_ticks < MAP_PREWARM_FRAMES {
                    return Ok(false);
                }
            } else {
                self.movie_requested = true;
                self.map_loaded = true;
            }
        }

        if !self.map_loaded {
            let bounds_ok = self
                .read_bounds_root(player, "map.mapPlaceholder")?
                .is_some_and(|b| b.width() > 1.0 && b.height() > 1.0);
            let width_ok = self.get_number(player, "map.mapPlaceholder._width")? > 1.0;
            if !(bounds_ok || width_ok) {
                if self.boot_ticks < MAP_PREWARM_FRAMES {
                    return Ok(false);
                }
                return Err(MovieError::Backend(
                    "StatusMenu tactical map movie did not load into map.mapPlaceholder within boot budget"
                        .to_string(),
                ));
            }

            // Measure `mapRect` in mapPlaceholder's own unscaled coordinates at 100% scale.
            self.invoke_raw(player, "map.setMapScale", &[AsValue::Number(100.0)])?;
            if let Some(rect) = self.read_bounds_in(player, "map.mapPlaceholder", "map.mapPlaceholder")?
                && rect.x_min.is_finite()
                && rect.x_max.is_finite()
                && rect.y_min.is_finite()
                && rect.y_max.is_finite()
                && rect.x_max > rect.x_min
                && rect.y_max > rect.y_min
            {
                self.map_rect = Some(rect);
            }

            // Toggle all extracted fog-of-war blobs (`UNVERIFIED` host choice matching `map.js:164`).
            let blobs: Vec<String> = self.meta.fog_blobs.clone();
            for blob in blobs {
                let _ = self.invoke_raw(
                    player,
                    "map.toggleFogOfWarBlob",
                    &[AsValue::String(blob), AsValue::Bool(false)],
                );
            }

            self.view_scale = MAP_MIN_SCALE;
            self.invoke_raw(player, "map.setMapScale", &[AsValue::Number(self.view_scale)])?;
            self.map_loaded = true;
        }

        // Re-read 3D tilt after settle, snap child intro tweens, and sample live header hitboxes.
        self.finish_map_tweens(player);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player)?;
        self.settle_frames_remaining = MAP_SETTLE_FRAMES;
        self.booted = true;
        Ok(true)
    }

    // -------------------------------------------------------------------------------------------- layout & state sync

    fn finish_map_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "map",
            "map.header",
            "map.infoPanel",
            "map.playersDisplay",
            "map.mapPlaceholder",
            "map.crosshairs",
            "map.bkgd",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
    }

    fn setup_map_chrome(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.set_bool(player, "ring._visible", false)?;
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let _ = self.goto_and_stop_label(player, Some("header"), "map");

        for candidate in StatusMenuTab::ALL {
            let frame = if candidate == StatusMenuTab::Map {
                "selected"
            } else {
                "up"
            };
            let clip = format!("header.{}", candidate.nav_clip_name());
            let _ = self.goto_and_stop_label(player, Some(&clip), frame);
        }
        let _ = self.set_string(player, "activeTab", StatusMenuTab::Map.frame_label());

        // Center BL2's `990x665` stage inside `1280x720` when running on a real movie with header bounds,
        // keeping `header` unobstructed above the map border and `tooltips` cleanly below it at 100% scale.
        if self.read_bounds_root(player, "header")?.is_some() {
            for (clip, dy) in [
                ("header", HEADER_CENTER_DY),
                ("map", MAP_CENTER_DY),
                ("tooltips", TOOLTIPS_CENTER_DY),
            ] {
                let x = self.get_number(player, &format!("{clip}._x"))?;
                let y = self.get_number(player, &format!("{clip}._y"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{clip}._x"), x + STAGE_CENTER_DX)?;
                }
                if y.is_finite() {
                    self.set_number(player, &format!("{clip}._y"), y + dy)?;
                }
            }
            self.set_number(player, "map._xscale", MAP_STAGE_SCALE_PCT)?;
            self.set_number(player, "map._yscale", MAP_STAGE_SCALE_PCT)?;
        }

        self.finish_map_tweens(player);
        self.update_3d_tilt(player)?;

        let cx = self.get_number(player, "map.crosshairs._x")?;
        let cy = self.get_number(player, "map.crosshairs._y")?;
        self.view_centre = [
            if cx.is_finite() { cx } else { 0.0 },
            if cy.is_finite() { cy } else { 0.0 },
        ];
        // Hide `map.crosshairs` (placed at depth 54 above `landmarkContainer` at depth 13 in
        // `StatusMenu.swf` `Sprite 507`) so its opaque black hexagon never covers Maya's yellow
        // directional player arrow (`07_real_status_map.png`, 2026-12-12).
        let _ = self.set_bool(player, "map.crosshairs._visible", false);

        // Replace unresolved `$<StringAliasMap:map_bar>` and embedded `WillowBody` with `$WillowBody`.
        let existing_tip = self
            .get_string_opt(player, "tooltips.tooltips.htmlText")?
            .unwrap_or_default();
        let tip_html = format_map_tooltip_html(&existing_tip, MAP_FALLBACK_TOOLTIP_HINT);
        self.set_bool(player, "tooltips.tooltips.html", true)?;
        self.set_string(player, "tooltips.tooltips.htmlText", &tip_html)?;

        // Sync Title-Case header map name (`Sanctuary`, matching `tabs_live.json` & `07_real_status_map.png`).
        if !self.meta.display_name.is_empty() {
            let title = self.meta.display_name.trim().to_string();
            self.set_map_header_name(player, &title)?;
            self.displayed_name = Some(title);
        }
        Ok(())
    }

    fn set_map_header_name(
        &mut self,
        player: &mut RuffleMoviePlayer,
        display_name: &str,
    ) -> Result<(), MovieError> {
        // `map.header.mapName` (`EditText 499`) is authored in `Compacta Bd BT` (`$WillowCompact`,
        // `size="32"`, `color="#a4e8f3"`) with Title Case (`"Sanctuary"` confirmed in `tabs_live.json`
        // & `07_real_status_map.png`, 2026-12-12).
        self.set_string(player, "map.header.mapName.text", display_name)?;
        self.set_bool(player, "map.header.mapName.html", true)?;
        self.set_string(
            player,
            "map.header.mapName.htmlText",
            &format!(
                "<font face=\"$WillowCompact\" size=\"32\" color=\"{MAP_TOOLTIP_DEFAULT_HEX}\">{}</font>",
                escape_flash_html(display_name)
            ),
        )
    }

    fn effective_display_name(&self, view: &MapTabView) -> String {
        let raw = if !self.meta.display_name.is_empty() {
            self.meta.display_name.as_str()
        } else {
            view.map_name.as_str()
        };
        raw.trim().to_string()
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = self.get_number(player, "map._yrotation")?;
        let ox = self.get_number(player, "map._x")?;
        let oy = self.get_number(player, "map._y")?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_MAP_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() { ox } else { 640.0 };
        let y = if oy.is_finite() { oy } else { 360.0 };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
        display_name: &str,
    ) -> Result<(), MovieError> {
        let map_view = tabs.map();

        if !display_name.is_empty() && self.displayed_name.as_deref() != Some(display_name) {
            self.set_map_header_name(player, display_name)?;
            self.displayed_name = Some(display_name.to_string());
        }

        // 1. Scale change (keeping point under crosshairs fixed, matching `map.js:132-136`).
        let target_scale = clamp_map_scale(f64::from(map_view.zoom_percent));
        if (target_scale - self.view_scale).abs() > 1.0e-4 {
            let k = target_scale / self.view_scale.max(1.0);
            self.view_scale = target_scale;
            if k.is_finite() {
                self.view_pan[0] *= k;
                self.view_pan[1] *= k;
            }
        }

        // 2. Incremental arrow-key pan steps (`dx > 0` = right -> map shifts left `-1`,
        //    `dy > 0` = down -> map shifts up `-1`, matching `map.js:144-148`).
        let cur_pan_steps = tabs.map_pan_steps();
        let dstep_x = cur_pan_steps[0].saturating_sub(self.last_pan_steps[0]);
        let dstep_y = cur_pan_steps[1].saturating_sub(self.last_pan_steps[1]);
        if dstep_x != 0 || dstep_y != 0 {
            let raw_w = self.get_number(player, "map.mapPlaceholder._width")?;
            let raw_h = self.get_number(player, "map.mapPlaceholder._height")?;
            let width = if raw_w.is_finite() && raw_w > 1.0 {
                raw_w
            } else {
                self.map_rect
                    .map_or(400.0, |r| r.width() * (self.view_scale / 100.0))
            };
            let height = if raw_h.is_finite() && raw_h > 1.0 {
                raw_h
            } else {
                self.map_rect
                    .map_or(400.0, |r| r.height() * (self.view_scale / 100.0))
            };
            let f = pan_fraction(self.view_scale);
            self.view_pan[0] -= f64::from(dstep_x) * width * f;
            self.view_pan[1] -= f64::from(dstep_y) * height * f;
            self.last_pan_steps = cur_pan_steps;
        }

        // 3. Project Maya's position, clamp pan to `mapRect`, and position `map.mapPlaceholder`.
        let centre = [f64::from(self.meta.centre[0]), f64::from(self.meta.centre[1])];
        let player_x = f64::from(map_view.player_position[0]);
        let player_y = f64::from(map_view.player_position[1]);
        let player_mv = movie_point(player_x, player_y, centre);
        self.view_pan = clamp_pan(self.view_pan, player_mv, self.map_rect, self.view_scale);

        let scale_factor = self.view_scale / 100.0;
        let map_x = self.view_centre[0] - player_mv[0] * scale_factor + self.view_pan[0];
        let map_y = self.view_centre[1] - player_mv[1] * scale_factor + self.view_pan[1];

        self.invoke_raw(player, "map.setMapScale", &[AsValue::Number(self.view_scale)])?;
        if map_x.is_finite() {
            self.set_number(player, "map.mapPlaceholder._x", map_x)?;
        }
        if map_y.is_finite() {
            self.set_number(player, "map.mapPlaceholder._y", map_y)?;
        }

        // 4. Place/update bundle landmarks + extra live `MapTabView` landmarks, then Maya's yellow
        //    directional player arrow LAST so `getNextHighestDepth()` keeps it cleanly above every
        //    vending / objective icon inside `map.landmarkContainer` (`07_real_status_map.png`).
        let _ = self.set_bool(player, "map.crosshairs._visible", false);
        let lc_x = self.get_number(player, "map.landmarkContainer._x")?;
        let lc_y = self.get_number(player, "map.landmarkContainer._y")?;
        let offset_x = if lc_x.is_finite() { lc_x } else { 0.0 };
        let offset_y = if lc_y.is_finite() { lc_y } else { 0.0 };

        let mut seen = BTreeSet::new();
        let mut inserted_non_player = false;

        // Static extracted landmarks from `TacticalMapBundle`
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let static_marks: Vec<(String, &'static str, [f32; 3])> = self
            .meta
            .landmarks
            .iter()
            .map(|lm| {
                let kind_str = lm.kind.as_str();
                let idx = counts.entry(kind_str).or_insert(0);
                let key = format!("{kind_str}{idx}");
                *idx += 1;
                (key, lm.kind.landmark_frame(), lm.location)
            })
            .collect();
        for (key, frame, loc) in static_marks {
            let [u, v] = movie_point(f64::from(loc[0]), f64::from(loc[1]), centre);
            let lx = map_x + u * scale_factor - offset_x;
            let ly = map_y + v * scale_factor - offset_y;
            inserted_non_player |=
                self.upsert_landmark(player, &key, "landmarks", lx, ly, 0.0, frame)?;
            seen.insert(key);
        }

        // Dynamic landmarks from `MapTabView` (e.g. quest objective / turn-in markers)
        let mut dyn_counts: BTreeMap<String, usize> = BTreeMap::new();
        for lm in &map_view.landmarks {
            let Some(frame) = landmark_frame_for_kind(&lm.kind) else {
                continue;
            };
            let kind_key = lm.kind.trim().to_ascii_lowercase();
            let idx = dyn_counts.entry(kind_key.clone()).or_insert(0);
            let key = format!("dyn_{kind_key}{idx}");
            *idx += 1;
            let [u, v] = movie_point(f64::from(lm.position[0]), f64::from(lm.position[1]), centre);
            let lx = map_x + u * scale_factor - offset_x;
            let ly = map_y + v * scale_factor - offset_y;
            inserted_non_player |=
                self.upsert_landmark(player, &key, "landmarks", lx, ly, 0.0, frame)?;
            seen.insert(key);
        }

        // Player arrow placed last so it renders on top of map icons and rotates with Maya's yaw.
        // If any new non-player landmark was inserted above, re-add the player arrow so it gets
        // `getNextHighestDepth()` above the newly added clips too.
        if inserted_non_player
            && let Some(prev_player) = self.placed_landmarks.remove("player")
        {
            let _ = self.invoke_raw(
                player,
                "map.removeLandmark",
                &[AsValue::String(prev_player)],
            );
        }
        let yaw_deg = if map_view.compass_heading_deg.is_finite() {
            f64::from(map_view.compass_heading_deg)
        } else {
            0.0
        };
        let p_screen_x = map_x + player_mv[0] * scale_factor - offset_x;
        let p_screen_y = map_y + player_mv[1] * scale_factor - offset_y;
        let _ = self.upsert_landmark(
            player,
            "player",
            "players",
            p_screen_x,
            p_screen_y,
            yaw_deg,
            "player",
        )?;
        seen.insert("player".to_string());

        // Remove stale landmark clips no longer present.
        let stale: Vec<(String, String)> = self
            .placed_landmarks
            .iter()
            .filter(|(k, _)| !seen.contains(*k))
            .map(|(k, clip)| (k.clone(), clip.clone()))
            .collect();
        for (key, clip) in stale {
            let _ = self.invoke_raw(player, "map.removeLandmark", &[AsValue::String(clip)]);
            self.placed_landmarks.remove(&key);
        }

        // 5. Legend visibility (`[Q]` -> `map.toggleLegend()`).
        let want_legend = tabs.map_legend_visible();
        if want_legend != self.displayed_legend {
            let _ = self.invoke_raw(player, "map.toggleLegend", &[]);
            self.displayed_legend = want_legend;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_landmark(
        &mut self,
        player: &mut RuffleMoviePlayer,
        key: &str,
        template: &str,
        x: f64,
        y: f64,
        rotation_deg: f64,
        frame: &str,
    ) -> Result<bool, MovieError> {
        let sx = if x.is_finite() { x } else { 0.0 };
        let sy = if y.is_finite() { y } else { 0.0 };
        let rot = if rotation_deg.is_finite() { rotation_deg } else { 0.0 };

        if let Some(existing_clip) = self.placed_landmarks.get(key).cloned() {
            let _ = self.invoke_raw(
                player,
                "map.updateLandmark",
                &[
                    AsValue::String(existing_clip),
                    AsValue::Number(sx),
                    AsValue::Number(sy),
                    AsValue::Number(rot),
                    AsValue::Number(100.0),
                    AsValue::String(frame.to_string()),
                    AsValue::String(String::new()),
                    AsValue::Bool(false),
                ],
            )?;
            Ok(false)
        } else {
            let ret = self.invoke_value(
                player,
                "map.addLandmark",
                &[
                    AsValue::String(template.to_string()),
                    AsValue::Number(sx),
                    AsValue::Number(sy),
                    AsValue::Number(rot),
                    AsValue::Number(100.0),
                    AsValue::String(frame.to_string()),
                    AsValue::String(String::new()),
                    AsValue::Bool(false),
                ],
            )?;
            let clip_name = match ret {
                AsValue::String(s) if !s.is_empty() => s,
                _ => format!("ow_{key}"),
            };
            // Ensure duplicated landmark/player clips are explicitly visible (`landmarkContainer`
            // Frame 1 hides the source `players` and `landmarks` templates).
            let _ = self.set_bool(player, &format!("map.landmarkContainer.{clip_name}._visible"), true);
            self.placed_landmarks.insert(key.to_string(), clip_name);
            Ok(true)
        }
    }

    // -------------------------------------------------------------------------------------------- getBounds hit-testing

    /// Samples live `getBounds(_root)` for `header.nav1..nav5` and `header.pcCloseButton`,
    /// projecting each through `self.tilt` into `1280x720` stage space.
    pub fn refresh_hit_targets(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.hit_rects.clear();
        for tab in StatusMenuTab::ALL {
            let path = format!("header.{}", tab.nav_clip_name());
            if let Some(b) = self.read_bounds_root(player, &path)? {
                self.hit_rects.push(MapHitRect {
                    target: MapHitTarget::NavTab(tab),
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }
        if let Some(b) = self.read_bounds_root(player, "header.pcCloseButton")? {
            self.hit_rects.push(MapHitRect {
                target: MapHitTarget::CloseButton,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn read_bounds_root(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, "_root")?;
        self.avm_calls_total += 1;
        Ok(b)
    }

    fn read_bounds_in(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        target_space: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, target_space)?;
        self.avm_calls_total += 1;
        Ok(b)
    }

    fn goto_and_stop_label(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        label: &str,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndStop"),
            None => "gotoAndStop".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::String(label.to_string())])
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<(), MovieError> {
        let _ = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn invoke_value(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        let v = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(v)
    }

    fn set_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::String(value.to_string()))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: bool,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Bool(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: f64,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Number(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn get_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<f64, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) => n,
            _ => f64::NAN,
        })
    }

    fn get_string_opt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<Option<String>, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::String(s) => Some(s),
            _ => None,
        })
    }
}

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::tactical_map::MapLandmarkKind;
    use ow_ui::movie::MovieDescriptor;

    /// Builds a synthetic 2-frame StatusMenu SWF with a `"map"` frame label and recording stubs on
    /// `_root.map` (`AGENTS.md` rule 9: synthetic fixtures only).
    fn build_synthetic_map_status_menu_swf() -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, FrameLabel, Header, Rectangle, SwfStr, Tag,
            Twips,
        };

        const OP_END: u8 = 0x00;
        const OP_STOP: u8 = 0x07;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;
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
        let init_child = |buf: &mut Vec<u8>, parent: &[&str], name: &str| {
            push_str(buf, "_root");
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
        let set_num = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let set_str = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: &str| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_str(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let define_setter_fn = |buf: &mut Vec<u8>,
                                parent: &[&str],
                                method_name: &str,
                                params: &[&str],
                                store_pairs: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst_field, param_name) in store_pairs {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst_field);
                push_str(&mut body, param_name);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut header_payload = Vec::new();
            header_payload.push(0);
            header_payload.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                header_payload.extend_from_slice(p.as_bytes());
                header_payload.push(0);
            }
            header_payload.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(header_payload.len() as u16).to_le_bytes());
            buf.extend_from_slice(&header_payload);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let frame1_asm = vec![OP_STOP, OP_END];
        let mut map_asm = Vec::new();
        init_child(&mut map_asm, &[], "ring");
        init_child(&mut map_asm, &[], "header");
        for nav in ["nav1", "nav2", "nav3", "nav4", "nav5", "pcCloseButton"] {
            init_child(&mut map_asm, &["header"], nav);
        }
        init_child(&mut map_asm, &[], "tooltips");
        init_child(&mut map_asm, &["tooltips"], "tooltips");
        set_str(
            &mut map_asm,
            &["tooltips", "tooltips"],
            "htmlText",
            "<FONT FACE=\"WillowBody\">$&lt;StringAliasMap:map_bar&gt;</FONT>",
        );
        init_child(&mut map_asm, &[], "map");
        set_num(&mut map_asm, &["map"], "_x", 640);
        set_num(&mut map_asm, &["map"], "_y", 360);
        init_child(&mut map_asm, &["map"], "header");
        init_child(&mut map_asm, &["map", "header"], "mapName");
        init_child(&mut map_asm, &["map"], "crosshairs");
        set_num(&mut map_asm, &["map", "crosshairs"], "_x", 100);
        set_num(&mut map_asm, &["map", "crosshairs"], "_y", 50);
        init_child(&mut map_asm, &["map"], "landmarkContainer");
        set_num(&mut map_asm, &["map", "landmarkContainer"], "_x", 0);
        set_num(&mut map_asm, &["map", "landmarkContainer"], "_y", 0);
        init_child(&mut map_asm, &["map"], "mapPlaceholder");
        set_str(&mut map_asm, &["map", "mapPlaceholder"], "_name", "mapPlaceholder");
        set_num(&mut map_asm, &["map", "mapPlaceholder"], "_width", 600);
        set_num(&mut map_asm, &["map", "mapPlaceholder"], "_height", 400);

        define_setter_fn(
            &mut map_asm,
            &["map"],
            "setMapMovie",
            &["url"],
            &[("rec_movie", "url")],
        );
        define_setter_fn(
            &mut map_asm,
            &["map"],
            "setMapScale",
            &["s"],
            &[("rec_scale", "s")],
        );
        define_setter_fn(
            &mut map_asm,
            &["map"],
            "toggleFogOfWarBlob",
            &["b", "en"],
            &[("rec_blob", "b")],
        );
        define_setter_fn(
            &mut map_asm,
            &["map"],
            "addLandmark",
            &["tpl", "x", "y", "r", "sc", "fr", "inf", "opt"],
            &[("rec_lm_frame", "fr"), ("rec_lm_x", "x")],
        );
        define_setter_fn(
            &mut map_asm,
            &["map"],
            "updateLandmark",
            &["clip", "x", "y", "r", "sc", "fr", "inf", "opt"],
            &[("rec_upd_frame", "fr"), ("rec_upd_x", "x")],
        );
        define_setter_fn(
            &mut map_asm,
            &["map"],
            "toggleLegend",
            &[],
            &[],
        );

        map_asm.push(OP_STOP);
        map_asm.push(OP_END);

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
            num_frames: 2,
        };
        let map_label = SwfStr::from_utf8_str("map");
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&frame1_asm),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: map_label,
                is_anchor: false,
            }),
            Tag::DoAction(&map_asm),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic map SWF must serialize");
        out
    }

    fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x00, 30]);
        body.extend_from_slice(&frame_count.to_le_bytes());
        if frame_count > 0 {
            body.extend_from_slice(&((1u16 << 6)).to_le_bytes());
        }
        body.extend_from_slice(&0u16.to_le_bytes());
        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn projection_scale_pan_clamping_and_tooltip_escaping_behave_deterministically() {
        // Projection: movie_x = (y - cy) / 128, movie_y = -(x - cx) / 128.
        let p = movie_point(256.0, 512.0, [128.0, 256.0]);
        assert!((p[0] - 2.0).abs() < 1e-9);
        assert!((p[1] + 1.0).abs() < 1e-9);

        // Non-finite coords sanitize cleanly.
        assert_eq!(movie_point(f64::NAN, f64::INFINITY, [0.0, 0.0]), [0.0, 0.0]);
        assert_eq!(clamp_map_scale(f64::NAN), MAP_MIN_SCALE);
        assert_eq!(clamp_map_scale(50.0), MAP_MIN_SCALE);
        assert_eq!(clamp_map_scale(999.0), MAP_MAX_SCALE);

        // Pan fraction at MIN_SCALE equals PAN_INCREMENT (0.05).
        assert!((pan_fraction(MAP_MIN_SCALE) - MAP_PAN_INCREMENT).abs() < 1e-9);
        assert!(pan_fraction(MAP_MAX_SCALE) > pan_fraction(MAP_MIN_SCALE));

        // Pan clamp keeps crosshairs inside `mapRect` at 200% scale.
        let rect = ClipBounds {
            x_min: -100.0,
            y_min: -80.0,
            x_max: 100.0,
            y_max: 80.0,
        };
        let clamped = clamp_pan([500.0, -500.0], [10.0, -5.0], Some(rect), 200.0);
        // hi_x = (10 - (-100)) * 2 = 220; lo_y = (-5 - 80) * 2 = -170.
        assert!((clamped[0] - 220.0).abs() < 1e-9);
        assert!((clamped[1] - (-170.0)).abs() < 1e-9);

        // Tooltip replacement upgrades `WillowBody` -> `$WillowBody` and escapes `<`/`>`/`&`.
        let replaced = format_map_tooltip_html(
            "<FONT FACE=\"WillowBody\">$&lt;StringAliasMap:map_bar&gt;</FONT>",
            "[+/-] Zoom & <Pan>",
        );
        assert!(replaced.contains("FACE=\"$WillowBody\""));
        assert!(replaced.contains("[+/-] Zoom &amp; &lt;Pan&gt;"));
        assert!(replaced.contains("leading=\"-2\""));
        assert!(!replaced.contains("StringAliasMap"));

        let fallback_tip = format_map_tooltip_html("", MAP_FALLBACK_TOOLTIP_HINT);
        assert!(fallback_tip.contains("[Enter] Waypoint   [+/-] Zoom   [Q] Legend   [Escape] Close"));
        assert!(fallback_tip.contains("#A4E8F3"));
        assert!(fallback_tip.contains("size=\"15\""));
        assert!(fallback_tip.contains("leading=\"-2\""));
    }

    #[test]
    fn synthetic_map_driver_boots_syncs_landmarks_pan_zoom_and_diff_skips() {
        let swf = build_synthetic_map_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic map SWF");

        let meta = MapMovieMetadata {
            display_name: "Synth Town".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/Synth_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: vec!["Synth_PWDA_0".to_string()],
            landmarks: vec![MapLandmark {
                kind: MapLandmarkKind::Shop,
                location: [256.0, 128.0, 0.0],
                definition: "Synth.Vending".to_string(),
                source: "Synth_P:Shop0".to_string(),
            }],
        };
        let mut driver = Bl2MapDriver::from_metadata(handle, meta);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose("Synth Town".to_string(), [128.0, 256.0, 0.0], 90.0);

        let mut booted = false;
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                booted = true;
                break;
            }
        }
        assert!(booted && driver.is_booted(), "map driver must boot on synthetic SWF");
        assert_eq!(
            player.get_variable(handle, "ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_movie").unwrap(),
            AsValue::String("../ui_tacticalmap_synth/synth_p.swf".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_blob").unwrap(),
            AsValue::String("Synth_PWDA_0".to_string())
        );
        assert_eq!(driver.placed_landmark_count(), 2, "player arrow + 1 shop landmark");
        assert_eq!(
            player.get_variable(handle, "map.crosshairs._visible").unwrap(),
            AsValue::Bool(false),
            "crosshairs must stay hidden so player arrow is unobstructed"
        );
        assert_eq!(
            player.get_variable(handle, "map.header.mapName.text").unwrap(),
            AsValue::String("Synth Town".to_string()),
            "map header title must preserve Title Case"
        );
        assert_eq!(
            player.get_variable(handle, "bMissionLogEnabled").unwrap(),
            AsValue::Bool(true)
        );

        // Settle and verify 0 AVM1 calls on idle ticks!
        for _ in 0..usize::from(MAP_SETTLE_FRAMES) + 2 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled map frame must issue 0 AVM1 calls"
        );

        // Zoom in + pan + toggle legend -> updates scale, pan, legend cleanly.
        assert!(tabs.zoom_map_steps(1));
        assert!(tabs.pan_map_steps(1, -1));
        assert!(tabs.toggle_map_legend());
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert!(driver.view_scale() > MAP_MIN_SCALE + 10.0);
        assert!(driver.view_pan()[0].abs() > 0.1);
        assert!(driver.view_pan()[1].abs() > 0.1);
    }

    #[test]
    fn map_driver_enforces_boot_budget_on_broken_movie() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/Zero.swf",
                build_minimal_empty_swf(0),
            ))
            .expect("load empty swf");
        let mut driver = Bl2MapDriver::from_metadata(handle, MapMovieMetadata::default());
        let tabs = StatusMenuTabState::default();
        let mut saw_err = false;
        for _ in 0..=MAP_PREWARM_FRAMES + 2 {
            match driver.tick(&mut player, &tabs, 1.0 / 30.0) {
                Ok(false) => {}
                Ok(true) => panic!("0-frame SWF must not boot"),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        assert!(saw_err, "map driver must fail cleanly after MAP_PREWARM_FRAMES");
        assert!(!driver.is_booted());
    }

    /// Real-install GPU visual proof: boots Borderlands 2's real `UI_StatusMenu.StatusMenu`
    /// `"map"` frame + real `extract_tactical_map_bundle(&cooked, "Sanctuary_P")` on `wgpu`,
    /// places Maya's arrow and Sanctuary's landmarks, renders `local/p1/status_tabs_proof/01_map_sanctuary.png`,
    /// and asserts 0 `wgpu` validation errors, non-empty pixels, and live `getBounds` header hit targets.
    #[test]
    #[ignore = "reads installed Borderlands 2 packages and renders offscreen on GPU"]
    fn real_install_bl2_map_movie_visual_proof() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let cooked = std::env::var_os("BL2_COOKED")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("BL2 CookedPCConsole directory not found (set BL2_COOKED)");
        let loc_dir = cooked
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());

        let status_bundle =
            ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc_dir.as_deref())
                .expect("convert_status_menu_bundle_with_loc must succeed");
        let map_bundle =
            ow_assets::tactical_map::extract_tactical_map_bundle(&cooked, "Sanctuary_P")
                .expect("extract_tactical_map_bundle must succeed");

        let mut merged_assets = status_bundle.virtual_assets;
        merged_assets.extend(map_bundle.virtual_assets.clone());

        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &status_bundle.status_menu_swf,
            crate::inventory_movie::STATUS_MENU_STAGE_WIDTH as u32,
            crate::inventory_movie::STATUS_MENU_STAGE_HEIGHT as u32,
        )
        .expect("rewrite_swf_stage_rect must succeed");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");

        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host real map visual proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("failed to request wgpu device");

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut compositor = crate::ui::UiCompositor::new(&device, format);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu must succeed");

        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", rewritten),
                merged_assets,
            )
            .expect("load StatusMenu.swf with merged tactical map virtual assets");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let mut driver = Bl2MapDriver::new(handle, &map_bundle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose(
            map_bundle.display_name.clone(),
            [map_bundle.centre[0], map_bundle.centre[1], 0.0],
            45.0,
        );

        for _ in 0..MAP_PREWARM_FRAMES {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames() {
                break;
            }
        }
        assert!(driver.is_booted(), "real StatusMenu map frame must boot");
        let hits = driver.hit_rects().len();
        eprintln!(
            "MAP_PROOF: tilt={:?}, map_rect={:?}, placed_landmarks={}, hit_targets={}, avm_calls={}",
            driver.menu_tilt(),
            driver.map_rect(),
            driver.placed_landmark_count(),
            hits,
            driver.avm_calls_total(),
        );
        assert!(hits >= 5, "expected >= 5 live header hit targets, got {hits}");
        assert!(
            driver.placed_landmark_count() >= 1,
            "expected player arrow + landmarks placed"
        );

        let tex = player
            .render_to_texture(handle)
            .expect("render_to_texture must succeed");
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let rgba = crate::anim::arms::capture_with(&device, &queue, format, (w, h), &mut |encoder, target| {
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("map-proof-clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.04,
                                g: 0.07,
                                b: 0.11,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            compositor.encode_with_tilt_and_fade(
                &device,
                &queue,
                encoder,
                target,
                &tex_view,
                driver.menu_tilt(),
                false,
            );
            Ok(())
        })
        .expect("capture_with must succeed");

        let non_bg_pixels = rgba
            .chunks_exact(4)
            .filter(|px| px[0] > 70 || px[1] > 90 || px[2] > 110)
            .count();
        assert!(
            non_bg_pixels > 20_000,
            "expected rich rendered Map pixels (>20000), got {non_bg_pixels}"
        );

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let out_path = repo_root
            .join("local")
            .join("p1")
            .join("status_tabs_proof")
            .join("01_map_sanctuary.png");
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let encoded = ow_assets::png::encode(w, h, &rgba).expect("png::encode must succeed");
        std::fs::write(&out_path, encoded).expect("write PNG must succeed");
        eprintln!("wrote {} ({non_bg_pixels} bright pixels)", out_path.display());

        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let gpu_errors = errors.lock().unwrap();
        assert!(
            gpu_errors.is_empty(),
            "expected 0 wgpu validation errors, got {:?}",
            *gpu_errors
        );
    }
}
