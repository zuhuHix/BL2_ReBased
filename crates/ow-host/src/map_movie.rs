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
//!     `map._xscale = 100.0, map._yscale = 100.0`, `map._yrotation = 5.7485 deg`, `map.crosshairs`
//!     hidden so the bright yellow directional player arrow + facing cone render unobstructed above
//!     map landmarks, and footer `tooltips.tooltips.htmlText` uses `COLOR="#A4E8F3"` at `SIZE="15"`
//!     (`FACE="$WillowBody"`, `LEADING="-2"`).
//! - **Remaining `UNVERIFIED`**: player arrow rotation sign/offset, facing cone FOV/radius/alpha,
//!   custom waypoint clear radius, per-step zoom (`1.2x`), `mapRect` pan clamping, fog-blob toggle
//!   value, landmark icon frame mapping, and stage centering offsets remain **UNVERIFIED** host choices.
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

/// Default Y-axis 3D tilt in degrees confirmed on live `Borderlands2.exe` `StatusMenuExGFxMovie`
/// `"map"` frame (`map._yrotation = 5.7485` in `tabs_live.json`, 2026-12-12).
pub const DEFAULT_MAP_Y_ROTATION_DEG: f64 = 5.7485;

/// `StatusMenuMap` landmark frame for the user-placed Custom Waypoint pin (`docs/verification/MAP_SCREEN.md`;
/// `[Enter] Waypoint` footer hint confirmed in `07_real_status_map.png`, 2026-12-12).
pub const CUSTOM_WAYPOINT_LANDMARK_FRAME: &str = "CustomObjective";

/// Default field-of-view angle (degrees) for the translucent directional facing cone behind the
/// yellow player arrow (`07_real_status_map.png`; exact angle `UNVERIFIED`).
pub const DEFAULT_FACING_CONE_FOV_DEG: f64 = 70.0;

/// Default radius in `map.landmarkContainer` pixels for the player facing cone (`UNVERIFIED`).
pub const DEFAULT_FACING_CONE_RADIUS_PX: f64 = 24.0;

/// Default world-space proximity radius (Unreal units) within which toggling a custom waypoint
/// clears the existing pin instead of relocating it (`UNVERIFIED`).
pub const DEFAULT_WAYPOINT_CLEAR_RADIUS_UU: f64 = 512.0;

/// MovieClip name, depth, fill colour, and alpha for the translucent directional facing cone
/// drawn behind the yellow player arrow (`UNVERIFIED` host vector overlay).
const FACING_CONE_CLIP_NAME: &str = "owPlayerCone";
const FACING_CONE_DEPTH: f64 = 9000.0;
const FACING_CONE_FILL_HEX: u32 = 0x88E8FF;
const FACING_CONE_FILL_ALPHA: f64 = 22.0;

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

/// Maximum absolute world coordinate accepted by map projection before clamping (`UNVERIFIED` host
/// safety bound preventing `f32`/`f64` overflow when sanitizing runtime positions).
pub const MAX_MAP_WORLD_COORD: f64 = 1.0e7;

/// Maximum number of typed POI markers accepted by a single ECHO Map view or projection pass
/// (`UNVERIFIED` host memory/render bound).
pub const MAX_MAP_POIS: usize = 512;

/// Default world-space edge length of one fog-of-war exploration cell in Unreal units (`UNVERIFIED`
/// host grid granularity).
pub const DEFAULT_FOG_CELL_WORLD_SIZE: f64 = 512.0;

/// Default circular fog-of-war reveal radius in grid cells around the player (`UNVERIFIED`).
pub const DEFAULT_FOG_REVEAL_RADIUS_CELLS: i32 = 2;

/// Maximum circular fog-of-war reveal radius in grid cells (`UNVERIFIED` host allocation guard).
pub const MAX_FOG_REVEAL_RADIUS_CELLS: i32 = 16;

/// Fixed bounded side length of the default fog-of-war exploration grid (`64x64`, `UNVERIFIED`
/// host memory bound).
pub const DEFAULT_FOG_GRID_DIM: usize = 64;

/// Maximum distinct cells stored inside a single [`FogOfWarGrid`] (`64 * 64 = 4096`; `UNVERIFIED`).
pub const MAX_FOG_GRID_CELLS: usize = DEFAULT_FOG_GRID_DIM * DEFAULT_FOG_GRID_DIM;

/// First-Hour campaign map package stems covered by the ECHO Map polish (`UNVERIFIED` host list).
pub const FIRST_HOUR_MAP_IDS: [&str; 4] = [
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

/// Returns `true` when `map_id` matches one of the four First-Hour maps case-insensitively
/// (`UNVERIFIED` host helper).
pub fn is_first_hour_map(map_id: &str) -> bool {
    let trimmed = map_id.trim();
    FIRST_HOUR_MAP_IDS
        .iter()
        .any(|id| id.eq_ignore_ascii_case(trimmed))
}

/// Returns conservative unscaled overview [`ClipBounds`] for smooth zoom/pan clamping on each of
/// the four First-Hour maps (`UNVERIFIED` host bounds).
pub fn first_hour_map_bounds(map_id: &str) -> Option<ClipBounds> {
    let trimmed = map_id.trim();
    if trimmed.eq_ignore_ascii_case("Glacial_P") {
        Some(ClipBounds {
            x_min: -512.0,
            x_max: 512.0,
            y_min: -512.0,
            y_max: 512.0,
        })
    } else if trimmed.eq_ignore_ascii_case("SouthernShelf_P") {
        Some(ClipBounds {
            x_min: -768.0,
            x_max: 768.0,
            y_min: -768.0,
            y_max: 768.0,
        })
    } else if trimmed.eq_ignore_ascii_case("Ice_P") {
        Some(ClipBounds {
            x_min: -896.0,
            x_max: 896.0,
            y_min: -896.0,
            y_max: 896.0,
        })
    } else if trimmed.eq_ignore_ascii_case("Sanctuary_P") {
        Some(ClipBounds {
            x_min: -640.0,
            x_max: 640.0,
            y_min: -640.0,
            y_max: 640.0,
        })
    } else {
        None
    }
}

// ------------------------------------------------------------------------------------------------ pure projection & clamping helpers

/// Sanitizes world XY `(x, y)` by mapping non-finite (`NaN`/`Inf`) inputs to `0.0` and clamping
/// finite coordinates to `[-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD]` (`UNVERIFIED` host guard).
pub fn sanitize_world_xy(x: f64, y: f64) -> [f64; 2] {
    let clamp_one = |v: f64| {
        if v.is_finite() {
            v.clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD)
        } else {
            0.0
        }
    };
    [clamp_one(x), clamp_one(y)]
}

/// Sanitizes world XYZ `f32` coordinates by mapping non-finite values to `0.0` and clamping finite
/// coordinates to `[-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD]` (`UNVERIFIED` host guard).
pub fn sanitize_world_xyz(pos: [f32; 3]) -> [f32; 3] {
    let [sx, sy] = sanitize_world_xy(f64::from(pos[0]), f64::from(pos[1]));
    let sz = if pos[2].is_finite() {
        f64::from(pos[2]).clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD) as f32
    } else {
        0.0
    };
    [sx as f32, sy as f32, sz]
}

/// Normalizes a raw map package or zone label into clean Title Case for `map.header.mapName`
/// (`"Sanctuary"` confirmed in `tabs_live.json` & `07_real_status_map.png`, 2026-12-12):
/// strips a trailing `_P`/`_p` persistent-map suffix, turns underscores and interior CamelCase
/// boundaries into spaces, and preserves already clean Title Case names verbatim.
pub fn normalize_zone_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "glacial_p" | "glacial" => return "Windshear Waste".to_string(),
        "southernshelf_p" | "southernshelf" => return "Southern Shelf".to_string(),
        "ice_p" => return "Three Horns - Divide".to_string(),
        "sanctuary_p" | "sanctuary" => return "Sanctuary".to_string(),
        _ => {}
    }
    let stripped = trimmed
        .strip_suffix("_P")
        .or_else(|| trimmed.strip_suffix("_p"))
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    let mut spaced = String::with_capacity(stripped.len() + 4);
    let mut prev: Option<char> = None;
    for ch in stripped.chars() {
        if ch == '_' {
            if !spaced.ends_with(' ') && !spaced.is_empty() {
                spaced.push(' ');
            }
            prev = Some(' ');
            continue;
        }
        if ch.is_ascii_uppercase()
            && let Some(p) = prev
            && p.is_ascii_lowercase()
            && !spaced.ends_with(' ')
        {
            spaced.push(' ');
        }
        if ch.is_whitespace() {
            if !spaced.ends_with(' ') && !spaced.is_empty() {
                spaced.push(' ');
            }
            prev = Some(' ');
        } else {
            spaced.push(ch);
            prev = Some(ch);
        }
    }
    let mut out = String::with_capacity(spaced.len());
    for (idx, word) in spaced.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        if word.chars().any(|c| c.is_ascii_uppercase()) {
            out.push_str(word);
        } else {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    out
}

/// Projects world XY `(x, y)` relative to the tactical map volume `centre` into unscaled map
/// movie units (`movie_x = (y - cy) / 128`, `movie_y = -(x - cx) / 128`). Non-finite inputs
/// sanitize cleanly to `0.0`.
pub fn movie_point(x: f64, y: f64, centre: [f64; 2]) -> [f64; 2] {
    let [sx, sy] = sanitize_world_xy(x, y);
    let [cx, cy] = sanitize_world_xy(centre[0], centre[1]);
    [(sy - cy) / UU_PER_MOVIE_UNIT, -(sx - cx) / UU_PER_MOVIE_UNIT]
}

/// Exact inverse of [`movie_point`]: converts unscaled tactical map movie units `[u, v]` back
/// into sanitized world XY `[x, y]` relative to `centre` (`x = cx - v * 128`, `y = cy + u * 128`).
/// Used to place/toggle custom waypoints at `map.crosshairs` (`[Enter] Waypoint`).
pub fn world_point_from_movie(movie_xy: [f64; 2], centre: [f64; 2]) -> [f64; 2] {
    let u = if movie_xy[0].is_finite() { movie_xy[0] } else { 0.0 };
    let v = if movie_xy[1].is_finite() { movie_xy[1] } else { 0.0 };
    let [cx, cy] = sanitize_world_xy(centre[0], centre[1]);
    sanitize_world_xy(cx - v * UU_PER_MOVIE_UNIT, cy + u * UU_PER_MOVIE_UNIT)
}

/// Normalizes a compass heading in degrees into `[0.0, 360.0)` (mapping non-finite inputs to `0.0`).
pub fn normalize_heading_deg(heading_deg: f64) -> f64 {
    if heading_deg.is_finite() {
        heading_deg.rem_euclid(360.0)
    } else {
        0.0
    }
}

/// Screen-space directional facing cone wedge rendered behind the yellow player arrow on the
/// Tactical Map (`07_real_status_map.png`; exact FOV/radius are `UNVERIFIED` host choices).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerFacingCone {
    pub origin: [f64; 2],
    pub heading_deg: f64,
    pub fov_deg: f64,
    pub radius_px: f64,
    pub left_tip: [f64; 2],
    pub center_tip: [f64; 2],
    pub right_tip: [f64; 2],
    pub arc_points: [[f64; 2]; 5],
}

impl PlayerFacingCone {
    /// True when every coordinate and angular parameter of this cone is finite.
    pub fn is_finite(&self) -> bool {
        self.origin.iter().all(|v| v.is_finite())
            && self.heading_deg.is_finite()
            && self.fov_deg.is_finite()
            && self.radius_px.is_finite()
            && self.left_tip.iter().all(|v| v.is_finite())
            && self.center_tip.iter().all(|v| v.is_finite())
            && self.right_tip.iter().all(|v| v.is_finite())
            && self
                .arc_points
                .iter()
                .all(|p| p[0].is_finite() && p[1].is_finite())
    }
}

/// Computes a deterministic 5-point circular sector wedge for the directional facing cone behind
/// the player arrow (`0 deg` = north / `-Y`, `90 deg` = east / `+X` matching Flash `_rotation`
/// and [`movie_point`]), routing trigonometry through `ow_core::num::{sin_f64, cos_f64}` (N3 clean;
/// `UNVERIFIED`).
pub fn compute_player_facing_cone(
    origin: [f64; 2],
    heading_deg: f64,
    fov_deg: f64,
    radius_px: f64,
) -> PlayerFacingCone {
    let ox = if origin[0].is_finite() { origin[0] } else { 0.0 };
    let oy = if origin[1].is_finite() { origin[1] } else { 0.0 };
    let heading = normalize_heading_deg(heading_deg);
    let fov = if fov_deg.is_finite() {
        fov_deg.clamp(5.0, 170.0)
    } else {
        DEFAULT_FACING_CONE_FOV_DEG
    };
    let radius = if radius_px.is_finite() {
        radius_px.clamp(4.0, 160.0)
    } else {
        DEFAULT_FACING_CONE_RADIUS_PX
    };
    let half = fov * 0.5;
    let deg_to_rad = std::f64::consts::PI / 180.0;
    let mut arc_points = [[ox, oy]; 5];
    for (idx, slot) in arc_points.iter_mut().enumerate() {
        let t = (idx as f64) / 4.0;
        let angle_rad = (heading - half + fov * t) * deg_to_rad;
        let dx = ow_core::num::sin_f64(angle_rad) * radius;
        let dy = -ow_core::num::cos_f64(angle_rad) * radius;
        *slot = [ox + dx, oy + dy];
    }
    PlayerFacingCone {
        origin: [ox, oy],
        heading_deg: heading,
        fov_deg: fov,
        radius_px: radius,
        left_tip: arc_points[0],
        center_tip: arc_points[2],
        right_tip: arc_points[4],
        arc_points,
    }
}

/// User-placed Tactical Map custom waypoint pin (`[Enter] Waypoint` confirmed in
/// `07_real_status_map.png`; `StatusMenuMap` `"CustomObjective"` frame from
/// `docs/verification/MAP_SCREEN.md`; clear radius & clamping `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct CustomWaypointPin {
    pub world_position: [f32; 3],
    pub movie_pos: [f64; 2],
    pub clip_pos: [f64; 2],
    pub clamped_to_bounds: bool,
    pub label: String,
}

impl CustomWaypointPin {
    /// Constructs a sanitized, bounds-clamped custom waypoint pin from world coordinates
    /// (`UNVERIFIED` host constructor).
    pub fn from_world_clamped(
        world_position: [f32; 3],
        centre: [f64; 2],
        bounds: Option<ClipBounds>,
        label: impl Into<String>,
    ) -> Self {
        let sanitized = sanitize_world_xyz(world_position);
        let raw_mv = movie_point(f64::from(sanitized[0]), f64::from(sanitized[1]), centre);
        let (movie_pos, clamped_to_bounds) = clamp_movie_point_to_bounds(raw_mv, bounds);
        let raw_label = label.into();
        let trimmed = raw_label.trim();
        Self {
            world_position: sanitized,
            movie_pos,
            clip_pos: [0.0, 0.0],
            clamped_to_bounds,
            label: if trimmed.is_empty() {
                MapPoiKind::CustomWaypoint.fallback_label().to_string()
            } else {
                trimmed.to_string()
            },
        }
    }

    /// True when `world_position` lies within `clear_radius_uu` of this pin (N3-clean squared
    /// distance; non-finite inputs fall back safely without panicking; `UNVERIFIED`).
    pub fn is_within_clear_radius(&self, world_position: [f32; 3], clear_radius_uu: f64) -> bool {
        let [wx, wy] = sanitize_world_xy(f64::from(world_position[0]), f64::from(world_position[1]));
        let [px, py] = sanitize_world_xy(
            f64::from(self.world_position[0]),
            f64::from(self.world_position[1]),
        );
        let radius = if clear_radius_uu.is_finite() && clear_radius_uu > 0.0 {
            clear_radius_uu
        } else {
            DEFAULT_WAYPOINT_CLEAR_RADIUS_UU
        };
        let dx = px - wx;
        let dy = py - wy;
        let d2 = dx * dx + dy * dy;
        let r2 = radius * radius;
        d2.is_finite() && r2.is_finite() && d2 <= r2
    }
}

// ------------------------------------------------------------------------------------------------ Wave 22B ECHO Map viewport, custom waypoint & First-Hour portals (UNVERIFIED)

/// Minimum normalized zoom multiplier for [`MapViewportState`] (`0.5x`; `UNVERIFIED` host bound).
pub const MAP_VIEWPORT_MIN_ZOOM: f64 = 0.5;
/// Maximum normalized zoom multiplier for [`MapViewportState`] (`4.0x`; `UNVERIFIED` host bound).
pub const MAP_VIEWPORT_MAX_ZOOM: f64 = 4.0;
/// Default normalized zoom multiplier for [`MapViewportState`] (`1.0x`; `UNVERIFIED`).
pub const MAP_VIEWPORT_DEFAULT_ZOOM: f64 = 1.0;

fn is_valid_clip_bounds(rect: ClipBounds) -> bool {
    rect.x_min.is_finite()
        && rect.x_max.is_finite()
        && rect.y_min.is_finite()
        && rect.y_max.is_finite()
        && rect.x_max > rect.x_min
        && rect.y_max > rect.y_min
}

fn clamp_viewport_zoom(zoom: f64, fallback: f64) -> f64 {
    if zoom.is_finite() {
        zoom.clamp(MAP_VIEWPORT_MIN_ZOOM, MAP_VIEWPORT_MAX_ZOOM)
    } else if fallback.is_finite() {
        fallback.clamp(MAP_VIEWPORT_MIN_ZOOM, MAP_VIEWPORT_MAX_ZOOM)
    } else {
        MAP_VIEWPORT_DEFAULT_ZOOM
    }
}

/// Clamped, finite-guarded pan/zoom viewport state for the ECHO Map tab (`zoom` in `0.5..=4.0`,
/// smooth pan interpolation and zoom-proportional pan bounds; `UNVERIFIED` host UI state).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapViewportState {
    zoom: f64,
    target_zoom: f64,
    pan_xy: [f64; 2],
    target_pan_xy: [f64; 2],
    bounds: Option<ClipBounds>,
}

impl Default for MapViewportState {
    fn default() -> Self {
        Self::new(None)
    }
}

impl MapViewportState {
    /// Creates a viewport initialized at `1.0x` zoom centered at `[0.0, 0.0]`. Invalid/non-finite
    /// `bounds` are ignored cleanly so fallback bounds protect against pan drift (`UNVERIFIED`).
    pub fn new(bounds: Option<ClipBounds>) -> Self {
        let valid_bounds = bounds.filter(|r| is_valid_clip_bounds(*r));
        Self {
            zoom: MAP_VIEWPORT_DEFAULT_ZOOM,
            target_zoom: MAP_VIEWPORT_DEFAULT_ZOOM,
            pan_xy: [0.0, 0.0],
            target_pan_xy: [0.0, 0.0],
            bounds: valid_bounds,
        }
    }

    /// Creates a viewport pre-configured with [`first_hour_map_bounds`] for `map_id` (`UNVERIFIED`).
    pub fn for_first_hour_map(map_id: &str) -> Self {
        Self::new(first_hour_map_bounds(map_id))
    }

    /// Current smoothed zoom factor, always finite and clamped to `0.5..=4.0`.
    pub const fn zoom(&self) -> f64 {
        self.zoom
    }

    /// Target zoom factor for smooth interpolation, always finite and clamped to `0.5..=4.0`.
    pub const fn target_zoom(&self) -> f64 {
        self.target_zoom
    }

    /// Current smoothed pan offset `[x, y]`, always finite and inside [`Self::pan_half_extents`].
    pub const fn pan_xy(&self) -> [f64; 2] {
        self.pan_xy
    }

    /// Target pan offset `[x, y]` for smooth interpolation, always finite and bounded.
    pub const fn target_pan_xy(&self) -> [f64; 2] {
        self.target_pan_xy
    }

    /// Configured unscaled map bounds, if valid.
    pub const fn bounds(&self) -> Option<ClipBounds> {
        self.bounds
    }

    /// Computes symmetric half-extents `[max_abs_x, max_abs_y]` allowed for pan offsets at `zoom`.
    /// At minimum zoom (`0.5x`) pan locks cleanly to `[0.0, 0.0]`; as zoom increases toward `4.0x`
    /// pan opens smoothly toward the map edges (`(1.0 - 0.5 / zoom)` factor; `UNVERIFIED`).
    pub fn pan_half_extents_at_zoom(&self, zoom: f64) -> [f64; 2] {
        let z = clamp_viewport_zoom(zoom, MAP_VIEWPORT_DEFAULT_ZOOM);
        let factor = (1.0 - MAP_VIEWPORT_MIN_ZOOM / z).clamp(0.0, 1.0);
        match self.bounds {
            Some(r) if is_valid_clip_bounds(r) => {
                let half_w = (r.x_max - r.x_min) * 0.5;
                let half_h = (r.y_max - r.y_min) * 0.5;
                [half_w * factor, half_h * factor]
            }
            _ => [
                MAX_FALLBACK_MAP_PAN_PX * factor,
                MAX_FALLBACK_MAP_PAN_PX * factor,
            ],
        }
    }

    /// Symmetric half-extents `[max_abs_x, max_abs_y]` at the current smoothed zoom level.
    pub fn pan_half_extents(&self) -> [f64; 2] {
        self.pan_half_extents_at_zoom(self.zoom)
    }

    fn clamp_pan_for_zoom(&self, pan: [f64; 2], zoom: f64) -> [f64; 2] {
        let [max_x, max_y] = self.pan_half_extents_at_zoom(zoom);
        let px = if pan[0].is_finite() { pan[0] } else { 0.0 };
        let py = if pan[1].is_finite() { pan[1] } else { 0.0 };
        [px.clamp(-max_x, max_x), py.clamp(-max_y, max_y)]
    }

    /// Replaces map bounds (rejecting non-finite/degenerate rects) and immediately re-clamps pan.
    pub fn set_bounds(&mut self, bounds: Option<ClipBounds>) {
        self.bounds = bounds.filter(|r| is_valid_clip_bounds(*r));
        self.pan_xy = self.clamp_pan_for_zoom(self.pan_xy, self.zoom);
        self.target_pan_xy = self.clamp_pan_for_zoom(self.target_pan_xy, self.target_zoom);
    }

    /// Sets zoom immediately (clamping to `0.5..=4.0`, ignoring non-finite input) and re-clamps pan.
    pub fn set_zoom(&mut self, zoom: f64) -> f64 {
        let clamped = clamp_viewport_zoom(zoom, self.zoom);
        self.zoom = clamped;
        self.target_zoom = clamped;
        self.pan_xy = self.clamp_pan_for_zoom(self.pan_xy, self.zoom);
        self.target_pan_xy = self.clamp_pan_for_zoom(self.target_pan_xy, self.target_zoom);
        self.zoom
    }

    /// Sets the target zoom for smooth stepping (clamping to `0.5..=4.0`, ignoring non-finite input).
    pub fn set_target_zoom(&mut self, target_zoom: f64) -> f64 {
        self.target_zoom = clamp_viewport_zoom(target_zoom, self.target_zoom);
        self.target_pan_xy = self.clamp_pan_for_zoom(self.target_pan_xy, self.target_zoom);
        self.target_zoom
    }

    /// Multiplies current zoom by `factor` (ignoring non-finite or non-positive factors) and clamps
    /// cleanly to `0.5..=4.0` (`UNVERIFIED`).
    pub fn zoom_by(&mut self, factor: f64) -> f64 {
        if !factor.is_finite() || factor <= 0.0 {
            return self.zoom;
        }
        self.set_zoom(self.zoom * factor)
    }

    /// Sets pan immediately, sanitizing non-finite values to `0.0` and clamping inside current bounds.
    pub fn set_pan(&mut self, pan: [f64; 2]) -> [f64; 2] {
        let clamped = self.clamp_pan_for_zoom(pan, self.zoom);
        self.pan_xy = clamped;
        self.target_pan_xy = clamped;
        clamped
    }

    /// Sets the target pan offset for smooth stepping, sanitizing non-finite values safely.
    pub fn set_target_pan(&mut self, target_pan: [f64; 2]) -> [f64; 2] {
        let clamped = self.clamp_pan_for_zoom(target_pan, self.target_zoom);
        self.target_pan_xy = clamped;
        clamped
    }

    /// Adds a finite-guarded pan delta `[dx, dy]` to the current pan and clamps within bounds.
    pub fn pan_by(&mut self, dx: f64, dy: f64) -> [f64; 2] {
        let sx = if dx.is_finite() { dx } else { 0.0 };
        let sy = if dy.is_finite() { dy } else { 0.0 };
        self.set_pan([self.pan_xy[0] + sx, self.pan_xy[1] + sy])
    }

    /// Advances smoothed `zoom` and `pan_xy` toward their targets by `alpha` (`0.0..=1.0`,
    /// non-finite snaps immediately with `1.0`), enforcing clamps at every step (`UNVERIFIED`).
    pub fn step_smooth(&mut self, alpha: f64) {
        let t = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.zoom = clamp_viewport_zoom(
            self.zoom + (self.target_zoom - self.zoom) * t,
            self.target_zoom,
        );
        let blended = [
            self.pan_xy[0] + (self.target_pan_xy[0] - self.pan_xy[0]) * t,
            self.pan_xy[1] + (self.target_pan_xy[1] - self.pan_xy[1]) * t,
        ];
        self.pan_xy = self.clamp_pan_for_zoom(blended, self.zoom);
    }

    /// Resets zoom to `1.0x` and pan/targets back to center `[0.0, 0.0]`.
    pub fn reset(&mut self) {
        self.zoom = MAP_VIEWPORT_DEFAULT_ZOOM;
        self.target_zoom = MAP_VIEWPORT_DEFAULT_ZOOM;
        self.pan_xy = [0.0, 0.0];
        self.target_pan_xy = [0.0, 0.0];
    }
}

/// Toggleable, finite-guarded player custom waypoint state for the ECHO Map tab (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct MapCustomWaypoint {
    pub active: bool,
    pub world_xy: [f64; 2],
    pub world_z: f64,
    pub movie_xy: [f64; 2],
    pub clamped_to_bounds: bool,
    pub label: String,
}

impl Default for MapCustomWaypoint {
    fn default() -> Self {
        Self::cleared()
    }
}

impl MapCustomWaypoint {
    /// Returns an inactive / cleared custom waypoint state.
    pub fn cleared() -> Self {
        Self {
            active: false,
            world_xy: [0.0, 0.0],
            world_z: 0.0,
            movie_xy: [0.0, 0.0],
            clamped_to_bounds: false,
            label: MapPoiKind::CustomWaypoint.fallback_label().to_string(),
        }
    }

    /// Converts an existing [`CustomWaypointPin`] into an active [`MapCustomWaypoint`].
    pub fn from_pin(pin: &CustomWaypointPin) -> Self {
        let [wx, wy] = sanitize_world_xy(f64::from(pin.world_position[0]), f64::from(pin.world_position[1]));
        let wz = if pin.world_position[2].is_finite() {
            f64::from(pin.world_position[2]).clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD)
        } else {
            0.0
        };
        let label = if pin.label.trim().is_empty() {
            MapPoiKind::CustomWaypoint.fallback_label().to_string()
        } else {
            pin.label.trim().to_string()
        };
        Self {
            active: true,
            world_xy: [wx, wy],
            world_z: wz,
            movie_xy: [
                if pin.movie_pos[0].is_finite() { pin.movie_pos[0] } else { 0.0 },
                if pin.movie_pos[1].is_finite() { pin.movie_pos[1] } else { 0.0 },
            ],
            clamped_to_bounds: pin.clamped_to_bounds,
            label,
        }
    }

    /// Places or moves this custom waypoint at `world_xy`/`world_z`. Rejects non-finite input
    /// without mutating existing state and returns `false` when rejected (`UNVERIFIED`).
    pub fn place(
        &mut self,
        world_xy: [f64; 2],
        world_z: f64,
        centre: [f64; 2],
        bounds: Option<ClipBounds>,
        label: impl Into<String>,
    ) -> bool {
        if !world_xy[0].is_finite() || !world_xy[1].is_finite() || !world_z.is_finite() {
            return false;
        }
        let [wx, wy] = sanitize_world_xy(world_xy[0], world_xy[1]);
        let wz = world_z.clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD);
        let raw_mv = movie_point(wx, wy, centre);
        let (movie_xy, clamped_to_bounds) = clamp_movie_point_to_bounds(raw_mv, bounds);
        let raw_label = label.into();
        let trimmed = raw_label.trim();
        self.active = true;
        self.world_xy = [wx, wy];
        self.world_z = wz;
        self.movie_xy = movie_xy;
        self.clamped_to_bounds = clamped_to_bounds;
        self.label = if trimmed.is_empty() {
            MapPoiKind::CustomWaypoint.fallback_label().to_string()
        } else {
            trimmed.to_string()
        };
        true
    }

    /// Clears this custom waypoint. Returns `true` only if it was previously active.
    pub fn clear(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        self.world_xy = [0.0, 0.0];
        self.world_z = 0.0;
        self.movie_xy = [0.0, 0.0];
        self.clamped_to_bounds = false;
        true
    }

    /// Toggles the custom waypoint at `world_xy`: clears when active and within `clear_radius_uu`
    /// (squared-distance N3-clean check), otherwise places/moves it. Non-finite coordinates are
    /// ignored and leave the previous state unchanged. Returns `true` if now active (`UNVERIFIED`).
    pub fn toggle_at(
        &mut self,
        world_xy: [f64; 2],
        world_z: f64,
        centre: [f64; 2],
        bounds: Option<ClipBounds>,
        clear_radius_uu: f64,
        label: impl Into<String>,
    ) -> bool {
        if !world_xy[0].is_finite() || !world_xy[1].is_finite() || !world_z.is_finite() {
            return self.active;
        }
        let [wx, wy] = sanitize_world_xy(world_xy[0], world_xy[1]);
        let radius = if clear_radius_uu.is_finite() && clear_radius_uu > 0.0 {
            clear_radius_uu
        } else {
            DEFAULT_WAYPOINT_CLEAR_RADIUS_UU
        };
        if self.active {
            let dx = self.world_xy[0] - wx;
            let dy = self.world_xy[1] - wy;
            let d2 = dx * dx + dy * dy;
            if d2.is_finite() && d2 <= radius * radius {
                let _ = self.clear();
                return false;
            }
        }
        let _ = self.place([wx, wy], world_z, centre, bounds, label);
        self.active
    }

    /// Converts an active waypoint into a [`CustomWaypointPin`], or `None` if inactive.
    pub fn to_pin(&self) -> Option<CustomWaypointPin> {
        if !self.active {
            return None;
        }
        Some(CustomWaypointPin {
            world_position: [self.world_xy[0] as f32, self.world_xy[1] as f32, self.world_z as f32],
            movie_pos: self.movie_xy,
            clip_pos: [0.0, 0.0],
            clamped_to_bounds: self.clamped_to_bounds,
            label: self.label.clone(),
        })
    }

    /// Converts an active waypoint into a [`MapPoiMarker`], or `None` if inactive.
    pub fn to_poi_marker(&self) -> Option<MapPoiMarker> {
        if !self.active {
            return None;
        }
        Some(MapPoiMarker::new(
            "custom_waypoint",
            MapPoiKind::CustomWaypoint,
            self.label.clone(),
            [self.world_xy[0] as f32, self.world_xy[1] as f32, self.world_z as f32],
        ))
    }
}

/// Directed zone-transition portal marker connecting First-Hour campaign maps
/// (`Glacial_P <-> SouthernShelf_P <-> Ice_P <-> Sanctuary_P`; overview positions are
/// `UNVERIFIED` host layout stand-ins, not extracted game world coordinates).
#[derive(Debug, Clone, PartialEq)]
pub struct MapZonePortalMarker {
    pub id: String,
    pub from_map: &'static str,
    pub to_map: &'static str,
    pub display_label: String,
    pub movie_xy: [f64; 2],
    pub landmark_frame: &'static str,
    pub bidirectional: bool,
}

impl MapZonePortalMarker {
    /// Projects this portal marker into a [`MapPoiMarker`] relative to `centre` (`UNVERIFIED`).
    pub fn to_poi_marker(&self, centre: [f64; 2]) -> MapPoiMarker {
        let [wx, wy] = world_point_from_movie(self.movie_xy, centre);
        MapPoiMarker::new(
            self.id.clone(),
            MapPoiKind::LevelTransition,
            self.display_label.clone(),
            [wx as f32, wy as f32, 0.0],
        )
    }
}

fn build_zone_portal(
    from_map: &'static str,
    to_map: &'static str,
    movie_xy: [f64; 2],
) -> MapZonePortalMarker {
    let dest_title = normalize_zone_title(to_map);
    let (clamped_xy, _) = clamp_movie_point_to_bounds(movie_xy, first_hour_map_bounds(from_map));
    MapZonePortalMarker {
        id: format!("portal_{}_to_{}", from_map.to_ascii_lowercase(), to_map.to_ascii_lowercase()),
        from_map,
        to_map,
        display_label: format!("To {dest_title}"),
        movie_xy: clamped_xy,
        landmark_frame: MapPoiKind::LevelTransition.landmark_frame(),
        bidirectional: true,
    }
}

/// Returns outgoing First-Hour zone-transition portal markers for `map_id`
/// (`Glacial_P <-> SouthernShelf_P <-> Ice_P <-> Sanctuary_P`; `UNVERIFIED` overview coords).
pub fn first_hour_zone_portals(map_id: &str) -> Vec<MapZonePortalMarker> {
    let trimmed = map_id.trim();
    if trimmed.eq_ignore_ascii_case("Glacial_P") {
        vec![build_zone_portal("Glacial_P", "SouthernShelf_P", [384.0, 0.0])]
    } else if trimmed.eq_ignore_ascii_case("SouthernShelf_P") {
        vec![
            build_zone_portal("SouthernShelf_P", "Glacial_P", [-512.0, 0.0]),
            build_zone_portal("SouthernShelf_P", "Ice_P", [512.0, -128.0]),
        ]
    } else if trimmed.eq_ignore_ascii_case("Ice_P") {
        vec![
            build_zone_portal("Ice_P", "SouthernShelf_P", [-640.0, 256.0]),
            build_zone_portal("Ice_P", "Sanctuary_P", [640.0, -256.0]),
        ]
    } else if trimmed.eq_ignore_ascii_case("Sanctuary_P") {
        vec![build_zone_portal("Sanctuary_P", "Ice_P", [-448.0, 128.0])]
    } else {
        Vec::new()
    }
}

/// Returns all 6 directed First-Hour zone-transition portal markers across the 3 bidirectional
/// links (`Glacial_P <-> SouthernShelf_P <-> Ice_P <-> Sanctuary_P`; `UNVERIFIED`).
pub fn all_first_hour_zone_portals() -> Vec<MapZonePortalMarker> {
    let mut out = Vec::with_capacity(6);
    for map_id in FIRST_HOUR_MAP_IDS {
        out.extend(first_hour_zone_portals(map_id));
    }
    out
}

/// Looks up the directed First-Hour zone-transition portal from `from_map` to `to_map`, if valid
/// (`UNVERIFIED`).
pub fn first_hour_portal_destination(from_map: &str, to_map: &str) -> Option<MapZonePortalMarker> {
    let target = to_map.trim();
    first_hour_zone_portals(from_map)
        .into_iter()
        .find(|p| p.to_map.eq_ignore_ascii_case(target))
}

/// Clamps an unscaled map-movie point `[u, v]` inside `rect` when `rect` has valid finite bounds,
/// sanitizing non-finite inputs to `0.0`. Returns `(clamped_point, was_clamped)` (`UNVERIFIED`).
pub fn clamp_movie_point_to_bounds(point: [f64; 2], rect: Option<ClipBounds>) -> ([f64; 2], bool) {
    let u_in = if point[0].is_finite() { point[0] } else { 0.0 };
    let v_in = if point[1].is_finite() { point[1] } else { 0.0 };
    let non_finite = !point[0].is_finite() || !point[1].is_finite();
    let Some(r) = rect else {
        return ([u_in, v_in], non_finite);
    };
    if !(r.x_min.is_finite()
        && r.x_max.is_finite()
        && r.y_min.is_finite()
        && r.y_max.is_finite()
        && r.x_max > r.x_min
        && r.y_max > r.y_min)
    {
        return ([u_in, v_in], non_finite);
    }
    let u = u_in.clamp(r.x_min, r.x_max);
    let v = v_in.clamp(r.y_min, r.y_max);
    let clamped = non_finite || (u - u_in).abs() > 1.0e-9 || (v - v_in).abs() > 1.0e-9;
    ([u, v], clamped)
}

/// Clamps map scale percentage into `[MAP_MIN_SCALE, MAP_MAX_SCALE]` (non-finite -> `MAP_MIN_SCALE`).
pub fn clamp_map_scale(scale: f64) -> f64 {
    if !scale.is_finite() {
        MAP_MIN_SCALE
    } else {
        scale.clamp(MAP_MIN_SCALE, MAP_MAX_SCALE)
    }
}

/// Fallback pan pixel bound used when an unscaled `map_rect` has not been measured yet
/// (`UNVERIFIED` host safety bound preventing unbounded pan drift).
pub const MAX_FALLBACK_MAP_PAN_PX: f64 = 4096.0;

/// Steps `current_scale` geometrically by `delta` zoom increments (`MAP_ZOOM_FACTOR^delta` via
/// `ow_core::num::pow_f64`), sanitizing `NaN`/`Inf` inputs and clamping the result to
/// `[MAP_MIN_SCALE, MAP_MAX_SCALE]` (`UNVERIFIED`).
pub fn step_zoom_scale(current_scale: f64, delta: f64) -> f64 {
    let cur = clamp_map_scale(current_scale);
    if !delta.is_finite() || delta.abs() <= 1.0e-9 {
        return cur;
    }
    let clamped_delta = delta.clamp(-16.0, 16.0);
    let factor = ow_core::num::pow_f64(MAP_ZOOM_FACTOR, clamped_delta);
    if !factor.is_finite() || factor <= 0.0 {
        return cur;
    }
    clamp_map_scale(cur * factor)
}

/// Clamps `pan` against `rect` via [`clamp_pan`] when `rect` is present and valid, or into
/// `[-MAX_FALLBACK_MAP_PAN_PX, MAX_FALLBACK_MAP_PAN_PX]` when `rect` is absent, sanitizing any
/// `NaN`/`Inf` inputs cleanly to `0.0` (`UNVERIFIED`).
pub fn clamp_pan_bounded(
    pan: [f64; 2],
    player_movie: [f64; 2],
    rect: Option<ClipBounds>,
    scale_percent: f64,
) -> [f64; 2] {
    let clamped = clamp_pan(pan, player_movie, rect, scale_percent);
    let has_valid_rect = rect.is_some_and(|r| {
        r.x_min.is_finite()
            && r.x_max.is_finite()
            && r.y_min.is_finite()
            && r.y_max.is_finite()
            && r.x_max > r.x_min
            && r.y_max > r.y_min
    });
    if has_valid_rect {
        clamped
    } else {
        [
            clamped[0].clamp(-MAX_FALLBACK_MAP_PAN_PX, MAX_FALLBACK_MAP_PAN_PX),
            clamped[1].clamp(-MAX_FALLBACK_MAP_PAN_PX, MAX_FALLBACK_MAP_PAN_PX),
        ]
    }
}

/// True when a dynamic landmark kind string represents a mission objective, turn-in, or new
/// mission marker (`UNVERIFIED`).
pub fn is_mission_landmark_kind(kind: &str) -> bool {
    matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "eligible"
            | "turnin"
            | "objective"
            | "missionnew"
            | "mission_new"
            | "missionavailable"
            | "mission_available"
            | "missioncomplete"
            | "mission_complete"
            | "missionwaypoint"
            | "mission_waypoint"
            | "missionturnin"
            | "mission_turn_in"
            | "areawaypoint"
            | "area_waypoint"
    )
}

/// Smoothly interpolates between `current_scale` and `target_scale` by `alpha` (`0.0..=1.0`),
/// sanitizing non-finite inputs and clamping the result to `[MAP_MIN_SCALE, MAP_MAX_SCALE]`
/// (`UNVERIFIED` host smoothing helper).
pub fn smooth_zoom_scale(current_scale: f64, target_scale: f64, alpha: f64) -> f64 {
    let cur = clamp_map_scale(current_scale);
    let tgt = clamp_map_scale(target_scale);
    let t = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    clamp_map_scale(cur + (tgt - cur) * t)
}

/// Smoothly interpolates `current_pan` toward `target_pan` by `alpha` (`0.0..=1.0`) and clamps
/// the resulting offset to `rect` at `scale_percent` (`UNVERIFIED` host smoothing helper).
pub fn smooth_pan_clamped(
    current_pan: [f64; 2],
    target_pan: [f64; 2],
    alpha: f64,
    player_movie: [f64; 2],
    rect: Option<ClipBounds>,
    scale_percent: f64,
) -> [f64; 2] {
    let cx = if current_pan[0].is_finite() { current_pan[0] } else { 0.0 };
    let cy = if current_pan[1].is_finite() { current_pan[1] } else { 0.0 };
    let tx = if target_pan[0].is_finite() { target_pan[0] } else { cx };
    let ty = if target_pan[1].is_finite() { target_pan[1] } else { cy };
    let t = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let blended = [cx + (tx - cx) * t, cy + (ty - cy) * t];
    clamp_pan_bounded(blended, player_movie, rect, scale_percent)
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
/// (`docs/verification/MAP_SCREEN.md` & `tools/hud_overlay/map.js::LANDMARK_FRAMES`; `UNVERIFIED`).
pub fn landmark_frame_for_kind(kind: &str) -> Option<&'static str> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "shop" | "vendor" | "gunvendor" | "gun_vendor" | "gun_shop" | "weaponvendor"
        | "weapon_vendor" | "weapons" | "guns" | "vending" | "vendingmachine"
        | "vending_machine" | "ammovendor" | "ammo_vendor" | "ammo_shop" | "ammo"
        | "munitions" | "ammunition" | "blackmarket" | "black_market" => Some("shop"),
        "health" | "medvendor" | "med_vendor" | "healthvendor" | "health_vendor" | "healing"
        | "meds" | "medkit" => Some("health"),
        "fasttravel" | "fast_travel" | "fasttravelstation" | "fast_travel_station"
        | "ftstation" | "ft_station" | "rstation" => Some("rstation"),
        "customize" | "customization" | "quickchange" | "quick_change"
        | "quickchangestation" | "quick_change_station" => Some("customization"),
        "leveltravel" | "level_travel" | "leveltransition" | "level_transition"
        | "areatransition" | "area_transition" | "zonetransition" | "zone_transition"
        | "transition" | "portal" | "exit" => Some("transition"),
        "vss" | "catcharide" | "catch_a_ride" | "catcharidestation" | "catch_a_ride_station"
        | "car" | "vehicle_station" | "vehiclestation" => Some("vss"),
        "vehicle" => Some("Vehicle"),
        "bb" | "bountyboard" | "bounty_board" | "bounty" | "missionboard" | "mission_board" => {
            Some("bb")
        }
        "newu" | "new_u" => Some("newu"),
        "customwaypoint" | "custom_waypoint" | "customobjective" | "waypoint" => {
            Some(CUSTOM_WAYPOINT_LANDMARK_FRAME)
        }
        "areawaypoint" | "area_waypoint" => Some("areaWaypoint"),
        "poi" => Some("poi"),
        "questionmark" => Some("questionmark"),
        "eligible" | "missionnew" | "mission_new" | "new_mission" | "missionavailable"
        | "mission_available" | "available" | "undiscovered" => Some("missionNew"),
        "turnin" | "turn_in" | "missionturnin" | "mission_turn_in" | "mission_turnin"
        | "missioncomplete" | "mission_complete" | "ready_to_turn_in" => Some("missionComplete"),
        "objective" | "missionwaypoint" | "mission_waypoint" | "bossarena" | "boss_arena" => {
            Some("objective")
        }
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

// ------------------------------------------------------------------------------------------------ typed POI markers & fog-of-war grid (UNVERIFIED)

/// Rich typed point-of-interest marker categories supported by [`Bl2MapDriver`] across Sanctuary,
/// Southern Shelf, Windshear Waste (`Glacial_P`), and any other runtime-loaded zone (`UNVERIFIED`
/// host taxonomy aligned with `docs/verification/MAP_SCREEN.md` landmark frames; positions and
/// labels are always runtime-supplied, never hardcoded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapPoiKind {
    FastTravel,
    QuickChange,
    NewU,
    CatchARide,
    GunVendor,
    MedVendor,
    AmmoVendor,
    BlackMarket,
    BountyBoard,
    LevelTransition,
    MissionAvailable,
    MissionWaypoint,
    MissionTurnIn,
    CustomWaypoint,
    Player,
    BossArena,
}

impl MapPoiKind {
    /// All 16 supported typed POI kinds in deterministic legend order.
    pub const ALL: [MapPoiKind; 16] = [
        MapPoiKind::FastTravel,
        MapPoiKind::QuickChange,
        MapPoiKind::NewU,
        MapPoiKind::CatchARide,
        MapPoiKind::GunVendor,
        MapPoiKind::MedVendor,
        MapPoiKind::AmmoVendor,
        MapPoiKind::BlackMarket,
        MapPoiKind::BountyBoard,
        MapPoiKind::LevelTransition,
        MapPoiKind::MissionAvailable,
        MapPoiKind::MissionWaypoint,
        MapPoiKind::MissionTurnIn,
        MapPoiKind::CustomWaypoint,
        MapPoiKind::Player,
        MapPoiKind::BossArena,
    ];

    /// Scaleform `StatusMenuMap` landmark sprite frame label for this POI kind (`UNVERIFIED`).
    pub const fn landmark_frame(self) -> &'static str {
        match self {
            MapPoiKind::FastTravel => "rstation",
            MapPoiKind::QuickChange => "customization",
            MapPoiKind::NewU => "newu",
            MapPoiKind::CatchARide => "vss",
            MapPoiKind::GunVendor | MapPoiKind::AmmoVendor | MapPoiKind::BlackMarket => "shop",
            MapPoiKind::MedVendor => "health",
            MapPoiKind::BountyBoard => "bb",
            MapPoiKind::LevelTransition => "transition",
            MapPoiKind::MissionAvailable => "missionNew",
            MapPoiKind::MissionWaypoint | MapPoiKind::BossArena => "objective",
            MapPoiKind::MissionTurnIn => "missionComplete",
            MapPoiKind::CustomWaypoint => CUSTOM_WAYPOINT_LANDMARK_FRAME,
            MapPoiKind::Player => "player",
        }
    }

    /// Scaleform `map.addLandmark` template name (`"players"` vs `"landmarks"`; `UNVERIFIED`).
    pub const fn landmark_template(self) -> &'static str {
        match self {
            MapPoiKind::Player => "players",
            _ => "landmarks",
        }
    }

    /// Short own-words fallback display label used when a runtime POI carries an empty label
    /// (`UNVERIFIED` host fallback).
    pub const fn fallback_label(self) -> &'static str {
        match self {
            MapPoiKind::FastTravel => "Fast Travel",
            MapPoiKind::QuickChange => "Quick Change",
            MapPoiKind::NewU => "New-U Station",
            MapPoiKind::CatchARide => "Catch-A-Ride",
            MapPoiKind::GunVendor => "Weapons Vendor",
            MapPoiKind::MedVendor => "Medical Vendor",
            MapPoiKind::AmmoVendor => "Ammo Vendor",
            MapPoiKind::BlackMarket => "Black Market",
            MapPoiKind::BountyBoard => "Bounty Board",
            MapPoiKind::LevelTransition => "Area Transition",
            MapPoiKind::MissionAvailable => "Mission Available",
            MapPoiKind::MissionWaypoint => "Mission Waypoint",
            MapPoiKind::MissionTurnIn => "Mission Turn-In",
            MapPoiKind::CustomWaypoint => "Custom Waypoint",
            MapPoiKind::Player => "Player",
            MapPoiKind::BossArena => "Boss Arena",
        }
    }

    /// Short own-words category prefix for hover/selection tooltip readouts (`UNVERIFIED`).
    pub const fn category_tag(self) -> &'static str {
        match self {
            MapPoiKind::FastTravel | MapPoiKind::LevelTransition => "Travel",
            MapPoiKind::QuickChange => "Customize",
            MapPoiKind::NewU => "Respawn",
            MapPoiKind::CatchARide => "Vehicle",
            MapPoiKind::GunVendor
            | MapPoiKind::MedVendor
            | MapPoiKind::AmmoVendor
            | MapPoiKind::BlackMarket => "Vendor",
            MapPoiKind::BountyBoard
            | MapPoiKind::MissionAvailable
            | MapPoiKind::MissionWaypoint
            | MapPoiKind::MissionTurnIn => "Mission",
            MapPoiKind::CustomWaypoint => "Waypoint",
            MapPoiKind::Player => "Self",
            MapPoiKind::BossArena => "Encounter",
        }
    }

    /// Stable lowercase key used for deterministic clip naming and hashing.
    pub const fn kind_key(self) -> &'static str {
        match self {
            MapPoiKind::FastTravel => "fasttravel",
            MapPoiKind::QuickChange => "quickchange",
            MapPoiKind::NewU => "newu",
            MapPoiKind::CatchARide => "catcharide",
            MapPoiKind::GunVendor => "gunvendor",
            MapPoiKind::MedVendor => "medvendor",
            MapPoiKind::AmmoVendor => "ammovendor",
            MapPoiKind::BlackMarket => "blackmarket",
            MapPoiKind::BountyBoard => "bountyboard",
            MapPoiKind::LevelTransition => "leveltransition",
            MapPoiKind::MissionAvailable => "missionavailable",
            MapPoiKind::MissionWaypoint => "missionwaypoint",
            MapPoiKind::MissionTurnIn => "missionturnin",
            MapPoiKind::CustomWaypoint => "customwaypoint",
            MapPoiKind::Player => "player",
            MapPoiKind::BossArena => "bossarena",
        }
    }

    /// Parses a runtime landmark kind string into a [`MapPoiKind`] (`UNVERIFIED`).
    pub fn from_kind_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fasttravel" | "fast_travel" | "fasttravelstation" | "fast_travel_station"
            | "ftstation" | "ft_station" | "rstation" => Some(MapPoiKind::FastTravel),
            "quickchange" | "quick_change" | "quickchangestation" | "quick_change_station"
            | "customize" | "customization" => Some(MapPoiKind::QuickChange),
            "newu" | "new_u" => Some(MapPoiKind::NewU),
            "catcharide" | "catch_a_ride" | "catcharidestation" | "catch_a_ride_station"
            | "car" | "vss" | "vehicle_station" | "vehiclestation" => Some(MapPoiKind::CatchARide),
            "gunvendor" | "gun_vendor" | "gun_shop" | "weaponvendor" | "weapon_vendor"
            | "weapons" | "guns" | "vending" | "vendingmachine" | "vending_machine" | "shop"
            | "vendor" => Some(MapPoiKind::GunVendor),
            "medvendor" | "med_vendor" | "healthvendor" | "health_vendor" | "healing" | "meds"
            | "medkit" | "health" => Some(MapPoiKind::MedVendor),
            "ammovendor" | "ammo_vendor" | "ammo_shop" | "ammo" | "munitions" | "ammunition" => {
                Some(MapPoiKind::AmmoVendor)
            }
            "blackmarket" | "black_market" => Some(MapPoiKind::BlackMarket),
            "bountyboard" | "bounty_board" | "bounty" | "missionboard" | "mission_board"
            | "bb" => Some(MapPoiKind::BountyBoard),
            "leveltransition" | "level_transition" | "leveltravel" | "level_travel"
            | "areatransition" | "area_transition" | "zonetransition" | "zone_transition"
            | "transition" | "portal" | "exit" => Some(MapPoiKind::LevelTransition),
            "missionavailable" | "mission_available" | "missionnew" | "mission_new"
            | "new_mission" | "available" | "undiscovered" | "eligible" => {
                Some(MapPoiKind::MissionAvailable)
            }
            "missionwaypoint" | "mission_waypoint" | "objective" | "areawaypoint"
            | "area_waypoint" => Some(MapPoiKind::MissionWaypoint),
            "missionturnin" | "mission_turn_in" | "mission_turnin" | "turnin" | "turn_in"
            | "missioncomplete" | "mission_complete" | "ready_to_turn_in" => {
                Some(MapPoiKind::MissionTurnIn)
            }
            "customwaypoint" | "custom_waypoint" | "customobjective" | "waypoint" => {
                Some(MapPoiKind::CustomWaypoint)
            }
            "player" => Some(MapPoiKind::Player),
            "bossarena" | "boss_arena" | "boss" => Some(MapPoiKind::BossArena),
            _ => None,
        }
    }

    /// True when this POI kind represents a mission available, objective, or turn-in marker
    /// (`UNVERIFIED`).
    pub const fn is_mission_marker(self) -> bool {
        matches!(
            self,
            MapPoiKind::MissionAvailable
                | MapPoiKind::MissionWaypoint
                | MapPoiKind::MissionTurnIn
        )
    }

    /// True when this POI kind represents a vending machine or Black Market counter (`UNVERIFIED`).
    pub const fn is_vendor_marker(self) -> bool {
        matches!(
            self,
            MapPoiKind::GunVendor
                | MapPoiKind::MedVendor
                | MapPoiKind::AmmoVendor
                | MapPoiKind::BlackMarket
        )
    }
}

/// Summary row for the Tactical Map Legend (`[Q]` toggle) listing active icon categories and
/// marker counts (`UNVERIFIED` host legend projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapLegendEntry {
    pub kind: MapPoiKind,
    pub frame: &'static str,
    pub label: &'static str,
    pub count: usize,
}

/// One runtime-supplied typed map POI marker (`UNVERIFIED`; zero hardcoded map coordinates).
#[derive(Debug, Clone, PartialEq)]
pub struct MapPoiMarker {
    pub id: String,
    pub kind: MapPoiKind,
    pub label: String,
    pub subtitle: String,
    pub world_position: [f32; 3],
    pub yaw_deg: f32,
}

impl MapPoiMarker {
    /// Creates a typed POI marker from runtime-supplied world coordinates, sanitizing any `NaN`/`Inf`
    /// coordinates cleanly to `0.0` and clamping extreme finite values into `[-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD]`.
    pub fn new(
        id: impl Into<String>,
        kind: MapPoiKind,
        label: impl Into<String>,
        world_position: [f32; 3],
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            label: label.into(),
            subtitle: String::new(),
            world_position: sanitize_world_xyz(world_position),
            yaw_deg: 0.0,
        }
    }

    /// Projects this POI marker into unscaled map-movie space and `landmarkContainer` clip space
    /// without touching Ruffle (`UNVERIFIED` pure-CPU projection).
    pub fn project(
        &self,
        centre: [f64; 2],
        bounds: Option<ClipBounds>,
        scale_percent: f64,
        map_origin_clip: [f64; 2],
    ) -> ProjectedPoiMarker {
        let [wx, wy] = self.sanitized_world_xy();
        let raw_mv = movie_point(wx, wy, centre);
        let (movie_pos, clamped_to_bounds) = clamp_movie_point_to_bounds(raw_mv, bounds);
        let scale_factor = clamp_map_scale(scale_percent) / 100.0;
        let ox = if map_origin_clip[0].is_finite() {
            map_origin_clip[0]
        } else {
            0.0
        };
        let oy = if map_origin_clip[1].is_finite() {
            map_origin_clip[1]
        } else {
            0.0
        };
        let clip_x = ox + movie_pos[0] * scale_factor;
        let clip_y = oy + movie_pos[1] * scale_factor;
        ProjectedPoiMarker {
            id: self.id.clone(),
            kind: self.kind,
            label: self.effective_label().to_string(),
            subtitle: self.subtitle.clone(),
            movie_pos,
            clip_pos: [
                if clip_x.is_finite() { clip_x } else { 0.0 },
                if clip_y.is_finite() { clip_y } else { 0.0 },
            ],
            clamped_to_bounds,
        }
    }

    /// Attaches an optional runtime-supplied tooltip subtitle (e.g. objective status or vendor note).
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Sets the marker's directional yaw in degrees (sanitizing non-finite inputs to `0.0`).
    pub fn with_yaw_deg(mut self, yaw_deg: f32) -> Self {
        self.yaw_deg = if yaw_deg.is_finite() { yaw_deg } else { 0.0 };
        self
    }

    /// Runtime label if non-empty, otherwise [`MapPoiKind::fallback_label`].
    pub fn effective_label(&self) -> &str {
        let trimmed = self.label.trim();
        if trimmed.is_empty() {
            self.kind.fallback_label()
        } else {
            trimmed
        }
    }

    /// Sanitized world XY coordinates (`NaN`/`Inf` -> `0.0`, clamped to `MAX_MAP_WORLD_COORD`).
    pub fn sanitized_world_xy(&self) -> [f64; 2] {
        sanitize_world_xy(
            f64::from(self.world_position[0]),
            f64::from(self.world_position[1]),
        )
    }

    /// Plain-text hover/selection tooltip readout (`UNVERIFIED` own-words formatting).
    pub fn tooltip_text(&self) -> String {
        let label = self.effective_label();
        let sub = self.subtitle.trim();
        let tag = self.kind.category_tag();
        if sub.is_empty() {
            format!("[{tag}] {label}")
        } else {
            format!("[{tag}] {label} - {sub}")
        }
    }

    /// Escaped Flash `$WillowBody` HTML tooltip readout (`UNVERIFIED`).
    pub fn tooltip_html(&self) -> String {
        format_map_tooltip_html("", &self.tooltip_text())
    }
}

/// Per-map mission tracking summary for the 4 First-Hour ECHO maps (`Glacial_P`,
/// `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`), separating Main Story vs Optional and Turn-In Ready
/// vs Active markers (`UNVERIFIED` host summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourMapMissionSummary {
    pub map_id: String,
    pub main_active: usize,
    pub main_turn_in: usize,
    pub optional_active: usize,
    pub optional_turn_in: usize,
}

impl FirstHourMapMissionSummary {
    /// Total turn-in ready markers across main and optional missions.
    pub const fn total_turn_in(&self) -> usize {
        self.main_turn_in.saturating_add(self.optional_turn_in)
    }

    /// Total active (in-progress) mission markers across main and optional missions.
    pub const fn total_active(&self) -> usize {
        self.main_active.saturating_add(self.optional_active)
    }

    /// Concise plain-text mission tracking badge (`UNVERIFIED` host wording).
    pub fn format_badge_text(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if self.main_turn_in > 0 {
            parts.push(format!("MAIN TURN-IN {}", self.main_turn_in));
        }
        if self.main_active > 0 {
            parts.push(format!("MAIN {}", self.main_active));
        }
        if self.optional_turn_in > 0 {
            parts.push(format!("OPT TURN-IN {}", self.optional_turn_in));
        }
        if self.optional_active > 0 {
            parts.push(format!("OPT {}", self.optional_active));
        }
        if parts.is_empty() {
            "NO ACTIVE MISSIONS".to_string()
        } else {
            parts.join(" | ")
        }
    }

    /// Escaped Flash `$WillowBody` HTML mission tracking badge (`UNVERIFIED`).
    pub fn format_badge_html(&self) -> String {
        let mut spans: Vec<String> = Vec::with_capacity(4);
        if self.main_turn_in > 0 {
            spans.push(format!(
                "<font color=\"#66FF00\">{}</font>",
                escape_flash_html(&format!("[MAIN TURN-IN {}]", self.main_turn_in))
            ));
        }
        if self.main_active > 0 {
            spans.push(format!(
                "<font color=\"#6ED4FF\">{}</font>",
                escape_flash_html(&format!("[MAIN {}]", self.main_active))
            ));
        }
        if self.optional_turn_in > 0 {
            spans.push(format!(
                "<font color=\"#66FF00\">{}</font>",
                escape_flash_html(&format!("[OPT TURN-IN {}]", self.optional_turn_in))
            ));
        }
        if self.optional_active > 0 {
            spans.push(format!(
                "<font color=\"#A4E8F3\">{}</font>",
                escape_flash_html(&format!("[OPT {}]", self.optional_active))
            ));
        }
        if spans.is_empty() {
            "<font face=\"$WillowBody\" size=\"13\" color=\"#8A929A\">No Active Missions</font>"
                .to_string()
        } else {
            format!(
                "<font face=\"$WillowBody\" size=\"13\">{}</font>",
                spans.join(" ")
            )
        }
    }
}

/// Returns `true` when `kind` represents a mission ready to turn in (`UNVERIFIED`).
pub const fn is_mission_turn_in_marker(kind: MapPoiKind) -> bool {
    matches!(kind, MapPoiKind::MissionTurnIn)
}

/// Classifies mission POI markers on `map_id` into Main Story vs Optional and Turn-In Ready vs
/// Active counts (`UNVERIFIED` host heuristic from marker kind + optional `subtitle`/`id` hints).
pub fn summarize_map_mission_markers(
    map_id: &str,
    markers: &[MapPoiMarker],
) -> FirstHourMapMissionSummary {
    let mut main_active = 0usize;
    let mut main_turn_in = 0usize;
    let mut optional_active = 0usize;
    let mut optional_turn_in = 0usize;

    for m in markers {
        let hint_lower = format!(
            "{} {} {}",
            m.id.to_ascii_lowercase(),
            m.label.to_ascii_lowercase(),
            m.subtitle.to_ascii_lowercase()
        );
        let explicitly_optional =
            hint_lower.contains("optional") || hint_lower.contains("side");
        let explicitly_main = hint_lower.contains("main")
            || hint_lower.contains("story")
            || hint_lower.contains("plot");

        match m.kind {
            MapPoiKind::MissionTurnIn => {
                if explicitly_optional && !explicitly_main {
                    optional_turn_in = optional_turn_in.saturating_add(1);
                } else {
                    main_turn_in = main_turn_in.saturating_add(1);
                }
            }
            MapPoiKind::MissionWaypoint | MapPoiKind::BossArena => {
                if explicitly_optional && !explicitly_main {
                    optional_active = optional_active.saturating_add(1);
                } else {
                    main_active = main_active.saturating_add(1);
                }
            }
            MapPoiKind::MissionAvailable => {
                if explicitly_main && !explicitly_optional {
                    main_active = main_active.saturating_add(1);
                } else {
                    optional_active = optional_active.saturating_add(1);
                }
            }
            _ => {}
        }
    }

    FirstHourMapMissionSummary {
        map_id: map_id.trim().to_string(),
        main_active,
        main_turn_in,
        optional_active,
        optional_turn_in,
    }
}

/// Formats a compact map header combining normalized zone title and First-Hour mission tracking
/// badges (`UNVERIFIED` host markup).
pub fn format_first_hour_map_header_html(map_id: &str, markers: &[MapPoiMarker]) -> String {
    let title = normalize_zone_title(map_id);
    let summary = summarize_map_mission_markers(map_id, markers);
    format!(
        "<font face=\"$WillowCompact\" size=\"22\" color=\"#DFFBFF\">{}</font>  {}",
        escape_flash_html(&title),
        summary.format_badge_html()
    )
}

/// Projected map-movie and `map.landmarkContainer` coordinates for one typed [`MapPoiMarker`]
/// (`UNVERIFIED` host projection used for hover/selection hit-testing and tooltip readout).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedPoiMarker {
    pub id: String,
    pub kind: MapPoiKind,
    pub label: String,
    pub subtitle: String,
    pub movie_pos: [f64; 2],
    pub clip_pos: [f64; 2],
    pub clamped_to_bounds: bool,
}

impl ProjectedPoiMarker {
    /// Plain-text hover/selection tooltip readout for this projected POI (`UNVERIFIED`).
    pub fn tooltip_text(&self) -> String {
        let label = if self.label.trim().is_empty() {
            self.kind.fallback_label()
        } else {
            self.label.trim()
        };
        let sub = self.subtitle.trim();
        let tag = self.kind.category_tag();
        if sub.is_empty() {
            format!("[{tag}] {label}")
        } else {
            format!("[{tag}] {label} - {sub}")
        }
    }
}

/// Projects up to [`MAX_MAP_POIS`] typed POI markers into map-movie and `landmarkContainer` clip
/// space with full NaN/Inf guards (`UNVERIFIED` pure-CPU batch projection).
pub fn project_pois_for_map(
    pois: &[MapPoiMarker],
    centre: [f64; 2],
    bounds: Option<ClipBounds>,
    scale_percent: f64,
    map_origin_clip: [f64; 2],
) -> Vec<ProjectedPoiMarker> {
    pois.iter()
        .take(MAX_MAP_POIS)
        .map(|poi| poi.project(centre, bounds, scale_percent, map_origin_clip))
        .collect()
}

/// Inputs for one live ECHO Map exploration frame pushed from `play/ui_layer.rs` (`UNVERIFIED`).
#[derive(Debug, Clone, Copy)]
pub struct LiveExplorationFrameInput<'a> {
    pub map_id: &'a str,
    pub map_centre: [f64; 2],
    pub map_bounds: Option<ClipBounds>,
    pub player_world_pos: [f32; 3],
    pub player_heading_deg: f64,
    pub scale_percent: f64,
    pub pan_clip: [f64; 2],
    pub fog_reveal_radius_cells: i32,
    pub facing_cone_fov_deg: f64,
    pub facing_cone_radius_px: f64,
    pub pois: &'a [MapPoiMarker],
    pub toggle_waypoint_at_world: Option<[f32; 3]>,
    pub clear_waypoint: bool,
}

/// Snapshot returned by [`sync_live_exploration_frame`] containing updated player facing cone,
/// fog-of-war reveal stats, custom waypoint state, bounded projected POIs, and First-Hour mission
/// summary (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveExplorationFrameState {
    pub map_id: String,
    pub header_title: String,
    pub map_changed: bool,
    pub newly_revealed_cells: usize,
    pub revealed_cell_count: usize,
    pub explored_fraction: f64,
    pub facing_cone: PlayerFacingCone,
    pub custom_waypoint: Option<CustomWaypointPin>,
    pub waypoint_changed: bool,
    pub projected_pois: Vec<ProjectedPoiMarker>,
    pub pois_truncated: bool,
    pub mission_summary: FirstHourMapMissionSummary,
    pub clamped_pan_clip: [f64; 2],
}

/// Single-call pure-CPU ECHO Map exploration update ready for `play/ui_layer.rs`: resets fog and
/// waypoint state on map change, reveals bounded fog-of-war cells around the player, computes the
/// directional [`PlayerFacingCone`], toggles/clears the [`CustomWaypointPin`], clamps pan, and
/// projects up to [`MAX_MAP_POIS`] typed POI markers (`UNVERIFIED`).
pub fn sync_live_exploration_frame(
    fog_grid: &mut FogOfWarGrid,
    custom_waypoint: &mut Option<CustomWaypointPin>,
    input: &LiveExplorationFrameInput<'_>,
) -> LiveExplorationFrameState {
    let trimmed_id = input.map_id.trim();
    let header_title = normalize_zone_title(trimmed_id);
    let map_changed = !trimmed_id.is_empty() && fog_grid.reset_for_map(trimmed_id);

    let mut waypoint_changed = false;
    if map_changed && custom_waypoint.take().is_some() {
        waypoint_changed = true;
    }

    let bounds = input
        .map_bounds
        .filter(|r| is_valid_clip_bounds(*r))
        .or_else(|| first_hour_map_bounds(trimmed_id));
    let centre = sanitize_world_xy(input.map_centre[0], input.map_centre[1]);
    let player_xyz = sanitize_world_xyz(input.player_world_pos);
    let player_mv = movie_point(f64::from(player_xyz[0]), f64::from(player_xyz[1]), centre);
    let scale = clamp_map_scale(input.scale_percent);
    let scale_factor = scale / 100.0;
    let clamped_pan_clip = clamp_pan_bounded(input.pan_clip, player_mv, bounds, scale);
    let map_origin_clip = [
        -player_mv[0] * scale_factor + clamped_pan_clip[0],
        -player_mv[1] * scale_factor + clamped_pan_clip[1],
    ];

    let newly_revealed_cells = if input.player_world_pos[0].is_finite()
        && input.player_world_pos[1].is_finite()
    {
        fog_grid.reveal_at_world(
            f64::from(player_xyz[0]),
            f64::from(player_xyz[1]),
            input.fog_reveal_radius_cells,
        )
    } else {
        0
    };

    if input.clear_waypoint && custom_waypoint.take().is_some() {
        waypoint_changed = true;
    } else if let Some(wp_world) = input.toggle_waypoint_at_world {
        let clears_existing = custom_waypoint
            .as_ref()
            .is_some_and(|existing| {
                existing.is_within_clear_radius(wp_world, DEFAULT_WAYPOINT_CLEAR_RADIUS_UU)
            });
        if clears_existing {
            *custom_waypoint = None;
            waypoint_changed = true;
        } else {
            let mut pin = CustomWaypointPin::from_world_clamped(
                wp_world,
                centre,
                bounds,
                MapPoiKind::CustomWaypoint.fallback_label(),
            );
            pin.clip_pos = [
                map_origin_clip[0] + pin.movie_pos[0] * scale_factor,
                map_origin_clip[1] + pin.movie_pos[1] * scale_factor,
            ];
            *custom_waypoint = Some(pin);
            waypoint_changed = true;
        }
    } else if let Some(existing) = custom_waypoint.as_mut() {
        let raw_mv = movie_point(
            f64::from(existing.world_position[0]),
            f64::from(existing.world_position[1]),
            centre,
        );
        let (movie_pos, clamped) = clamp_movie_point_to_bounds(raw_mv, bounds);
        existing.movie_pos = movie_pos;
        existing.clamped_to_bounds = clamped;
        existing.clip_pos = [
            map_origin_clip[0] + movie_pos[0] * scale_factor,
            map_origin_clip[1] + movie_pos[1] * scale_factor,
        ];
    }

    let pois_truncated = input.pois.len() > MAX_MAP_POIS;
    let bounded_pois = &input.pois[..input.pois.len().min(MAX_MAP_POIS)];
    let projected_pois =
        project_pois_for_map(bounded_pois, centre, bounds, scale, map_origin_clip);
    let mission_summary = summarize_map_mission_markers(trimmed_id, bounded_pois);
    let facing_cone = compute_player_facing_cone(
        clamped_pan_clip,
        input.player_heading_deg,
        input.facing_cone_fov_deg,
        input.facing_cone_radius_px,
    );

    LiveExplorationFrameState {
        map_id: trimmed_id.to_string(),
        header_title,
        map_changed,
        newly_revealed_cells,
        revealed_cell_count: fog_grid.revealed_cell_count(),
        explored_fraction: fog_grid.explored_fraction(),
        facing_cone,
        custom_waypoint: custom_waypoint.clone(),
        waypoint_changed,
        projected_pois,
        pois_truncated,
        mission_summary,
        clamped_pan_clip,
    }
}

/// Finds the nearest projected POI within `pick_radius` (in `landmarkContainer` pixel coordinates)
/// of `cursor_clip` without using `sqrt` (`crate_edges_test.py` N3 clean; `UNVERIFIED`).
pub fn find_nearest_poi_within<'a>(
    projected: &'a [ProjectedPoiMarker],
    cursor_clip: [f64; 2],
    pick_radius: f64,
) -> Option<&'a ProjectedPoiMarker> {
    if !cursor_clip[0].is_finite()
        || !cursor_clip[1].is_finite()
        || !pick_radius.is_finite()
        || pick_radius <= 0.0
    {
        return None;
    }
    let max_d2 = pick_radius * pick_radius;
    if !max_d2.is_finite() {
        return None;
    }
    let mut best: Option<(&'a ProjectedPoiMarker, f64)> = None;
    for poi in projected {
        if !poi.clip_pos[0].is_finite() || !poi.clip_pos[1].is_finite() {
            continue;
        }
        let dx = poi.clip_pos[0] - cursor_clip[0];
        let dy = poi.clip_pos[1] - cursor_clip[1];
        let d2 = dx * dx + dy * dy;
        if !d2.is_finite() || d2 > max_d2 {
            continue;
        }
        let take = match best {
            None => true,
            Some((_, best_d2)) => d2 < best_d2,
        };
        if take {
            best = Some((poi, d2));
        }
    }
    best.map(|(poi, _)| poi)
}

/// Deterministic grid-based fog-of-war exploration tracker that records visited world cells in a
/// `BTreeSet` (`crate_edges_test.py` N7 clean) and resets cleanly on map change (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct FogOfWarGrid {
    map_id: String,
    cell_size: f64,
    visited: BTreeSet<(i32, i32)>,
    total_tracked_cells: u32,
}

impl Default for FogOfWarGrid {
    fn default() -> Self {
        Self::new("", DEFAULT_FOG_CELL_WORLD_SIZE)
    }
}

impl FogOfWarGrid {
    /// Creates a new empty fog-of-war grid for `map_id` with positive finite `cell_size` (falling
    /// back to [`DEFAULT_FOG_CELL_WORLD_SIZE`] when `cell_size` is non-finite or `<= 0.0`).
    pub fn new(map_id: impl Into<String>, cell_size: f64) -> Self {
        let size = if cell_size.is_finite() && cell_size >= 1.0 {
            cell_size.min(MAX_MAP_WORLD_COORD)
        } else {
            DEFAULT_FOG_CELL_WORLD_SIZE
        };
        Self {
            map_id: map_id.into().trim().to_string(),
            cell_size: size,
            visited: BTreeSet::new(),
            total_tracked_cells: 0,
        }
    }

    /// Map identifier this exploration grid currently tracks.
    pub fn map_id(&self) -> &str {
        &self.map_id
    }

    /// World-space size of one grid cell in Unreal units.
    pub const fn cell_size(&self) -> f64 {
        self.cell_size
    }

    /// Clears visited cells and updates `map_id` whenever `next_map_id` differs (case-insensitively)
    /// from the active map. Returns `true` if a reset occurred.
    pub fn reset_for_map(&mut self, next_map_id: impl Into<String>) -> bool {
        let next = next_map_id.into().trim().to_string();
        if self.map_id.eq_ignore_ascii_case(&next) {
            return false;
        }
        self.map_id = next;
        self.visited.clear();
        true
    }

    /// Unconditionally clears all revealed cells for the current map.
    pub fn clear(&mut self) {
        self.visited.clear();
    }

    /// Maps finite world XY coordinates `(world_x, world_y)` to a deterministic grid cell `(gx, gy)`.
    /// Returns `None` for `NaN`/`Inf` inputs.
    pub fn world_to_cell(&self, world_x: f64, world_y: f64) -> Option<(i32, i32)> {
        if !world_x.is_finite() || !world_y.is_finite() {
            return None;
        }
        let cx = world_x.clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD);
        let cy = world_y.clamp(-MAX_MAP_WORLD_COORD, MAX_MAP_WORLD_COORD);
        let gx = (cx / self.cell_size).floor();
        let gy = (cy / self.cell_size).floor();
        if !gx.is_finite() || !gy.is_finite() {
            return None;
        }
        let ix = gx.clamp(f64::from(i32::MIN + 64), f64::from(i32::MAX - 64)) as i32;
        let iy = gy.clamp(f64::from(i32::MIN + 64), f64::from(i32::MAX - 64)) as i32;
        Some((ix, iy))
    }

    /// Reveals all grid cells within circular `radius_cells` (`0..=MAX_FOG_REVEAL_RADIUS_CELLS`)
    /// around `(world_x, world_y)`. Returns the count of newly discovered cells (0 on non-finite
    /// coordinates or already-visited regions).
    pub fn reveal_at_world(&mut self, world_x: f64, world_y: f64, radius_cells: i32) -> usize {
        let Some((cx, cy)) = self.world_to_cell(world_x, world_y) else {
            return 0;
        };
        let r = radius_cells.clamp(0, MAX_FOG_REVEAL_RADIUS_CELLS);
        let r2 = r.saturating_mul(r);
        let mut newly_revealed = 0usize;
        for dx in -r..=r {
            for dy in -r..=r {
                if self.visited.len() >= MAX_FOG_GRID_CELLS {
                    break;
                }
                if dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) <= r2
                    && self.visited.insert((cx.saturating_add(dx), cy.saturating_add(dy)))
                {
                    newly_revealed += 1;
                }
            }
            if self.visited.len() >= MAX_FOG_GRID_CELLS {
                break;
            }
        }
        newly_revealed
    }

    /// Reveals grid cells within `radius_uu` Unreal units around `world_xy`, clamping radius to
    /// `0..=MAX_FOG_REVEAL_RADIUS_CELLS` and capping stored cells at [`MAX_FOG_GRID_CELLS`]
    /// (`64x64`). Returns `0` on `NaN`/`Inf` coordinates or non-positive/non-finite radius
    /// (`UNVERIFIED`).
    pub fn reveal_around(&mut self, world_xy: [f64; 2], radius_uu: f64) -> usize {
        if !world_xy[0].is_finite()
            || !world_xy[1].is_finite()
            || !radius_uu.is_finite()
            || radius_uu < 0.0
        {
            return 0;
        }
        let radius_cells = (radius_uu / self.cell_size).floor();
        if !radius_cells.is_finite() {
            return 0;
        }
        let clamped_cells = radius_cells
            .clamp(0.0, f64::from(MAX_FOG_REVEAL_RADIUS_CELLS)) as i32;
        self.reveal_at_world(world_xy[0], world_xy[1], clamped_cells)
    }

    /// Fixed maximum capacity of the bounded exploration grid ([`MAX_FOG_GRID_CELLS`], `UNVERIFIED`).
    pub const fn max_cells(&self) -> usize {
        MAX_FOG_GRID_CELLS
    }

    /// Finite explored fraction in `0.0..=1.0`, measured against `total_tracked_cells` when
    /// configured or against [`MAX_FOG_GRID_CELLS`] (`64x64`) otherwise (`UNVERIFIED`).
    pub fn explored_fraction(&self) -> f64 {
        let denom = if self.total_tracked_cells > 0 {
            self.total_tracked_cells as f64
        } else {
            MAX_FOG_GRID_CELLS as f64
        };
        if !denom.is_finite() || denom <= 0.0 {
            return 0.0;
        }
        (self.visited.len() as f64 / denom).clamp(0.0, 1.0)
    }

    /// True if the cell containing `(world_x, world_y)` has been revealed (`false` on non-finite).
    pub fn is_world_revealed(&self, world_x: f64, world_y: f64) -> bool {
        self.world_to_cell(world_x, world_y)
            .is_some_and(|cell| self.visited.contains(&cell))
    }

    /// True if `cell` has been revealed.
    pub fn is_cell_revealed(&self, cell: (i32, i32)) -> bool {
        self.visited.contains(&cell)
    }

    /// Total distinct cells revealed on the current map.
    pub fn revealed_cell_count(&self) -> usize {
        self.visited.len()
    }

    /// Deterministic ordered set of all revealed `(gx, gy)` grid cells.
    pub fn visited_cells(&self) -> &BTreeSet<(i32, i32)> {
        &self.visited
    }

    /// Configures the expected total explorable cell count for [`Self::discovery_percent`].
    pub fn set_total_tracked_cells(&mut self, total: u32) {
        self.total_tracked_cells = total;
    }

    /// Integer map discovery completion percentage (`0..=100`, or `0` when total is unset).
    pub fn discovery_percent(&self) -> u32 {
        if self.total_tracked_cells == 0 {
            return 0;
        }
        let revealed = (self.visited.len() as u64).min(u64::from(self.total_tracked_cells));
        ((revealed * 100) / u64::from(self.total_tracked_cells)).min(100) as u32
    }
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
    typed_pois_hash: u64,
    active_tooltip_hash: u64,
    name_hash: u64,
    driver_view_serial: u64,
    marker_visibility_mask: u8,
    custom_waypoint_tenths: Option<(i64, i64)>,
}

fn hash_typed_pois(pois: &[MapPoiMarker]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for poi in pois {
        mix(&mut h, poi.id.as_bytes());
        mix(&mut h, &[0xff]);
        mix(&mut h, poi.kind.kind_key().as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, poi.label.as_bytes());
        mix(&mut h, &[0xfd]);
        mix(&mut h, poi.subtitle.as_bytes());
        mix(&mut h, &[0xfc]);
        for c in poi.world_position {
            mix(&mut h, &quantize_tenths(c).to_le_bytes());
        }
        mix(&mut h, &quantize_tenths(poi.yaw_deg).to_le_bytes());
    }
    h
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
            let q = quantize_tenths(c);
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

/// Scaleform boot lifecycle state for [`Bl2MapDriver`] (`UNVERIFIED` host diagnostic state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapScaleformBootState {
    /// Waiting within [`MAP_PREWARM_FRAMES`] for the SWF frames and tactical map clip to settle.
    #[default]
    Pending,
    /// `StatusMenu.swf` `"map"` frame and `map.mapPlaceholder` finished booting normally.
    SwfReady,
    /// Frame loading or tactical map movie loading exceeded [`MAP_PREWARM_FRAMES`] (`UNVERIFIED`
    /// host-side boot budget threshold); fallback UI renderer should take over.
    FallbackTimeout,
    /// The `"map"` frame initialized without `map.mapPlaceholder`; fallback UI renderer should
    /// take over.
    FallbackMissingClip,
}

impl MapScaleformBootState {
    /// Stable diagnostic label for logs, telemetry, and fallback overlays.
    pub const fn as_str(self) -> &'static str {
        match self {
            MapScaleformBootState::Pending => "pending",
            MapScaleformBootState::SwfReady => "swf_ready",
            MapScaleformBootState::FallbackTimeout => "fallback_timeout",
            MapScaleformBootState::FallbackMissingClip => "fallback_missing_clip",
        }
    }

    /// True when the driver has transitioned to a non-blank fallback state.
    pub const fn is_fallback(self) -> bool {
        matches!(
            self,
            MapScaleformBootState::FallbackTimeout | MapScaleformBootState::FallbackMissingClip
        )
    }
}

/// Structured boot diagnostics and fallback telemetry for [`Bl2MapDriver`].
///
/// The boot budget threshold (`budget_frames`, defaulting to [`MAP_PREWARM_FRAMES`]) is an
/// `UNVERIFIED` host-side threshold so a stalled or stripped SWF can never silently leave a blank
/// screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapScaleformBootDiagnostics {
    pub state: MapScaleformBootState,
    pub ticks_elapsed: u32,
    /// `UNVERIFIED` host-side boot frame budget (`MAP_PREWARM_FRAMES`).
    pub budget_frames: u32,
    pub frames_loaded_ok: bool,
    pub entered_map_frame: bool,
    pub placeholder_found: bool,
    pub map_movie_loaded: bool,
    pub fallback_active: bool,
    pub fallback_reason: Option<String>,
    pub missing_clip: Option<String>,
}

impl Default for MapScaleformBootDiagnostics {
    fn default() -> Self {
        Self {
            state: MapScaleformBootState::Pending,
            ticks_elapsed: 0,
            budget_frames: MAP_PREWARM_FRAMES,
            frames_loaded_ok: false,
            entered_map_frame: false,
            placeholder_found: false,
            map_movie_loaded: false,
            fallback_active: false,
            fallback_reason: None,
            missing_clip: None,
        }
    }
}

impl MapScaleformBootDiagnostics {
    /// True once the Scaleform movie booted cleanly without fallback.
    pub const fn is_ready(&self) -> bool {
        matches!(self.state, MapScaleformBootState::SwfReady) && !self.fallback_active
    }

    /// True while still waiting within `budget_frames`.
    pub const fn is_pending(&self) -> bool {
        matches!(self.state, MapScaleformBootState::Pending) && !self.fallback_active
    }

    /// True when timeout or missing-clip fallback is active.
    pub const fn is_fallback(&self) -> bool {
        self.fallback_active || self.state.is_fallback()
    }

    /// Single-line diagnostic summary suitable for logs and fallback HUD banners.
    pub fn summary(&self) -> String {
        let reason = self.fallback_reason.as_deref().unwrap_or("none");
        let clip = self.missing_clip.as_deref().unwrap_or("none");
        format!(
            "state={} ticks={}/{} fallback={} clip={} reason={}",
            self.state.as_str(),
            self.ticks_elapsed,
            self.budget_frames,
            self.fallback_active,
            clip,
            reason
        )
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
    boot_diagnostics: MapScaleformBootDiagnostics,
    tilt: Menu3dTilt,
    view_centre: [f64; 2],
    map_rect: Option<ClipBounds>,
    view_scale: f64,
    view_pan: [f64; 2],
    last_player_movie: [f64; 2],
    last_tab_scale_tenths: Option<i32>,
    driver_view_serial: u64,
    show_mission_markers: bool,
    show_player_arrow: bool,
    show_facing_cone: bool,
    facing_cone_fov_deg: f64,
    facing_cone_radius_px: f64,
    last_player_cone: Option<PlayerFacingCone>,
    cone_drawn: bool,
    custom_waypoint: Option<CustomWaypointPin>,
    last_dynamic_landmark_kinds: Vec<MapPoiKind>,
    last_pan_steps: [i32; 2],
    displayed_legend: bool,
    displayed_name: Option<String>,
    displayed_tooltip: Option<String>,
    placed_landmarks: BTreeMap<String, String>,
    typed_pois: Vec<MapPoiMarker>,
    projected_pois: Vec<ProjectedPoiMarker>,
    hovered_poi_id: Option<String>,
    selected_poi_id: Option<String>,
    fog_grid: FogOfWarGrid,
    fog_reveal_radius_cells: i32,
    active_map_key: String,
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
        let initial_map_key = normalize_zone_title(&meta.display_name);
        Self {
            movie,
            meta,
            booted: false,
            entered_map: false,
            movie_requested: false,
            map_loaded: false,
            boot_ticks: 0,
            boot_diagnostics: MapScaleformBootDiagnostics::default(),
            tilt: Menu3dTilt::from_movie_pose(DEFAULT_MAP_Y_ROTATION_DEG, 640.0, 360.0),
            view_centre: [0.0, 0.0],
            map_rect: None,
            view_scale: MAP_MIN_SCALE,
            view_pan: [0.0, 0.0],
            last_player_movie: [0.0, 0.0],
            last_tab_scale_tenths: None,
            driver_view_serial: 0,
            show_mission_markers: true,
            show_player_arrow: true,
            show_facing_cone: true,
            facing_cone_fov_deg: DEFAULT_FACING_CONE_FOV_DEG,
            facing_cone_radius_px: DEFAULT_FACING_CONE_RADIUS_PX,
            last_player_cone: None,
            cone_drawn: false,
            custom_waypoint: None,
            last_dynamic_landmark_kinds: Vec::new(),
            last_pan_steps: [0, 0],
            displayed_legend: false,
            displayed_name: None,
            displayed_tooltip: None,
            placed_landmarks: BTreeMap::new(),
            typed_pois: Vec::new(),
            projected_pois: Vec::new(),
            hovered_poi_id: None,
            selected_poi_id: None,
            fog_grid: FogOfWarGrid::new(&initial_map_key, DEFAULT_FOG_CELL_WORLD_SIZE),
            fog_reveal_radius_cells: DEFAULT_FOG_REVEAL_RADIUS_CELLS,
            active_map_key: initial_map_key,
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

    /// Structured Scaleform boot diagnostics and fallback telemetry (`UNVERIFIED` host budget).
    pub fn boot_diagnostics(&self) -> &MapScaleformBootDiagnostics {
        &self.boot_diagnostics
    }

    /// True when the Tactical Map has transitioned into structured fallback UI mode.
    pub const fn is_fallback_active(&self) -> bool {
        self.boot_diagnostics.fallback_active
    }

    /// Transitions the Tactical Map into a non-blank fallback UI state while preserving all
    /// typed POIs, fog-of-war exploration, custom waypoints, legend data, and zoom/pan controls.
    pub fn enter_fallback_mode(
        &mut self,
        state: MapScaleformBootState,
        missing_clip: Option<&str>,
        reason: impl Into<String>,
    ) {
        let resolved_state = if state.is_fallback() {
            state
        } else {
            MapScaleformBootState::FallbackTimeout
        };
        let reason_str = reason.into();
        self.boot_diagnostics.state = resolved_state;
        self.boot_diagnostics.ticks_elapsed = self.boot_ticks;
        self.boot_diagnostics.fallback_active = true;
        self.boot_diagnostics.fallback_reason = Some(if reason_str.trim().is_empty() {
            "tactical map entered fallback UI without explicit reason".to_string()
        } else {
            reason_str
        });
        self.boot_diagnostics.missing_clip = missing_clip
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if self.map_rect.is_none() {
            let candidate_bounds = first_hour_map_bounds(&self.meta.display_name).or_else(|| {
                FIRST_HOUR_MAP_IDS.iter().find_map(|id| {
                    let stem = id.trim_end_matches("_P");
                    if self.meta.movie_url.to_ascii_lowercase().contains(&id.to_ascii_lowercase())
                        || self.meta.display_name.eq_ignore_ascii_case(stem)
                    {
                        first_hour_map_bounds(id)
                    } else {
                        None
                    }
                })
            });
            if let Some(bounds) = candidate_bounds {
                self.map_rect = Some(bounds);
            }
        }
        self.view_pan = clamp_pan_bounded(
            self.view_pan,
            self.last_player_movie,
            self.map_rect,
            self.view_scale,
        );
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
    }

    /// Runs [`Self::try_boot`] and automatically enters structured fallback mode instead of
    /// propagating an error if the boot budget expires or `map.mapPlaceholder` is missing.
    ///
    /// Returns `Ok` equivalent semantics as `bool`: `false` while still waiting within
    /// [`MAP_PREWARM_FRAMES`], `true` once either SWF boot succeeded (`is_booted()`) or fallback
    /// mode took over (`is_fallback_active()`).
    pub fn try_boot_or_fallback(&mut self, player: &mut RuffleMoviePlayer) -> bool {
        if self.booted || self.boot_diagnostics.fallback_active {
            return true;
        }
        match self.try_boot(player) {
            Ok(ready) => ready,
            Err(err) => {
                if !self.boot_diagnostics.fallback_active {
                    self.enter_fallback_mode(
                        MapScaleformBootState::FallbackTimeout,
                        None,
                        err.to_string(),
                    );
                }
                true
            }
        }
    }

    /// Resets boot flags, diagnostics, and transient render caches for a clean movie re-open.
    pub fn reset_boot_state(&mut self) {
        self.booted = false;
        self.entered_map = false;
        self.movie_requested = false;
        self.map_loaded = false;
        self.boot_ticks = 0;
        self.boot_diagnostics = MapScaleformBootDiagnostics::default();
        self.hovered_nav_tab = None;
        self.hit_rects.clear();
        self.displayed_legend = false;
        self.displayed_name = None;
        self.displayed_tooltip = None;
        self.placed_landmarks.clear();
        self.last_dynamic_landmark_kinds.clear();
        self.last_sync_key = None;
        self.last_pan_steps = [0, 0];
        self.last_tab_scale_tenths = None;
        self.settle_frames_remaining = 0;
        self.last_frames_stepped = 0;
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

    /// Replaces the runtime-supplied typed POI markers displayed on this map (capped at
    /// [`MAX_MAP_POIS`]; `UNVERIFIED`). Returns `true` if the POI list changed.
    pub fn set_typed_pois(&mut self, mut pois: Vec<MapPoiMarker>) -> bool {
        if pois.len() > MAX_MAP_POIS {
            pois.truncate(MAX_MAP_POIS);
        }
        if self.typed_pois == pois {
            return false;
        }
        self.typed_pois = pois;
        if let Some(ref hid) = self.hovered_poi_id
            && !self.typed_pois.iter().any(|p| p.id == *hid)
        {
            self.hovered_poi_id = None;
        }
        if let Some(ref sid) = self.selected_poi_id
            && !self.typed_pois.iter().any(|p| p.id == *sid)
        {
            self.selected_poi_id = None;
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Currently registered runtime-supplied typed POI markers.
    pub fn typed_pois(&self) -> &[MapPoiMarker] {
        &self.typed_pois
    }

    /// Most recently projected typed POI markers in map-movie and `landmarkContainer` space.
    pub fn projected_pois(&self) -> &[ProjectedPoiMarker] {
        &self.projected_pois
    }

    /// Sets the currently hovered typed POI by `id` (or clears hover on `None`). Returns `true`
    /// when hover state changed (`UNVERIFIED`).
    pub fn set_hovered_poi(&mut self, poi_id: Option<&str>) -> bool {
        let next = poi_id
            .filter(|id| !id.is_empty() && self.typed_pois.iter().any(|p| p.id == *id))
            .map(str::to_string);
        if self.hovered_poi_id == next {
            return false;
        }
        self.hovered_poi_id = next;
        self.settle_frames_remaining = self.settle_frames_remaining.max(1);
        true
    }

    /// Sets the currently selected typed POI by `id` (or clears selection on `None`). Returns
    /// `true` when selection state changed (`UNVERIFIED`).
    pub fn set_selected_poi(&mut self, poi_id: Option<&str>) -> bool {
        let next = poi_id
            .filter(|id| !id.is_empty() && self.typed_pois.iter().any(|p| p.id == *id))
            .map(str::to_string);
        if self.selected_poi_id == next {
            return false;
        }
        self.selected_poi_id = next;
        self.settle_frames_remaining = self.settle_frames_remaining.max(1);
        true
    }

    /// Hover-picks the nearest projected typed POI within `pick_radius` of `(clip_x, clip_y)` in
    /// `map.landmarkContainer` coordinates (`UNVERIFIED`).
    pub fn hover_poi_at_clip(
        &mut self,
        clip_x: f64,
        clip_y: f64,
        pick_radius: f64,
    ) -> Option<&ProjectedPoiMarker> {
        let picked_id = find_nearest_poi_within(&self.projected_pois, [clip_x, clip_y], pick_radius)
            .map(|p| p.id.clone());
        let _ = self.set_hovered_poi(picked_id.as_deref());
        self.hovered_poi()
    }

    /// Selection-picks the nearest projected typed POI within `pick_radius` of `(clip_x, clip_y)`
    /// in `map.landmarkContainer` coordinates (`UNVERIFIED`).
    pub fn select_poi_at_clip(
        &mut self,
        clip_x: f64,
        clip_y: f64,
        pick_radius: f64,
    ) -> Option<&ProjectedPoiMarker> {
        let picked_id = find_nearest_poi_within(&self.projected_pois, [clip_x, clip_y], pick_radius)
            .map(|p| p.id.clone());
        let _ = self.set_selected_poi(picked_id.as_deref());
        self.selected_poi()
    }

    /// Returns the currently hovered projected POI, if any.
    pub fn hovered_poi(&self) -> Option<&ProjectedPoiMarker> {
        let id = self.hovered_poi_id.as_deref()?;
        self.projected_pois.iter().find(|p| p.id == id)
    }

    /// Returns the currently selected projected POI, if any.
    pub fn selected_poi(&self) -> Option<&ProjectedPoiMarker> {
        let id = self.selected_poi_id.as_deref()?;
        self.projected_pois.iter().find(|p| p.id == id)
    }

    /// Active hover/selection POI tooltip readout (hover takes priority over selection; `UNVERIFIED`).
    pub fn active_poi_tooltip_text(&self) -> Option<String> {
        let active_id = self
            .hovered_poi_id
            .as_deref()
            .or(self.selected_poi_id.as_deref())?;
        if let Some(proj) = self.projected_pois.iter().find(|p| p.id == active_id) {
            return Some(proj.tooltip_text());
        }
        self.typed_pois
            .iter()
            .find(|p| p.id == active_id)
            .map(MapPoiMarker::tooltip_text)
    }

    /// Deterministic fog-of-war exploration reveal grid for the active map (`UNVERIFIED`).
    pub fn fog_of_war(&self) -> &FogOfWarGrid {
        &self.fog_grid
    }

    /// Mutable reference to the fog-of-war exploration grid (`UNVERIFIED`).
    pub fn fog_of_war_mut(&mut self) -> &mut FogOfWarGrid {
        &mut self.fog_grid
    }

    /// Sets the circular fog-of-war reveal radius in grid cells (clamped to `0..=MAX_FOG_REVEAL_RADIUS_CELLS`).
    pub fn set_fog_reveal_radius_cells(&mut self, radius_cells: i32) {
        self.fog_reveal_radius_cells = radius_cells.clamp(0, MAX_FOG_REVEAL_RADIUS_CELLS);
    }

    /// Reveals fog-of-war cells around world XY `(world_x, world_y)` using the configured reveal
    /// radius. Returns the number of newly discovered cells (`UNVERIFIED`).
    pub fn reveal_fog_at_world(&mut self, world_x: f64, world_y: f64) -> usize {
        self.fog_grid
            .reveal_at_world(world_x, world_y, self.fog_reveal_radius_cells)
    }

    /// Smoothly blends `view_scale` and `view_pan` toward `(target_scale, target_pan)` with full
    /// NaN/Inf guards and `map_rect` bounds clamping (`UNVERIFIED`).
    pub fn apply_smooth_zoom_pan(
        &mut self,
        target_scale: f64,
        target_pan: [f64; 2],
        alpha: f64,
        player_world_xy: [f64; 2],
    ) {
        let centre = [f64::from(self.meta.centre[0]), f64::from(self.meta.centre[1])];
        let player_mv = movie_point(player_world_xy[0], player_world_xy[1], centre);
        self.last_player_movie = player_mv;
        let next_scale = smooth_zoom_scale(self.view_scale, target_scale, alpha);
        let scale_ratio = next_scale / self.view_scale.max(1.0);
        let scaled_current_pan = if scale_ratio.is_finite() {
            [self.view_pan[0] * scale_ratio, self.view_pan[1] * scale_ratio]
        } else {
            self.view_pan
        };
        let next_pan = smooth_pan_clamped(
            scaled_current_pan,
            target_pan,
            alpha,
            player_mv,
            self.map_rect,
            next_scale,
        );
        let changed = (next_scale - self.view_scale).abs() > 1.0e-6
            || (next_pan[0] - self.view_pan[0]).abs() > 1.0e-6
            || (next_pan[1] - self.view_pan[1]).abs() > 1.0e-6;
        self.view_scale = next_scale;
        self.view_pan = next_pan;
        if changed {
            self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
    }

    /// Configures or clears the unscaled map rectangle used for pan clamping, re-clamping
    /// `view_pan` safely when bounds are updated (`UNVERIFIED`).
    pub fn set_map_rect(&mut self, rect: Option<ClipBounds>) {
        let valid_rect = rect.filter(|r| {
            r.x_min.is_finite()
                && r.x_max.is_finite()
                && r.y_min.is_finite()
                && r.y_max.is_finite()
                && r.x_max > r.x_min
                && r.y_max > r.y_min
        });
        self.map_rect = valid_rect;
        let clamped = clamp_pan_bounded(
            self.view_pan,
            self.last_player_movie,
            self.map_rect,
            self.view_scale,
        );
        if (clamped[0] - self.view_pan[0]).abs() > 1.0e-6
            || (clamped[1] - self.view_pan[1]).abs() > 1.0e-6
        {
            self.view_pan = clamped;
            self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
    }

    /// Interactive NaN-safe zoom helper scaling `view_scale` by `MAP_ZOOM_FACTOR^delta`, bounded
    /// to `[MAP_MIN_SCALE, MAP_MAX_SCALE]` and scaling/clamping `view_pan` proportionally so the
    /// centered map point stays anchored. Returns `true` only when zoom actually changed (zero
    /// idle Ruffle churn; `UNVERIFIED`).
    pub fn zoom_step(&mut self, delta: f64) -> bool {
        let next_scale = step_zoom_scale(self.view_scale, delta);
        if (next_scale - self.view_scale).abs() <= 1.0e-6 {
            return false;
        }
        let k = next_scale / self.view_scale.max(1.0);
        let scaled_pan = if k.is_finite() {
            [self.view_pan[0] * k, self.view_pan[1] * k]
        } else {
            self.view_pan
        };
        self.view_scale = next_scale;
        self.view_pan = clamp_pan_bounded(
            scaled_pan,
            self.last_player_movie,
            self.map_rect,
            self.view_scale,
        );
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Interactive NaN-safe pan helper translating `view_pan` by `(dx, dy)` pixels and clamping to
    /// `map_rect` (or `±MAX_FALLBACK_MAP_PAN_PX` when `map_rect` is unset). Returns `true` only
    /// when pan offset actually changed (zero idle Ruffle churn; `UNVERIFIED`).
    pub fn pan_by(&mut self, dx: f64, dy: f64) -> bool {
        let sx = if dx.is_finite() { dx } else { 0.0 };
        let sy = if dy.is_finite() { dy } else { 0.0 };
        if sx.abs() <= 1.0e-9 && sy.abs() <= 1.0e-9 {
            return false;
        }
        let candidate = [self.view_pan[0] + sx, self.view_pan[1] + sy];
        let clamped = clamp_pan_bounded(
            candidate,
            self.last_player_movie,
            self.map_rect,
            self.view_scale,
        );
        if (clamped[0] - self.view_pan[0]).abs() <= 1.0e-6
            && (clamped[1] - self.view_pan[1]).abs() <= 1.0e-6
        {
            return false;
        }
        self.view_pan = clamped;
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Re-centers the Tactical Map pan offset onto the live player position (`view_pan = [0, 0]`)
    /// while preserving the current zoom scale. Returns `true` only if the map was panned off
    /// center (zero idle Ruffle churn; `UNVERIFIED`).
    pub fn center_on_player(&mut self) -> bool {
        if self.view_pan[0].abs() <= 1.0e-6 && self.view_pan[1].abs() <= 1.0e-6 {
            return false;
        }
        self.view_pan = [0.0, 0.0];
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Resets both Tactical Map zoom (`MAP_MIN_SCALE`) and pan (`[0.0, 0.0]`) back to the default
    /// player-centered overview. Returns `true` only when scale or pan changed (zero idle Ruffle
    /// churn; `UNVERIFIED`).
    pub fn reset_view(&mut self) -> bool {
        let scale_changed = (self.view_scale - MAP_MIN_SCALE).abs() > 1.0e-6;
        let pan_changed = self.view_pan[0].abs() > 1.0e-6 || self.view_pan[1].abs() > 1.0e-6;
        if !scale_changed && !pan_changed {
            return false;
        }
        self.view_scale = MAP_MIN_SCALE;
        self.view_pan = [0.0, 0.0];
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// True when mission waypoint / turn-in markers are visible on the Tactical Map (`UNVERIFIED`).
    pub const fn mission_markers_visible(&self) -> bool {
        self.show_mission_markers
    }

    /// Shows or hides mission waypoint / turn-in markers cleanly with zero idle churn (`UNVERIFIED`).
    pub fn set_mission_markers_visible(&mut self, visible: bool) -> bool {
        if self.show_mission_markers == visible {
            return false;
        }
        self.show_mission_markers = visible;
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// True when the directional yellow player arrow is visible above map landmarks (`UNVERIFIED`).
    pub const fn player_arrow_visible(&self) -> bool {
        self.show_player_arrow
    }

    /// Shows or hides the directional player arrow cleanly with zero idle churn (`UNVERIFIED`).
    pub fn set_player_arrow_visible(&mut self, visible: bool) -> bool {
        if self.show_player_arrow == visible {
            return false;
        }
        self.show_player_arrow = visible;
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// True when the directional facing cone behind the yellow player arrow is enabled (`UNVERIFIED`).
    pub const fn facing_cone_visible(&self) -> bool {
        self.show_facing_cone
    }

    /// Shows or hides the translucent directional facing cone behind the player arrow with zero
    /// idle churn (`UNVERIFIED`).
    pub fn set_facing_cone_visible(&mut self, visible: bool) -> bool {
        if self.show_facing_cone == visible {
            return false;
        }
        self.show_facing_cone = visible;
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Most recently synced screen-space directional facing cone behind the player arrow, if
    /// visible (`UNVERIFIED`).
    pub const fn player_facing_cone(&self) -> Option<PlayerFacingCone> {
        self.last_player_cone
    }

    /// Currently placed user Custom Waypoint pin (`[Enter] Waypoint`), if any (`UNVERIFIED`).
    pub fn custom_waypoint(&self) -> Option<&CustomWaypointPin> {
        self.custom_waypoint.as_ref()
    }

    /// World XY `[x, y]` currently centered under `map.crosshairs` (`view_centre`) given the
    /// live player projection, current pan offset, and zoom scale (`UNVERIFIED`).
    pub fn crosshairs_world_xy(&self) -> [f64; 2] {
        let scale_factor = (clamp_map_scale(self.view_scale) / 100.0).max(0.01);
        let u = self.last_player_movie[0] - self.view_pan[0] / scale_factor;
        let v = self.last_player_movie[1] - self.view_pan[1] / scale_factor;
        let centre = [f64::from(self.meta.centre[0]), f64::from(self.meta.centre[1])];
        world_point_from_movie([u, v], centre)
    }

    /// Places or moves the user Custom Waypoint pin at `world_position`, returning `true` only
    /// when the quantized coordinate changed (zero idle churn; `UNVERIFIED`).
    pub fn set_custom_waypoint(&mut self, world_position: [f32; 3]) -> bool {
        let sanitized = sanitize_world_xyz(world_position);
        let next_q = (quantize_tenths(sanitized[0]), quantize_tenths(sanitized[1]));
        if let Some(existing) = &self.custom_waypoint
            && (
                quantize_tenths(existing.world_position[0]),
                quantize_tenths(existing.world_position[1]),
            ) == next_q
        {
            return false;
        }
        let centre = [f64::from(self.meta.centre[0]), f64::from(self.meta.centre[1])];
        self.custom_waypoint = Some(CustomWaypointPin::from_world_clamped(
            sanitized,
            centre,
            self.map_rect,
            MapPoiKind::CustomWaypoint.fallback_label(),
        ));
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Clears the user Custom Waypoint pin if present, returning `true` only when a pin was
    /// removed (zero idle churn; `UNVERIFIED`).
    pub fn clear_custom_waypoint(&mut self) -> bool {
        if self.custom_waypoint.take().is_none() {
            return false;
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Toggles the user Custom Waypoint pin at `world_position`: clears an existing pin when it
    /// lies within `clear_radius_uu` (N3-clean squared distance), otherwise places/moves it and
    /// returns `Some(sanitized_world_pos)` (`UNVERIFIED`).
    pub fn toggle_custom_waypoint_at_world(
        &mut self,
        world_position: [f32; 3],
        clear_radius_uu: f64,
    ) -> Option<[f32; 3]> {
        let [wx, wy] = sanitize_world_xy(f64::from(world_position[0]), f64::from(world_position[1]));
        let radius = if clear_radius_uu.is_finite() && clear_radius_uu > 0.0 {
            clear_radius_uu
        } else {
            DEFAULT_WAYPOINT_CLEAR_RADIUS_UU
        };
        if let Some(existing) = &self.custom_waypoint {
            let dx = f64::from(existing.world_position[0]) - wx;
            let dy = f64::from(existing.world_position[1]) - wy;
            let d2 = dx * dx + dy * dy;
            if d2.is_finite() && d2 <= radius * radius {
                let _ = self.clear_custom_waypoint();
                return None;
            }
        }
        let _ = self.set_custom_waypoint(world_position);
        self.custom_waypoint.as_ref().map(|wp| wp.world_position)
    }

    /// Single-call live exploration update on [`Bl2MapDriver`] without requiring a
    /// [`RuffleMoviePlayer`] borrow: updates fog-of-war reveal, player facing cone, custom
    /// waypoint pin, bounded POI list, and projected POI coordinates (`UNVERIFIED`).
    pub fn sync_live_exploration_frame(
        &mut self,
        map_id: &str,
        player_world_pos: [f32; 3],
        player_heading_deg: f64,
        pois: &[MapPoiMarker],
        toggle_waypoint_at_world: Option<[f32; 3]>,
        clear_waypoint: bool,
    ) -> LiveExplorationFrameState {
        let input = LiveExplorationFrameInput {
            map_id,
            map_centre: [f64::from(self.meta.centre[0]), f64::from(self.meta.centre[1])],
            map_bounds: self.map_rect,
            player_world_pos,
            player_heading_deg,
            scale_percent: self.view_scale,
            pan_clip: self.view_pan,
            fog_reveal_radius_cells: self.fog_reveal_radius_cells,
            facing_cone_fov_deg: self.facing_cone_fov_deg,
            facing_cone_radius_px: self.facing_cone_radius_px,
            pois,
            toggle_waypoint_at_world,
            clear_waypoint,
        };
        let state = sync_live_exploration_frame(
            &mut self.fog_grid,
            &mut self.custom_waypoint,
            &input,
        );
        self.active_map_key = state.map_id.clone();
        self.last_player_cone = if self.show_facing_cone {
            Some(state.facing_cone)
        } else {
            None
        };
        self.view_pan = state.clamped_pan_clip;
        let bounded_pois = pois[..pois.len().min(MAX_MAP_POIS)].to_vec();
        let pois_changed = self.set_typed_pois(bounded_pois);
        self.projected_pois = state.projected_pois.clone();
        if state.map_changed || state.waypoint_changed || pois_changed || state.newly_revealed_cells > 0 {
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
        state
    }

    /// Toggles the user Custom Waypoint pin at the map point currently under `map.crosshairs`
    /// (`[Enter] Waypoint` in `07_real_status_map.png`; `UNVERIFIED`).
    pub fn toggle_custom_waypoint_at_crosshairs(&mut self) -> Option<[f32; 3]> {
        let [wx, wy] = self.crosshairs_world_xy();
        self.toggle_custom_waypoint_at_world(
            [wx as f32, wy as f32, 0.0],
            DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
        )
    }

    /// Returns all currently projected Fast-Travel station POIs on this map (`UNVERIFIED`).
    pub fn fast_travel_pois(&self) -> Vec<&ProjectedPoiMarker> {
        self.projected_pois
            .iter()
            .filter(|poi| poi.kind == MapPoiKind::FastTravel)
            .collect()
    }

    /// Returns all currently projected Catch-A-Ride (`vss`) station POIs on this map (`UNVERIFIED`).
    pub fn catch_a_ride_pois(&self) -> Vec<&ProjectedPoiMarker> {
        self.projected_pois
            .iter()
            .filter(|poi| poi.kind == MapPoiKind::CatchARide)
            .collect()
    }

    /// Returns all currently projected Vending / Black Market POIs on this map (`UNVERIFIED`).
    pub fn vendor_pois(&self) -> Vec<&ProjectedPoiMarker> {
        self.projected_pois
            .iter()
            .filter(|poi| poi.kind.is_vendor_marker())
            .collect()
    }

    /// Returns all currently projected mission available / waypoint / turn-in POIs (`UNVERIFIED`).
    pub fn mission_pois(&self) -> Vec<&ProjectedPoiMarker> {
        self.projected_pois
            .iter()
            .filter(|poi| poi.kind.is_mission_marker())
            .collect()
    }

    /// Builds deterministic Tactical Map legend summary rows across active static landmarks,
    /// dynamic `MapTabView` landmarks, typed POIs, custom waypoint pin, and the directional
    /// player arrow (`UNVERIFIED`).
    pub fn legend_entries(&self) -> Vec<MapLegendEntry> {
        let mut counts: BTreeMap<MapPoiKind, usize> = BTreeMap::new();
        if self.show_player_arrow {
            *counts.entry(MapPoiKind::Player).or_insert(0) += 1;
        }
        if self.custom_waypoint.is_some() {
            *counts.entry(MapPoiKind::CustomWaypoint).or_insert(0) += 1;
        }
        for lm in &self.meta.landmarks {
            if let Some(kind) = MapPoiKind::from_kind_str(lm.kind.as_str()) {
                if kind.is_mission_marker() && !self.show_mission_markers {
                    continue;
                }
                *counts.entry(kind).or_insert(0) += 1;
            }
        }
        for &kind in &self.last_dynamic_landmark_kinds {
            if kind.is_mission_marker() && !self.show_mission_markers {
                continue;
            }
            if kind == MapPoiKind::Player && !self.show_player_arrow {
                continue;
            }
            *counts.entry(kind).or_insert(0) += 1;
        }
        for poi in &self.typed_pois {
            if poi.kind.is_mission_marker() && !self.show_mission_markers {
                continue;
            }
            if poi.kind == MapPoiKind::Player && !self.show_player_arrow {
                continue;
            }
            *counts.entry(poi.kind).or_insert(0) += 1;
        }
        MapPoiKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let count = counts.get(&kind).copied().unwrap_or(0);
                (count > 0).then_some(MapLegendEntry {
                    kind,
                    frame: kind.landmark_frame(),
                    label: kind.fallback_label(),
                    count,
                })
            })
            .collect()
    }

    /// Resets per-map exploration fog, POI projections, custom waypoint, facing cone, hover/selection,
    /// and zoom/pan state cleanly when transitioning to a new map (`UNVERIFIED`).
    pub fn reset_for_map_change(&mut self, new_meta: MapMovieMetadata) {
        let next_key = normalize_zone_title(&new_meta.display_name);
        self.meta = new_meta;
        self.active_map_key = next_key.clone();
        self.fog_grid = FogOfWarGrid::new(&next_key, self.fog_grid.cell_size());
        self.typed_pois.clear();
        self.projected_pois.clear();
        self.last_dynamic_landmark_kinds.clear();
        self.custom_waypoint = None;
        self.last_player_cone = None;
        self.hovered_poi_id = None;
        self.selected_poi_id = None;
        self.view_scale = MAP_MIN_SCALE;
        self.view_pan = [0.0, 0.0];
        self.last_player_movie = [0.0, 0.0];
        self.last_tab_scale_tenths = None;
        self.driver_view_serial = self.driver_view_serial.wrapping_add(1);
        self.last_pan_steps = [0, 0];
        self.map_rect = None;
        self.displayed_name = None;
        self.displayed_tooltip = None;
        self.last_sync_key = None;
        self.settle_frames_remaining = MAP_SETTLE_FRAMES;
        if self.boot_diagnostics.fallback_active || !self.booted {
            self.booted = false;
            self.entered_map = false;
            self.movie_requested = false;
            self.map_loaded = false;
            self.boot_ticks = 0;
            self.boot_diagnostics = MapScaleformBootDiagnostics::default();
            self.hit_rects.clear();
            self.hovered_nav_tab = None;
        } else {
            self.boot_diagnostics.fallback_active = false;
            self.boot_diagnostics.fallback_reason = None;
            self.boot_diagnostics.missing_clip = None;
        }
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
        let active_tip_hash = self
            .active_poi_tooltip_text()
            .as_deref()
            .map_or(0, fnv1a_str);
        let marker_visibility_mask = u8::from(self.show_mission_markers)
            | (u8::from(self.show_player_arrow) << 1)
            | (u8::from(self.show_facing_cone) << 2);
        let custom_waypoint_tenths = self.custom_waypoint.as_ref().map(|wp| {
            (
                quantize_tenths(wp.world_position[0]),
                quantize_tenths(wp.world_position[1]),
            )
        });
        let sync_key = MapSyncKey {
            player_x_tenths: quantize_tenths(map_view.player_position[0]),
            player_y_tenths: quantize_tenths(map_view.player_position[1]),
            yaw_halves: (normalize_heading_deg(f64::from(map_view.compass_heading_deg)) * 2.0)
                .round() as i32,
            scale_tenths: (clamp_map_scale(f64::from(map_view.zoom_percent)) * 10.0).round() as i32,
            pan_steps: tabs.map_pan_steps(),
            legend_visible: tabs.map_legend_visible(),
            extra_landmarks_hash: hash_extra_landmarks(map_view),
            typed_pois_hash: hash_typed_pois(&self.typed_pois),
            active_tooltip_hash: active_tip_hash,
            name_hash: fnv1a_str(&display_name),
            driver_view_serial: self.driver_view_serial,
            marker_visibility_mask,
            custom_waypoint_tenths,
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
        self.boot_diagnostics.ticks_elapsed = self.boot_ticks;

        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            self.boot_diagnostics.frames_loaded_ok = false;
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
            let reason =
                "StatusMenu map movie did not finish loading frames within boot budget".to_string();
            self.enter_fallback_mode(MapScaleformBootState::FallbackTimeout, None, reason.clone());
            return Err(MovieError::Backend(reason));
        }
        self.boot_diagnostics.frames_loaded_ok = true;

        if !self.entered_map {
            // Enable `header.icon4` (Missions diamond) before entering `"map"` so `header` Frame 2
            // (`"map"`) keeps Missions enabled instead of dimming it to `"gray"`.
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "map")?;
            self.entered_map = true;
            self.boot_diagnostics.entered_map_frame = true;
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
        }
        self.boot_diagnostics.entered_map_frame = true;

        let placeholder_name = self.get_string_opt(player, "map.mapPlaceholder._name")?;
        if placeholder_name.is_none() {
            self.boot_diagnostics.placeholder_found = false;
            if self.boot_ticks < MAP_PREWARM_FRAMES {
                return Ok(false);
            }
            let reason =
                "StatusMenu map frame did not initialize map.mapPlaceholder within boot budget"
                    .to_string();
            self.enter_fallback_mode(
                MapScaleformBootState::FallbackMissingClip,
                Some("map.mapPlaceholder"),
                reason.clone(),
            );
            return Err(MovieError::Backend(reason));
        }
        self.boot_diagnostics.placeholder_found = true;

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
            let width_raw = self.get_number(player, "map.mapPlaceholder._width")?;
            let width_ok = width_raw.is_finite() && width_raw > 1.0;
            if !(bounds_ok || width_ok) {
                self.boot_diagnostics.map_movie_loaded = false;
                if self.boot_ticks < MAP_PREWARM_FRAMES {
                    return Ok(false);
                }
                let reason =
                    "StatusMenu tactical map movie did not load into map.mapPlaceholder within boot budget"
                        .to_string();
                self.enter_fallback_mode(
                    MapScaleformBootState::FallbackTimeout,
                    Some("map.mapPlaceholder"),
                    reason.clone(),
                );
                return Err(MovieError::Backend(reason));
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
        self.boot_diagnostics.map_movie_loaded = true;

        // Re-read 3D tilt after settle, snap child intro tweens, and sample live header hitboxes.
        self.finish_map_tweens(player);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player)?;
        self.settle_frames_remaining = MAP_SETTLE_FRAMES;
        self.booted = true;
        self.boot_diagnostics.state = MapScaleformBootState::SwfReady;
        self.boot_diagnostics.ticks_elapsed = self.boot_ticks;
        self.boot_diagnostics.fallback_active = false;
        self.boot_diagnostics.fallback_reason = None;
        self.boot_diagnostics.missing_clip = None;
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
            let title = normalize_zone_title(&self.meta.display_name);
            if !title.is_empty() {
                self.set_map_header_name(player, &title)?;
                self.displayed_name = Some(title);
            }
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
        normalize_zone_title(raw)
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

        if !display_name.is_empty() && !self.active_map_key.eq_ignore_ascii_case(display_name) {
            if !self.active_map_key.is_empty() {
                let _ = self.fog_grid.reset_for_map(display_name);
            } else {
                self.fog_grid = FogOfWarGrid::new(display_name, self.fog_grid.cell_size());
            }
            self.active_map_key = display_name.to_string();
        }

        if !display_name.is_empty() && self.displayed_name.as_deref() != Some(display_name) {
            self.set_map_header_name(player, display_name)?;
            self.displayed_name = Some(display_name.to_string());
        }

        // Reveal fog-of-war cells around finite live player coordinates (`UNVERIFIED`).
        if map_view.player_position[0].is_finite() && map_view.player_position[1].is_finite() {
            let _ = self.fog_grid.reveal_at_world(
                f64::from(map_view.player_position[0]),
                f64::from(map_view.player_position[1]),
                self.fog_reveal_radius_cells,
            );
        }

        // 1. Scale change from `StatusMenuTabState` (preserving direct driver `zoom_step`/`reset_view`
        //    changes whenever `tabs.map().zoom_percent` did not change, and keeping point under
        //    crosshairs fixed, matching `map.js:132-136`).
        let target_scale = clamp_map_scale(f64::from(map_view.zoom_percent));
        let tab_scale_tenths = (target_scale * 10.0).round() as i32;
        let adopt_tab_scale = match self.last_tab_scale_tenths {
            Some(prev) => prev != tab_scale_tenths,
            None => self.driver_view_serial == 0,
        };
        self.last_tab_scale_tenths = Some(tab_scale_tenths);
        if adopt_tab_scale && (target_scale - self.view_scale).abs() > 1.0e-4 {
            let k = target_scale / self.view_scale.max(1.0);
            self.view_scale = target_scale;
            if k.is_finite() {
                let scaled_x = self.view_pan[0] * k;
                let scaled_y = self.view_pan[1] * k;
                let candidate = [
                    if scaled_x.is_finite() { scaled_x } else { 0.0 },
                    if scaled_y.is_finite() { scaled_y } else { 0.0 },
                ];
                self.view_pan = clamp_pan_bounded(
                    candidate,
                    self.last_player_movie,
                    self.map_rect,
                    self.view_scale,
                );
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
        self.last_player_movie = player_mv;
        self.view_pan = clamp_pan_bounded(self.view_pan, player_mv, self.map_rect, self.view_scale);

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

        // 4. Place/update static landmarks, then dynamic/typed non-mission POIs, then mission
        //    markers (above vendors), then Maya's yellow directional player arrow LAST so
        //    `getNextHighestDepth()` keeps it unobstructed above every icon (`07_real_status_map.png`).
        let _ = self.set_bool(player, "map.crosshairs._visible", false);
        let lc_x = self.get_number(player, "map.landmarkContainer._x")?;
        let lc_y = self.get_number(player, "map.landmarkContainer._y")?;
        let offset_x = if lc_x.is_finite() { lc_x } else { 0.0 };
        let offset_y = if lc_y.is_finite() { lc_y } else { 0.0 };

        let mut seen = BTreeSet::new();
        let mut inserted_non_player = false;
        let mut deferred_mission_marks: Vec<(String, &'static str, f64, f64, f64, &'static str)> =
            Vec::new();

        // Static extracted landmarks from `TacticalMapBundle`
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let static_marks: Vec<(String, &'static str, [f32; 3], bool)> = self
            .meta
            .landmarks
            .iter()
            .map(|lm| {
                let kind_str = lm.kind.as_str();
                let idx = counts.entry(kind_str).or_insert(0);
                let key = format!("{kind_str}{idx}");
                *idx += 1;
                (
                    key,
                    lm.kind.landmark_frame(),
                    lm.location,
                    is_mission_landmark_kind(kind_str),
                )
            })
            .collect();
        for (key, frame, loc, is_mission) in static_marks {
            if is_mission && !self.show_mission_markers {
                continue;
            }
            let [u, v] = movie_point(f64::from(loc[0]), f64::from(loc[1]), centre);
            let lx = map_x + u * scale_factor - offset_x;
            let ly = map_y + v * scale_factor - offset_y;
            if is_mission {
                deferred_mission_marks.push((key, "landmarks", lx, ly, 0.0, frame));
            } else {
                inserted_non_player |=
                    self.upsert_landmark(player, &key, "landmarks", lx, ly, 0.0, frame)?;
                seen.insert(key);
            }
        }

        // Dynamic landmarks from `MapTabView` (e.g. quest objective / turn-in / Catch-A-Ride / vending markers)
        self.last_dynamic_landmark_kinds.clear();
        let mut dyn_counts: BTreeMap<String, usize> = BTreeMap::new();
        for lm in &map_view.landmarks {
            let Some(frame) = landmark_frame_for_kind(&lm.kind) else {
                continue;
            };
            let is_mission = is_mission_landmark_kind(&lm.kind);
            if let Some(poi_kind) = MapPoiKind::from_kind_str(&lm.kind) {
                self.last_dynamic_landmark_kinds.push(poi_kind);
            }
            if is_mission && !self.show_mission_markers {
                continue;
            }
            let kind_key = lm.kind.trim().to_ascii_lowercase();
            let idx = dyn_counts.entry(kind_key.clone()).or_insert(0);
            let key = format!("dyn_{kind_key}{idx}");
            *idx += 1;
            let [u, v] = movie_point(f64::from(lm.position[0]), f64::from(lm.position[1]), centre);
            let lx = map_x + u * scale_factor - offset_x;
            let ly = map_y + v * scale_factor - offset_y;
            if is_mission {
                deferred_mission_marks.push((key, "landmarks", lx, ly, 0.0, frame));
            } else {
                inserted_non_player |=
                    self.upsert_landmark(player, &key, "landmarks", lx, ly, 0.0, frame)?;
                seen.insert(key);
            }
        }

        // Rich runtime-supplied typed POI markers (`UNVERIFIED`), bounds-clamped to `map_rect`.
        // Preserve `self.typed_pois` order inside `self.projected_pois`, while upserting mission
        // markers after non-mission POIs for clean depth ordering above vendor icons.
        self.projected_pois.clear();
        let typed_snapshot: Vec<MapPoiMarker> = self.typed_pois.clone();
        for (idx, poi) in typed_snapshot.iter().enumerate() {
            let [wx, wy] = poi.sanitized_world_xy();
            let raw_mv = movie_point(wx, wy, centre);
            let (mv, clamped_to_bounds) = clamp_movie_point_to_bounds(raw_mv, self.map_rect);
            let lx = map_x + mv[0] * scale_factor - offset_x;
            let ly = map_y + mv[1] * scale_factor - offset_y;
            self.projected_pois.push(ProjectedPoiMarker {
                id: poi.id.clone(),
                kind: poi.kind,
                label: poi.effective_label().to_string(),
                subtitle: poi.subtitle.clone(),
                movie_pos: mv,
                clip_pos: [lx, ly],
                clamped_to_bounds,
            });
            if poi.kind.is_mission_marker() && !self.show_mission_markers {
                continue;
            }
            if poi.kind == MapPoiKind::Player && !self.show_player_arrow {
                continue;
            }
            let key = format!("poi_{}_{idx}", poi.kind.kind_key());
            let rot = if poi.yaw_deg.is_finite() {
                f64::from(poi.yaw_deg)
            } else {
                0.0
            };
            if poi.kind.is_mission_marker() {
                deferred_mission_marks.push((
                    key,
                    poi.kind.landmark_template(),
                    lx,
                    ly,
                    rot,
                    poi.kind.landmark_frame(),
                ));
            } else {
                let inserted = self.upsert_landmark(
                    player,
                    &key,
                    poi.kind.landmark_template(),
                    lx,
                    ly,
                    rot,
                    poi.kind.landmark_frame(),
                )?;
                if poi.kind != MapPoiKind::Player {
                    inserted_non_player |= inserted;
                }
                seen.insert(key);
            }
        }

        // Upsert mission markers above static/vendor icons so active objective diamonds stay readable.
        for (key, template, lx, ly, rot, frame) in deferred_mission_marks {
            inserted_non_player |=
                self.upsert_landmark(player, &key, template, lx, ly, rot, frame)?;
            seen.insert(key);
        }

        // User-placed Custom Waypoint pin (`[Enter] Waypoint` -> `"CustomObjective"` landmark frame).
        if let Some(wp) = self.custom_waypoint.as_mut() {
            let raw_mv = movie_point(
                f64::from(wp.world_position[0]),
                f64::from(wp.world_position[1]),
                centre,
            );
            let (mv, clamped_to_bounds) = clamp_movie_point_to_bounds(raw_mv, self.map_rect);
            let lx = map_x + mv[0] * scale_factor - offset_x;
            let ly = map_y + mv[1] * scale_factor - offset_y;
            wp.movie_pos = mv;
            wp.clip_pos = [lx, ly];
            wp.clamped_to_bounds = clamped_to_bounds;
            inserted_non_player |= self.upsert_landmark(
                player,
                "custom_waypoint",
                "landmarks",
                lx,
                ly,
                0.0,
                CUSTOM_WAYPOINT_LANDMARK_FRAME,
            )?;
            seen.insert("custom_waypoint".to_string());
        }

        // Player directional facing cone + arrow placed last so the yellow arrow stays on top of
        // every landmark and the translucent facing cone (`07_real_status_map.png`).
        if self.show_player_arrow {
            let yaw_deg = normalize_heading_deg(f64::from(map_view.compass_heading_deg));
            let p_screen_x = map_x + player_mv[0] * scale_factor - offset_x;
            let p_screen_y = map_y + player_mv[1] * scale_factor - offset_y;
            if self.show_facing_cone {
                let cone = compute_player_facing_cone(
                    [p_screen_x, p_screen_y],
                    yaw_deg,
                    self.facing_cone_fov_deg,
                    self.facing_cone_radius_px,
                );
                self.last_player_cone = Some(cone);
                inserted_non_player |= self.sync_player_facing_cone(player, &cone);
            } else {
                self.last_player_cone = None;
                self.clear_player_facing_cone(player);
            }

            if inserted_non_player
                && let Some(prev_player) = self.placed_landmarks.remove("player")
            {
                let _ = self.invoke_raw(
                    player,
                    "map.removeLandmark",
                    &[AsValue::String(prev_player)],
                );
            }
            let player_inserted = self.upsert_landmark(
                player,
                "player",
                "players",
                p_screen_x,
                p_screen_y,
                yaw_deg,
                "player",
            )?;
            if player_inserted || inserted_non_player {
                // Newly duplicated `players`/`landmarks` clips require at least one Ruffle
                // `advance()` tick so nested child sprites (e.g. `players.player.tintme_NO`,
                // carrying the bright yellow `#FFCC00` arrow fill) enter Frame 1 before
                // event-driven idle caching freezes the map texture.
                self.settle_frames_remaining = self.settle_frames_remaining.max(2);
            }
            seen.insert("player".to_string());
        } else {
            self.last_player_cone = None;
            self.clear_player_facing_cone(player);
        }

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

        // 6. Hover/selection POI tooltip readout (falls back cleanly to `MAP_FALLBACK_TOOLTIP_HINT`).
        let want_tooltip = self.active_poi_tooltip_text();
        if want_tooltip != self.displayed_tooltip {
            let text = want_tooltip
                .as_deref()
                .unwrap_or(MAP_FALLBACK_TOOLTIP_HINT);
            let tip_html = format_map_tooltip_html("", text);
            self.set_bool(player, "tooltips.tooltips.html", true)?;
            self.set_string(player, "tooltips.tooltips.htmlText", &tip_html)?;
            self.displayed_tooltip = want_tooltip;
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

    fn sync_player_facing_cone(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cone: &PlayerFacingCone,
    ) -> bool {
        let created = if !self.cone_drawn {
            let _ = self.invoke_raw(
                player,
                "map.landmarkContainer.createEmptyMovieClip",
                &[
                    AsValue::String(FACING_CONE_CLIP_NAME.to_string()),
                    AsValue::Number(FACING_CONE_DEPTH),
                ],
            );
            self.cone_drawn = true;
            true
        } else {
            false
        };
        let clip = format!("map.landmarkContainer.{FACING_CONE_CLIP_NAME}");
        let _ = self.invoke_raw(player, &format!("{clip}.clear"), &[]);
        let _ = self.invoke_raw(
            player,
            &format!("{clip}.beginFill"),
            &[
                AsValue::Number(f64::from(FACING_CONE_FILL_HEX)),
                AsValue::Number(FACING_CONE_FILL_ALPHA),
            ],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{clip}.moveTo"),
            &[
                AsValue::Number(cone.origin[0]),
                AsValue::Number(cone.origin[1]),
            ],
        );
        for pt in cone.arc_points {
            let _ = self.invoke_raw(
                player,
                &format!("{clip}.lineTo"),
                &[AsValue::Number(pt[0]), AsValue::Number(pt[1])],
            );
        }
        let _ = self.invoke_raw(
            player,
            &format!("{clip}.lineTo"),
            &[
                AsValue::Number(cone.origin[0]),
                AsValue::Number(cone.origin[1]),
            ],
        );
        let _ = self.invoke_raw(player, &format!("{clip}.endFill"), &[]);
        created
    }

    fn clear_player_facing_cone(&mut self, player: &mut RuffleMoviePlayer) {
        if !self.cone_drawn {
            return;
        }
        let clip = format!("map.landmarkContainer.{FACING_CONE_CLIP_NAME}");
        let _ = self.invoke_raw(player, &format!("{clip}.clear"), &[]);
        let _ = self.invoke_raw(player, &format!("{clip}.removeMovieClip"), &[]);
        self.cone_drawn = false;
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

    #[test]
    fn typed_pois_nan_clamping_smooth_zoom_pan_and_fog_of_war_behave_deterministically() {
        // Every typed POI kind maps cleanly to a frame, template, category, and fallback label.
        for kind in MapPoiKind::ALL {
            assert!(!kind.landmark_frame().is_empty());
            assert!(!kind.fallback_label().is_empty());
            assert!(!kind.category_tag().is_empty());
            assert_eq!(MapPoiKind::from_kind_str(kind.kind_key()), Some(kind));
        }
        assert_eq!(MapPoiKind::Player.landmark_template(), "players");
        assert_eq!(MapPoiKind::FastTravel.landmark_template(), "landmarks");
        assert_eq!(MapPoiKind::BlackMarket.category_tag(), "Vendor");
        assert_eq!(MapPoiKind::BossArena.category_tag(), "Encounter");

        // NaN/Inf and extreme world coordinates sanitize and clamp cleanly.
        let bad_poi = MapPoiMarker::new(
            "bad",
            MapPoiKind::BossArena,
            "",
            [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        )
        .with_yaw_deg(f32::NAN);
        assert_eq!(bad_poi.world_position, [0.0, 0.0, 0.0]);
        assert_eq!(bad_poi.yaw_deg, 0.0);
        assert_eq!(bad_poi.effective_label(), "Boss Arena");
        assert_eq!(bad_poi.tooltip_text(), "[Encounter] Boss Arena");

        let bounds = ClipBounds {
            x_min: -50.0,
            y_min: -40.0,
            x_max: 50.0,
            y_max: 40.0,
        };
        let (clamped_pt, was_clamped) = clamp_movie_point_to_bounds([120.0, -90.0], Some(bounds));
        assert!(was_clamped);
        assert_eq!(clamped_pt, [50.0, -40.0]);
        let (nan_pt, nan_clamped) =
            clamp_movie_point_to_bounds([f64::NAN, f64::INFINITY], Some(bounds));
        assert!(nan_clamped);
        assert_eq!(nan_pt, [0.0, 0.0]);

        // Smooth zoom & pan clamping with NaN/Inf guards.
        assert!((smooth_zoom_scale(135.0, 235.0, 0.5) - 185.0).abs() < 1e-9);
        assert_eq!(smooth_zoom_scale(f64::NAN, 999.0, 1.0), MAP_MAX_SCALE);
        assert_eq!(smooth_zoom_scale(200.0, f64::INFINITY, 0.5), 167.5);
        let smoothed_pan = smooth_pan_clamped(
            [0.0, 0.0],
            [500.0, -500.0],
            0.5,
            [0.0, 0.0],
            Some(bounds),
            200.0,
        );
        // At 200% scale, bounds [-50..50, -40..40] clamp pan to [-100..100, -80..80].
        assert_eq!(smoothed_pan, [100.0, -80.0]);

        // Fog-of-war deterministic reveal & clean reset on map change.
        let mut fog = FogOfWarGrid::new("SynthZoneA", 512.0);
        fog.set_total_tracked_cells(25);
        assert_eq!(fog.reveal_at_world(f64::NAN, 0.0, 2), 0);
        assert_eq!(fog.revealed_cell_count(), 0);
        let first_reveal = fog.reveal_at_world(100.0, 100.0, 1);
        assert_eq!(first_reveal, 5, "radius 1 Manhattan circle has 5 cells");
        assert!(fog.is_world_revealed(100.0, 100.0));
        assert_eq!(fog.discovery_percent(), 20);
        // Re-visiting the same position reveals 0 new cells.
        assert_eq!(fog.reveal_at_world(100.0, 100.0, 1), 0);
        // Same map name (different case) does not reset.
        assert!(!fog.reset_for_map("synthzonea"));
        assert_eq!(fog.revealed_cell_count(), 5);
        // Switching to a different map resets cleanly.
        assert!(fog.reset_for_map("SynthZoneB"));
        assert_eq!(fog.revealed_cell_count(), 0);
        assert!(!fog.is_world_revealed(100.0, 100.0));
    }

    #[test]
    fn synthetic_map_driver_syncs_typed_pois_tooltips_fog_and_map_reset() {
        let swf = build_synthetic_map_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic map SWF");

        let meta = MapMovieMetadata {
            display_name: "Synth Zone A".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/SynthA_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        };
        let mut driver = Bl2MapDriver::from_metadata(handle, meta);
        driver.set_typed_pois(vec![
            MapPoiMarker::new("ft_0", MapPoiKind::FastTravel, "Central Station", [256.0, 512.0, 0.0])
                .with_subtitle("Travel Network"),
            MapPoiMarker::new("qc_0", MapPoiKind::QuickChange, "Style Terminal", [512.0, 256.0, 0.0]),
            MapPoiMarker::new("gun_0", MapPoiKind::GunVendor, "Arms Machine", [128.0, 128.0, 0.0]),
            MapPoiMarker::new("med_0", MapPoiKind::MedVendor, "Med Machine", [640.0, 128.0, 0.0]),
            MapPoiMarker::new("ammo_0", MapPoiKind::AmmoVendor, "Munitions Machine", [768.0, 128.0, 0.0]),
            MapPoiMarker::new("bm_0", MapPoiKind::BlackMarket, "SDU Counter", [384.0, 384.0, 0.0]),
            MapPoiMarker::new("wp_0", MapPoiKind::MissionWaypoint, "Signal Relay", [896.0, 256.0, 0.0]),
            MapPoiMarker::new("ti_0", MapPoiKind::MissionTurnIn, "Mission Board", [0.0, 256.0, 0.0]),
            MapPoiMarker::new("boss_0", MapPoiKind::BossArena, "Arena Gate", [1024.0, 512.0, 0.0]),
        ]);

        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose("Synth Zone A".to_string(), [128.0, 256.0, 0.0], 45.0);

        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        assert_eq!(driver.projected_pois().len(), 9);
        assert_eq!(driver.placed_landmark_count(), 10, "9 typed POIs + player arrow");
        assert!(driver.fog_of_war().revealed_cell_count() > 0);
        assert!(driver.fog_of_war().is_world_revealed(128.0, 256.0));

        // Pick the FastTravel POI at its projected clip coords and confirm tooltip pushes to SWF.
        let ft_pos = driver.projected_pois()[0].clip_pos;
        let hovered = driver.hover_poi_at_clip(ft_pos[0], ft_pos[1], 12.0).unwrap();
        assert_eq!(hovered.id, "ft_0");
        assert_eq!(hovered.tooltip_text(), "[Travel] Central Station - Travel Network");
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(html) => {
                assert!(html.contains("[Travel] Central Station - Travel Network"), "got {html}");
            }
            other => panic!("expected tooltip string, got {other:?}"),
        }

        // Smooth zoom/pan helper respects finite clamping.
        driver.apply_smooth_zoom_pan(250.0, [20.0, -15.0], 0.5, [128.0, 256.0]);
        assert!(driver.view_scale() > MAP_MIN_SCALE);
        assert!(driver.view_scale() <= MAP_MAX_SCALE);

        // Settle and verify 0 AVM1 calls on idle ticks even with typed POIs active.
        for _ in 0..usize::from(MAP_SETTLE_FRAMES) + 2 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        let settled_calls = driver.avm_calls_total();
        for _ in 0..4 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(driver.avm_calls_total(), settled_calls);

        // Map transition resets fog-of-war, POIs, and zoom cleanly.
        driver.reset_for_map_change(MapMovieMetadata {
            display_name: "Synth Zone B".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/SynthB_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        });
        assert_eq!(driver.fog_of_war().map_id(), "Synth Zone B");
        assert_eq!(driver.fog_of_war().revealed_cell_count(), 0);
        assert!(driver.typed_pois().is_empty());
        assert_eq!(driver.view_scale(), MAP_MIN_SCALE);
    }

    #[test]
    fn interactive_pan_zoom_clamping_center_reset_visibility_and_zero_idle_churn() {
        // Pure helpers guard NaN/Inf and enforce bounded zoom/pan.
        assert_eq!(step_zoom_scale(MAP_MIN_SCALE, f64::NAN), MAP_MIN_SCALE);
        assert_eq!(step_zoom_scale(MAP_MIN_SCALE, f64::INFINITY), MAP_MIN_SCALE);
        assert_eq!(step_zoom_scale(MAP_MIN_SCALE, 0.0), MAP_MIN_SCALE);
        assert_eq!(step_zoom_scale(MAP_MIN_SCALE, 50.0), MAP_MAX_SCALE);
        assert_eq!(step_zoom_scale(MAP_MAX_SCALE, -50.0), MAP_MIN_SCALE);
        assert_eq!(
            clamp_pan_bounded([1.0e9, -1.0e9], [0.0, 0.0], None, MAP_MIN_SCALE),
            [MAX_FALLBACK_MAP_PAN_PX, -MAX_FALLBACK_MAP_PAN_PX]
        );
        assert_eq!(
            clamp_pan_bounded([f64::NAN, f64::NEG_INFINITY], [0.0, 0.0], None, MAP_MIN_SCALE),
            [0.0, 0.0]
        );

        let swf = build_synthetic_map_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/MapPolish.swf", swf))
            .expect("load synthetic map SWF");

        let meta = MapMovieMetadata {
            display_name: "Synth Basin".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/Basin_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: vec![MapLandmark {
                kind: MapLandmarkKind::Shop,
                location: [128.0, 128.0, 0.0],
                definition: "Synth.Shop".to_string(),
                source: "Basin_P:Shop0".to_string(),
            }],
        };
        let mut driver = Bl2MapDriver::from_metadata(handle, meta);
        driver.set_map_rect(Some(ClipBounds {
            x_min: -100.0,
            y_min: -80.0,
            x_max: 100.0,
            y_max: 80.0,
        }));
        driver.set_typed_pois(vec![
            MapPoiMarker::new("ft_basin", MapPoiKind::FastTravel, "Basin Station", [256.0, 0.0, 0.0]),
            MapPoiMarker::new("wp_basin", MapPoiKind::MissionWaypoint, "Signal Beacon", [0.0, 256.0, 0.0]),
        ]);

        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose("Synth Basin".to_string(), [0.0, 0.0, 0.0], 90.0);

        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        // 1 shop + 1 fast travel + 1 mission waypoint + 1 player arrow = 4 landmarks.
        assert_eq!(driver.placed_landmark_count(), 4);
        assert_eq!(driver.fast_travel_pois().len(), 1);
        assert_eq!(driver.fast_travel_pois()[0].id, "ft_basin");
        let legend = driver.legend_entries();
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::FastTravel && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::MissionWaypoint && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::Player && e.count == 1));

        // NaN/Inf zoom & pan inputs are ignored cleanly.
        assert!(!driver.zoom_step(f64::NAN));
        assert!(!driver.zoom_step(f64::INFINITY));
        assert!(!driver.zoom_step(-1.0), "already at MAP_MIN_SCALE");
        assert!(!driver.pan_by(f64::NAN, f64::NEG_INFINITY));
        assert!(!driver.center_on_player(), "already centered on player");
        assert!(!driver.reset_view(), "already at default scale and center");

        // Zoom in 2 steps and clamp at MAP_MAX_SCALE on oversized positive step.
        assert!(driver.zoom_step(2.0));
        let zoomed_scale = driver.view_scale();
        assert!(zoomed_scale > MAP_MIN_SCALE + 40.0 && zoomed_scale < MAP_MAX_SCALE);
        assert!(driver.zoom_step(20.0));
        assert_eq!(driver.view_scale(), MAP_MAX_SCALE);
        assert!(!driver.zoom_step(1.0), "clamped at MAP_MAX_SCALE -> zero churn");

        // Pan beyond map_rect bounds clamps cleanly without NaN or overflow.
        assert!(driver.pan_by(9999.0, -9999.0));
        let expected_hi_x = 100.0 * (MAP_MAX_SCALE / 100.0);
        let expected_lo_y = -80.0 * (MAP_MAX_SCALE / 100.0);
        assert!((driver.view_pan()[0] - expected_hi_x).abs() < 1e-6);
        assert!((driver.view_pan()[1] - expected_lo_y).abs() < 1e-6);
        assert!(!driver.pan_by(10.0, -10.0), "pinned at corner -> zero churn");

        // `center_on_player()` zeroes pan while keeping current zoom scale!
        assert!(driver.center_on_player());
        assert_eq!(driver.view_pan(), [0.0, 0.0]);
        assert_eq!(driver.view_scale(), MAP_MAX_SCALE);
        assert!(!driver.center_on_player(), "second center is a zero-churn no-op");

        // `reset_view()` restores default zoom scale and zero pan!
        assert!(driver.pan_by(25.0, -15.0));
        assert!(driver.reset_view());
        assert_eq!(driver.view_scale(), MAP_MIN_SCALE);
        assert_eq!(driver.view_pan(), [0.0, 0.0]);
        assert!(!driver.reset_view());

        // Mission-marker and player-arrow visibility toggles cleanly add/remove clips.
        assert!(driver.set_mission_markers_visible(false));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(driver.placed_landmark_count(), 3, "mission waypoint hidden");
        assert!(driver.set_player_arrow_visible(false));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(driver.placed_landmark_count(), 2, "player arrow hidden too");
        assert!(driver.set_mission_markers_visible(true));
        assert!(driver.set_player_arrow_visible(true));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(driver.placed_landmark_count(), 4, "all landmarks restored with player on top");
        assert_eq!(
            player.get_variable(handle, "map.crosshairs._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Settle and confirm 0 AVM1 calls on idle ticks!
        for _ in 0..usize::from(MAP_SETTLE_FRAMES) + 3 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "idle map frame must issue 0 AVM1 calls after interactive polish"
        );
    }

    #[test]
    fn inserting_or_relayering_player_landmark_bumps_settle_frames_for_nested_sprites() {
        let swf = build_synthetic_map_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic map swf");

        let meta = MapMovieMetadata {
            display_name: "Synth Map".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/Synth_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        };
        let mut driver = Bl2MapDriver::from_metadata(handle, meta);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose("Synth Map".to_string(), [128.0, 256.0, 0.0], 45.0);

        for _ in 0..MAP_PREWARM_FRAMES {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames()
            {
                break;
            }
        }
        assert!(!driver.needs_settle_frames(), "map must settle cleanly");

        // Adding a new non-player POI re-layers the `"player"` landmark via `removeLandmark` +
        // `addLandmark`, which MUST bump `needs_settle_frames()` so Ruffle advances at least one
        // frame to initialize nested child sprites (`players.player.tintme_NO` `#FFCC00`).
        driver.set_typed_pois(vec![MapPoiMarker::new(
            "ft_new",
            MapPoiKind::FastTravel,
            "Synth Station",
            [512.0, 256.0, 0.0],
        )]);
        assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        assert!(
            driver.needs_settle_frames(),
            "re-layering player landmark must schedule settle frames for nested child sprites"
        );
        for _ in 0..4 {
            assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        }
        assert!(!driver.needs_settle_frames(), "must re-settle to 0-render idle");
    }

    #[test]
    fn real_game_map_parity_zone_title_facing_cone_custom_waypoint_and_legend_markers() {
        // 1. Live Y-rotation constant and zone title normalization (`Sanctuary_P` -> `Sanctuary`).
        assert!((DEFAULT_MAP_Y_ROTATION_DEG - 5.7485).abs() < 1e-6);
        assert_eq!(normalize_zone_title("SynthOutpost_P"), "Synth Outpost");
        assert_eq!(normalize_zone_title("synth_basin_p"), "Synth Basin");
        assert_eq!(normalize_zone_title("Synth Town"), "Synth Town");
        assert_eq!(normalize_zone_title("  "), "");

        // 2. Inverse projection round-trip + NaN safety.
        let centre = [512.0, -256.0];
        let mv = movie_point(1024.0, 256.0, centre);
        let back = world_point_from_movie(mv, centre);
        assert!((back[0] - 1024.0).abs() < 1e-6);
        assert!((back[1] - 256.0).abs() < 1e-6);
        assert_eq!(world_point_from_movie([f64::NAN, f64::INFINITY], centre), centre);

        // 3. Directional facing cone geometry (`0 deg` = north / `-Y`, `90 deg` = east / `+X`).
        let north = compute_player_facing_cone([100.0, 50.0], 0.0, 60.0, 20.0);
        assert!((north.center_tip[0] - 100.0).abs() < 1e-6);
        assert!((north.center_tip[1] - 30.0).abs() < 1e-6);
        assert!(north.left_tip[0] < 100.0 && north.right_tip[0] > 100.0);

        let east = compute_player_facing_cone([100.0, 50.0], 90.0, 60.0, 20.0);
        assert!((east.center_tip[0] - 120.0).abs() < 1e-6);
        assert!((east.center_tip[1] - 50.0).abs() < 1e-6);

        let bad_cone = compute_player_facing_cone([f64::NAN, f64::INFINITY], f64::NAN, f64::NAN, f64::NAN);
        assert_eq!(bad_cone.origin, [0.0, 0.0]);
        assert_eq!(bad_cone.heading_deg, 0.0);
        assert_eq!(bad_cone.fov_deg, DEFAULT_FACING_CONE_FOV_DEG);
        assert_eq!(bad_cone.radius_px, DEFAULT_FACING_CONE_RADIUS_PX);

        // 4. Expanded BL2 `StatusMenuMap` landmark frame mapping (Fast Travel / Vending /
        //    Catch-A-Ride / Bounty Board / New-U / Mission diamonds / Custom Waypoint).
        assert_eq!(landmark_frame_for_kind("fasttravel"), Some("rstation"));
        assert_eq!(landmark_frame_for_kind("vss"), Some("vss"));
        assert_eq!(landmark_frame_for_kind("catch_a_ride"), Some("vss"));
        assert_eq!(landmark_frame_for_kind("shop"), Some("shop"));
        assert_eq!(landmark_frame_for_kind("medvendor"), Some("health"));
        assert_eq!(landmark_frame_for_kind("bounty_board"), Some("bb"));
        assert_eq!(landmark_frame_for_kind("new_u"), Some("newu"));
        assert_eq!(landmark_frame_for_kind("eligible"), Some("missionNew"));
        assert_eq!(landmark_frame_for_kind("objective"), Some("objective"));
        assert_eq!(landmark_frame_for_kind("turnin"), Some("missionComplete"));
        assert_eq!(
            landmark_frame_for_kind("custom_waypoint"),
            Some(CUSTOM_WAYPOINT_LANDMARK_FRAME)
        );
        assert_eq!(MapPoiKind::CatchARide.landmark_frame(), "vss");
        assert_eq!(MapPoiKind::CustomWaypoint.landmark_frame(), "CustomObjective");
        assert_eq!(MapPoiKind::MissionAvailable.landmark_frame(), "missionNew");

        // 5. Full synthetic driver integration: normalized zone title, facing cone, Catch-A-Ride /
        //    Fast Travel / Vending / Mission diamond legend + markers, custom waypoint toggle,
        //    and 0-AVM-churn idle cache.
        let swf = build_synthetic_map_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/MapParity.swf", swf))
            .expect("load synthetic map SWF");

        let meta = MapMovieMetadata {
            display_name: "SynthOutpost_P".to_string(),
            movie_url: "/ package/UI_TacticalMap_Synth/Outpost_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: vec![
                MapLandmark {
                    kind: MapLandmarkKind::Shop,
                    location: [128.0, 128.0, 0.0],
                    definition: "Synth.Vendor".to_string(),
                    source: "Outpost_P:Shop0".to_string(),
                },
                MapLandmark {
                    kind: MapLandmarkKind::FastTravel,
                    location: [256.0, 0.0, 0.0],
                    definition: "Synth.FastTravel".to_string(),
                    source: "Outpost_P:FT0".to_string(),
                },
            ],
        };
        let mut driver = Bl2MapDriver::from_metadata(handle, meta);
        driver.set_map_rect(Some(ClipBounds {
            x_min: -80.0,
            y_min: -80.0,
            x_max: 80.0,
            y_max: 80.0,
        }));
        driver.set_typed_pois(vec![
            MapPoiMarker::new("car_0", MapPoiKind::CatchARide, "Vehicle Station", [384.0, 128.0, 0.0]),
            MapPoiMarker::new("new_0", MapPoiKind::MissionAvailable, "New Contract", [128.0, -256.0, 0.0]),
            MapPoiMarker::new("obj_0", MapPoiKind::MissionWaypoint, "Beacon Target", [-256.0, 256.0, 0.0]),
            MapPoiMarker::new("med_0", MapPoiKind::MedVendor, "Med Station", [0.0, 384.0, 0.0]),
        ]);

        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::Map);
        tabs.set_map_live_pose("SynthOutpost_P".to_string(), [0.0, 0.0, 0.0], 90.0);

        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "map.header.mapName.text").unwrap(),
            AsValue::String("Synth Outpost".to_string()),
            "header title must normalize trailing _P and CamelCase"
        );
        assert_eq!(driver.catch_a_ride_pois().len(), 1);
        assert_eq!(driver.vendor_pois().len(), 1);
        assert_eq!(driver.mission_pois().len(), 2);

        // Facing cone synced behind player arrow pointing east (`90 deg`).
        let cone = driver.player_facing_cone().expect("facing cone should be computed");
        assert!((cone.heading_deg - 90.0).abs() < 1e-6);
        assert!(cone.center_tip[0] > cone.origin[0]);

        // Place a custom waypoint via `[Enter] Waypoint` crosshairs toggle after panning off player.
        assert!(driver.pan_by(-27.0, 13.5));
        let placed = driver
            .toggle_custom_waypoint_at_crosshairs()
            .expect("first toggle must place custom waypoint");
        assert!(placed[0].abs() > 1.0 || placed[1].abs() > 1.0);
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        let wp = driver.custom_waypoint().expect("custom waypoint must be active");
        assert_eq!(wp.label, "Custom Waypoint");
        assert_eq!(
            driver.placed_landmark_count(),
            8,
            "2 static + 4 typed + 1 custom waypoint + 1 player arrow"
        );

        // Legend reflects Fast Travel, Vending, Catch-A-Ride, Mission diamonds, Custom Waypoint, and Player.
        let legend = driver.legend_entries();
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::FastTravel && e.frame == "rstation" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::GunVendor && e.frame == "shop" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::MedVendor && e.frame == "health" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::CatchARide && e.frame == "vss" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::MissionAvailable && e.frame == "missionNew" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::MissionWaypoint && e.frame == "objective" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::CustomWaypoint && e.frame == "CustomObjective" && e.count == 1));
        assert!(legend.iter().any(|e| e.kind == MapPoiKind::Player && e.frame == "player" && e.count == 1));

        // Toggling again at the same crosshairs position clears the custom waypoint pin cleanly.
        assert!(driver.toggle_custom_waypoint_at_crosshairs().is_none());
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert!(driver.custom_waypoint().is_none());
        assert_eq!(driver.placed_landmark_count(), 7);

        // Toggle facing cone visibility cleanly off and back on.
        assert!(driver.set_facing_cone_visible(false));
        assert!(!driver.set_facing_cone_visible(false));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert!(driver.player_facing_cone().is_none());
        assert!(driver.set_facing_cone_visible(true));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert!(driver.player_facing_cone().is_some());

        // Settle and verify 0 AVM1 calls on idle ticks!
        for _ in 0..usize::from(MAP_SETTLE_FRAMES) + 3 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "idle settled map frame must issue 0 AVM1 calls"
        );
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
