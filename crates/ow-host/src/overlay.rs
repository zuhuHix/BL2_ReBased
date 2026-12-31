//! Owner: lane H4-WEAPON. The play mode's placeholder first-person overlay: a crosshair, a grey block where the held
//! weapon will be (the weapon mesh is lane H6 stage 2's), a muzzle flash on the frame a shot fires, and a marker on
//! the last shot's impact point for two seconds (red when the shot has a damage number, orange when it is `NotYet`).
//! Nothing here is the game's HUD or weapon presentation; sizes and colours are the host's.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-61-*`.
//!
//! [`rects`] builds the overlay as screen rectangles (pixels, top left origin), a pure function of the drawable size,
//! the snapshot's last shot and the view-projection (the impact is projected with `crate::frame`'s matrix, the only
//! conversion). [`Overlay`] draws them in one pass over the frame (load, no depth), and [`paint`] paints the same
//! rectangles into a screenshot's pixels, since the scene capture draws the scene only.

use std::borrow::Cow;

use ow_assets::swf_movie::ScopeSwfBundle;
use ow_core::fmt::fmt_f;
use ow_core::num::{cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_ui::movie::{AsValue, MovieDescriptor, MovieError, MovieHandle, MoviePlayer};

use crate::down::{
    DownPhase, ELEMENTAL_FX_CUTOFF, ElementalScreenFxState, PhaselockEdgePulseState,
    ScreenFeedbackElement,
};
use crate::frame::Mat4;
use crate::inventory::{
    BACKPACK_VISIBLE_ROWS, CompareArrow, GearSlotKind, InventoryItemCardView, InventoryOverlayView,
    InventoryPanelFocus, ItemMark,
};
use crate::loadout::WeaponFamily;
use crate::sim::{HudSnapshot, LoadoutHudView, ShotView};
use crate::ui::{RuffleMoviePlayer, UiScaleMode, rewrite_swf_stage_rect};
use crate::vendors::{VendorOverlayView, VendorTab};

/// How long the impact marker stays, simulation steps (2 s at 1/60 s).
pub const MARKER_STEPS: u64 = 120;
/// Legacy cap for basic debug rects (kept for existing callers/tests).
pub const MAX_RECTS: usize = 24;
/// GPU vertex buffer capacity in rectangles, large enough for full side-by-side ECHO Inventory compare cards,
/// equipped slots, backpack rows, ammo/currency footer, and 5x7 bitmap glyphs without truncation.
const GPU_MAX_RECTS: usize = 65_536;

/// A filled rectangle: pixels `x0..x1` by `y0..y1` (top left origin) in an sRGB colour.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub srgb: [u8; 4],
}

/// Alias for [`Rect`] shared by overlay banner helpers (`rects_down_state_overlay`, `rects_status_toast`).
pub type OverlayRect = Rect;

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32, srgb: [u8; 4]) -> Rect {
        Rect { x0, y0, x1, y1, srgb }
    }
}

const WHITE: [u8; 4] = [235, 235, 235, 255];
const BODY: [u8; 4] = [70, 72, 76, 255];
const BARREL: [u8; 4] = [40, 41, 44, 255];
const FLASH: [u8; 4] = [255, 214, 90, 255];
const HIT: [u8; 4] = [230, 40, 40, 255];
const NOT_YET: [u8; 4] = [255, 150, 30, 255];
const BAR_BG: [u8; 4] = [24, 26, 30, 255];
const HEALTH_FILL: [u8; 4] = [208, 46, 46, 255];
/// Critical-health red warning triangle fill & dark outline colors mirrored next to the fallback
/// bottom-left health bar when `health_frac <= CRITICAL_HEALTH_WARN_FRAC` (`<= 25%` HP, matching
/// `ref_01.png` / `ref_angel_live.png`; **UNVERIFIED** host UI stand-in).
const CRITICAL_HEALTH_TRIANGLE_FILL: [u8; 4] = [226, 28, 32, 255];
const CRITICAL_HEALTH_TRIANGLE_OUTLINE: [u8; 4] = [14, 10, 12, 245];
/// Health fraction threshold at or below which the fallback HUD mirrors BL2's critical-health red
/// warning triangle (`<= 25%` HP while alive; **UNVERIFIED** native threshold).
pub const CRITICAL_HEALTH_WARN_FRAC: f32 = 0.25;
const SHIELD_FILL: [u8; 4] = [56, 166, 232, 255];
const FFYL_FILL: [u8; 4] = [235, 160, 36, 255];
const PROMPT_FILL: [u8; 4] = [235, 224, 120, 255];
const HUD_PANEL_BG: [u8; 4] = [14, 18, 24, 210];
const HUD_BORDER: [u8; 4] = [68, 78, 92, 220];
const HUD_TEXT_MAIN: [u8; 4] = [242, 244, 248, 255];
const HUD_TEXT_SUB: [u8; 4] = [196, 206, 218, 255];
const HUD_PHASELOCK_READY: [u8; 4] = [198, 128, 255, 255];
const HUD_PHASELOCK_ACTIVE: [u8; 4] = [238, 120, 255, 255];
const HUD_PHASELOCK_CD: [u8; 4] = [165, 170, 184, 255];
const PROMPT_BANNER_BG: [u8; 4] = [12, 16, 22, 218];
const PROMPT_BANNER_BORDER: [u8; 4] = [68, 198, 232, 235];
const PROMPT_KEYCAP_BG: [u8; 4] = [242, 188, 42, 255];
const PROMPT_KEYCAP_BORDER: [u8; 4] = [255, 228, 130, 255];
const PROMPT_KEYCAP_TEXT: [u8; 4] = [18, 20, 24, 255];
const VENDOR_SCRIM: [u8; 4] = [6, 9, 14, 152];
const VENDOR_PANEL_BG: [u8; 4] = [14, 20, 28, 238];
const VENDOR_HEADER_BG: [u8; 4] = [20, 28, 40, 245];
const VENDOR_ROW_BG: [u8; 4] = [22, 30, 42, 220];
const VENDOR_ROW_SELECTED: [u8; 4] = [34, 54, 76, 245];
const VENDOR_GOLD: [u8; 4] = [250, 204, 52, 255];
const VENDOR_CYAN: [u8; 4] = [68, 204, 238, 255];
const VENDOR_TOAST_OK_BG: [u8; 4] = [22, 68, 44, 238];
const VENDOR_TOAST_ERR_BG: [u8; 4] = [96, 24, 28, 242];
const VENDOR_PRICE_CANT_AFFORD: [u8; 4] = [232, 82, 82, 255];
const VENDOR_SOLD_OUT_TEXT: [u8; 4] = [132, 140, 152, 255];
const INV_SCRIM: [u8; 4] = [5, 10, 18, 174];
const INV_PANEL_BG_STANDALONE: [u8; 4] = [11, 19, 30, 232];
const INV_HEADER_BG: [u8; 4] = [16, 28, 46, 240];
const INV_SUBHEADER_BG: [u8; 4] = [18, 34, 54, 214];
const INV_ROW_BG: [u8; 4] = [18, 28, 42, 216];
const INV_ROW_SELECTED: [u8; 4] = [32, 58, 86, 242];
const INV_CARD_BG: [u8; 4] = [12, 21, 34, 238];
const INV_CYAN: [u8; 4] = [68, 206, 242, 255];
const INV_GOLD: [u8; 4] = [250, 204, 52, 255];
const INV_COMPARE_GREEN: [u8; 4] = [76, 224, 118, 255];
const INV_ARROW_BETTER: [u8; 4] = [72, 232, 104, 255];
const INV_ARROW_WORSE: [u8; 4] = [240, 74, 74, 255];
const INV_ARROW_EQUAL: [u8; 4] = [138, 158, 178, 255];
const INV_ERIDIUM: [u8; 4] = [210, 120, 255, 255];
const INV_FLAVOR_RED: [u8; 4] = [238, 92, 84, 255];
const INV_SWAP_BANNER_BG: [u8; 4] = [64, 46, 12, 242];
const INV_FAV_BG: [u8; 4] = [78, 60, 14, 235];
const INV_JUNK_BG: [u8; 4] = [96, 28, 32, 235];
const INV_DIM_BORDER: [u8; 4] = [44, 66, 88, 220];
const DOWN_BANNER_BG: [u8; 4] = [18, 12, 14, 224];
const DOWN_FFYL_BORDER: [u8; 4] = [235, 160, 36, 245];
const DOWN_FFYL_BAR_BG: [u8; 4] = [34, 22, 20, 235];
const DOWN_FFYL_BAR_FILL: [u8; 4] = [238, 134, 34, 255];
const DOWN_NEWU_BG: [u8; 4] = [10, 18, 28, 228];
const DOWN_NEWU_BORDER: [u8; 4] = [68, 204, 238, 245];
const DOWN_SW_BG: [u8; 4] = [16, 26, 18, 228];
const DOWN_SW_BORDER: [u8; 4] = [250, 204, 52, 255];
const TOAST_BG: [u8; 4] = [12, 18, 28, 224];
const TOAST_BORDER: [u8; 4] = [68, 204, 238, 240];
const TOAST_ACCENT: [u8; 4] = [250, 204, 52, 255];

// Lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES (AI-assisted (Antigravity / Gemini 4 Neon);
// UNVERIFIED host stand-in dimensions, colors, fade curves, and projection offsets).
const MAX_FLOATING_DAMAGE_EVENTS: usize = 64;
const FLOATING_DAMAGE_LIFETIME_SEC: f32 = 1.2;
const FLOATING_DAMAGE_FADE_WINDOW_SEC: f32 = 0.35;
const FLOATING_DAMAGE_RISE_PX: f32 = 52.0;
const DAMAGE_SHADOW_RGB: [u8; 3] = [8, 10, 14];
const CRIT_BANNER_FILL_RGB: [u8; 3] = [184, 24, 24];
const CRIT_BANNER_GOLD_RGB: [u8; 3] = [255, 214, 56];
// Wave 13 #3: RESIST! / BLOCKED! callout banner palettes (UNVERIFIED host stand-in presentation).
const RESIST_BANNER_FILL_RGB: [u8; 3] = [44, 58, 78];
const RESIST_BANNER_TEXT_RGB: [u8; 3] = [156, 190, 224];
const BLOCKED_BANNER_FILL_RGB: [u8; 3] = [52, 56, 64];
const BLOCKED_BANNER_TEXT_RGB: [u8; 3] = [208, 216, 226];
/// Hard upper bound on rectangles emitted per floating-damage event (Wave 13 #3; **UNVERIFIED**).
pub const MAX_FLOATING_DAMAGE_RECTS_PER_EVENT: usize = 512;
/// Hard upper bound on total rectangles emitted by [`rects_floating_damage_numbers`] (Wave 13 #3;
/// **UNVERIFIED**).
pub const MAX_FLOATING_DAMAGE_TOTAL_RECTS: usize =
    MAX_FLOATING_DAMAGE_EVENTS * MAX_FLOATING_DAMAGE_RECTS_PER_EVENT;

const MAX_ENEMY_HEALTH_BARS: usize = 24;
const ENEMY_BAR_FRAME_BG: [u8; 4] = [12, 15, 20, 224];
const ENEMY_BAR_FRAME_BORDER: [u8; 4] = [74, 84, 98, 235];
const ENEMY_BAR_TRACK_BG: [u8; 4] = [26, 28, 34, 240];
const ENEMY_HEALTH_FILL: [u8; 4] = [214, 38, 42, 255];
const ENEMY_SHIELD_FILL: [u8; 4] = [52, 186, 242, 255];
const STATUS_BADGE_SLAG: [u8; 4] = [184, 98, 252, 255];
const STATUS_BADGE_FIRE: [u8; 4] = [248, 140, 36, 255];
const STATUS_BADGE_SHK: [u8; 4] = [68, 212, 248, 255];
const STATUS_BADGE_COR: [u8; 4] = [92, 224, 78, 255];
const STATUS_BADGE_LOCK: [u8; 4] = [242, 92, 222, 255];
const STATUS_BADGE_TEXT: [u8; 4] = [12, 14, 18, 255];

// Lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS & UI-PARITY-C
// (AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in dimensions, colors, fade curves,
// radar scaling, and indicator geometry).
const MAX_MINIMAP_BLIPS: usize = 128;
const MAX_MINIMAP_RECTS: usize = 3584;
const MINIMAP_ELEVATION_THRESHOLD_UU: f32 = 180.0;
const MINIMAP_BG: [u8; 4] = [8, 16, 28, 184];
const MINIMAP_INNER_SHADE: [u8; 4] = [4, 10, 18, 152];
const MINIMAP_BORDER: [u8; 4] = [66, 202, 240, 224];
const MINIMAP_CORNER_ACCENT: [u8; 4] = [126, 232, 255, 245];
const MINIMAP_GRID: [u8; 4] = [56, 148, 188, 52];
const MINIMAP_RING: [u8; 4] = [74, 182, 224, 96];
const MINIMAP_NORTH_BG: [u8; 4] = [6, 14, 24, 224];
const MINIMAP_NORTH_FG: [u8; 4] = [252, 214, 68, 255];
const MINIMAP_PLAYER_CHEVRON: [u8; 4] = [244, 250, 255, 255];
const MINIMAP_PLAYER_OUTLINE: [u8; 4] = [8, 14, 20, 230];
const MINIMAP_BLIP_OUTLINE: [u8; 4] = [8, 12, 16, 224];
const MINIMAP_BLIP_ENEMY: [u8; 4] = [238, 46, 46, 255];
const MINIMAP_BLIP_ELEV_UP: [u8; 4] = [255, 208, 208, 255];
const MINIMAP_BLIP_ELEV_DOWN: [u8; 4] = [255, 172, 172, 255];
const MINIMAP_BLIP_FRIENDLY: [u8; 4] = [86, 224, 134, 255];
const MINIMAP_BLIP_VENDOR: [u8; 4] = [62, 228, 96, 255];
const MINIMAP_BLIP_FAST_TRAVEL: [u8; 4] = [56, 224, 250, 255];
const MINIMAP_BLIP_OBJECTIVE: [u8; 4] = [255, 212, 48, 255];
const MINIMAP_BLIP_LOOT_RARE: [u8; 4] = [184, 96, 255, 255];
const MINIMAP_BLIP_LOOT_LEGENDARY: [u8; 4] = [255, 154, 34, 255];
const MINIMAP_BLIP_LOOT_CORE: [u8; 4] = [255, 240, 170, 255];
const MINIMAP_BLIP_COMPANION: [u8; 4] = [104, 194, 255, 255];
// Wave 10 First-Hour POI stand-in palettes (UNVERIFIED host presentation).
const MINIMAP_BLIP_CATCH_A_RIDE: [u8; 4] = [32, 214, 198, 255];
const MINIMAP_BLIP_CATCH_A_RIDE_CORE: [u8; 4] = [182, 250, 244, 255];
const MINIMAP_BLIP_BOUNTY_BOARD: [u8; 4] = [234, 174, 52, 255];
const MINIMAP_BLIP_BOUNTY_BOARD_CORE: [u8; 4] = [54, 36, 16, 255];
const MINIMAP_BLIP_QUICK_CHANGE: [u8; 4] = [228, 92, 232, 255];
const MINIMAP_BLIP_QUICK_CHANGE_ACCENT: [u8; 4] = [88, 236, 248, 255];
const MINIMAP_BLIP_LEVEL_TRANSITION: [u8; 4] = [255, 128, 24, 255];
const MINIMAP_BLIP_MISSION_TURN_IN: [u8; 4] = [255, 192, 32, 255];
const MINIMAP_BLIP_MISSION_AVAILABLE: [u8; 4] = [250, 238, 64, 255];
const MINIMAP_BLIP_GLYPH_DARK: [u8; 4] = [18, 16, 10, 255];

const HITMARKER_NORMAL_RGB: [u8; 3] = [248, 248, 252];
const HITMARKER_CRIT_RGB: [u8; 3] = [242, 42, 42];
const HITMARKER_KILL_ACCENT_RGB: [u8; 3] = [255, 88, 52];
// Wave 13 #3: Shield / Blocked hitmarker palettes & rect budget (UNVERIFIED host stand-in presentation).
const HITMARKER_SHIELD_RGB: [u8; 3] = [62, 206, 255];
const HITMARKER_SHIELD_CHEVRON_RGB: [u8; 3] = [178, 240, 255];
const HITMARKER_BLOCKED_RGB: [u8; 3] = [156, 166, 178];
const HITMARKER_BLOCKED_EDGE_RGB: [u8; 3] = [210, 218, 226];
/// Hard upper bound on rectangles emitted by a single hitmarker draw call (Wave 13 #3; **UNVERIFIED**).
pub const MAX_HITMARKER_RECTS: usize = 280;

const MAX_DIRECTIONAL_DAMAGE_ARCS: usize = 16;
const DAMAGE_ARC_HEALTH_RGB: [u8; 3] = [232, 34, 38];
const DAMAGE_ARC_HEALTH_CORE_RGB: [u8; 3] = [255, 118, 96];
const DAMAGE_ARC_SHIELD_RGB: [u8; 3] = [52, 198, 252];
const DAMAGE_ARC_SHIELD_CORE_RGB: [u8; 3] = [168, 236, 255];

// Wave 9B #5: Animated Elemental Affliction Screen-Edge FX + Phaselock Siren Radial Edge Pulse
// (AI-assisted (Antigravity / remote zuhuPC worker); all procedural aesthetics, palettes, timing
// curves, and perimeter geometry remain **UNVERIFIED** against running `Borderlands2.exe`).
/// Minimum clear centered crosshair keepout fraction (`55%` × `55%` screen center never occluded;
/// Wave 9B #5; **UNVERIFIED** host playability invariant).
pub const SCREEN_EDGE_FX_CENTER_KEEPOUT_FRAC: f32 = 0.55;
/// Hard upper bound on total overlay rectangles emitted by [`rects_elemental_screen_fx`] across all
/// four elemental channels plus Maya's Phaselock Siren pulse combined (Wave 9B #5; **UNVERIFIED**).
pub const MAX_ELEMENTAL_SCREEN_FX_RECTS: usize = 512;
const SCREEN_EDGE_FX_MIN_VIEWPORT_PX: u32 = 8;

const FX_FIRE_RIM_RGB: [u8; 3] = [228, 64, 14];
const FX_FIRE_OUTER_RGB: [u8; 3] = [246, 94, 18];
const FX_FIRE_MID_RGB: [u8; 3] = [255, 152, 26];
const FX_FIRE_GOLD_RGB: [u8; 3] = [255, 224, 78];
const FX_FIRE_EMBER_RGB: [u8; 3] = [255, 238, 132];

const FX_SHOCK_RIM_RGB: [u8; 3] = [32, 168, 255];
const FX_SHOCK_ARC_OUTER_RGB: [u8; 3] = [44, 214, 255];
const FX_SHOCK_ARC_CORE_RGB: [u8; 3] = [200, 248, 255];
const FX_SHOCK_SPARK_RGB: [u8; 3] = [238, 252, 255];

const FX_CORROSIVE_SLUDGE_RGB: [u8; 3] = [42, 178, 28];
const FX_CORROSIVE_RING_RGB: [u8; 3] = [24, 118, 18];
const FX_CORROSIVE_BUBBLE_RGB: [u8; 3] = [96, 238, 42];
const FX_CORROSIVE_GLINT_RGB: [u8; 3] = [188, 255, 96];

const FX_SLAG_RIM_RGB: [u8; 3] = [96, 18, 156];
const FX_SLAG_CRYSTAL_RGB: [u8; 3] = [148, 30, 220];
const FX_SLAG_VEIN_RGB: [u8; 3] = [204, 88, 252];
const FX_SLAG_GLINT_RGB: [u8; 3] = [236, 178, 255];

const FX_PHASELOCK_HALO_RGB: [u8; 3] = [168, 38, 224];
const FX_PHASELOCK_PULSE_RGB: [u8; 3] = [236, 72, 246];
const FX_PHASELOCK_CREST_RGB: [u8; 3] = [255, 172, 255];

const MAX_XP_POPUPS: usize = 12;
#[cfg(test)]
const XP_POPUP_BG_RGB: [u8; 3] = [10, 18, 28];
/// Pure white XP gain glyph color confirmed live in `ORACLE-LIVE-1`
/// (`ref_xp_popup.png` & `ref_xp_popup_t2.png`: `"250xp"` in white `#FFFFFF` with crisp dark outline).
const XP_POPUP_WHITE_RGB: [u8; 3] = [255, 255, 255];
/// Cyan XP-bar pulse accent color aligned with `ref_xp_popup.png` / `ref_xp_popup_t3.png` XP bar
/// absorption glow.
const XP_POPUP_CYAN_RGB: [u8; 3] = [102, 236, 255];
const LEVEL_UP_BG_RGB: [u8; 3] = [28, 18, 6];
const LEVEL_UP_GOLD_RGB: [u8; 3] = [255, 204, 48];
const LEVEL_UP_ORANGE_RGB: [u8; 3] = [248, 128, 24];
const LEVEL_UP_SKILL_CYAN_RGB: [u8; 3] = [110, 232, 255];

// Lane L6-4: 3D World-Space Mission Waypoint Diamond Reticle (AI-assisted (Antigravity / Gemini 4 Neon);
// UNVERIFIED host HUD stand-in dimensions, safe margins, colors, diamond geometry, and distance readout).
const WORLD_WAYPOINT_MIN_DISTANCE_M: f32 = 3.0;
const WORLD_WAYPOINT_EDGE_MARGIN_PX: f32 = 48.0;
const WORLD_WAYPOINT_OUTLINE: [u8; 4] = [8, 14, 22, 232];
const WORLD_WAYPOINT_PRIMARY_CYAN: [u8; 4] = [64, 224, 255, 245];
const WORLD_WAYPOINT_PRIMARY_GOLD: [u8; 4] = [255, 214, 58, 255];
const WORLD_WAYPOINT_OPTIONAL_CYAN: [u8; 4] = [112, 214, 236, 220];
const WORLD_WAYPOINT_OPTIONAL_PIP: [u8; 4] = [204, 246, 255, 245];
const WORLD_WAYPOINT_CORE_WHITE: [u8; 4] = [248, 252, 255, 255];
const WORLD_WAYPOINT_DIST_BG: [u8; 4] = [8, 14, 22, 188];
const WORLD_WAYPOINT_DIST_TEXT: [u8; 4] = [232, 248, 255, 255];
const WORLD_WAYPOINT_LABEL_TEXT: [u8; 4] = [255, 228, 128, 245];

// Wave 14 #5: Floating 3D World-Space Mission Giver (`!`), Turn-In (`?`) & Objective Markers
// (AI-assisted (Antigravity / Gemini Helium); UNVERIFIED host HUD stand-in geometry, colors,
// bobbing curves, and distance fade ranges).
/// Maximum number of floating 3D world-space mission markers projected or drawn per frame
/// (Wave 14 #5; **UNVERIFIED** host cap).
pub const MAX_WORLD_MISSION_MARKERS: usize = 24;
/// Approximate Unreal-units-to-meters ratio used for distance readouts
/// (Wave 14 #5; **UNVERIFIED** host stand-in conversion).
pub const WORLD_MISSION_UU_PER_METER: f32 = 100.0;
/// Distance (uu) where marker scale and alpha begin to attenuate smoothly
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_FADE_START_UU: f32 = 1_800.0;
/// Distance (uu) where marker scale and alpha reach their floor values
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_FADE_END_UU: f32 = 8_000.0;
/// Minimum scale factor applied to distant world mission markers
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_MIN_SCALE: f32 = 0.55;
/// Maximum scale factor applied to nearby world mission markers
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_MAX_SCALE: f32 = 1.25;
/// Vertical bobbing amplitude in pixels at 720p for `!` and `?` markers
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_BOB_AMPLITUDE_PX: f32 = 4.5;
/// Vertical bobbing frequency in Hz for `!` and `?` markers
/// (Wave 14 #5; **UNVERIFIED** host tuning).
pub const WORLD_MISSION_MARKER_BOB_SPEED_HZ: f32 = 1.15;
const WORLD_MISSION_MARKER_EDGE_MARGIN_PX: f32 = 48.0;
const WORLD_MISSION_MARKER_LABEL_MAX_CHARS: usize = 24;
const WORLD_MISSION_MARKER_OUTLINE: [u8; 4] = [10, 12, 16, 240];
const WORLD_MISSION_BADGE_BG: [u8; 4] = [14, 18, 24, 180];
const WORLD_MISSION_GIVER_YELLOW: [u8; 4] = [255, 224, 32, 255];
const WORLD_MISSION_GIVER_HIGHLIGHT: [u8; 4] = [255, 250, 176, 255];
const WORLD_MISSION_GIVER_HALO: [u8; 4] = [255, 196, 20, 92];
const WORLD_MISSION_TURN_IN_GOLD: [u8; 4] = [255, 184, 24, 255];
const WORLD_MISSION_TURN_IN_HIGHLIGHT: [u8; 4] = [255, 236, 138, 255];
const WORLD_MISSION_TURN_IN_HALO: [u8; 4] = [255, 148, 16, 104];

// Lane WE2-BL2-SCOPED-OPTIC-RETICLE-OVERLAY (AI-assisted (Antigravity / Gemini 4 Neon);
// UNVERIFIED host stand-in dimensions, colors, bezel accents, crosshair stadia, and ammo gauge geometry).
const SCOPE_APERTURE_RADIUS_FRAC: f32 = 0.43;
const SCOPE_APERTURE_BANDS: usize = 64;
const SCOPE_RIM_SEGMENTS: usize = 72;
const SCOPE_STADIA_TICKS: usize = 5;
const SCOPE_AMMO_SEGMENTS: usize = 10;
const SCOPE_HOUSING_RGB: [u8; 3] = [6, 8, 12];
const SCOPE_INNER_BEVEL_RGB: [u8; 3] = [4, 6, 10];
const SCOPE_HAIRLINE_RGB: [u8; 3] = [14, 18, 24];
const SCOPE_READOUT_BG_RGB: [u8; 3] = [8, 12, 18];
const SCOPE_AMMO_EMPTY_RGB: [u8; 3] = [28, 36, 46];
const SCOPE_AMMO_LOW_RGB: [u8; 3] = [246, 68, 48];
const SCOPE_STANDARD_RIM_RGB: [u8; 3] = [116, 178, 206];
const SCOPE_STANDARD_ACCENT_RGB: [u8; 3] = [212, 236, 248];
const SCOPE_STANDARD_PIP_RGB: [u8; 3] = [244, 58, 58];
const SCOPE_MALIWAN_RIM_RGB: [u8; 3] = [56, 228, 236];
const SCOPE_MALIWAN_ACCENT_RGB: [u8; 3] = [132, 246, 252];
const SCOPE_HYPERION_RIM_RGB: [u8; 3] = [58, 212, 248];
const SCOPE_HYPERION_ACCENT_RGB: [u8; 3] = [252, 206, 54];
const SCOPE_JAKOBS_RIM_RGB: [u8; 3] = [214, 172, 86];
const SCOPE_JAKOBS_ACCENT_RGB: [u8; 3] = [244, 214, 134];
const SCOPE_JAKOBS_PIP_RGB: [u8; 3] = [246, 86, 48];
const SCOPE_DAHL_RIM_RGB: [u8; 3] = [68, 204, 224];
const SCOPE_DAHL_ACCENT_RGB: [u8; 3] = [174, 234, 244];
const SCOPE_VLADOF_RIM_RGB: [u8; 3] = [232, 68, 52];
const SCOPE_VLADOF_ACCENT_RGB: [u8; 3] = [252, 148, 64];
const SCOPE_TORGUE_RIM_RGB: [u8; 3] = [246, 134, 38];
const SCOPE_TORGUE_ACCENT_RGB: [u8; 3] = [255, 204, 54];

// Lane STORY-D2 & P3-BOSS: Freeze-Frame Boss Intro Title Cards (AI-assisted (Antigravity / Gemini 4 Neon);
// UNVERIFIED card phase ratios and cooked `Mati_TCText_*` linear->sRGB palettes;
// fallback 2D rect geometry remains an UNVERIFIED host stand-in).
/// Default boss intro splash card duration in seconds (**UNVERIFIED** legacy host timing, kept for compatibility).
pub const BOSS_INTRO_DEFAULT_DURATION_SEC: f32 = 2.8;
/// Full main-sequence InterpData_1 length (ow-package InterpLength, not the card hold).
pub const BOSS_INTRO_MATINEE_DURATION_SEC: f32 = 10.35;
/// UNVERIFIED visible window used by the existing normalized title and audio beats.
pub const BOSS_TITLE_WINDOW_SEC: f32 = 4.65;
/// UNVERIFIED offset into the full `InterpData_1` Matinee where the visible title-card freeze
/// window begins (`10.35 - 4.65 = 5.70 s`, past the initial cliff-leap approach).
pub(crate) const BOSS_TITLE_POSE_START_SEC: f32 =
    BOSS_INTRO_MATINEE_DURATION_SEC - BOSS_TITLE_WINDOW_SEC;
pub(crate) const BOSS_BAR_FRACTION: f32 = 0.115;

/// Advance through the entrance inside the title-card window, then hold one pose until the
/// overlay clears. UNVERIFIED host staging. Do not let a looping clip wrap during the hold.
pub(crate) fn boss_title_pose_time(progress: f32) -> f32 {
    if !progress.is_finite() {
        return BOSS_TITLE_POSE_START_SEC;
    }
    BOSS_TITLE_POSE_START_SEC + progress.clamp(0.0, BOSS_INTRO_TITLE_IN_END) * BOSS_TITLE_WINDOW_SEC
}
/// Normalized end of background / letterbox punch-in (`0.40 / 4.65`).
pub const BOSS_INTRO_BG_IN_END: f32 = 0.086;
/// Normalized start of boss title slide-in (`0.20 / 4.65`).
pub const BOSS_INTRO_TITLE_START: f32 = 0.043;
/// Normalized end of boss title slide-in (`0.40 / 4.65`).
pub const BOSS_INTRO_TITLE_IN_END: f32 = 0.086;
/// Normalized start of delayed flavor-text punch-in synced to `_FLAVORTEXT` audio sting (`1.40 / 4.65`).
pub const BOSS_INTRO_FLAVOR_START: f32 = 0.301;
/// Normalized end of flavor-text punch-in (`1.575 / 4.65`).
pub const BOSS_INTRO_FLAVOR_IN_END: f32 = 0.339;
/// Normalized start of synchronized text/card exit (`4.40 / 4.65`).
pub const BOSS_INTRO_TEXT_OUT_START: f32 = 0.946;

const BOSS_INTRO_SLIDE_IN_END: f32 = 0.18;
const BOSS_INTRO_HOLD_END: f32 = 0.82;
const BOSS_INTRO_SLANT_SLICES: usize = 20;
const BOSS_INTRO_TAG_SLANT_SLICES: usize = 12;

/// Solid matte black letterbox fill (`[0.03, 0.03, 0.04, 1.0]` in sRGB bytes, 100% opaque).
const BOSS_BAR_INK_RGB: [u8; 3] = [8, 8, 10];
const BOSS_CRIMSON_INK_RGB: [u8; 3] = [18, 18, 20];
const BOSS_CRIMSON_PRIMARY_RGB: [u8; 3] = [255, 230, 36];
const BOSS_CRIMSON_SECONDARY_RGB: [u8; 3] = [255, 158, 27];
const BOSS_CRIMSON_TITLE_RGB: [u8; 3] = [247, 254, 255];
const BOSS_CRIMSON_TAG_BG_RGB: [u8; 3] = [28, 22, 18];
const BOSS_CRIMSON_TAG_TEXT_RGB: [u8; 3] = [255, 230, 36];

const BOSS_ARCTIC_INK_RGB: [u8; 3] = [15, 19, 26];
const BOSS_ARCTIC_PRIMARY_RGB: [u8; 3] = [30, 130, 255];
const BOSS_ARCTIC_SECONDARY_RGB: [u8; 3] = [255, 107, 26];
const BOSS_ARCTIC_TITLE_RGB: [u8; 3] = [245, 250, 255];
const BOSS_ARCTIC_TAG_BG_RGB: [u8; 3] = [16, 27, 46];
const BOSS_ARCTIC_TAG_TEXT_RGB: [u8; 3] = [184, 212, 255];

const BOSS_PYRO_INK_RGB: [u8; 3] = [18, 10, 8];
const BOSS_PYRO_PRIMARY_RGB: [u8; 3] = [255, 75, 82];
const BOSS_PYRO_SECONDARY_RGB: [u8; 3] = [255, 208, 40];
const BOSS_PYRO_TITLE_RGB: [u8; 3] = [250, 255, 252];
const BOSS_PYRO_TAG_BG_RGB: [u8; 3] = [33, 16, 12];
const BOSS_PYRO_TAG_TEXT_RGB: [u8; 3] = [255, 208, 40];

const BOSS_HYPERION_INK_RGB: [u8; 3] = [14, 15, 20];
const BOSS_HYPERION_PRIMARY_RGB: [u8; 3] = [250, 196, 36];
const BOSS_HYPERION_SECONDARY_RGB: [u8; 3] = [90, 208, 255];
const BOSS_HYPERION_TITLE_RGB: [u8; 3] = [255, 255, 255];
const BOSS_HYPERION_TAG_BG_RGB: [u8; 3] = [21, 25, 36];
const BOSS_HYPERION_TAG_TEXT_RGB: [u8; 3] = [232, 238, 246];

fn linear_channel_to_srgb_u8(linear: f32) -> u8 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0;
    }
    let c = f64::from(linear.clamp(0.0, 1.0));
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * pow_f64(c, 1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8
}

/// Compact 5x7 ASCII bitmap glyph rows (bit 4 = leftmost pixel, bit 0 = rightmost pixel).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' | '—' | '–' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '\'' => [0b00100, 0b00100, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        '$' => [0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00100, 0b01000],
        '>' => [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
        '<' => [0b00001, 0b00010, 0b00100, 0b01000, 0b00100, 0b00010, 0b00001],
        '*' => [0b00000, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00000],
        '=' => [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000],
        '^' => [0b00100, 0b01010, 0b10001, 0b00000, 0b00000, 0b00000, 0b00000],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '"' => [0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}

/// Emits horizontal run-merged pixel rectangles for `text` in a 5x7 bitmap font (`scale` px per pixel) so strings
/// stay compact inside `GPU_MAX_RECTS`.
fn push_bitmap_text(out: &mut Vec<Rect>, x0: f32, y0: f32, scale: f32, text: &str, color: [u8; 4]) {
    let mut cursor_x = x0;
    let advance = 6.0 * scale;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let py0 = y0 + (ry as f32) * scale;
            let py1 = py0 + scale;
            let mut col = 0u8;
            while col < 5 {
                let mask = 1u8 << (4 - col);
                if (bits & mask) != 0 {
                    let start = col;
                    while col < 5 && (bits & (1u8 << (4 - col))) != 0 {
                        col += 1;
                    }
                    out.push(Rect::new(
                        cursor_x + f32::from(start) * scale,
                        py0,
                        cursor_x + f32::from(col) * scale,
                        py1,
                        color,
                    ));
                } else {
                    col += 1;
                }
            }
        }
        cursor_x += advance;
    }
}

/// Builds a crisp Borderlands-style lower-center `[E] ...` interaction prompt banner.
///
/// Designed to overlay cleanly alongside Borderlands 2's Scaleform `UI_HUD.HUD` without hiding `UI_HUD`
/// (lane I1; **UNVERIFIED** host UI stand-in).
pub fn rects_interact_prompt(width: u32, height: u32, prompt: &str) -> Vec<Rect> {
    let trimmed = prompt.trim();
    if width == 0 || height == 0 || trimmed.is_empty() {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale = if width >= 960 { 2.0 } else { 1.5 };
    let glyph_h = 7.0 * scale;
    let char_adv = 6.0 * scale;

    // Split an optional leading `[X]` keycap (e.g. `[E] Open Door`) so the key gets a Borderlands amber badge.
    let (keycap, label) = if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((key, tail)) = rest.split_once(']')
        && !key.is_empty()
        && key.chars().count() <= 3
    {
        (Some(key.trim()), tail.trim())
    } else {
        (None, trimmed)
    };

    let pad_x = 12.0;
    let pad_y = 8.0;
    let key_pad_x = 6.0;
    let key_pad_y = 4.0;
    let gap = if keycap.is_some() && !label.is_empty() { 10.0 } else { 0.0 };

    let key_w = keycap.map_or(0.0, |k| {
        (k.chars().count() as f32) * char_adv - scale + key_pad_x * 2.0
    });
    let max_banner_w = (w * 0.72).max(pad_x * 2.0 + key_w + gap + char_adv * 4.0);
    let max_label_w = (max_banner_w - pad_x * 2.0 - key_w - gap).max(0.0);
    let max_label_chars = ((max_label_w + scale) / char_adv).floor().max(0.0) as usize;
    let fitted_label = fit_text(label, max_label_chars);
    let label_w = if fitted_label.is_empty() {
        0.0
    } else {
        (fitted_label.chars().count() as f32) * char_adv - scale
    };
    let content_w = key_w + gap + label_w;
    let banner_w = (content_w + pad_x * 2.0).min(w * 0.72);
    let banner_h = glyph_h + (key_pad_y + pad_y) * 2.0;

    let cx = w * 0.5;
    let cy = h * 0.68;
    let margin_x = 8.0_f32.min(w * 0.5);
    let margin_y = 8.0_f32.min(h * 0.5);
    let x0 = (cx - banner_w * 0.5).max(margin_x);
    let x1 = (cx + banner_w * 0.5).min(w - margin_x);
    let y0 = (cy - banner_h * 0.5).max(margin_y);
    let y1 = (cy + banner_h * 0.5).min(h - margin_y);
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }

    let est_glyph_chars = keycap.map_or(0, str::len) + fitted_label.len();
    let mut out = Vec::with_capacity(64 + est_glyph_chars * 8);
    // Dark slate backdrop with crisp Borderlands cyan accent borders and amber left bar.
    out.push(Rect::new(x0, y0, x1, y1, PROMPT_BANNER_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 2.0, PROMPT_BANNER_BORDER));
    out.push(Rect::new(x0, y1 - 1.0, x1, y1, PROMPT_BANNER_BORDER));
    out.push(Rect::new(x0, y0, x0 + 3.0, y1, PROMPT_KEYCAP_BG));

    let mut cursor_x = x0 + pad_x;
    let text_y = y0 + (banner_h - glyph_h) * 0.5;
    if let Some(key) = keycap {
        let kx0 = cursor_x;
        let kx1 = kx0 + key_w;
        let ky0 = text_y - key_pad_y;
        let ky1 = text_y + glyph_h + key_pad_y;
        out.push(Rect::new(kx0, ky0, kx1, ky1, PROMPT_KEYCAP_BG));
        out.push(Rect::new(kx0, ky0, kx1, ky0 + 1.0, PROMPT_KEYCAP_BORDER));
        push_bitmap_text(&mut out, kx0 + key_pad_x, text_y, scale, key, PROMPT_KEYCAP_TEXT);
        cursor_x = kx1 + gap;
    }
    if !fitted_label.is_empty() {
        push_bitmap_text(&mut out, cursor_x, text_y, scale, &fitted_label, HUD_TEXT_MAIN);
    }
    clamp_rects_to_viewport(&mut out, width, height);
    out
}

fn fit_text(text: &str, max_chars: usize) -> Cow<'_, str> {
    if text.chars().count() <= max_chars {
        return Cow::Borrowed(text);
    }
    if max_chars >= 4 {
        let mut s: String = text.chars().take(max_chars - 3).collect();
        s.push_str("...");
        Cow::Owned(s)
    } else {
        Cow::Owned(text.chars().take(max_chars).collect())
    }
}

fn clamp_rects_from(rects: &mut Vec<OverlayRect>, start: usize, w: f32, h: f32) {
    let mut write = start;
    for read in start..rects.len() {
        let mut r = rects[read];
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            continue;
        }
        r.x0 = r.x0.clamp(0.0, w);
        r.x1 = r.x1.clamp(0.0, w);
        r.y0 = r.y0.clamp(0.0, h);
        r.y1 = r.y1.clamp(0.0, h);
        if r.x1 > r.x0 && r.y1 > r.y0 {
            rects[write] = r;
            write += 1;
        }
    }
    rects.truncate(write);
}

fn clamp_rects_to_viewport(rects: &mut Vec<OverlayRect>, width: u32, height: u32) {
    clamp_rects_from(rects, 0, width as f32, height as f32);
}

/// Projects a world-space 3D position through `vp` into top-left screen pixels (`0..width`, `0..height`),
/// returning `None` for zero viewports, non-finite inputs, behind-camera points (`w <= 0`), or off-screen NDC.
fn project_world_to_screen(width: u32, height: u32, vp: &Mat4, world_pos: [f32; 3]) -> Option<(f32, f32)> {
    if width == 0 || height == 0 || !world_pos.iter().all(|v| v.is_finite()) {
        return None;
    }
    let c = vp.apply([world_pos[0], world_pos[1], world_pos[2], 1.0]);
    if !c.iter().all(|v| v.is_finite()) || c[3] <= 0.0 {
        return None;
    }
    let nx = c[0] / c[3];
    let ny = c[1] / c[3];
    if !nx.is_finite() || !ny.is_finite() || !(-1.0..=1.0).contains(&nx) || !(-1.0..=1.0).contains(&ny) {
        return None;
    }
    let px = (nx + 1.0) / 2.0 * (width as f32);
    let py = (1.0 - ny) / 2.0 * (height as f32);
    if px.is_finite() && py.is_finite() {
        Some((px, py))
    } else {
        None
    }
}

fn text_width_5x7(text: &str, scale: f32) -> f32 {
    let count = text.chars().count();
    if count == 0 {
        0.0
    } else {
        (count as f32) * 6.0 * scale - scale
    }
}

fn scale_alpha(base_alpha: u8, factor: f32) -> u8 {
    ((f32::from(base_alpha) * factor.clamp(0.0, 1.0)) + 0.5)
        .floor()
        .clamp(0.0, 255.0) as u8
}

fn push_shadowed_bitmap_text(out: &mut Vec<Rect>, x0: f32, y0: f32, scale: f32, text: &str, color: [u8; 4]) {
    let shadow_off = (scale * 0.75).clamp(1.0, 3.0);
    let shadow_alpha = scale_alpha(color[3], 0.85);
    if shadow_alpha > 0 {
        push_bitmap_text(
            out,
            x0 + shadow_off,
            y0 + shadow_off,
            scale,
            text,
            [DAMAGE_SHADOW_RGB[0], DAMAGE_SHADOW_RGB[1], DAMAGE_SHADOW_RGB[2], shadow_alpha],
        );
    }
    push_bitmap_text(out, x0, y0, scale, text, color);
}

/// Returns `true` when player health is alive (`> 0`) and at or below [`CRITICAL_HEALTH_WARN_FRAC`]
/// (`<= 25%` HP), mirroring BL2's red warning triangle next to the fallback health bar (**UNVERIFIED**).
pub fn is_critical_health_frac(health: f32, max_health: f32) -> bool {
    health.is_finite()
        && max_health.is_finite()
        && max_health > 0.0
        && health > 0.0
        && (health / max_health) <= CRITICAL_HEALTH_WARN_FRAC
}

/// Draws a compact dark-outlined red warning triangle (`!`) to the right of the bottom-left
/// fallback health bar (`ref_01.png` / `ref_angel_live.png`; **UNVERIFIED** host stand-in).
fn push_critical_health_warning_triangle(
    out: &mut Vec<Rect>,
    bar_x1: f32,
    bar_y0: f32,
    bar_y1: f32,
    viewport_w: f32,
) {
    let tri_h = ((bar_y1 - bar_y0) * 1.6).clamp(14.0, 22.0);
    let tri_half_w = tri_h * 0.56;
    let cx = bar_x1 + 8.0 + tri_half_w;
    if cx + tri_half_w + 2.0 > viewport_w {
        return;
    }
    let cy = 0.5 * (bar_y0 + bar_y1);
    let top_y = (cy - tri_h * 0.55).max(0.0);
    let steps = 7usize;
    let band_h = tri_h / (steps as f32);
    // Dark outline silhouette pass (1.25 px expanded horizontally and vertically).
    for i in 0..steps {
        let frac = (i as f32 + 0.5) / (steps as f32);
        let half = tri_half_w * frac + 1.25;
        let ry0 = top_y + (i as f32) * band_h - if i == 0 { 1.25 } else { 0.0 };
        let ry1 = top_y + ((i + 1) as f32) * band_h + if i + 1 == steps { 1.25 } else { 0.0 };
        out.push(Rect::new(cx - half, ry0, cx + half, ry1, CRITICAL_HEALTH_TRIANGLE_OUTLINE));
    }
    // Red warning triangle interior pass.
    for i in 0..steps {
        let frac = (i as f32 + 0.5) / (steps as f32);
        let half = (tri_half_w * frac).max(1.0);
        let ry0 = top_y + (i as f32) * band_h;
        let ry1 = top_y + ((i + 1) as f32) * band_h;
        out.push(Rect::new(cx - half, ry0, cx + half, ry1, CRITICAL_HEALTH_TRIANGLE_FILL));
    }
    // Crisp dark exclamation mark (`!`) centered inside the red triangle.
    let stem_w = (tri_h * 0.11).clamp(1.2, 2.2);
    out.push(Rect::new(
        cx - stem_w * 0.5,
        top_y + tri_h * 0.28,
        cx + stem_w * 0.5,
        top_y + tri_h * 0.68,
        CRITICAL_HEALTH_TRIANGLE_OUTLINE,
    ));
    out.push(Rect::new(
        cx - stem_w * 0.5,
        top_y + tri_h * 0.76,
        cx + stem_w * 0.5,
        top_y + tri_h * 0.88,
        CRITICAL_HEALTH_TRIANGLE_OUTLINE,
    ));
}

/// Combat hit callout banner attached to a floating damage number
/// (Wave 13 #3; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host UI stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FloatingDamageCallout {
    #[default]
    None,
    Critical,
    Resist,
    Blocked,
}

/// World-space floating combat damage number descriptor (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host UI stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatingDamageView {
    pub world_pos: [f32; 3],
    pub amount: f32,
    pub color_srgb: [u8; 4],
    pub is_critical: bool,
    pub is_dot: bool,
    pub age_sec: f32,
    pub callout: FloatingDamageCallout,
}

impl FloatingDamageView {
    pub fn new(
        world_pos: [f32; 3],
        amount: f32,
        color_srgb: [u8; 4],
        is_critical: bool,
        is_dot: bool,
        age_sec: f32,
    ) -> Self {
        Self {
            world_pos,
            amount,
            color_srgb,
            is_critical,
            is_dot,
            age_sec,
            callout: if is_critical {
                FloatingDamageCallout::Critical
            } else {
                FloatingDamageCallout::None
            },
        }
    }

    /// Constructs a floating damage view with an explicit [`FloatingDamageCallout`] banner
    /// (Wave 13 #3; **UNVERIFIED** host UI stand-in).
    pub fn new_with_callout(
        world_pos: [f32; 3],
        amount: f32,
        color_srgb: [u8; 4],
        callout: FloatingDamageCallout,
        is_dot: bool,
        age_sec: f32,
    ) -> Self {
        Self {
            world_pos,
            amount,
            color_srgb,
            is_critical: matches!(callout, FloatingDamageCallout::Critical),
            is_dot,
            age_sec,
            callout,
        }
    }

    /// Returns a copy with `callout` updated (keeping `is_critical` consistent for `Critical`).
    pub fn with_callout(mut self, callout: FloatingDamageCallout) -> Self {
        self.callout = callout;
        if matches!(callout, FloatingDamageCallout::Critical) {
            self.is_critical = true;
        }
        self
    }

    /// Resolves the effective callout, treating `is_critical == true` with `None` callout as
    /// [`FloatingDamageCallout::Critical`] for backwards compatibility.
    pub const fn effective_callout(&self) -> FloatingDamageCallout {
        match self.callout {
            FloatingDamageCallout::None if self.is_critical => FloatingDamageCallout::Critical,
            other => other,
        }
    }
}

/// Projects world-space floating combat damage numbers and callout popups (`"CRITICAL!"`, `"RESIST!"`,
/// `"BLOCKED!"`) into screen rectangles
/// (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES & Wave 13 #3; AI-assisted (Antigravity / Gemini 4 Neon,
/// Gemini Helium); **UNVERIFIED** host stand-in dimensions, rise curve, fade curve, and banner styling).
///
/// Skips non-finite or negative amounts, behind-camera or off-screen points, and events outside
/// `0.0..=1.2` seconds; suppresses fake `"1"` digits on zero-damage `Resist`/`Blocked` hits; caps
/// rendered events at [`MAX_FLOATING_DAMAGE_EVENTS`] and total rects at [`MAX_FLOATING_DAMAGE_TOTAL_RECTS`].
pub fn rects_floating_damage_numbers(
    width: u32,
    height: u32,
    vp: &Mat4,
    events: &[FloatingDamageView],
) -> Vec<Rect> {
    if width == 0 || height == 0 || events.is_empty() {
        return Vec::new();
    }
    let h = height as f32;
    let vp_scale: f32 = if width >= 960 { 1.0 } else { 0.8 };
    let rise_max = FLOATING_DAMAGE_RISE_PX * (h / 720.0).clamp(0.75, 1.5);
    let fade_start = FLOATING_DAMAGE_LIFETIME_SEC - FLOATING_DAMAGE_FADE_WINDOW_SEC;

    let mut out = Vec::with_capacity(events.len().min(MAX_FLOATING_DAMAGE_EVENTS) * 32);
    let mut rendered = 0usize;

    for ev in events {
        if rendered >= MAX_FLOATING_DAMAGE_EVENTS || out.len() >= MAX_FLOATING_DAMAGE_TOTAL_RECTS {
            break;
        }
        if !ev.amount.is_finite()
            || ev.amount < 0.0
            || !ev.age_sec.is_finite()
            || ev.age_sec < 0.0
            || ev.age_sec > FLOATING_DAMAGE_LIFETIME_SEC
            || !ev.world_pos.iter().all(|c| c.is_finite())
        {
            continue;
        }
        let fade = if ev.age_sec <= fade_start {
            1.0
        } else {
            ((FLOATING_DAMAGE_LIFETIME_SEC - ev.age_sec) / FLOATING_DAMAGE_FADE_WINDOW_SEC).clamp(0.0, 1.0)
        };
        let alpha = scale_alpha(ev.color_srgb[3], fade);
        if alpha == 0 {
            continue;
        }
        let Some((px, py)) = project_world_to_screen(width, height, vp, ev.world_pos) else {
            continue;
        };
        if !px.is_finite() || !py.is_finite() {
            continue;
        }

        // Smooth ease-out upward float in screen pixels over 0.0..=1.2 s (UNVERIFIED host stand-in).
        let t = (ev.age_sec / FLOATING_DAMAGE_LIFETIME_SEC).clamp(0.0, 1.0);
        let rise = rise_max * (t * (2.0 - t));
        let callout = ev.effective_callout();

        // Zero-damage Blocked and Resist hits suppress the fake "1" digit and show only the callout banner.
        let show_number = match callout {
            FloatingDamageCallout::Blocked | FloatingDamageCallout::Resist => ev.amount > 0.0,
            FloatingDamageCallout::None | FloatingDamageCallout::Critical => true,
        };
        let clamped_amount = ev.amount.clamp(0.0, 999_999_999.0);
        let digits_opt = if show_number {
            Some((clamped_amount.round().max(1.0) as u64).to_string())
        } else {
            None
        };

        let num_scale = if matches!(callout, FloatingDamageCallout::Critical) {
            3.0 * vp_scale
        } else if ev.is_dot {
            1.5 * vp_scale
        } else {
            2.2 * vp_scale
        };
        let digits_h = 7.0 * num_scale;
        let dy = py - rise - digits_h * 0.5;
        let text_col = [ev.color_srgb[0], ev.color_srgb[1], ev.color_srgb[2], alpha];
        let ev_start = out.len();

        let banner_spec = match callout {
            FloatingDamageCallout::None => None,
            FloatingDamageCallout::Critical => {
                Some(("CRITICAL!", CRIT_BANNER_FILL_RGB, CRIT_BANNER_GOLD_RGB, 228u8))
            }
            FloatingDamageCallout::Resist => {
                Some(("RESIST!", RESIST_BANNER_FILL_RGB, RESIST_BANNER_TEXT_RGB, 218u8))
            }
            FloatingDamageCallout::Blocked => {
                Some(("BLOCKED!", BLOCKED_BANNER_FILL_RGB, BLOCKED_BANNER_TEXT_RGB, 228u8))
            }
        };

        if let Some((banner_text, fill_rgb, fg_rgb, fill_base_a)) = banner_spec {
            let banner_scale = 1.6 * vp_scale;
            let banner_w = text_width_5x7(banner_text, banner_scale);
            let banner_h = 7.0 * banner_scale;
            let pad_x = 5.0 * vp_scale;
            let pad_y = 2.5 * vp_scale;
            let gap = 4.0 * vp_scale;
            let bx0 = px - (banner_w * 0.5 + pad_x);
            let bx1 = px + (banner_w * 0.5 + pad_x);
            let (by0, by1) = if digits_opt.is_some() {
                let y1 = dy - gap;
                (y1 - (banner_h + pad_y * 2.0), y1)
            } else {
                let half_h = banner_h * 0.5 + pad_y;
                (py - rise - half_h, py - rise + half_h)
            };

            let banner_fill = [
                fill_rgb[0],
                fill_rgb[1],
                fill_rgb[2],
                scale_alpha(fill_base_a, fade),
            ];
            let banner_fg = [fg_rgb[0], fg_rgb[1], fg_rgb[2], scale_alpha(255, fade)];
            out.push(Rect::new(bx0, by0, bx1, by1, banner_fill));
            push_frame_outline(&mut out, bx0, by0, bx1, by1, 1.5, banner_fg);
            push_shadowed_bitmap_text(&mut out, px - banner_w * 0.5, by0 + pad_y, banner_scale, banner_text, banner_fg);
        }

        if let Some(digits) = digits_opt {
            let digits_w = text_width_5x7(&digits, num_scale);
            let dx = px - digits_w * 0.5;
            push_shadowed_bitmap_text(&mut out, dx, dy, num_scale, &digits, text_col);
        }

        if out.len().saturating_sub(ev_start) > MAX_FLOATING_DAMAGE_RECTS_PER_EVENT {
            out.truncate(ev_start + MAX_FLOATING_DAMAGE_RECTS_PER_EVENT);
        }
        rendered += 1;
    }

    if out.len() > MAX_FLOATING_DAMAGE_TOTAL_RECTS {
        out.truncate(MAX_FLOATING_DAMAGE_TOTAL_RECTS);
    }
    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// World-space overhead enemy health/shield/status bar descriptor
/// (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host UI stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct OverheadEnemyBarView {
    pub world_head_pos: [f32; 3],
    pub display_name: String,
    pub level: u32,
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
    pub slagged: bool,
    pub burning: bool,
    pub electrocuted: bool,
    pub corroding: bool,
    pub phaselocked: bool,
}

impl OverheadEnemyBarView {
    pub fn new(
        world_head_pos: [f32; 3],
        display_name: impl Into<String>,
        level: u32,
        health_frac: f32,
        shield_frac: f32,
        has_shield: bool,
    ) -> Self {
        Self {
            world_head_pos,
            display_name: display_name.into(),
            level,
            health_frac,
            shield_frac,
            has_shield,
            slagged: false,
            burning: false,
            electrocuted: false,
            corroding: false,
            phaselocked: false,
        }
    }
}

/// Projects overhead enemy health/shield/status bars into screen rectangles
/// (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in nameplate dimensions, colors, bar sizes, and status badge styling).
///
/// Skips behind-camera, off-screen, non-finite, or dead (`health_frac <= 0.0`) entries; caps at 24 bars.
pub fn rects_enemy_health_bars(
    width: u32,
    height: u32,
    vp: &Mat4,
    bars: &[OverheadEnemyBarView],
) -> Vec<Rect> {
    if width == 0 || height == 0 || bars.is_empty() {
        return Vec::new();
    }
    let vp_scale: f32 = if width >= 960 { 1.0 } else { 0.85 };
    let bar_w = (152.0 * vp_scale).round();
    let health_h = (8.0 * vp_scale).round().max(4.0);
    let shield_h = (6.0 * vp_scale).round().max(3.0);
    let bar_gap = 2.0;
    let pad_x = 6.0;
    let pad_y = 4.0;
    let name_scale = 1.25 * vp_scale;
    let name_h = 7.0 * name_scale;
    let name_char_w = 6.0 * name_scale;
    let badge_scale = 1.0 * vp_scale;
    let badge_pad_x = 3.0;
    let badge_pad_y = 2.0;
    let badge_h = 7.0 * badge_scale + badge_pad_y * 2.0;
    let anchor_offset = 10.0 * vp_scale;
    let max_name_chars = ((bar_w + name_scale) / name_char_w).floor().max(4.0) as usize;

    let mut out = Vec::with_capacity(bars.len().min(MAX_ENEMY_HEALTH_BARS) * 48);
    let mut rendered = 0usize;

    for bar in bars {
        if rendered >= MAX_ENEMY_HEALTH_BARS {
            break;
        }
        if !bar.health_frac.is_finite() || bar.health_frac <= 0.0 || !bar.shield_frac.is_finite() {
            continue;
        }
        let Some((px, py)) = project_world_to_screen(width, height, vp, bar.world_head_pos) else {
            continue;
        };

        let h_frac = bar.health_frac.clamp(0.0, 1.0);
        let s_frac = bar.shield_frac.clamp(0.0, 1.0);
        let bars_block_h = health_h + if bar.has_shield { shield_h + bar_gap } else { 0.0 };
        let frame_w = bar_w + pad_x * 2.0;
        let frame_h = pad_y + name_h + 4.0 + bars_block_h + pad_y;

        let fx0 = px - frame_w * 0.5;
        let fx1 = fx0 + frame_w;
        let fy1 = py - anchor_offset;
        let fy0 = fy1 - frame_h;

        // Dark framed nameplate backdrop + crisp border.
        out.push(Rect::new(fx0, fy0, fx1, fy1, ENEMY_BAR_FRAME_BG));
        push_frame_outline(&mut out, fx0, fy0, fx1, fy1, 1.0, ENEMY_BAR_FRAME_BORDER);

        // Nameplate text: `LV <N> <NAME>` (level prefix accented gold, name white).
        let lv_prefix = format!("LV {}", bar.level);
        let clean_name = bar.display_name.trim();
        let full_label = if clean_name.is_empty() {
            lv_prefix.clone()
        } else {
            format!("{lv_prefix} {clean_name}")
        };
        let fitted = fit_text(&full_label, max_name_chars);
        let name_x = fx0 + pad_x;
        let name_y = fy0 + pad_y;
        if let Some(rest) = fitted.strip_prefix(&lv_prefix)
            && !rest.is_empty()
        {
            push_bitmap_text(&mut out, name_x, name_y, name_scale, &lv_prefix, VENDOR_GOLD);
            let rest_x = name_x + (lv_prefix.chars().count() as f32) * name_char_w;
            push_bitmap_text(&mut out, rest_x, name_y, name_scale, rest, HUD_TEXT_MAIN);
        } else {
            push_bitmap_text(&mut out, name_x, name_y, name_scale, &fitted, VENDOR_GOLD);
        }

        // Optional cyan Shield bar above crimson Health bar.
        let bx0 = fx0 + pad_x;
        let bx1 = bx0 + bar_w;
        let mut bar_y = fy0 + pad_y + name_h + 4.0;
        if bar.has_shield {
            out.push(Rect::new(bx0, bar_y, bx1, bar_y + shield_h, ENEMY_BAR_TRACK_BG));
            if s_frac > 0.0 {
                out.push(Rect::new(bx0, bar_y, bx0 + bar_w * s_frac, bar_y + shield_h, ENEMY_SHIELD_FILL));
            }
            bar_y += shield_h + bar_gap;
        }
        out.push(Rect::new(bx0, bar_y, bx1, bar_y + health_h, ENEMY_BAR_TRACK_BG));
        out.push(Rect::new(bx0, bar_y, bx0 + bar_w * h_frac, bar_y + health_h, ENEMY_HEALTH_FILL));

        // Compact elemental/status badges right beside the bar frame.
        let statuses = [
            (bar.slagged, "SLAG", STATUS_BADGE_SLAG),
            (bar.burning, "FIRE", STATUS_BADGE_FIRE),
            (bar.electrocuted, "SHK", STATUS_BADGE_SHK),
            (bar.corroding, "COR", STATUS_BADGE_COR),
            (bar.phaselocked, "LOCK", STATUS_BADGE_LOCK),
        ];
        let mut badge_x = fx1 + 4.0;
        let badge_y0 = fy0 + (frame_h - badge_h) * 0.5;
        for (active, tag, bg) in statuses {
            if !active {
                continue;
            }
            let bw = text_width_5x7(tag, badge_scale) + badge_pad_x * 2.0;
            out.push(Rect::new(badge_x, badge_y0, badge_x + bw, badge_y0 + badge_h, bg));
            push_bitmap_text(
                &mut out,
                badge_x + badge_pad_x,
                badge_y0 + badge_pad_y,
                badge_scale,
                tag,
                STATUS_BADGE_TEXT,
            );
            badge_x += bw + 3.0;
        }

        rendered += 1;
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// NPC dialog subtitle banner descriptor (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host UI stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DialogSubtitleView {
    pub speaker: String,
    pub line: String,
    pub remaining_sec: f32,
}

impl DialogSubtitleView {
    pub fn new(speaker: impl Into<String>, line: impl Into<String>, remaining_sec: f32) -> Self {
        Self {
            speaker: speaker.into(),
            line: line.into(),
            remaining_sec,
        }
    }
}

/// Builds a crisp centered upper-middle Fight-For-Your-Life or Second Wind overlay banner
/// (lane SL2-PLAY-FFYL-RESPAWN-HUD; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host UI stand-in).
///
/// Positioned above the crosshair and below [`rects_status_toast`] so banners do not overlap. Returns an empty
/// `Vec` during `DownPhase::BleedingOut` and `DownPhase::Respawning` (so no placeholder `"NEW-U RECONSTRUCTION..."`
/// banner ever obscures the Death Camera, full-screen cobalt-blue New-U wormhole tunnel, or 3rd-person
/// `Player_ReRez` materialization shot), when `phase == DownPhase::Alive && !second_wind_active`, or when either
/// viewport dimension is `0`.
pub fn rects_down_state_overlay(
    width: u32,
    height: u32,
    phase: DownPhase,
    ffyl_ratio: Option<f32>,
    second_wind_active: bool,
) -> Vec<OverlayRect> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 960 {
        2.0
    } else if width >= 480 {
        1.5
    } else {
        1.0
    };
    let char_adv = 6.0 * scale;
    let glyph_h = 7.0 * scale;
    let pad_x = (16.0_f32 * (scale / 2.0)).max(6.0);
    let pad_y = (10.0_f32 * (scale / 2.0)).max(4.0);

    let mut out = Vec::with_capacity(96);

    match phase {
        DownPhase::Alive => {
            if !second_wind_active {
                return Vec::new();
            }
            let title = "SECOND WIND!";
            let max_w = (w * 0.72).max(16.0).min(w);
            let max_chars = (((max_w - pad_x * 2.0).max(char_adv) + scale) / char_adv)
                .floor()
                .max(1.0) as usize;
            let fitted = fit_text(title, max_chars);
            let text_w = ((fitted.chars().count() as f32) * char_adv - scale).max(0.0);
            let banner_w = (text_w + pad_x * 2.0).clamp(16.0_f32.min(w), max_w);
            let banner_h = (glyph_h + pad_y * 2.0).min(h);
            let x0 = ((w - banner_w) * 0.5).max(0.0);
            let x1 = (x0 + banner_w).min(w);
            let y0 = (h * 0.18).clamp(8.0, 150.0).min((h - banner_h).max(0.0));
            let y1 = (y0 + banner_h).min(h);

            out.push(Rect::new(x0, y0, x1, y1, DOWN_SW_BG));
            out.push(Rect::new(x0, y0, x1, y0 + 2.0, DOWN_SW_BORDER));
            out.push(Rect::new(x0, y1 - 2.0, x1, y1, DOWN_SW_BORDER));
            out.push(Rect::new(x0, y0, x0 + 4.0, y1, DOWN_SW_BORDER));
            out.push(Rect::new(x1 - 4.0, y0, x1, y1, DOWN_SW_BORDER));

            let tx = x0 + ((x1 - x0) - text_w) * 0.5;
            let ty = y0 + ((y1 - y0) - glyph_h) * 0.5;
            push_bitmap_text(&mut out, tx, ty, scale, &fitted, DOWN_SW_BORDER);
        }
        DownPhase::Downed => {
            let ratio = ffyl_ratio
                .filter(|r| r.is_finite())
                .map(|r| r.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let title = "FIGHT FOR YOUR LIFE!";
            let max_w = (w * 0.78).max(20.0).min(w);
            let max_chars = (((max_w - pad_x * 2.0).max(char_adv) + scale) / char_adv)
                .floor()
                .max(1.0) as usize;
            let fitted = fit_text(title, max_chars);
            let text_w = ((fitted.chars().count() as f32) * char_adv - scale).max(0.0);
            let min_bar_banner = (w * 0.34).min(360.0).min(max_w);
            let banner_w = (text_w + pad_x * 2.0).max(min_bar_banner).min(max_w);
            let bar_h = (10.0 * (scale / 2.0)).max(4.0);
            let bar_gap = (8.0 * (scale / 2.0)).max(3.0);
            let banner_h = (pad_y * 2.0 + glyph_h + bar_gap + bar_h).min(h);
            let x0 = ((w - banner_w) * 0.5).max(0.0);
            let x1 = (x0 + banner_w).min(w);
            let y0 = (h * 0.18).clamp(8.0, 150.0).min((h - banner_h).max(0.0));
            let y1 = (y0 + banner_h).min(h);

            out.push(Rect::new(x0, y0, x1, y1, DOWN_BANNER_BG));
            out.push(Rect::new(x0, y0, x1, y0 + 2.0, DOWN_FFYL_BORDER));
            out.push(Rect::new(x0, y1 - 2.0, x1, y1, DOWN_FFYL_BORDER));
            out.push(Rect::new(x0, y0, x0 + 4.0, y1, DOWN_FFYL_BORDER));

            let tx = x0 + ((x1 - x0) - text_w) * 0.5;
            let ty = y0 + pad_y;
            push_bitmap_text(&mut out, tx, ty, scale, &fitted, DOWN_FFYL_BORDER);

            let bx0 = (x0 + pad_x).min(x1);
            let bx1 = (x1 - pad_x).max(bx0);
            let by0 = (ty + glyph_h + bar_gap).min(y1);
            let by1 = (by0 + bar_h).min(y1 - 2.0).max(by0);
            let bar_w = (bx1 - bx0).max(0.0);
            if bar_w > 0.0 && by1 > by0 {
                out.push(Rect::new(bx0, by0, bx1, by1, DOWN_FFYL_BAR_BG));
                if ratio > 0.0 {
                    let fill_w = (bar_w * ratio).clamp(1.0_f32.min(bar_w), bar_w);
                    out.push(Rect::new(bx0, by0, bx0 + fill_w, by1, DOWN_FFYL_BAR_FILL));
                }
            }
        }
        DownPhase::BleedingOut | DownPhase::Respawning => {
            // Never draw a fake "NEW-U RECONSTRUCTION..." banner over the Death Camera,
            // full-screen cobalt-blue New-U wormhole tunnel, or 3rd-person Player_ReRez shot.
            return Vec::new();
        }
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// Builds a clean left-side `Reconstruction` ECHO fallback card and bottom-right cash / red `-$<fee>`
/// readout ONLY when the native Scaleform `UI_HUD.HUD` movie is absent (`native_hud_active == false`;
/// lane P2-NEWU-RESPAWN-TUNNEL-AND-REREZ; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host fallback layout).
///
/// Always returns an empty `Vec` when `native_hud_active` is `true` (native `p1.training`,
/// `p1.slotmachine`, and `p1.moneyRemoval` own the post-arrival notice), when the viewport is too
/// small (`width < 240 || height < 160`), or when both `title` and `body` are blank.
pub fn rects_reconstruction_notice_overlay(
    width: u32,
    height: u32,
    title: &str,
    body: &str,
    fee: u32,
    remaining_cash: u32,
    native_hud_active: bool,
) -> Vec<OverlayRect> {
    if native_hud_active || width < 240 || height < 160 {
        return Vec::new();
    }
    let clean_title = title.trim();
    let clean_body = body.trim();
    if clean_title.is_empty() && clean_body.is_empty() {
        return Vec::new();
    }

    let (w, h) = (width as f32, height as f32);
    let title_scale: f32 = if width >= 960 { 1.75 } else { 1.25 };
    let body_scale: f32 = if width >= 960 { 1.35 } else { 1.0 };
    let title_h = 7.0 * title_scale;
    let body_h = 7.0 * body_scale;
    let title_char_w = 6.0 * title_scale;
    let body_char_w = 6.0 * body_scale;

    let pad_x = 14.0;
    let pad_y = 10.0;
    let card_w = (w * 0.30).clamp(200.0_f32.min(w - 24.0), 390.0);
    let inner_w = (card_w - pad_x * 2.0).max(body_char_w * 8.0);
    let max_body_chars = (inner_w / body_char_w).floor().max(8.0) as usize;
    let body_lines = if clean_body.is_empty() {
        Vec::new()
    } else {
        wrap_lines(clean_body, max_body_chars, 5)
    };

    let header_h = if clean_title.is_empty() {
        0.0
    } else {
        title_h + pad_y * 1.4
    };
    let line_pitch = body_h + 6.0;
    let body_block_h = if body_lines.is_empty() {
        0.0
    } else {
        (body_lines.len() as f32) * line_pitch + pad_y
    };
    let card_h = (header_h + body_block_h + pad_y).clamp(38.0, (h * 0.45).max(38.0));

    let x0 = (w * 0.025).clamp(12.0, 36.0);
    let x1 = (x0 + card_w).min(w - 12.0);
    let y0 = (h * 0.36).clamp(24.0, (h - card_h - 16.0).max(24.0));
    let y1 = (y0 + card_h).min(h - 12.0);

    let mut out = Vec::with_capacity(192);
    // Translucent dark cobalt-slate ECHO training card + crisp cyan borders.
    out.push(Rect::new(x0, y0, x1, y1, DOWN_NEWU_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 2.0, DOWN_NEWU_BORDER));
    out.push(Rect::new(x0, y1 - 2.0, x1, y1, DOWN_NEWU_BORDER));
    out.push(Rect::new(x0, y0, x0 + 4.0, y1, DOWN_NEWU_BORDER));
    out.push(Rect::new(x1 - 1.5, y0, x1, y1, INV_DIM_BORDER));

    let mut cy = y0 + pad_y * 0.7;
    if !clean_title.is_empty() {
        let max_title = (inner_w / title_char_w).floor().max(6.0) as usize;
        let fitted_title = fit_text(clean_title, max_title);
        out.push(Rect::new(x0 + 4.0, y0 + 2.0, x1 - 1.5, y0 + header_h, INV_HEADER_BG));
        out.push(Rect::new(x0 + 4.0, y0 + header_h, x1 - 1.5, y0 + header_h + 1.0, DOWN_NEWU_BORDER));
        push_bitmap_text(&mut out, x0 + pad_x, cy, title_scale, &fitted_title, DOWN_NEWU_BORDER);
        cy = y0 + header_h + pad_y * 0.8;
    }

    for line in &body_lines {
        if cy + body_h > y1 - 4.0 {
            break;
        }
        push_bitmap_text(&mut out, x0 + pad_x, cy, body_scale, line, HUD_TEXT_MAIN);
        cy += line_pitch;
    }

    // Bottom-right cash balance box + bold red `-$<fee>` readout above it when `fee > 0`.
    let cash_str = format!("${remaining_cash}");
    let fee_str = format!("-${fee}");
    let cash_w = ((cash_str.chars().count() as f32) * title_char_w).max(60.0) + 20.0;
    let cash_h = title_h + 14.0;
    let cx1 = w - 24.0;
    let cx0 = (cx1 - cash_w).max(x1 + 12.0);
    let cy1 = h - 28.0;
    let cy0 = (cy1 - cash_h).max(12.0);
    if cx1 > cx0 + 24.0 && cy1 > cy0 + 12.0 {
        out.push(Rect::new(cx0, cy0, cx1, cy1, DOWN_NEWU_BG));
        out.push(Rect::new(cx0, cy0, cx1, cy0 + 2.0, VENDOR_GOLD));
        out.push(Rect::new(cx0, cy1 - 1.0, cx1, cy1, VENDOR_GOLD));
        let max_cash_chars = ((cx1 - cx0 - 16.0) / title_char_w).floor().max(1.0) as usize;
        let fitted_cash = fit_text(&cash_str, max_cash_chars);
        let txt_w = (fitted_cash.chars().count() as f32) * title_char_w - title_scale;
        push_bitmap_text(
            &mut out,
            (cx1 - 10.0 - txt_w).max(cx0 + 6.0),
            cy0 + (cash_h - title_h) * 0.5,
            title_scale,
            &fitted_cash,
            VENDOR_GOLD,
        );
        if fee > 0 {
            let fee_w = ((fee_str.chars().count() as f32) * title_char_w).max(56.0) + 18.0;
            let fx1 = cx1;
            let fx0 = (fx1 - fee_w).max(x1 + 12.0);
            let fy1 = (cy0 - 6.0).max(16.0);
            let fy0 = (fy1 - cash_h).max(8.0);
            if fx1 > fx0 + 20.0 && fy1 > fy0 + 10.0 {
                out.push(Rect::new(fx0, fy0, fx1, fy1, VENDOR_TOAST_ERR_BG));
                out.push(Rect::new(fx0, fy0, fx0 + 3.0, fy1, INV_ARROW_WORSE));
                let max_fee_chars = ((fx1 - fx0 - 16.0) / title_char_w).floor().max(1.0) as usize;
                let fitted_fee = fit_text(&fee_str, max_fee_chars);
                let ftxt_w = (fitted_fee.chars().count() as f32) * title_char_w - title_scale;
                push_bitmap_text(
                    &mut out,
                    (fx1 - 9.0 - ftxt_w).max(fx0 + 6.0),
                    fy0 + (cash_h - title_h) * 0.5,
                    title_scale,
                    &fitted_fee,
                    INV_ARROW_WORSE,
                );
            }
        }
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// Builds a concise top-center status toast strip (e.g. mission accepted / completed; lane SL2-PLAY-FFYL-RESPAWN-HUD;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host UI stand-in).
///
/// Returns an empty `Vec` when `text` is blank or either viewport dimension is `0`.
pub fn rects_status_toast(width: u32, height: u32, text: &str) -> Vec<OverlayRect> {
    let trimmed = text.trim();
    if width == 0 || height == 0 || trimmed.is_empty() {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 960 {
        2.0
    } else if width >= 480 {
        1.5
    } else {
        1.0
    };
    let char_adv = 6.0 * scale;
    let glyph_h = 7.0 * scale;
    let pad_x = (14.0_f32 * (scale / 2.0)).max(6.0);
    let pad_y = (8.0_f32 * (scale / 2.0)).max(4.0);

    let max_w = (w * 0.76).max(16.0).min(w);
    let max_chars = (((max_w - pad_x * 2.0).max(char_adv) + scale) / char_adv)
        .floor()
        .max(1.0) as usize;
    let fitted = fit_text(trimmed, max_chars);
    let text_w = ((fitted.chars().count() as f32) * char_adv - scale).max(0.0);
    let banner_w = (text_w + pad_x * 2.0).clamp(16.0_f32.min(w), max_w);
    let banner_h = (glyph_h + pad_y * 2.0).min(h);

    let x0 = ((w - banner_w) * 0.5).max(0.0);
    let x1 = (x0 + banner_w).min(w);
    let y0 = (h * 0.05).clamp(4.0, 44.0).min((h - banner_h).max(0.0));
    let y1 = (y0 + banner_h).min(h);

    let mut out = Vec::with_capacity(64);
    out.push(Rect::new(x0, y0, x1, y1, TOAST_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 2.0, TOAST_BORDER));
    out.push(Rect::new(x0, y1 - 1.0, x1, y1, TOAST_BORDER));
    out.push(Rect::new(x0, y0, x0 + 4.0, y1, TOAST_ACCENT));

    let tx = x0 + ((x1 - x0) - text_w) * 0.5;
    let ty = y0 + ((y1 - y0) - glyph_h) * 0.5;
    push_bitmap_text(&mut out, tx, ty, scale, &fitted, HUD_TEXT_MAIN);

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// Builds a lightweight top-left FPS / performance overlay (`HostUserOptions::fps_overlay`;
/// integer-only formatting to comply with N6; **UNVERIFIED** host telemetry pill).
///
/// - When `detailed` is `None` (`FpsOverlayPreset::Fps`): draws `"<fps> FPS  <ms>.<tenths> MS"`.
/// - When `detailed` is `Some((draws, lights, scale_pct))` (`FpsOverlayPreset::Detailed`): adds a
///   second compact line `"DRAWS <draws>  LIGHTS <lights>  SCALE <scale_pct>%"`.
pub fn rects_fps_perf_overlay(
    width: u32,
    height: u32,
    fps: u32,
    frame_ms_tenths: u32,
    detailed: Option<(usize, usize, u32)>,
) -> Vec<OverlayRect> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let scale: f32 = if width >= 1280 { 2.0 } else { 1.0 };
    let char_adv = 6.0 * scale;
    let glyph_h = 7.0 * scale;
    let pad_x = 8.0 * (scale * 0.5).max(1.0);
    let pad_y = 6.0 * (scale * 0.5).max(1.0);
    let line_gap = 4.0 * (scale * 0.5).max(1.0);

    let ms_whole = frame_ms_tenths / 10;
    let ms_frac = frame_ms_tenths % 10;
    let line1 = format!("{fps} FPS  {ms_whole}.{ms_frac} MS");
    let line2 = detailed.map(|(draws, lights, scale_pct)| {
        format!("DRAWS {draws}  LIGHTS {lights}  SCALE {scale_pct}%")
    });

    let max_chars = line1
        .chars()
        .count()
        .max(line2.as_ref().map_or(0, |s| s.chars().count()));
    let text_w = ((max_chars as f32) * char_adv - scale).max(0.0);
    let box_w = (text_w + pad_x * 2.0).min(width as f32);
    let lines_h = if line2.is_some() {
        glyph_h * 2.0 + line_gap
    } else {
        glyph_h
    };
    let box_h = (lines_h + pad_y * 2.0).min(height as f32);

    let x0 = 10.0_f32.min((width as f32 - box_w).max(0.0));
    let y0 = 10.0_f32.min((height as f32 - box_h).max(0.0));
    let x1 = (x0 + box_w).min(width as f32);
    let y1 = (y0 + box_h).min(height as f32);

    let mut out = Vec::with_capacity(96);
    out.push(Rect::new(x0, y0, x1, y1, [10, 15, 24, 200]));
    out.push(Rect::new(x0, y0, x0 + 3.0, y1, [56, 224, 158, 242]));
    push_bitmap_text(&mut out, x0 + pad_x, y0 + pad_y, scale, &line1, [192, 250, 220, 255]);
    if let Some(ref l2) = line2 {
        push_bitmap_text(
            &mut out,
            x0 + pad_x,
            y0 + pad_y + glyph_h + line_gap,
            scale,
            l2,
            [184, 224, 245, 242],
        );
    }
    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// Overlay snapshot for a live Badass Challenge tier progress banner with a next-token threshold
/// bar (`UNVERIFIED` host UI stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ChallengeBannerOverlayView {
    pub title: String,
    pub tier_label: String,
    pub progress_label: String,
    pub reward_label: String,
    /// Clamped challenge tier fill ratio in `0.0..=1.0` (non-finite maps to `0.0`).
    pub progress_frac: f32,
    /// Clamped next-token Badass Rank bar fill ratio in `0.0..=1.0` (non-finite maps to `0.0`).
    pub next_token_frac: f32,
    pub next_token_label: String,
    pub completed: bool,
}

/// Builds a compact top-center Badass Challenge live progress card displaying tier (`T1..T5`),
/// `current / target`, BAR reward label, tier progress bar, and next-token threshold bar
/// (`UNVERIFIED` host stand-in layout; strictly bounded and NaN/Inf safe).
pub fn rects_challenge_progress_banner(
    width: u32,
    height: u32,
    view: &ChallengeBannerOverlayView,
) -> Vec<OverlayRect> {
    let title = view.title.trim();
    if width < 160 || height < 90 || title.is_empty() {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 960 { 1.5 } else { 1.0 };
    let char_adv = 6.0 * scale;
    let glyph_h = 7.0 * scale;
    let pad_x = (12.0 * (scale / 1.5)).max(6.0);
    let pad_y = (7.0 * (scale / 1.5)).max(4.0);
    let bar_h = (6.0 * (scale / 1.5)).max(4.0);

    let safe_prog = if view.progress_frac.is_finite() {
        view.progress_frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let safe_tok = if view.next_token_frac.is_finite() {
        view.next_token_frac.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let banner_w = (w * 0.44).clamp(148.0_f32.min(w), 460.0_f32.min(w));
    let banner_h = (pad_y * 2.0 + glyph_h * 2.0 + bar_h * 2.0 + 14.0).min(h);
    let x0 = ((w - banner_w) * 0.5).max(0.0);
    let x1 = (x0 + banner_w).min(w);
    let y0 = (h * 0.04).clamp(4.0, 34.0).min((h - banner_h).max(0.0));
    let y1 = (y0 + banner_h).min(h);

    let accent = if view.completed {
        VENDOR_GOLD
    } else {
        INV_COMPARE_GREEN
    };
    let mut out = Vec::with_capacity(256);
    out.push(Rect::new(x0, y0, x1, y1, TOAST_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 2.0, TOAST_BORDER));
    out.push(Rect::new(x0, y1 - 1.0, x1, y1, TOAST_BORDER));
    out.push(Rect::new(x0, y0, x0 + 4.0, y1, accent));

    let inner_x0 = (x0 + pad_x + 2.0).min(x1);
    let inner_x1 = (x1 - pad_x).max(inner_x0);
    let inner_w = (inner_x1 - inner_x0).max(1.0);
    let max_chars = (((inner_w + scale) / char_adv).floor().max(1.0)) as usize;

    let header_raw = format!(
        "{} [{}] {} {}",
        title,
        view.tier_label.trim(),
        view.progress_label.trim(),
        view.reward_label.trim()
    );
    let header_fit = fit_text(header_raw.trim(), max_chars);
    let mut cy = y0 + pad_y;
    push_bitmap_text(&mut out, inner_x0, cy, scale, &header_fit, HUD_TEXT_MAIN);
    cy += glyph_h + 4.0;

    // Tier progress bar.
    out.push(Rect::new(inner_x0, cy, inner_x1, cy + bar_h, BAR_BG));
    if safe_prog > 0.0 {
        out.push(Rect::new(
            inner_x0,
            cy,
            inner_x0 + inner_w * safe_prog,
            cy + bar_h,
            accent,
        ));
    }
    cy += bar_h + 5.0;

    // Next Badass Token threshold bar + label.
    let tok_label = if view.next_token_label.trim().is_empty() {
        "NEXT TOKEN"
    } else {
        view.next_token_label.trim()
    };
    let tok_fit = fit_text(tok_label, max_chars);
    push_bitmap_text(&mut out, inner_x0, cy, scale, &tok_fit, HUD_TEXT_SUB);
    cy += glyph_h + 3.0;

    out.push(Rect::new(inner_x0, cy, inner_x1, cy + bar_h, BAR_BG));
    if safe_tok > 0.0 {
        out.push(Rect::new(
            inner_x0,
            cy,
            inner_x0 + inner_w * safe_tok,
            cy + bar_h,
            VENDOR_CYAN,
        ));
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// Builds a crisp Borderlands-style interactive Vending Machine shop overlay (dark-slate panel, cyan/amber borders,
/// `ITEM OF THE DAY` header, rarity-colored rows, `$` wallet balance, `MM:SS` restock countdown, feedback toast,
/// and keybind footer; lane I2, **UNVERIFIED** host UI stand-in).
pub fn rects_vendor_overlay(width: u32, height: u32, view: &VendorOverlayView) -> Vec<Rect> {
    if width < 240 || height < 180 {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 1100 { 2.0 } else { 1.5 };
    let small_scale = (scale * 0.75).max(1.0);
    let char_w = 6.0 * scale;
    let small_char_w = 6.0 * small_scale;
    let glyph_h = 7.0 * scale;
    let small_h = 7.0 * small_scale;

    let panel_w = (w * 0.74).clamp(480.0_f32.min(w - 24.0), 960.0);
    let panel_h = (h * 0.78).clamp(360.0_f32.min(h - 24.0), 620.0);
    let x0 = ((w - panel_w) * 0.5).max(12.0);
    let y0 = ((h - panel_h) * 0.5).max(12.0);
    let x1 = (x0 + panel_w).min(w - 12.0);
    let y1 = (y0 + panel_h).min(h - 12.0);
    let inner_w = (x1 - x0 - 32.0).max(120.0);

    let mut out = Vec::with_capacity(512);
    // Dimming backdrop scrim.
    out.push(Rect::new(0.0, 0.0, w, h, VENDOR_SCRIM));
    // Main Borderlands dark-slate container + cyan/amber borders.
    out.push(Rect::new(x0, y0, x1, y1, VENDOR_PANEL_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 3.0, VENDOR_CYAN));
    out.push(Rect::new(x0, y1 - 2.0, x1, y1, VENDOR_CYAN));
    out.push(Rect::new(x0, y0, x0 + 4.0, y1, VENDOR_GOLD));
    out.push(Rect::new(x1 - 2.0, y0, x1, y1, HUD_BORDER));

    // Header bar (vendor title + wallet balance + restock timer).
    let header_h = glyph_h + small_h + 24.0;
    let hy1 = y0 + header_h;
    out.push(Rect::new(x0 + 4.0, y0 + 3.0, x1 - 2.0, hy1, VENDOR_HEADER_BG));
    out.push(Rect::new(x0 + 4.0, hy1, x1 - 2.0, hy1 + 1.0, VENDOR_CYAN));

    let left_x = x0 + 18.0;
    let title_chars = ((inner_w * 0.58) / char_w).floor().max(8.0) as usize;
    let vendor_title = fit_text(&view.vendor_name, title_chars);
    push_bitmap_text(&mut out, left_x, y0 + 11.0, scale, &vendor_title, VENDOR_GOLD);
    push_bitmap_text(
        &mut out,
        left_x,
        y0 + 15.0 + glyph_h,
        small_scale,
        &view.shop_kind_label,
        HUD_TEXT_SUB,
    );

    let money_str = format!("${}", view.player_money);
    let money_w = (money_str.chars().count() as f32) * char_w;
    push_bitmap_text(&mut out, x1 - 18.0 - money_w, y0 + 11.0, scale, &money_str, VENDOR_GOLD);
    let timer_str = format!("RESTOCK {}", view.countdown_text);
    let timer_w = (timer_str.chars().count() as f32) * small_char_w;
    push_bitmap_text(
        &mut out,
        x1 - 18.0 - timer_w,
        y0 + 15.0 + glyph_h,
        small_scale,
        &timer_str,
        VENDOR_CYAN,
    );

    // BUY / SELL tabs.
    let tab_y0 = hy1 + 8.0;
    let tab_h = small_h + 14.0;
    let tab_w = 108.0;
    let buy_bg = if view.tab == VendorTab::Buy { VENDOR_GOLD } else { VENDOR_ROW_BG };
    let buy_fg = if view.tab == VendorTab::Buy { PROMPT_KEYCAP_TEXT } else { HUD_TEXT_SUB };
    let sell_bg = if view.tab == VendorTab::Sell { VENDOR_GOLD } else { VENDOR_ROW_BG };
    let sell_fg = if view.tab == VendorTab::Sell { PROMPT_KEYCAP_TEXT } else { HUD_TEXT_SUB };
    out.push(Rect::new(left_x, tab_y0, left_x + tab_w, tab_y0 + tab_h, buy_bg));
    push_bitmap_text(&mut out, left_x + 28.0, tab_y0 + 7.0, small_scale, "BUY", buy_fg);
    let sell_x = left_x + tab_w + 10.0;
    out.push(Rect::new(sell_x, tab_y0, sell_x + tab_w, tab_y0 + tab_h, sell_bg));
    push_bitmap_text(&mut out, sell_x + 24.0, tab_y0 + 7.0, small_scale, "SELL", sell_fg);

    // Optional ITEM OF THE DAY strip when on BUY tab.
    let mut list_y0 = tab_y0 + tab_h + 10.0;
    if view.tab == VendorTab::Buy
        && let Some(feat) = &view.featured
    {
        let iotd_h = small_h + 14.0;
        out.push(Rect::new(left_x, list_y0, x1 - 18.0, list_y0 + iotd_h, [36, 30, 16, 232]));
        out.push(Rect::new(left_x, list_y0, left_x + 4.0, list_y0 + iotd_h, VENDOR_GOLD));
        out.push(Rect::new(left_x, list_y0, x1 - 18.0, list_y0 + 1.0, VENDOR_GOLD));
        let tag = format!("ITEM OF THE DAY: {}", feat.title);
        let max_c = ((inner_w - 90.0) / small_char_w).floor().max(10.0) as usize;
        push_bitmap_text(
            &mut out,
            left_x + 10.0,
            list_y0 + 7.0,
            small_scale,
            &fit_text(&tag, max_c),
            VENDOR_GOLD,
        );
        let p_str = format!("{}{}", feat.currency_symbol, feat.price);
        let pw = (p_str.chars().count() as f32) * small_char_w;
        push_bitmap_text(
            &mut out,
            x1 - 24.0 - pw,
            list_y0 + 7.0,
            small_scale,
            &p_str,
            if feat.sold_out { VENDOR_SOLD_OUT_TEXT } else { HUD_TEXT_MAIN },
        );
        list_y0 += iotd_h + 8.0;
    }

    // Footer + optional feedback toast geometry reserved from bottom.
    let footer_h = small_h + 14.0;
    let footer_y0 = y1 - footer_h - 6.0;
    let toast_h = if view.toast.is_some() { small_h + 14.0 } else { 0.0 };
    let list_y1 = footer_y0 - toast_h - if view.toast.is_some() { 10.0 } else { 6.0 };

    // Item list rows (windowed around `selected_index`).
    let row_h = (small_h * 2.0 + 16.0).max(34.0);
    let row_gap = 5.0;
    let avail_h = (list_y1 - list_y0).max(row_h);
    let max_visible = ((avail_h + row_gap) / (row_h + row_gap)).floor().max(1.0) as usize;
    let total_rows = view.rows.len();
    let start_idx = if total_rows <= max_visible {
        0
    } else {
        let half = max_visible / 2;
        view.selected_index.saturating_sub(half).min(total_rows - max_visible)
    };
    let end_idx = (start_idx + max_visible).min(total_rows);

    if total_rows == 0 {
        let empty_msg = match view.tab {
            VendorTab::Buy => "NO ITEMS IN STOCK",
            VendorTab::Sell => "NO WEAPONS TO SELL",
        };
        push_bitmap_text(&mut out, left_x + 12.0, list_y0 + 12.0, scale, empty_msg, HUD_TEXT_SUB);
    } else {
        for (vis_i, row_idx) in (start_idx..end_idx).enumerate() {
            let row = &view.rows[row_idx];
            let ry0 = list_y0 + (vis_i as f32) * (row_h + row_gap);
            let ry1 = ry0 + row_h;
            let selected = row_idx == view.selected_index;
            let bg = if selected { VENDOR_ROW_SELECTED } else { VENDOR_ROW_BG };
            let rarity_srgb = [
                linear_channel_to_srgb_u8(row.rarity_color[0]),
                linear_channel_to_srgb_u8(row.rarity_color[1]),
                linear_channel_to_srgb_u8(row.rarity_color[2]),
                255,
            ];
            out.push(Rect::new(left_x, ry0, x1 - 18.0, ry1, bg));
            out.push(Rect::new(left_x, ry0, left_x + 5.0, ry1, rarity_srgb));
            if selected {
                out.push(Rect::new(left_x, ry0, x1 - 18.0, ry0 + 1.5, VENDOR_GOLD));
                out.push(Rect::new(left_x, ry1 - 1.5, x1 - 18.0, ry1, VENDOR_GOLD));
            }
            let prefix = if selected { "> " } else { "  " };
            let badge = if row.sold_out {
                " [SOLD]"
            } else if row.featured {
                " [IOTD]"
            } else {
                ""
            };
            let title_raw = format!("{prefix}{}{badge}", row.title);
            let max_title = ((inner_w - 115.0) / small_char_w).floor().max(10.0) as usize;
            let title_col = if row.sold_out {
                VENDOR_SOLD_OUT_TEXT
            } else if selected {
                HUD_TEXT_MAIN
            } else {
                rarity_srgb
            };
            push_bitmap_text(
                &mut out,
                left_x + 11.0,
                ry0 + 5.0,
                small_scale,
                &fit_text(&title_raw, max_title),
                title_col,
            );
            let max_sub = ((inner_w - 115.0) / small_char_w).floor().max(10.0) as usize;
            push_bitmap_text(
                &mut out,
                left_x + 22.0,
                ry0 + 8.0 + small_h,
                small_scale,
                &fit_text(&row.subtitle, max_sub),
                HUD_TEXT_SUB,
            );

            let price_str = if row.sold_out {
                "SOLD".to_string()
            } else {
                format!("{}{}", row.currency_symbol, row.price)
            };
            let price_col = if row.sold_out {
                VENDOR_SOLD_OUT_TEXT
            } else if !row.affordable && view.tab == VendorTab::Buy {
                VENDOR_PRICE_CANT_AFFORD
            } else {
                VENDOR_GOLD
            };
            let pw = (price_str.chars().count() as f32) * small_char_w;
            push_bitmap_text(&mut out, x1 - 26.0 - pw, ry0 + 9.0, small_scale, &price_str, price_col);
        }
    }

    // Optional feedback toast.
    if let Some(toast) = &view.toast {
        let ty0 = footer_y0 - toast_h - 4.0;
        let ty1 = ty0 + toast_h;
        let bg = if view.toast_is_error { VENDOR_TOAST_ERR_BG } else { VENDOR_TOAST_OK_BG };
        let accent = if view.toast_is_error { VENDOR_PRICE_CANT_AFFORD } else { VENDOR_GOLD };
        out.push(Rect::new(left_x, ty0, x1 - 18.0, ty1, bg));
        out.push(Rect::new(left_x, ty0, left_x + 4.0, ty1, accent));
        let max_c = ((inner_w - 20.0) / small_char_w).floor().max(10.0) as usize;
        push_bitmap_text(
            &mut out,
            left_x + 12.0,
            ty0 + 7.0,
            small_scale,
            &fit_text(toast, max_c),
            HUD_TEXT_MAIN,
        );
    }

    // Keybind footer.
    out.push(Rect::new(x0 + 4.0, footer_y0, x1 - 2.0, y1 - 2.0, VENDOR_HEADER_BG));
    out.push(Rect::new(x0 + 4.0, footer_y0, x1 - 2.0, footer_y0 + 1.0, HUD_BORDER));
    let footer = "[W/S] SELECT  [TAB] BUY/SELL  [ENTER/E] CONFIRM  [ESC] CLOSE";
    let max_f = ((inner_w) / small_char_w).floor().max(16.0) as usize;
    push_bitmap_text(
        &mut out,
        left_x,
        footer_y0 + 7.0,
        small_scale,
        &fit_text(footer, max_f),
        HUD_TEXT_SUB,
    );

    out
}

/// Computes the fallback Pause Menu panel & per-entry rectangles in physical pixels
/// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host fallback layout).
fn pause_menu_fallback_layout(
    width: u32,
    height: u32,
    entry_count: usize,
) -> Option<([f32; 4], Vec<[f32; 4]>, f32, f32)> {
    if width < 240 || height < 180 {
        return None;
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 1100 { 2.0 } else { 1.5 };
    let small_scale = (scale * 0.75).max(1.0);
    let panel_w = (w * 0.42).clamp(320.0_f32.min(w - 24.0), 540.0);
    let row_h = (7.0 * scale + 20.0).max(32.0);
    let row_gap = 8.0;
    let header_h = 7.0 * scale + 7.0 * small_scale + 28.0;
    let footer_h = 7.0 * small_scale + 18.0;
    let note_h = 7.0 * small_scale + 20.0;
    let rows_h = (entry_count as f32) * (row_h + row_gap) + 12.0;
    let panel_h = (header_h + rows_h + note_h + footer_h + 16.0).min(h - 24.0);
    let x0 = ((w - panel_w) * 0.5).max(12.0);
    let y0 = ((h - panel_h) * 0.5).max(12.0);
    let x1 = (x0 + panel_w).min(w - 12.0);
    let y1 = (y0 + panel_h).min(h - 12.0);
    let row_x0 = x0 + 20.0;
    let row_x1 = x1 - 20.0;
    let list_y0 = y0 + header_h + 12.0;
    let mut row_rects = Vec::with_capacity(entry_count);
    for idx in 0..entry_count {
        let ry0 = list_y0 + (idx as f32) * (row_h + row_gap);
        row_rects.push([row_x0, ry0, row_x1, ry0 + row_h]);
    }
    Some(([x0, y0, x1, y1], row_rects, scale, small_scale))
}

/// Hit-tests physical pointer coordinates `(px, py)` against the fallback Pause Menu overlay rows
/// (used only when native Scaleform `TitleMenusClik.swf` is not loaded; **UNVERIFIED**).
pub fn hit_test_pause_menu_overlay(
    width: u32,
    height: u32,
    px: f32,
    py: f32,
    state: &crate::pause_movie::PauseMenuState,
) -> Option<usize> {
    if !state.open || !px.is_finite() || !py.is_finite() {
        return None;
    }
    let (_, row_rects, _, _) = pause_menu_fallback_layout(width, height, state.entries.len())?;
    for (idx, r) in row_rects.iter().enumerate() {
        if px >= r[0] && px <= r[2] && py >= r[1] && py <= r[3] {
            return Some(idx);
        }
    }
    None
}

/// Fallback bitmap Pause Menu overlay painted ONLY when native Scaleform `TitleMenusClik.swf` is
/// unavailable (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host fallback).
pub fn rects_pause_menu_overlay(
    width: u32,
    height: u32,
    state: &crate::pause_movie::PauseMenuState,
) -> Vec<Rect> {
    if !state.open {
        return Vec::new();
    }
    let Some(([x0, y0, x1, y1], row_rects, scale, small_scale)) =
        pause_menu_fallback_layout(width, height, state.entries.len())
    else {
        return Vec::new();
    };
    let (w, h) = (width as f32, height as f32);
    let glyph_h = 7.0 * scale;
    let small_h = 7.0 * small_scale;
    let small_char_w = 6.0 * small_scale;
    let inner_w = (x1 - x0 - 40.0).max(80.0);

    let mut out = Vec::with_capacity(256);
    out.push(Rect::new(0.0, 0.0, w, h, VENDOR_SCRIM));
    out.push(Rect::new(x0, y0, x1, y1, VENDOR_PANEL_BG));
    out.push(Rect::new(x0, y0, x1, y0 + 3.0, VENDOR_CYAN));
    out.push(Rect::new(x0, y1 - 2.0, x1, y1, VENDOR_CYAN));
    out.push(Rect::new(x0, y0, x0 + 4.0, y1, VENDOR_GOLD));
    out.push(Rect::new(x1 - 2.0, y0, x1, y1, HUD_BORDER));

    let header_h = glyph_h + small_h + 28.0;
    let hy1 = y0 + header_h;
    out.push(Rect::new(x0 + 4.0, y0 + 3.0, x1 - 2.0, hy1, VENDOR_HEADER_BG));
    out.push(Rect::new(x0 + 4.0, hy1, x1 - 2.0, hy1 + 1.0, VENDOR_CYAN));

    let title = if state.map_label.trim().is_empty() {
        "PAUSE MENU".to_string()
    } else {
        format!("PAUSE - {}", state.map_label.trim().to_ascii_uppercase())
    };
    let max_title = ((inner_w) / (6.0 * scale)).floor().max(8.0) as usize;
    push_bitmap_text(&mut out, x0 + 20.0, y0 + 12.0, scale, &fit_text(&title, max_title), VENDOR_GOLD);
    if !state.player_summary.trim().is_empty() {
        let max_sub = (inner_w / small_char_w).floor().max(12.0) as usize;
        push_bitmap_text(
            &mut out,
            x0 + 20.0,
            y0 + 16.0 + glyph_h,
            small_scale,
            &fit_text(&state.player_summary, max_sub),
            HUD_TEXT_SUB,
        );
    }

    let sel = state.selected.min(state.entries.len().saturating_sub(1));
    for (idx, (entry, r)) in state.entries.iter().zip(&row_rects).enumerate() {
        let is_sel = idx == sel;
        let bg = if is_sel { VENDOR_ROW_SELECTED } else { VENDOR_ROW_BG };
        let fg = if is_sel { VENDOR_GOLD } else { HUD_TEXT_MAIN };
        out.push(Rect::new(r[0], r[1], r[2], r[3], bg));
        if is_sel {
            out.push(Rect::new(r[0], r[1], r[0] + 4.0, r[3], VENDOR_GOLD));
        }
        let text_y = r[1] + ((r[3] - r[1] - glyph_h) * 0.5).max(4.0);
        push_bitmap_text(&mut out, r[0] + 14.0, text_y, scale, entry.label(), fg);
    }

    let footer_h = small_h + 18.0;
    let footer_y0 = (y1 - footer_h - 2.0).max(hy1 + 20.0);
    if let Some(note) = state.status_note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let ny0 = (footer_y0 - small_h - 14.0).max(hy1 + 10.0);
        out.push(Rect::new(x0 + 20.0, ny0, x1 - 20.0, footer_y0 - 4.0, VENDOR_TOAST_OK_BG));
        let max_n = ((inner_w - 12.0) / small_char_w).floor().max(10.0) as usize;
        push_bitmap_text(
            &mut out,
            x0 + 26.0,
            ny0 + 5.0,
            small_scale,
            &fit_text(note, max_n),
            VENDOR_CYAN,
        );
    }

    out.push(Rect::new(x0 + 4.0, footer_y0, x1 - 2.0, y1 - 2.0, VENDOR_HEADER_BG));
    out.push(Rect::new(x0 + 4.0, footer_y0, x1 - 2.0, footer_y0 + 1.0, HUD_BORDER));
    let footer = "[W/S] SELECT  [ENTER] CONFIRM  [ESC] RESUME";
    let max_f = (inner_w / small_char_w).floor().max(14.0) as usize;
    push_bitmap_text(
        &mut out,
        x0 + 20.0,
        footer_y0 + 7.0,
        small_scale,
        &fit_text(footer, max_f),
        HUD_TEXT_SUB,
    );
    out
}

fn srgb_from_linear_rgb(rgb: [f32; 3]) -> [u8; 4] {
    [
        linear_channel_to_srgb_u8(rgb[0]),
        linear_channel_to_srgb_u8(rgb[1]),
        linear_channel_to_srgb_u8(rgb[2]),
        255,
    ]
}

fn push_frame_outline(out: &mut Vec<Rect>, x0: f32, y0: f32, x1: f32, y1: f32, t: f32, color: [u8; 4]) {
    out.push(Rect::new(x0, y0, x1, y0 + t, color));
    out.push(Rect::new(x0, y1 - t, x1, y1, color));
    out.push(Rect::new(x0, y0, x0 + t, y1, color));
    out.push(Rect::new(x1 - t, y0, x1, y1, color));
}

fn push_compare_arrow(out: &mut Vec<Rect>, cx: f32, cy: f32, half_h: f32, arrow: CompareArrow) {
    match arrow {
        CompareArrow::None => {}
        CompareArrow::Equal => {
            out.push(Rect::new(cx - 4.0, cy - 2.5, cx + 4.0, cy - 0.8, INV_ARROW_EQUAL));
            out.push(Rect::new(cx - 4.0, cy + 0.8, cx + 4.0, cy + 2.5, INV_ARROW_EQUAL));
        }
        CompareArrow::Better => {
            let steps = 5usize;
            let row_h = (half_h * 2.0) / (steps as f32);
            for i in 0..steps {
                let frac = (i as f32 + 1.0) / (steps as f32);
                let hw = (half_h * frac).max(1.2);
                let ry0 = cy - half_h + (i as f32) * row_h;
                out.push(Rect::new(cx - hw, ry0, cx + hw, ry0 + row_h + 0.25, INV_ARROW_BETTER));
            }
        }
        CompareArrow::Worse => {
            let steps = 5usize;
            let row_h = (half_h * 2.0) / (steps as f32);
            for i in 0..steps {
                let frac = ((steps - i) as f32) / (steps as f32);
                let hw = (half_h * frac).max(1.2);
                let ry0 = cy - half_h + (i as f32) * row_h;
                out.push(Rect::new(cx - hw, ry0, cx + hw, ry0 + row_h + 0.25, INV_ARROW_WORSE));
            }
        }
    }
}

fn push_mark_badge(out: &mut Vec<Rect>, right_x: f32, y0: f32, scale: f32, mark: ItemMark) -> f32 {
    let (label, bg, fg) = match mark {
        ItemMark::None => return 0.0,
        ItemMark::Favorite => ("*FAV", INV_FAV_BG, INV_GOLD),
        ItemMark::Junk => ("JUNK", INV_JUNK_BG, INV_ARROW_WORSE),
    };
    let char_w = 6.0 * scale;
    let pad_x = 4.0;
    let pad_y = 2.0;
    let bw = (label.chars().count() as f32) * char_w - scale + pad_x * 2.0;
    let bh = 7.0 * scale + pad_y * 2.0;
    let bx0 = right_x - bw;
    out.push(Rect::new(bx0, y0, right_x, y0 + bh, bg));
    push_frame_outline(out, bx0, y0, right_x, y0 + bh, 1.0, fg);
    push_bitmap_text(out, bx0 + pad_x, y0 + pad_y, scale, label, fg);
    bw + 4.0
}

fn wrap_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    if max_chars == 0 || max_lines == 0 {
        return Vec::new();
    }
    let mut lines = Vec::with_capacity(max_lines.min(16));
    let mut current = String::new();
    for word in text.split_whitespace() {
        let add_len = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if add_len <= max_chars {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                if lines.len() >= max_lines {
                    break;
                }
            }
            if word.chars().count() > max_chars {
                current = fit_text(word, max_chars).into_owned();
            } else {
                current.push_str(word);
            }
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn push_inventory_item_card(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    card: &InventoryItemCardView,
    is_compare_card: bool,
    player_level: u32,
    title_scale: f32,
    body_scale: f32,
    tiny_scale: f32,
) {
    let w = (x1 - x0).max(80.0);
    let pad = 12.0;
    let inner_x0 = x0 + pad;
    let inner_x1 = x1 - pad;
    let inner_w = (inner_x1 - inner_x0).max(40.0);

    let frame_col = if is_compare_card { INV_COMPARE_GREEN } else { INV_GOLD };
    let rarity_srgb = srgb_from_linear_rgb(card.rarity_color);

    out.push(Rect::new(x0, y0, x1, y1, INV_CARD_BG));
    push_frame_outline(out, x0, y0, x1, y1, 2.0, frame_col);
    // Top rarity accent bar inside the frame.
    out.push(Rect::new(x0 + 2.0, y0 + 2.0, x1 - 2.0, y0 + 7.0, rarity_srgb));

    let title_char_w = 6.0 * title_scale;
    let body_char_w = 6.0 * body_scale;
    let tiny_char_w = 6.0 * tiny_scale;
    let title_h = 7.0 * title_scale;
    let body_h = 7.0 * body_scale;
    let tiny_h = 7.0 * tiny_scale;

    // Header role tag + Level requirement.
    let mut cy = y0 + 13.0;
    let role_tag = if is_compare_card {
        "EQUIPPED COMPARE"
    } else if card.active_weapon {
        "EQUIPPED - ACTIVE"
    } else if card.equipped {
        "EQUIPPED"
    } else {
        "SELECTED ITEM"
    };
    push_bitmap_text(out, inner_x0, cy, tiny_scale, role_tag, frame_col);

    let lvl_str = format!("LV {}", card.level);
    let lvl_w = (lvl_str.chars().count() as f32) * tiny_char_w;
    let lvl_col = if card.level > player_level {
        INV_ARROW_WORSE
    } else {
        HUD_TEXT_MAIN
    };
    push_bitmap_text(out, inner_x1 - lvl_w, cy, tiny_scale, &lvl_str, lvl_col);
    cy += tiny_h + 7.0;

    // Item title (wrapped up to 2 lines in rarity color).
    let max_title_chars = (inner_w / title_char_w).floor().max(8.0) as usize;
    let title_lines = wrap_lines(&card.title, max_title_chars, 2);
    for line in &title_lines {
        push_bitmap_text(out, inner_x0, cy, title_scale, line, rarity_srgb);
        cy += title_h + 4.0;
    }

    // Manufacturer + item type subtitle + optional Fav/Junk badge.
    let badge_used = push_mark_badge(out, inner_x1, cy - 2.0, tiny_scale, card.mark);
    let sub_raw = format!("{} {}", card.manufacturer, card.item_type_label);
    let max_sub_chars = ((inner_w - badge_used) / tiny_char_w).floor().max(8.0) as usize;
    push_bitmap_text(
        out,
        inner_x0,
        cy + 1.0,
        tiny_scale,
        &fit_text(&sub_raw, max_sub_chars),
        HUD_TEXT_SUB,
    );
    cy += tiny_h + 10.0;

    // Divider line.
    out.push(Rect::new(inner_x0, cy, inner_x1, cy + 1.0, INV_DIM_BORDER));
    cy += 10.0;

    // Reserve footer strip at bottom of card.
    let footer_h = body_h + 14.0;
    let footer_y0 = y1 - footer_h - 2.0;

    // Stat rows with right-aligned values and crisp green/red compare arrows.
    let row_pitch = (body_h + 11.0).max(22.0);
    let arrow_col_w = 16.0;
    for (idx, stat) in card.stats.iter().enumerate() {
        if cy + row_pitch > footer_y0 - 4.0 {
            break;
        }
        if idx % 2 == 0 {
            out.push(Rect::new(
                inner_x0 - 4.0,
                cy - 3.0,
                inner_x1 + 4.0,
                cy + body_h + 5.0,
                [18, 30, 46, 150],
            ));
        }
        let val_w = (stat.display.chars().count() as f32) * body_char_w;
        let has_arrow = !is_compare_card && stat.compare != CompareArrow::None;
        let val_right = if has_arrow {
            inner_x1 - arrow_col_w
        } else {
            inner_x1 - 2.0
        };
        let label_avail = (val_right - val_w - 8.0 - inner_x0).max(24.0);
        let max_lbl = (label_avail / tiny_char_w).floor().max(6.0) as usize;
        push_bitmap_text(
            out,
            inner_x0,
            cy + (body_h - tiny_h) * 0.5,
            tiny_scale,
            &fit_text(&stat.label, max_lbl),
            HUD_TEXT_SUB,
        );
        let val_col = if !is_compare_card {
            match stat.compare {
                CompareArrow::Better => INV_ARROW_BETTER,
                CompareArrow::Worse => INV_ARROW_WORSE,
                CompareArrow::Equal | CompareArrow::None => HUD_TEXT_MAIN,
            }
        } else {
            HUD_TEXT_MAIN
        };
        push_bitmap_text(out, val_right - val_w, cy, body_scale, &stat.display, val_col);
        if has_arrow {
            push_compare_arrow(
                out,
                inner_x1 - arrow_col_w * 0.45,
                cy + body_h * 0.5,
                (body_h * 0.45).clamp(4.0, 6.0),
                stat.compare,
            );
        }
        cy += row_pitch;
    }

    // Optional flavor / special notes block above the card footer.
    if let Some(flavor) = card.flavor.as_deref()
        && !flavor.trim().is_empty()
        && cy + tiny_h + 12.0 < footer_y0
    {
        cy += 4.0;
        out.push(Rect::new(inner_x0, cy, inner_x1, cy + 1.0, INV_DIM_BORDER));
        cy += 8.0;
        let avail_lines = (((footer_y0 - 6.0 - cy) / (tiny_h + 4.0)).floor() as usize).clamp(1, 3);
        let max_fl = (inner_w / tiny_char_w).floor().max(10.0) as usize;
        let flavor_col = if card.is_weapon { INV_FLAVOR_RED } else { [186, 218, 240, 255] };
        for line in wrap_lines(flavor, max_fl, avail_lines) {
            push_bitmap_text(out, inner_x0, cy, tiny_scale, &line, flavor_col);
            cy += tiny_h + 4.0;
        }
    }

    // Card footer: rarity badge left, `$VALUE` right.
    out.push(Rect::new(x0 + 2.0, footer_y0, x1 - 2.0, y1 - 2.0, INV_HEADER_BG));
    out.push(Rect::new(x0 + 2.0, footer_y0, x1 - 2.0, footer_y0 + 1.0, INV_DIM_BORDER));
    let rar_max = ((w * 0.45) / tiny_char_w).floor().max(5.0) as usize;
    push_bitmap_text(
        out,
        inner_x0,
        footer_y0 + (footer_h - tiny_h) * 0.5,
        tiny_scale,
        &fit_text(&card.rarity_name, rar_max),
        rarity_srgb,
    );
    let val_str = format!("${}", card.monetary_value.max(0));
    let vw = (val_str.chars().count() as f32) * body_char_w;
    push_bitmap_text(
        out,
        inner_x1 - vw,
        footer_y0 + (footer_h - body_h) * 0.5,
        body_scale,
        &val_str,
        INV_GOLD,
    );
}

/// Builds a crisp, readable Borderlands ECHO Inventory & Backpack fallback screen from
/// [`InventoryOverlayView`] (lane VP-INV1; **UNVERIFIED** host UI stand-in).
///
/// Works cleanly in both modes:
/// - `native_statusmenu_active == false`: renders a complete self-contained ECHO Inventory fallback
///   screen (dimming scrim, top ECHO tabs, Equipped weapons + 2x2 Gear, Backpack list with sort mode
///   and sub-headers, Selected & Compare stat cards with green/red arrows, Ammo/Currency footer,
///   Pending Swap banner, Toast, and PC keybind strip).
/// - `native_statusmenu_active == true`: suppresses ALL custom 5x7 inventory panels, cards, and
///   top-center swap/toast banners so native BL2 `UI_StatusMenu.StatusMenu` renders cleanly with
///   zero homemade overlay rects.
pub fn rects_inventory_overlay(
    width: u32,
    height: u32,
    view: &InventoryOverlayView,
    native_statusmenu_active: bool,
) -> Vec<Rect> {
    if native_statusmenu_active || width < 320 || height < 240 {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let compact_w = width < 1060;
    let title_scale: f32 = if compact_w { 1.25 } else { 1.5 };
    let body_scale: f32 = if compact_w { 1.15 } else { 1.35 };
    let tiny_scale: f32 = if compact_w { 1.0 } else { 1.15 };
    let header_scale: f32 = if compact_w { 1.35 } else { 1.7 };

    let body_char_w = 6.0 * body_scale;
    let tiny_char_w = 6.0 * tiny_scale;
    let header_char_w = 6.0 * header_scale;
    let body_h = 7.0 * body_scale;
    let tiny_h = 7.0 * tiny_scale;
    let header_h = 7.0 * header_scale;

    let panel_bg = INV_PANEL_BG_STANDALONE;

    let mut out = Vec::with_capacity(2048);

    // 1. Standalone dimming backdrop + top ECHO tab bar when native StatusMenu SWF is not active.
    let margin_x = (w * 0.02).clamp(12.0, 26.0);
    let content_top = {
        out.push(Rect::new(0.0, 0.0, w, h, INV_SCRIM));
        let bar_y0 = 14.0;
        let bar_h = (header_h + 22.0).clamp(34.0, 48.0);
        let bar_y1 = bar_y0 + bar_h;
        out.push(Rect::new(margin_x, bar_y0, w - margin_x, bar_y1, INV_HEADER_BG));
        out.push(Rect::new(margin_x, bar_y0, w - margin_x, bar_y0 + 2.0, INV_CYAN));
        out.push(Rect::new(margin_x, bar_y1 - 2.0, w - margin_x, bar_y1, INV_DIM_BORDER));
        out.push(Rect::new(margin_x, bar_y0, margin_x + 4.0, bar_y1, INV_GOLD));

        let tabs = [
            ("1 MISSIONS", false),
            ("2 MAP", false),
            ("3 INVENTORY", true),
            ("4 SKILLS", false),
            ("5 CHALLENGES", false),
        ];
        let mut tx = margin_x + 14.0;
        for (label, active) in tabs {
            let tw = (label.chars().count() as f32) * tiny_char_w + 16.0;
            if tx + tw > w - margin_x - 240.0 {
                break;
            }
            if active {
                out.push(Rect::new(tx, bar_y0 + 5.0, tx + tw, bar_y1 - 5.0, INV_GOLD));
                push_bitmap_text(
                    &mut out,
                    tx + 8.0,
                    bar_y0 + (bar_h - tiny_h) * 0.5,
                    tiny_scale,
                    label,
                    PROMPT_KEYCAP_TEXT,
                );
            } else {
                out.push(Rect::new(tx, bar_y0 + 5.0, tx + tw, bar_y1 - 5.0, INV_ROW_BG));
                push_bitmap_text(
                    &mut out,
                    tx + 8.0,
                    bar_y0 + (bar_h - tiny_h) * 0.5,
                    tiny_scale,
                    label,
                    HUD_TEXT_SUB,
                );
            }
            tx += tw + 8.0;
        }

        let char_badge = format!("MAYA LV {:02}", view.player_level);
        let cw = (char_badge.chars().count() as f32) * header_char_w;
        push_bitmap_text(
            &mut out,
            w - margin_x - 14.0 - cw,
            bar_y0 + (bar_h - header_h) * 0.5,
            header_scale,
            &char_badge,
            INV_CYAN,
        );
        bar_y1 + 10.0
    };

    // 2. Reserve bottom keybind strip + ammo/currency bar.
    let margin_bottom = (h * 0.018).clamp(10.0, 18.0);
    let keybind_h = (tiny_h + 14.0).clamp(22.0, 28.0);
    let keybind_y0 = h - margin_bottom - keybind_h;
    let keybind_y1 = keybind_y0 + keybind_h;

    let ammo_h = (tiny_h * 2.0 + 16.0).clamp(34.0, 44.0);
    let ammo_y0 = keybind_y0 - 6.0 - ammo_h;
    let ammo_y1 = ammo_y0 + ammo_h;

    // Optional Pending Swap banner at top of content band.
    let mut main_y0 = content_top;
    if let Some(swap_label) = view.pending_swap_label.as_deref() {
        let banner_h = (body_h + 12.0).clamp(22.0, 28.0);
        out.push(Rect::new(margin_x, main_y0, w - margin_x, main_y0 + banner_h, INV_SWAP_BANNER_BG));
        push_frame_outline(&mut out, margin_x, main_y0, w - margin_x, main_y0 + banner_h, 1.5, INV_GOLD);
        let banner_txt = format!("SWAP MODE: {swap_label}  |  [ENTER/E] CONFIRM  [ESC] CANCEL");
        let max_b = ((w - margin_x * 2.0 - 20.0) / tiny_char_w).floor().max(16.0) as usize;
        push_bitmap_text(
            &mut out,
            margin_x + 10.0,
            main_y0 + (banner_h - tiny_h) * 0.5,
            tiny_scale,
            &fit_text(&banner_txt, max_b),
            INV_GOLD,
        );
        main_y0 += banner_h + 6.0;
    }

    // Optional feedback toast strip just above the Ammo/Currency bar.
    let mut main_y1 = ammo_y0 - 8.0;
    if let Some((toast_msg, is_err)) = view.toast.as_ref() {
        let toast_h = (tiny_h + 12.0).clamp(20.0, 26.0);
        let ty0 = main_y1 - toast_h;
        let bg = if *is_err { VENDOR_TOAST_ERR_BG } else { VENDOR_TOAST_OK_BG };
        let accent = if *is_err { INV_ARROW_WORSE } else { INV_GOLD };
        out.push(Rect::new(margin_x, ty0, w - margin_x, main_y1, bg));
        out.push(Rect::new(margin_x, ty0, margin_x + 4.0, main_y1, accent));
        let max_t = ((w - margin_x * 2.0 - 20.0) / tiny_char_w).floor().max(14.0) as usize;
        push_bitmap_text(
            &mut out,
            margin_x + 12.0,
            ty0 + (toast_h - tiny_h) * 0.5,
            tiny_scale,
            &fit_text(toast_msg, max_t),
            HUD_TEXT_MAIN,
        );
        main_y1 = ty0 - 6.0;
    }

    // 3. Column geometry: 3 columns in normal view, 4 non-overlapping columns in side-by-side Compare view.
    let usable_w = (w - margin_x * 2.0).max(280.0);
    let col_gap = 10.0;
    let showing_compare = view.compare_active && view.compare_card.is_some();

    let (eq_x0, eq_x1, bp_x0, bp_x1, card1_x0, card1_x1, card2_rect) = if showing_compare {
        let eq_w = (usable_w * 0.215).floor();
        let bp_w = (usable_w * 0.225).floor();
        let cards_w = (usable_w - eq_w - bp_w - col_gap * 3.0).max(160.0);
        let each_card_w = (cards_w * 0.5).floor();
        let ex0 = margin_x;
        let ex1 = ex0 + eq_w;
        let bx0 = ex1 + col_gap;
        let bx1 = bx0 + bp_w;
        let c1x0 = bx1 + col_gap;
        let c1x1 = c1x0 + each_card_w;
        let c2x0 = c1x1 + col_gap;
        let c2x1 = (margin_x + usable_w).max(c2x0 + 80.0);
        (ex0, ex1, bx0, bx1, c1x0, c1x1, Some((c2x0, c2x1)))
    } else {
        let eq_w = (usable_w * 0.30).floor();
        let bp_w = (usable_w * 0.34).floor();
        let ex0 = margin_x;
        let ex1 = ex0 + eq_w;
        let bx0 = ex1 + col_gap;
        let bx1 = bx0 + bp_w;
        let c1x0 = bx1 + col_gap;
        let c1x1 = (margin_x + usable_w).max(c1x0 + 120.0);
        (ex0, ex1, bx0, bx1, c1x0, c1x1, None)
    };

    // ------------------------------------------------------------------------ Col 1: EQUIPPED (4 Weapons + 2x2 Gear)
    let eq_focused = view.focus == InventoryPanelFocus::Equipped;
    let eq_border = if eq_focused { INV_GOLD } else { INV_CYAN };
    out.push(Rect::new(eq_x0, main_y0, eq_x1, main_y1, panel_bg));
    push_frame_outline(&mut out, eq_x0, main_y0, eq_x1, main_y1, if eq_focused { 2.0 } else { 1.0 }, eq_border);

    let sec_hdr_h = (body_h + 12.0).clamp(22.0, 28.0);
    out.push(Rect::new(eq_x0 + 2.0, main_y0 + 2.0, eq_x1 - 2.0, main_y0 + sec_hdr_h, INV_HEADER_BG));
    out.push(Rect::new(eq_x0 + 2.0, main_y0 + sec_hdr_h, eq_x1 - 2.0, main_y0 + sec_hdr_h + 1.0, eq_border));
    push_bitmap_text(
        &mut out,
        eq_x0 + 10.0,
        main_y0 + (sec_hdr_h - body_h) * 0.5,
        body_scale,
        "EQUIPPED",
        if eq_focused { INV_GOLD } else { INV_CYAN },
    );

    let eq_pad = 8.0;
    let eq_inner_x0 = eq_x0 + eq_pad;
    let eq_inner_x1 = eq_x1 - eq_pad;
    let eq_inner_w = (eq_inner_x1 - eq_inner_x0).max(60.0);
    let eq_body_y0 = main_y0 + sec_hdr_h + 8.0;
    let eq_body_h = (main_y1 - eq_pad - eq_body_y0).max(120.0);

    // Allocate ~60% height to 4 weapon slots, ~40% to Gear divider + 2x2 gear grid.
    let gear_label_h = tiny_h + 8.0;
    let weapons_total_h = ((eq_body_h - gear_label_h - 10.0) * 0.58).max(80.0);
    let weap_gap = 5.0;
    let weap_h = ((weapons_total_h - weap_gap * 3.0) / 4.0).max(24.0);

    for slot_idx in 0..4 {
        let sy0 = eq_body_y0 + (slot_idx as f32) * (weap_h + weap_gap);
        let sy1 = sy0 + weap_h;
        let is_selected = eq_focused && view.equipped_cursor == slot_idx;
        let row_bg = if is_selected { INV_ROW_SELECTED } else { INV_ROW_BG };
        out.push(Rect::new(eq_inner_x0, sy0, eq_inner_x1, sy1, row_bg));

        let card_opt = view.equipped_weapons[slot_idx].as_ref();
        let stripe_col = card_opt.map_or(INV_DIM_BORDER, |c| srgb_from_linear_rgb(c.rarity_color));
        out.push(Rect::new(eq_inner_x0, sy0, eq_inner_x0 + 5.0, sy1, stripe_col));
        if is_selected {
            push_frame_outline(&mut out, eq_inner_x0, sy0, eq_inner_x1, sy1, 1.5, INV_GOLD);
        }

        // Keycap badge [1]..[4].
        let is_active = card_opt.is_some_and(|c| c.active_weapon);
        let cap_w = tiny_char_w + 10.0;
        let cap_h = tiny_h + 6.0;
        let cap_x0 = eq_inner_x0 + 9.0;
        let cap_y0 = sy0 + (weap_h - cap_h) * 0.5;
        let cap_bg = if is_active { INV_GOLD } else { [34, 46, 62, 240] };
        let cap_fg = if is_active { PROMPT_KEYCAP_TEXT } else { HUD_TEXT_SUB };
        out.push(Rect::new(cap_x0, cap_y0, cap_x0 + cap_w, cap_y0 + cap_h, cap_bg));
        push_bitmap_text(
            &mut out,
            cap_x0 + 5.0,
            cap_y0 + 3.0,
            tiny_scale,
            &(slot_idx + 1).to_string(),
            cap_fg,
        );

        let tx = cap_x0 + cap_w + 8.0;
        let text_avail_w = (eq_inner_x1 - 6.0 - tx).max(24.0);
        if let Some(card) = card_opt {
            let badge_w = push_mark_badge(&mut out, eq_inner_x1 - 5.0, sy0 + 4.0, tiny_scale * 0.85, card.mark);
            let max_t = ((text_avail_w - badge_w) / tiny_char_w).floor().max(5.0) as usize;
            let title_col = if is_selected { HUD_TEXT_MAIN } else { stripe_col };
            let line1_y = if weap_h >= tiny_h * 2.0 + 12.0 {
                sy0 + 5.0
            } else {
                sy0 + (weap_h - tiny_h) * 0.5
            };
            push_bitmap_text(&mut out, tx, line1_y, tiny_scale, &fit_text(&card.title, max_t), title_col);
            if weap_h >= tiny_h * 2.0 + 12.0 {
                let sub = format!("{} {} LV{}", card.manufacturer, card.item_type_label, card.level);
                let max_s = (text_avail_w / tiny_char_w).floor().max(5.0) as usize;
                push_bitmap_text(
                    &mut out,
                    tx,
                    line1_y + tiny_h + 4.0,
                    tiny_scale,
                    &fit_text(&sub, max_s),
                    HUD_TEXT_SUB,
                );
            }
        } else {
            let max_e = (text_avail_w / tiny_char_w).floor().max(5.0) as usize;
            push_bitmap_text(
                &mut out,
                tx,
                sy0 + (weap_h - tiny_h) * 0.5,
                tiny_scale,
                &fit_text("(EMPTY SLOT)", max_e),
                VENDOR_SOLD_OUT_TEXT,
            );
        }
    }

    // Gear section divider + 2x2 Gear Grid (Shield / Grenade Mod / Class Mod / Relic).
    let gear_hdr_y0 = eq_body_y0 + weapons_total_h + 6.0;
    push_bitmap_text(&mut out, eq_inner_x0, gear_hdr_y0 + 2.0, tiny_scale, "EQUIPPED GEAR", INV_CYAN);
    let gear_grid_y0 = gear_hdr_y0 + gear_label_h;
    let gear_grid_h = (main_y1 - eq_pad - gear_grid_y0).max(56.0);
    let g_gap = 6.0;
    let cell_w = ((eq_inner_w - g_gap) * 0.5).max(36.0);
    let cell_h = ((gear_grid_h - g_gap) * 0.5).max(24.0);
    let gear_labels = ["SHIELD", "GRENADE", "CLASS MOD", "RELIC"];

    // BL2 2x2 column-major gear order (`tools/hud_overlay/inventory.js:1344-1345`):
    // col 0: Shield (TL), Grenade Mod (BL); col 1: Class Mod (TR), Relic (BR).
    for g_idx in 0..4 {
        let col = g_idx / 2;
        let row = g_idx % 2;
        let gx0 = eq_inner_x0 + (col as f32) * (cell_w + g_gap);
        let gy0 = gear_grid_y0 + (row as f32) * (cell_h + g_gap);
        let gx1 = gx0 + cell_w;
        let gy1 = gy0 + cell_h;
        let is_selected = eq_focused && view.equipped_cursor == 4 + g_idx;
        let card_opt = view.equipped_gear[g_idx].as_ref();
        let stripe_col = card_opt.map_or(INV_DIM_BORDER, |c| srgb_from_linear_rgb(c.rarity_color));

        out.push(Rect::new(gx0, gy0, gx1, gy1, if is_selected { INV_ROW_SELECTED } else { INV_ROW_BG }));
        out.push(Rect::new(gx0, gy0, gx0 + 4.0, gy1, stripe_col));
        if is_selected {
            push_frame_outline(&mut out, gx0, gy0, gx1, gy1, 1.5, INV_GOLD);
        } else {
            push_frame_outline(&mut out, gx0, gy0, gx1, gy1, 1.0, INV_DIM_BORDER);
        }

        let g_label = GearSlotKind::from_index(g_idx)
            .map(|_| gear_labels[g_idx])
            .unwrap_or("GEAR");
        let max_g = ((cell_w - 12.0) / tiny_char_w).floor().max(4.0) as usize;
        push_bitmap_text(&mut out, gx0 + 8.0, gy0 + 5.0, tiny_scale * 0.9, &fit_text(g_label, max_g), INV_CYAN);

        if let Some(card) = card_opt {
            if cell_h >= tiny_h * 2.0 + 14.0 {
                let name_col = if is_selected { HUD_TEXT_MAIN } else { stripe_col };
                push_bitmap_text(
                    &mut out,
                    gx0 + 8.0,
                    gy0 + tiny_h + 9.0,
                    tiny_scale,
                    &fit_text(&card.title, max_g),
                    name_col,
                );
            }
            if cell_h >= tiny_h * 3.0 + 20.0 {
                let foot = match card.mark {
                    ItemMark::Favorite => format!("LV {} *FAV", card.level),
                    ItemMark::Junk => format!("LV {} JUNK", card.level),
                    ItemMark::None => format!("LV {}", card.level),
                };
                let foot_col = match card.mark {
                    ItemMark::Favorite => INV_GOLD,
                    ItemMark::Junk => INV_ARROW_WORSE,
                    ItemMark::None => HUD_TEXT_SUB,
                };
                push_bitmap_text(
                    &mut out,
                    gx0 + 8.0,
                    gy1 - tiny_h - 5.0,
                    tiny_scale * 0.9,
                    &fit_text(&foot, max_g),
                    foot_col,
                );
            }
        } else if cell_h >= tiny_h * 2.0 + 14.0 {
            push_bitmap_text(
                &mut out,
                gx0 + 8.0,
                gy0 + tiny_h + 9.0,
                tiny_scale,
                &fit_text("EMPTY", max_g),
                VENDOR_SOLD_OUT_TEXT,
            );
        }
    }

    // ------------------------------------------------------------------------ Col 2: BACKPACK (Sort + Sub-headers + 7 Rows)
    let bp_focused = view.focus == InventoryPanelFocus::Backpack;
    let bp_border = if bp_focused { INV_GOLD } else { INV_CYAN };
    out.push(Rect::new(bp_x0, main_y0, bp_x1, main_y1, panel_bg));
    push_frame_outline(&mut out, bp_x0, main_y0, bp_x1, main_y1, if bp_focused { 2.0 } else { 1.0 }, bp_border);

    out.push(Rect::new(bp_x0 + 2.0, main_y0 + 2.0, bp_x1 - 2.0, main_y0 + sec_hdr_h, INV_HEADER_BG));
    out.push(Rect::new(bp_x0 + 2.0, main_y0 + sec_hdr_h, bp_x1 - 2.0, main_y0 + sec_hdr_h + 1.0, bp_border));

    let bp_hdr = format!("BACKPACK ({})", view.sort_mode.label());
    let cap_str = format!("{}/{}", view.backpack_used, view.backpack_capacity);
    let cap_w = (cap_str.chars().count() as f32) * body_char_w;
    let max_bp_hdr = (((bp_x1 - bp_x0) - cap_w - 28.0) / body_char_w).floor().max(8.0) as usize;
    push_bitmap_text(
        &mut out,
        bp_x0 + 10.0,
        main_y0 + (sec_hdr_h - body_h) * 0.5,
        body_scale,
        &fit_text(&bp_hdr, max_bp_hdr),
        if bp_focused { INV_GOLD } else { INV_CYAN },
    );
    let cap_col = if view.backpack_used >= view.backpack_capacity {
        INV_ARROW_WORSE
    } else {
        HUD_TEXT_MAIN
    };
    push_bitmap_text(
        &mut out,
        bp_x1 - 10.0 - cap_w,
        main_y0 + (sec_hdr_h - body_h) * 0.5,
        body_scale,
        &cap_str,
        cap_col,
    );

    let bp_pad = 8.0;
    let bp_inner_x0 = bp_x0 + bp_pad;
    let bp_inner_x1 = bp_x1 - bp_pad;
    let bp_inner_w = (bp_inner_x1 - bp_inner_x0).max(60.0);
    let mut bp_y = main_y0 + sec_hdr_h + 7.0;
    let bp_limit_y = main_y1 - bp_pad;

    if view.backpack_rows.is_empty() {
        push_bitmap_text(
            &mut out,
            bp_inner_x0 + 8.0,
            bp_y + 12.0,
            body_scale,
            "NO ITEMS IN THIS VIEW",
            HUD_TEXT_SUB,
        );
    } else {
        let scroll = view.backpack_scroll.min(view.backpack_rows.len().saturating_sub(1));
        let end = (scroll + BACKPACK_VISIBLE_ROWS).min(view.backpack_rows.len());
        let has_above = scroll > 0;
        let has_below = end < view.backpack_rows.len();

        let scroll_bar_h = tiny_h + 4.0;
        if has_above {
            push_bitmap_text(&mut out, bp_inner_x0 + 6.0, bp_y, tiny_scale * 0.9, "^ MORE ABOVE", INV_CYAN);
            bp_y += scroll_bar_h;
        }
        let rows_bottom = if has_below {
            bp_limit_y - scroll_bar_h
        } else {
            bp_limit_y
        };

        // Count sub-headers in the visible slice so row height fits cleanly inside the panel.
        let mut header_count = 0usize;
        let mut prev_hdr: Option<&str> = None;
        for row in &view.backpack_rows[scroll..end] {
            let h_opt = row.category_header.as_deref();
            if h_opt.is_some() && h_opt != prev_hdr {
                header_count += 1;
            }
            prev_hdr = h_opt;
        }
        let vis_count = (end - scroll).max(1);
        let sub_hdr_h = tiny_h + 7.0;
        let row_gap = 4.0;
        let avail_for_rows = (rows_bottom - bp_y - (header_count as f32) * (sub_hdr_h + 2.0)).max(24.0);
        let row_h = ((avail_for_rows - row_gap * (vis_count.saturating_sub(1) as f32)) / (vis_count as f32))
            .clamp(24.0, 56.0);

        let mut last_hdr: Option<&str> = None;
        for (offset, row) in view.backpack_rows[scroll..end].iter().enumerate() {
            let abs_idx = scroll + offset;
            if let Some(hdr) = row.category_header.as_deref()
                && Some(hdr) != last_hdr
                && bp_y + sub_hdr_h <= rows_bottom
            {
                out.push(Rect::new(bp_inner_x0, bp_y, bp_inner_x1, bp_y + sub_hdr_h, INV_SUBHEADER_BG));
                let max_h = ((bp_inner_w - 10.0) / tiny_char_w).floor().max(6.0) as usize;
                push_bitmap_text(
                    &mut out,
                    bp_inner_x0 + 6.0,
                    bp_y + 3.0,
                    tiny_scale * 0.9,
                    &fit_text(hdr, max_h),
                    INV_CYAN,
                );
                bp_y += sub_hdr_h + 2.0;
            }
            last_hdr = row.category_header.as_deref();
            if bp_y + 18.0 > rows_bottom {
                break;
            }
            let ry0 = bp_y;
            let ry1 = (bp_y + row_h).min(rows_bottom);
            let actual_h = ry1 - ry0;
            let is_selected = bp_focused && view.backpack_cursor == abs_idx;
            let stripe_col = srgb_from_linear_rgb(row.rarity_color);

            out.push(Rect::new(bp_inner_x0, ry0, bp_inner_x1, ry1, if is_selected { INV_ROW_SELECTED } else { INV_ROW_BG }));
            out.push(Rect::new(bp_inner_x0, ry0, bp_inner_x0 + 5.0, ry1, stripe_col));
            if is_selected {
                push_frame_outline(&mut out, bp_inner_x0, ry0, bp_inner_x1, ry1, 1.5, INV_GOLD);
            }

            let price_str = format!("${}", row.monetary_value.max(0));
            let price_w = (price_str.chars().count() as f32) * tiny_char_w;
            let badge_w = push_mark_badge(&mut out, bp_inner_x1 - 6.0, ry0 + 4.0, tiny_scale * 0.85, row.mark);
            let right_reserved = badge_w.max(price_w + 8.0);
            let tx = bp_inner_x0 + 10.0;
            let title_avail = (bp_inner_x1 - 8.0 - right_reserved - tx).max(24.0);
            let max_t = (title_avail / tiny_char_w).floor().max(5.0) as usize;
            let prefix = if is_selected { "> " } else { "" };
            let title_raw = format!("{prefix}{}", row.title);
            let title_col = if is_selected { HUD_TEXT_MAIN } else { stripe_col };

            let two_lines = actual_h >= tiny_h * 2.0 + 11.0;
            let line1_y = if two_lines {
                ry0 + 5.0
            } else {
                ry0 + (actual_h - tiny_h) * 0.5
            };
            push_bitmap_text(&mut out, tx, line1_y, tiny_scale, &fit_text(&title_raw, max_t), title_col);
            if two_lines {
                let sub = format!("{} {} LV{}", row.manufacturer, row.item_type_label, row.level);
                let max_s = ((bp_inner_x1 - 12.0 - price_w - tx) / tiny_char_w).floor().max(5.0) as usize;
                push_bitmap_text(
                    &mut out,
                    tx,
                    line1_y + tiny_h + 4.0,
                    tiny_scale * 0.9,
                    &fit_text(&sub, max_s),
                    HUD_TEXT_SUB,
                );
                push_bitmap_text(
                    &mut out,
                    bp_inner_x1 - 6.0 - price_w,
                    line1_y + tiny_h + 4.0,
                    tiny_scale * 0.9,
                    &price_str,
                    INV_GOLD,
                );
            } else if badge_w == 0.0 {
                push_bitmap_text(
                    &mut out,
                    bp_inner_x1 - 6.0 - price_w,
                    line1_y,
                    tiny_scale * 0.9,
                    &price_str,
                    INV_GOLD,
                );
            }
            bp_y = ry1 + row_gap;
        }

        if has_below {
            push_bitmap_text(
                &mut out,
                bp_inner_x0 + 6.0,
                bp_limit_y - tiny_h - 1.0,
                tiny_scale * 0.9,
                "v MORE BELOW",
                INV_CYAN,
            );
        }
    }

    // ------------------------------------------------------------------------ Col 3 (+ Col 4): Item Card & Compare Card
    if let Some(sel) = view.selected_card.as_ref() {
        push_inventory_item_card(
            &mut out,
            card1_x0,
            main_y0,
            card1_x1,
            main_y1,
            sel,
            false,
            view.player_level,
            title_scale,
            body_scale,
            tiny_scale,
        );
    } else {
        out.push(Rect::new(card1_x0, main_y0, card1_x1, main_y1, INV_CARD_BG));
        push_frame_outline(&mut out, card1_x0, main_y0, card1_x1, main_y1, 1.0, INV_DIM_BORDER);
        push_bitmap_text(
            &mut out,
            card1_x0 + 16.0,
            main_y0 + 24.0,
            body_scale,
            "EMPTY SLOT",
            HUD_TEXT_SUB,
        );
    }

    if let (Some((c2x0, c2x1)), Some(cmp)) = (card2_rect, view.compare_card.as_ref()) {
        push_inventory_item_card(
            &mut out,
            c2x0,
            main_y0,
            c2x1,
            main_y1,
            cmp,
            true,
            view.player_level,
            title_scale,
            body_scale,
            tiny_scale,
        );
    }

    // ------------------------------------------------------------------------ Ammo Pools + Wallet Strip
    out.push(Rect::new(margin_x, ammo_y0, w - margin_x, ammo_y1, panel_bg));
    push_frame_outline(&mut out, margin_x, ammo_y0, w - margin_x, ammo_y1, 1.0, INV_CYAN);

    let wallet_w = (usable_w * 0.23).clamp(160.0, 260.0);
    let ammo_area_x1 = w - margin_x - wallet_w - 8.0;
    let pool_count = view.ammo_pools.len().max(1);
    let pool_w = ((ammo_area_x1 - (margin_x + 8.0)) / (pool_count as f32)).max(36.0);
    for (idx, pool) in view.ammo_pools.iter().enumerate() {
        let px0 = margin_x + 8.0 + (idx as f32) * pool_w;
        let px1 = (px0 + pool_w - 4.0).min(ammo_area_x1);
        let py0 = ammo_y0 + 4.0;
        let py1 = ammo_y1 - 4.0;
        let bg = if pool.active { INV_ROW_SELECTED } else { INV_ROW_BG };
        out.push(Rect::new(px0, py0, px1, py1, bg));
        if pool.active {
            push_frame_outline(&mut out, px0, py0, px1, py1, 1.0, INV_GOLD);
        }
        let short_lbl = match pool.key.as_str() {
            "pistol" => "PISTOL",
            "smg" => "SMG",
            "ar" => "AR",
            "shotgun" => "SHOTGUN",
            "sniper" => "SNIPER",
            "launcher" => "ROCKET",
            "grenade" => "GRENADE",
            _ => pool.label.as_str(),
        };
        let max_p = ((px1 - px0 - 6.0) / (tiny_char_w * 0.9)).floor().max(3.0) as usize;
        push_bitmap_text(
            &mut out,
            px0 + 4.0,
            py0 + 3.0,
            tiny_scale * 0.85,
            &fit_text(short_lbl, max_p),
            if pool.active { INV_GOLD } else { INV_CYAN },
        );
        let ratio = format!("{}/{}", pool.current, pool.max);
        let val_col = if pool.current <= 0 {
            INV_ARROW_WORSE
        } else {
            HUD_TEXT_MAIN
        };
        push_bitmap_text(
            &mut out,
            px0 + 4.0,
            py0 + tiny_h + 7.0,
            tiny_scale * 0.9,
            &fit_text(&ratio, max_p),
            val_col,
        );
    }

    // Wallet divider + Credits ($) + Eridium (E).
    let wx0 = ammo_area_x1 + 6.0;
    out.push(Rect::new(wx0, ammo_y0 + 4.0, wx0 + 1.0, ammo_y1 - 4.0, INV_DIM_BORDER));
    let money_str = format!("${}", view.money);
    let erid_str = format!("ERIDIUM {}", view.eridium);
    push_bitmap_text(&mut out, wx0 + 10.0, ammo_y0 + 6.0, body_scale, &money_str, INV_GOLD);
    push_bitmap_text(
        &mut out,
        wx0 + 10.0,
        ammo_y0 + body_h + 11.0,
        tiny_scale,
        &erid_str,
        INV_ERIDIUM,
    );

    // ------------------------------------------------------------------------ PC Keybind Footer Bar
    out.push(Rect::new(margin_x, keybind_y0, w - margin_x, keybind_y1, INV_HEADER_BG));
    out.push(Rect::new(margin_x, keybind_y0, w - margin_x, keybind_y0 + 1.0, INV_DIM_BORDER));
    let keybinds = if view.pending_swap_label.is_some() {
        "[W/S] PICK SLOT  [ENTER/E] CONFIRM SWAP  [ESC] CANCEL SWAP"
    } else if view.compare_active {
        "[W/S] NAV  [A/D] PANEL  [E/ENTER] EQUIP  [C] HIDE COMPARE  [Q/PGDN] SORT  [G] DROP  [V] FAV  [X] JUNK  [I/TAB/ESC] CLOSE"
    } else {
        "[W/S] NAV  [A/D] PANEL  [E/ENTER] EQUIP  [C] COMPARE  [Q/PGDN] SORT  [G] DROP  [V] FAV  [X] JUNK  [I/TAB/ESC] CLOSE"
    };
    let max_kb = ((usable_w - 20.0) / (tiny_char_w * 0.95)).floor().max(20.0) as usize;
    push_bitmap_text(
        &mut out,
        margin_x + 10.0,
        keybind_y0 + (keybind_h - tiny_h * 0.95) * 0.5,
        tiny_scale * 0.95,
        &fit_text(keybinds, max_kb),
        HUD_TEXT_SUB,
    );

    out
}

/// First-person play HUD rectangles gated by `show_fallback_hud` (lane U4):
/// returns an empty `Vec` when Borderlands 2's real Scaleform `UI_HUD.HUD` is active (`show_fallback_hud = false`),
/// suppressing the homemade 5x7 bitmap panel box, fallback status bars, and duplicate 2D crosshair.
#[allow(clippy::too_many_arguments)]
pub fn rects_first_person_gated(
    width: u32,
    height: u32,
    shot: Option<&ShotView>,
    hud: Option<&HudSnapshot>,
    loadout_hud: Option<&LoadoutHudView>,
    has_3d_viewmodel: bool,
    include_status_bars: bool,
    show_fallback_hud: bool,
    view_proj: &Mat4,
) -> Vec<Rect> {
    if !show_fallback_hud {
        return Vec::new();
    }
    rects_first_person(
        width,
        height,
        shot,
        hud,
        loadout_hud,
        has_3d_viewmodel,
        include_status_bars,
        view_proj,
    )
}

/// First-person play HUD rectangles (lane G4; **UNVERIFIED** host HUD):
/// - Subtle center crosshair (and impact marker when recent).
/// - Never draws the legacy lane-H4 grey placeholder gun block (`BODY`/`BARREL`), even when
///   unarmed or in headless drawers without 3D viewmodel arms attached.
/// - Includes bottom-left health/shield/FFYL bars from `hud` when `include_status_bars` is true.
/// - Includes a compact bottom-right weapon loadout + ammo + Phaselock indicator panel when `loadout_hud` is present.
pub fn rects_first_person(
    width: u32,
    height: u32,
    shot: Option<&ShotView>,
    hud: Option<&HudSnapshot>,
    loadout_hud: Option<&LoadoutHudView>,
    has_3d_viewmodel: bool,
    include_status_bars: bool,
    view_proj: &Mat4,
) -> Vec<Rect> {
    let _ = has_3d_viewmodel;
    if width == 0 || height == 0 {
        return Vec::new();
    }

    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    // Optional finite, bounded crosshair bloom gap from held weapon recoil/spread (**UNVERIFIED** host fallback layout).
    let bloom_gap = loadout_hud
        .map(|lh| {
            if lh.crosshair_bloom.is_finite() && lh.crosshair_bloom > 0.0 {
                (lh.crosshair_bloom.clamp(0.0, 1.0) * 18.0) * vp_scale
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let inner_gap = 3.0 + bloom_gap;
    let outer_tip = 8.0 + bloom_gap;
    let mut out = Vec::with_capacity(if loadout_hud.is_some() { 256 } else { 16 });
    // Subtle crisp center crosshair (4 ticks, expanding smoothly with finite crosshair bloom).
    out.push(Rect::new(cx - outer_tip, cy - 1.0, cx - inner_gap, cy + 1.0, WHITE));
    out.push(Rect::new(cx + inner_gap, cy - 1.0, cx + outer_tip, cy + 1.0, WHITE));
    out.push(Rect::new(cx - 1.0, cy - outer_tip, cx + 1.0, cy - inner_gap, WHITE));
    out.push(Rect::new(cx - 1.0, cy + inner_gap, cx + 1.0, cy + outer_tip, WHITE));

    if let Some(shot) = shot
        && let Some(p) = shot.impact
        && shot.age_steps < MARKER_STEPS
        && let Some((px, py)) = project_world_to_screen(width, height, view_proj, p)
    {
        let colour = if shot.damage_known { HIT } else { NOT_YET };
        out.push(Rect::new(px - 4.0, py - 4.0, px + 4.0, py + 4.0, colour));
    }

    if include_status_bars
        && let Some(hud) = hud
    {
        let x0 = (w * 0.03).clamp(12.0, 48.0).min(w * 0.25);
        let bar_w = (w * 0.18).clamp(80.0, 240.0).min((w - x0).max(0.0));
        let mut y = h - (h * 0.05).clamp(20.0, 48.0).min(h * 0.5);
        if let (Some(hp), Some(max_hp)) = (hud.health, hud.max_health)
            && hp.is_finite()
            && max_hp.is_finite()
            && max_hp > 0.0
        {
            let frac = (hp / max_hp).clamp(0.0, 1.0);
            out.push(Rect::new(x0, y - 10.0, x0 + bar_w, y, BAR_BG));
            if frac > 0.0 {
                out.push(Rect::new(x0, y - 10.0, x0 + bar_w * frac, y, HEALTH_FILL));
            }
            if is_critical_health_frac(hp, max_hp) {
                push_critical_health_warning_triangle(&mut out, x0 + bar_w, y - 10.0, y, w);
            }
            y -= 14.0;
        }
        if let (Some(sh), Some(max_sh)) = (hud.shield, hud.max_shield)
            && sh.is_finite()
            && max_sh.is_finite()
            && max_sh > 0.0
        {
            let frac = (sh / max_sh).clamp(0.0, 1.0);
            out.push(Rect::new(x0, y - 8.0, x0 + bar_w, y, BAR_BG));
            if frac > 0.0 {
                out.push(Rect::new(x0, y - 8.0, x0 + bar_w * frac, y, SHIELD_FILL));
            }
            y -= 12.0;
        }
        if matches!(hud.down_phase, DownPhase::Downed | DownPhase::BleedingOut | DownPhase::Respawning) {
            out.push(Rect::new(x0, y - 8.0, x0 + bar_w, y, FFYL_FILL));
        }
        if hud.target_prompt.is_some() {
            let py = h * 0.62;
            out.push(Rect::new(cx - 24.0, py - 3.0, cx + 24.0, py + 3.0, PROMPT_FILL));
        }
    }

    if let Some(lh) = loadout_hud {
        let scale = if width >= 1100 { 2.0 } else { 1.5 };
        let line1 = format!(
            "[{}/{}] {} ({} {})",
            lh.slot_index.saturating_add(1),
            lh.slot_count.max(1),
            lh.title,
            lh.manufacturer,
            lh.weapon_type,
        );
        let ammo_str = match (lh.ammo_in_clip, lh.ammo_clip_size) {
            (Some(cur), Some(cap)) if lh.reloading => format!("RELOAD {cur}/{cap}"),
            (Some(cur), Some(cap)) => format!("{cur}/{cap}"),
            _ => "--/--".to_string(),
        };
        let line2_ammo = format!("{ammo_str} | ");
        let line2_pl = format!("F: {}", lh.phaselock_label);
        let chars_w = line1.chars().count().max(line2_ammo.chars().count() + line2_pl.chars().count()) as f32;
        let pad_x = 12.0;
        let pad_y = 9.0;
        let line_h = 7.0 * scale;
        let line_gap = 6.0;
        let panel_w = (chars_w * 6.0 * scale + pad_x * 2.0 + 8.0).min(w * 0.62);
        let panel_h = pad_y * 2.0 + line_h * 2.0 + line_gap;
        let margin = (w * 0.02).clamp(12.0, 28.0);
        let px1 = (w - margin).max(0.0);
        let px0 = (px1 - panel_w).max(margin.min(px1));
        let py1 = (h - margin).max(0.0);
        let py0 = (py1 - panel_h).max(margin.min(py1));

        let rarity_srgb = [
            linear_channel_to_srgb_u8(lh.rarity_color[0]),
            linear_channel_to_srgb_u8(lh.rarity_color[1]),
            linear_channel_to_srgb_u8(lh.rarity_color[2]),
            255,
        ];
        // Panel backdrop, top hairline border, and rarity left accent bar.
        out.push(Rect::new(px0, py0, px1, py1, HUD_PANEL_BG));
        out.push(Rect::new(px0, py0, px1, py0 + 1.0, HUD_BORDER));
        out.push(Rect::new(px0, py0, px0 + 4.0, py1, rarity_srgb));

        let tx = px0 + 4.0 + pad_x * 0.75;
        let ty1 = py0 + pad_y;
        let ty2 = ty1 + line_h + line_gap;
        let inner_chars = ((px1 - tx - pad_x * 0.5).max(0.0) / (6.0 * scale))
            .floor()
            .max(0.0) as usize;
        let fitted_line1 = fit_text(&line1, inner_chars);
        let fitted_line2_ammo = fit_text(&line2_ammo, inner_chars);
        let rem_chars = inner_chars.saturating_sub(fitted_line2_ammo.chars().count());
        let fitted_line2_pl = fit_text(&line2_pl, rem_chars);
        push_bitmap_text(&mut out, tx, ty1, scale, &fitted_line1, HUD_TEXT_MAIN);
        push_bitmap_text(&mut out, tx, ty2, scale, &fitted_line2_ammo, HUD_TEXT_SUB);
        let pl_x = tx + (fitted_line2_ammo.chars().count() as f32) * 6.0 * scale;
        let pl_color = if lh.phaselock_label.contains("ACTIVE") {
            HUD_PHASELOCK_ACTIVE
        } else if lh.phaselock_label.contains("CD") {
            HUD_PHASELOCK_CD
        } else {
            HUD_PHASELOCK_READY
        };
        if !fitted_line2_pl.is_empty() {
            push_bitmap_text(&mut out, pl_x, ty2, scale, &fitted_line2_pl, pl_color);
        }
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// [`rects`] plus placeholder bottom-left health/shield/FFYL/prompt status bars when `hud` is present
/// (host stand-in debug overlay, UNVERIFIED as the game's HUD).
pub fn rects_with_hud(
    width: u32,
    height: u32,
    shot: Option<&ShotView>,
    hud: Option<&HudSnapshot>,
    view_proj: &Mat4,
) -> Vec<Rect> {
    let mut out = rects(width, height, shot, view_proj);
    let Some(hud) = hud else { return out };
    if width == 0 || height == 0 {
        return out;
    }
    out.reserve(6);
    let (w, h) = (width as f32, height as f32);
    let x0 = (w * 0.03).clamp(12.0, 48.0).min(w * 0.25);
    let bar_w = (w * 0.18).clamp(80.0, 240.0).min((w - x0).max(0.0));
    let mut y = h - (h * 0.05).clamp(20.0, 48.0).min(h * 0.5);
    if let (Some(hp), Some(max_hp)) = (hud.health, hud.max_health)
        && hp.is_finite()
        && max_hp.is_finite()
        && max_hp > 0.0
    {
        let frac = (hp / max_hp).clamp(0.0, 1.0);
        out.push(Rect::new(x0, y - 10.0, x0 + bar_w, y, BAR_BG));
        if frac > 0.0 {
            out.push(Rect::new(x0, y - 10.0, x0 + bar_w * frac, y, HEALTH_FILL));
        }
        if is_critical_health_frac(hp, max_hp) {
            push_critical_health_warning_triangle(&mut out, x0 + bar_w, y - 10.0, y, w);
        }
        y -= 14.0;
    }
    if let (Some(sh), Some(max_sh)) = (hud.shield, hud.max_shield)
        && sh.is_finite()
        && max_sh.is_finite()
        && max_sh > 0.0
    {
        let frac = (sh / max_sh).clamp(0.0, 1.0);
        out.push(Rect::new(x0, y - 8.0, x0 + bar_w, y, BAR_BG));
        if frac > 0.0 {
            out.push(Rect::new(x0, y - 8.0, x0 + bar_w * frac, y, SHIELD_FILL));
        }
        y -= 12.0;
    }
    if matches!(hud.down_phase, DownPhase::Downed | DownPhase::BleedingOut | DownPhase::Respawning) {
        out.push(Rect::new(x0, y - 8.0, x0 + bar_w, y, FFYL_FILL));
    }
    if hud.target_prompt.is_some() {
        let cx = w / 2.0;
        let cy = h * 0.62;
        out.push(Rect::new(cx - 24.0, cy - 3.0, cx + 24.0, cy + 3.0, PROMPT_FILL));
    }
    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// The overlay of a `width` x `height` frame (module documentation).
pub fn rects(width: u32, height: u32, shot: Option<&ShotView>, view_proj: &Mat4) -> Vec<Rect> {
    let (w, h) = (width as f32, height as f32);
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut out = Vec::with_capacity(8);
    out.push(Rect::new(cx - 9.0, cy - 1.0, cx - 3.0, cy + 1.0, WHITE));
    out.push(Rect::new(cx + 3.0, cy - 1.0, cx + 9.0, cy + 1.0, WHITE));
    out.push(Rect::new(cx - 1.0, cy - 9.0, cx + 1.0, cy - 3.0, WHITE));
    out.push(Rect::new(cx - 1.0, cy + 3.0, cx + 1.0, cy + 9.0, WHITE));
    // The weapon placeholder: a body at the lower right and a barrel toward the centre.
    out.push(Rect::new(0.62 * w, 0.80 * h, 0.82 * w, h, BODY));
    out.push(Rect::new(0.58 * w, 0.76 * h, 0.66 * w, 0.82 * h, BARREL));
    let Some(shot) = shot else {
        clamp_rects_to_viewport(&mut out, width, height);
        return out;
    };
    if shot.this_frame {
        out.push(Rect::new(0.555 * w, 0.725 * h, 0.595 * w, 0.775 * h, FLASH));
    }
    if let Some(p) = shot.impact
        && shot.age_steps < MARKER_STEPS
        && let Some((px, py)) = project_world_to_screen(width, height, view_proj, p)
    {
        let colour = if shot.damage_known { HIT } else { NOT_YET };
        out.push(Rect::new(px - 4.0, py - 4.0, px + 4.0, py + 4.0, colour));
    }
    clamp_rects_to_viewport(&mut out, width, height);
    out
}

/// sRGB byte to linear (the standard curve), for a target that encodes linear colour as sRGB.
fn linear(byte: u8) -> f32 {
    let c = f64::from(byte) / 255.0;
    let l = if c <= 0.04045 { c / 12.92 } else { pow_f64((c + 0.055) / 1.055, 2.4) };
    l as f32
}

/// Paints `rects` into `rgba` (`width` x `height`, rows top first, 4 bytes a pixel), clipped to the image.
pub fn paint(rgba: &mut [u8], width: u32, height: u32, rects: &[Rect]) {
    let (w, h) = (width as usize, height as usize);
    if rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return;
    }
    let clip = |v: f32, n: usize| -> usize { crate::movement::geom::floor_index(f64::from(v), n) };
    for r in rects {
        let (x0, x1) = (clip(r.x0, w), clip(r.x1, w));
        let (y0, y1) = (clip(r.y0, h), clip(r.y1, h));
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                if r.srgb[3] == 255 {
                    rgba[i..i + 4].copy_from_slice(&r.srgb);
                } else {
                    let a = u16::from(r.srgb[3]);
                    let inv = 255u16 - a;
                    for c in 0..3 {
                        let blended = (u16::from(r.srgb[c]) * a + u16::from(rgba[i + c]) * inv + 127) / 255;
                        rgba[i + c] = blended as u8;
                    }
                    rgba[i + 3] = 255;
                }
            }
        }
    }
}

const SHADER: &str = "
struct Out { @builtin(position) position: vec4<f32>, @location(0) colour: vec4<f32> };
@vertex fn vs_main(@location(0) position: vec2<f32>, @location(1) colour: vec4<f32>) -> Out {
    var o: Out;
    o.position = vec4<f32>(position, 0.0, 1.0);
    o.colour = colour;
    return o;
}
@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> { return i.colour; }
";

/// Bytes a vertex: a clip-space position (2 floats) and a colour (4 floats).
const VERTEX: u64 = 24;

/// Packs up to `GPU_MAX_RECTS` overlay rectangles into `bytes` (clearing and reusing its
/// existing allocation) and returns the resulting vertex count (`6` vertices per rect).
fn pack_overlay_rects_into(
    bytes: &mut Vec<u8>,
    size: (u32, u32),
    rects: &[Rect],
    srgb_target: bool,
) -> u32 {
    bytes.clear();
    if size.0 == 0 || size.1 == 0 || rects.is_empty() {
        return 0;
    }
    let (w, h) = (size.0 as f32, size.1 as f32);
    let count_rects = rects.len().min(GPU_MAX_RECTS);
    let needed = count_rects * 6 * VERTEX as usize;
    if bytes.capacity() < needed {
        bytes.reserve(needed - bytes.len());
    }
    for r in rects.iter().take(GPU_MAX_RECTS) {
        if !(r.x0.is_finite()
            && r.y0.is_finite()
            && r.x1.is_finite()
            && r.y1.is_finite()
            && r.x1 > r.x0
            && r.y1 > r.y0)
        {
            continue;
        }
        let colour = [
            if srgb_target { linear(r.srgb[0]) } else { f32::from(r.srgb[0]) / 255.0 },
            if srgb_target { linear(r.srgb[1]) } else { f32::from(r.srgb[1]) / 255.0 },
            if srgb_target { linear(r.srgb[2]) } else { f32::from(r.srgb[2]) / 255.0 },
            f32::from(r.srgb[3]) / 255.0,
        ];
        let (x0, x1) = (r.x0 / w * 2.0 - 1.0, r.x1 / w * 2.0 - 1.0);
        let (y0, y1) = (1.0 - r.y0 / h * 2.0, 1.0 - r.y1 / h * 2.0);
        if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite()) {
            continue;
        }
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
            for v in [x, y, colour[0], colour[1], colour[2], colour[3]] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    (bytes.len() as u64 / VERTEX) as u32
}

/// The overlay's pipeline, vertex buffer, and persistent CPU staging buffer.
pub struct Overlay {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    srgb_target: bool,
    staging_bytes: std::sync::Mutex<Vec<u8>>,
}

impl Overlay {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Overlay {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("overlay shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay vertices"),
            size: (GPU_MAX_RECTS as u64) * 6 * VERTEX,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Overlay {
            pipeline,
            vertices,
            srgb_target: format.is_srgb(),
            staging_bytes: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Draws `rects` over `target` (`size` pixels), keeping what is there, while reusing the
    /// persistent `staging_bytes` buffer across frames to avoid per-frame heap allocation.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        rects: &[Rect],
    ) {
        if size.0 == 0 || size.1 == 0 || rects.is_empty() {
            return;
        }
        let mut bytes = self
            .staging_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = pack_overlay_rects_into(&mut bytes, size, rects, self.srgb_target);
        if count == 0 {
            return;
        }
        queue.write_buffer(&self.vertices, 0, &bytes);
        drop(bytes);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..count, 0..1);
    }
}

/// Blip category rendered on the top-right rotating radar minimap
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MinimapBlipKind {
    Enemy,
    FriendlyNpc,
    Vendor,
    FastTravel,
    MissionObjective,
    LootRare,
    LootLegendary,
    TurretOrCompanion,
    /// Catch-A-Ride vehicle station badge (`Ice_P`, `Sanctuary_P`; **UNVERIFIED** icon geometry/palette).
    CatchARide,
    /// Bounty Board mission terminal badge (`SouthernShelf_P`, `Sanctuary_P`; **UNVERIFIED** icon geometry/palette).
    BountyBoard,
    /// Quick-Change customization station badge (`Sanctuary_P`; **UNVERIFIED** icon geometry/palette).
    QuickChange,
    /// Level transition portal chevron (first-hour maps; **UNVERIFIED** icon geometry/palette).
    LevelTransition,
    /// Mission turn-in gold diamond with `?` glyph (**UNVERIFIED** icon geometry/palette).
    MissionTurnIn,
    /// Mission available yellow badge with `!` glyph (**UNVERIFIED** icon geometry/palette).
    MissionAvailable,
}

/// World-space entity blip projected onto the rotating top-right minimap
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, PartialEq)]
pub struct MinimapBlip {
    pub world_pos: [f32; 3],
    pub kind: MinimapBlipKind,
    pub host_label: Option<String>,
}

/// Top-right live rotating Borderlands-style minimap state
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS & UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
///
/// `area_label` is preserved for API compatibility; [`rects_minimap`] renders a clean BL2 ECHO radar frame
/// without a raw package-stem footer banner underneath.
#[derive(Debug, Clone, PartialEq)]
pub struct MinimapOverlayState {
    pub visible: bool,
    pub player_pos: [f32; 3],
    pub player_yaw_rad: f32,
    pub radar_range_uu: f32,
    pub area_label: String,
    pub blips: Vec<MinimapBlip>,
}

/// Hitmarker visual category differentiating normal hits, crits, shield hits, and deflected blocks
/// (Wave 13 #3; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host stand-in presentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HitmarkerKind {
    #[default]
    Normal,
    Crit,
    Shield,
    Blocked,
}

/// Reticle hitmarker confirmation state around screen center
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
///
/// Fields are intentionally kept unchanged for 100% struct-literal backwards compatibility; use
/// [`rects_hitmarker_with_kind`] or [`OverlayRenderer::push_hitmarker_with_kind`] to render
/// [`HitmarkerKind::Shield`] or [`HitmarkerKind::Blocked`] styling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitmarkerOverlayState {
    pub alpha: f32,
    pub is_crit: bool,
    pub is_kill: bool,
    pub element_rgb: Option<[f32; 3]>,
}

impl HitmarkerOverlayState {
    /// Resolves the backwards-compatible [`HitmarkerKind`] implied by `self.is_crit`.
    pub const fn default_kind(&self) -> HitmarkerKind {
        if self.is_crit {
            HitmarkerKind::Crit
        } else {
            HitmarkerKind::Normal
        }
    }
}

/// Directional incoming-damage warning chevron placed around the screen-center reticle ring
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
///
/// `relative_yaw_rad` convention: `0` = ahead/top, `PI` = behind/bottom, `+PI/2` = right, `-PI/2` = left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectionalDamageArc {
    pub relative_yaw_rad: f32,
    pub alpha: f32,
    pub is_shield_hit: bool,
}

/// Floating `+XP` kill popup entry near the bottom-center XP bar
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XpPopupEntry {
    pub xp_amount: u32,
    pub age_s: f32,
    pub max_age_s: f32,
}

/// Celebratory golden-orange `"LEVEL UP!"` banner state across upper-center screen
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelUpBannerState {
    pub new_level: u8,
    pub alpha: f32,
    pub skill_point_awarded: bool,
}

/// Combined XP popup list and optional level-up banner overlay state
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XpBannerOverlayState {
    pub popups: Vec<XpPopupEntry>,
    pub level_up: Option<LevelUpBannerState>,
}

/// Manufacturer-styled scoped optic reticle theme
/// (lane WE2-BL2-SCOPED-OPTIC-RETICLE-OVERLAY; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScopeReticleStyle {
    #[default]
    StandardCrosshair,
    MaliwanElemental,
    HyperionTech,
    JakobsClassic,
    DahlTactical,
    VladofSniper,
    TorgueHeavy,
}

impl ScopeReticleStyle {
    /// Maps a weapon manufacturer name (case-insensitive) to a host stand-in scoped reticle style,
    /// falling back to [`ScopeReticleStyle::StandardCrosshair`].
    pub fn from_manufacturer(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        if lower.contains("maliwan") {
            Self::MaliwanElemental
        } else if lower.contains("hyperion") {
            Self::HyperionTech
        } else if lower.contains("jakobs") {
            Self::JakobsClassic
        } else if lower.contains("dahl") {
            Self::DahlTactical
        } else if lower.contains("vladof") {
            Self::VladofSniper
        } else if lower.contains("torgue") {
            Self::TorgueHeavy
        } else {
            Self::StandardCrosshair
        }
    }
}

/// Full-screen Borderlands-style scoped optic overlay state
/// (lane WE2-BL2-SCOPED-OPTIC-RETICLE-OVERLAY; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeOverlayState {
    pub alpha: f32,
    pub zoom_magnification: f32,
    pub style: ScopeReticleStyle,
    pub element_rgb: Option<[f32; 3]>,
    pub ammo_ratio: f32,
}

impl Default for ScopeOverlayState {
    fn default() -> Self {
        Self {
            alpha: 0.0,
            zoom_magnification: 1.0,
            style: ScopeReticleStyle::StandardCrosshair,
            element_rgb: None,
            ammo_ratio: 1.0,
        }
    }
}

/// Screen-projected 3D world-space mission waypoint descriptor
/// (lane L6-4; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host HUD stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldWaypointOverlayView {
    pub screen_x: f32,
    pub screen_y: f32,
    pub distance_m: f32,
    pub on_screen: bool,
    pub label: Option<String>,
    pub is_optional: bool,
}

/// Kind of floating 3D world-space mission marker
/// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorldMissionMarkerKind {
    /// Available mission giver (`!`), bright Borderlands yellow.
    AvailableGiver,
    /// Ready-to-turn-in mission (`?`), bright gold.
    ReadyTurnIn,
    /// Active primary mission objective diamond (cyan/gold).
    ActiveObjective,
    /// Optional mission objective diamond (soft cyan).
    OptionalObjective,
}

impl WorldMissionMarkerKind {
    /// Stable token serialized to Scaleform (`_root.__ow_mission_markers`).
    pub const fn as_token(self) -> &'static str {
        match self {
            Self::AvailableGiver => "available_giver",
            Self::ReadyTurnIn => "ready_turn_in",
            Self::ActiveObjective => "active_objective",
            Self::OptionalObjective => "optional_objective",
        }
    }

    /// Short iconic glyph token (`"!"`, `"?"`, or `"<>"`).
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::AvailableGiver => "!",
            Self::ReadyTurnIn => "?",
            Self::ActiveObjective | Self::OptionalObjective => "<>",
        }
    }
}

/// Input descriptor for a floating 3D world-space mission marker
/// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldMissionMarker {
    pub world_pos: [f32; 3],
    pub kind: WorldMissionMarkerKind,
    pub distance_uu: f32,
    pub label: Option<String>,
    pub bob_phase_sec: f32,
}

impl WorldMissionMarker {
    pub fn new(
        world_pos: [f32; 3],
        kind: WorldMissionMarkerKind,
        distance_uu: f32,
        label: Option<String>,
        bob_phase_sec: f32,
    ) -> Self {
        Self {
            world_pos,
            kind,
            distance_uu,
            label,
            bob_phase_sec,
        }
    }
}

/// Projected, viewport-clamped 3D world-space mission marker produced by the shared projection
/// helper so both the fallback 2D overlay and the Scaleform HUD bridge read one source of truth
/// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedWorldMissionMarker {
    pub kind: WorldMissionMarkerKind,
    pub screen_x: f32,
    pub screen_y: f32,
    pub distance_uu: f32,
    pub distance_m: f32,
    pub on_screen: bool,
    pub behind_camera: bool,
    pub clamped_to_edge: bool,
    /// Unit vector pointing from viewport center toward the target when edge-clamped.
    pub edge_dir: Option<[f32; 2]>,
    pub scale: f32,
    pub alpha: f32,
    pub bob_offset_px: f32,
    pub label: Option<String>,
}

/// Bounded snapshot bundle bridging projected 3D world-space mission markers into Scaleform HUD
/// (`_root.__ow_mission_markers`) (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium);
/// **UNVERIFIED** host HUD stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldMissionMarkerSync {
    pub markers: Vec<ProjectedWorldMissionMarker>,
}

impl WorldMissionMarkerSync {
    /// Returns a compact, bounded semicolon-delimited snapshot string safe for AS2/Ruffle variables.
    pub fn to_serialized_string(&self) -> String {
        let mut out = String::new();
        for (idx, m) in self.markers.iter().take(MAX_WORLD_MISSION_MARKERS).enumerate() {
            if idx > 0 {
                out.push(';');
            }
            out.push_str(m.kind.as_token());
            out.push(',');
            out.push_str(&fmt_f(f64::from(m.screen_x), 1));
            out.push(',');
            out.push_str(&fmt_f(f64::from(m.screen_y), 1));
            out.push(',');
            out.push_str(&fmt_f(f64::from(m.distance_m), 1));
            out.push(',');
            out.push(if m.on_screen { '1' } else { '0' });
            out.push(',');
            out.push(if m.behind_camera { '1' } else { '0' });
            out.push(',');
            out.push(if m.clamped_to_edge { '1' } else { '0' });
            out.push(',');
            out.push_str(&fmt_f(f64::from(m.scale), 2));
            out.push(',');
            out.push_str(&fmt_f(f64::from(m.alpha), 2));
            out.push(',');
            if let Some(ref lbl) = m.label {
                for ch in lbl.chars().take(WORLD_MISSION_MARKER_LABEL_MAX_CHARS) {
                    if ch == ';' || ch == ',' || ch.is_control() {
                        out.push(' ');
                    } else {
                        out.push(ch);
                    }
                }
            }
        }
        out
    }
}

/// CPU-side overlay rectangle batch builder (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
///
/// Collects [`Rect`] quads via `push_*` helpers so callers can feed [`Overlay::encode`] or [`paint`]
/// without requiring a GPU device for layout or unit tests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayRenderer {
    rects: Vec<Rect>,
}

/// Alias for [`OverlayRenderer`] for HUD overlay draw-list callers (lane L6-4).
pub type OverlayDrawList = OverlayRenderer;

impl OverlayRenderer {
    pub fn new() -> Self {
        Self { rects: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            rects: Vec::with_capacity(capacity),
        }
    }

    pub fn from_rects(rects: Vec<Rect>) -> Self {
        Self { rects }
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn into_rects(self) -> Vec<Rect> {
        self.rects
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn len(&self) -> usize {
        self.rects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn push_rect(&mut self, rect: Rect) {
        self.rects.push(rect);
    }

    pub fn extend(&mut self, rects: impl IntoIterator<Item = Rect>) {
        self.rects.extend(rects);
    }

    /// Appends the top-right live rotating Borderlands-style minimap quads
    /// (**UNVERIFIED** host stand-in presentation).
    pub fn push_minimap(&mut self, viewport: (u32, u32), state: &MinimapOverlayState) {
        push_minimap_into(&mut self.rects, viewport.0, viewport.1, state);
    }

    /// Appends crisp diagonal reticle hitmarker quads around screen center
    /// (**UNVERIFIED** host stand-in presentation).
    pub fn push_hitmarker(&mut self, viewport: (u32, u32), state: &HitmarkerOverlayState) {
        push_hitmarker_into(&mut self.rects, viewport.0, viewport.1, state);
    }

    /// Appends differentiated reticle hitmarker quads for an explicit [`HitmarkerKind`]
    /// (Wave 13 #3; **UNVERIFIED** host stand-in presentation).
    pub fn push_hitmarker_with_kind(
        &mut self,
        viewport: (u32, u32),
        state: &HitmarkerOverlayState,
        kind: HitmarkerKind,
    ) {
        push_hitmarker_with_kind_into(&mut self.rects, viewport.0, viewport.1, state, kind);
    }

    /// Appends directional incoming-damage warning chevrons around the reticle ring
    /// (**UNVERIFIED** host stand-in presentation).
    pub fn push_directional_damage(&mut self, viewport: (u32, u32), arcs: &[DirectionalDamageArc]) {
        push_directional_damage_into(&mut self.rects, viewport.0, viewport.1, arcs);
    }

    /// Appends animated perimeter-only elemental affliction (`Fire`/`Shock`/`Corrosive`/`Slag`)
    /// and Maya Phaselock Siren radial edge-pulse rectangles while keeping the centered 55%×55%
    /// crosshair keepout zone completely clear (Wave 9B #5; **UNVERIFIED** procedural host
    /// aesthetics).
    pub fn push_elemental_screen_fx(
        &mut self,
        viewport: (u32, u32),
        state: &ElementalScreenFxState,
    ) {
        push_elemental_screen_fx_into(&mut self.rects, viewport.0, viewport.1, state);
    }

    /// Appends floating `+XP` kill popups near the bottom-center XP bar and an optional golden-orange
    /// `"LEVEL UP!"` banner across upper-center screen (**UNVERIFIED** host stand-in presentation).
    pub fn push_xp_and_level_up(
        &mut self,
        viewport: (u32, u32),
        popups: &[XpPopupEntry],
        level_up: Option<&LevelUpBannerState>,
    ) {
        push_xp_and_level_up_above_into(&mut self.rects, viewport.0, viewport.1, popups, level_up, None);
    }

    /// Variant of [`Self::push_xp_and_level_up`] that keeps floating `+XP` popups cleanly above
    /// an active bottom-center subtitle strip (`subtitle_top_y`) so `+50 XP` never overlaps
    /// live dialogue text (**UNVERIFIED** host layout).
    pub fn push_xp_and_level_up_above(
        &mut self,
        viewport: (u32, u32),
        popups: &[XpPopupEntry],
        level_up: Option<&LevelUpBannerState>,
        subtitle_top_y: Option<f32>,
    ) {
        push_xp_and_level_up_above_into(
            &mut self.rects,
            viewport.0,
            viewport.1,
            popups,
            level_up,
            subtitle_top_y,
        );
    }

    /// Appends a Borderlands-style full-screen scoped optic reticle overlay
    /// (**UNVERIFIED** host stand-in presentation).
    pub fn push_scope_overlay(&mut self, viewport: (u32, u32), state: &ScopeOverlayState) {
        push_scope_overlay_into(&mut self.rects, viewport.0, viewport.1, state);
    }

    /// Appends a Borderlands-style freeze-frame graphic-novel boss intro splash card
    /// (lane STORY-D2; **UNVERIFIED** host stand-in presentation).
    pub fn push_boss_intro_card(&mut self, viewport: (u32, u32), view: &BossIntroCardView) {
        push_boss_intro_card_into(&mut self.rects, viewport.0, viewport.1, view);
    }

    /// Appends a BL2-styled 3D world-space mission waypoint diamond reticle (or edge-clamped
    /// directional chevron when off-screen) with distance readout beneath it
    /// (lane L6-4; **UNVERIFIED** host HUD stand-in).
    pub fn push_world_waypoint_diamond(&mut self, vp: [f32; 2], wp: &WorldWaypointOverlayView) {
        push_world_waypoint_diamond_into(&mut self.rects, vp, wp);
    }

    /// Appends floating 3D world-space mission markers (`!` givers, `?` turn-ins, and objective
    /// diamonds) with distance fade/scaling, subtle vertical bob, and edge clamping
    /// (Wave 14 #5; **UNVERIFIED** host HUD stand-in).
    pub fn push_world_mission_markers(
        &mut self,
        viewport: (u32, u32),
        view_proj: &Mat4,
        markers: &[WorldMissionMarker],
    ) {
        push_world_mission_markers_into(&mut self.rects, viewport.0, viewport.1, view_proj, markers);
    }

    /// Appends 1–2 dedicated top-center boss health/shield/status bars (supporting dual Boom & Bewm
    /// encounters) with skull danger badges, delayed yellow-white damage-drain trails, and active
    /// elemental affliction chips (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_boss_health_bars(
        &mut self,
        viewport: (u32, u32),
        player_level: u32,
        bosses: &[BossHealthBarView],
    ) {
        push_boss_health_bars_into(&mut self.rects, viewport.0, viewport.1, player_level, bosses);
    }

    /// Appends the active kill-skill and action-skill buff icon strip above the XP bar, capped at
    /// [`MAX_HUD_BUFF_ICONS`] (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_skill_buff_strip(&mut self, viewport: (u32, u32), buffs: &[HudBuffIconEntry]) {
        push_skill_buff_strip_into(&mut self.rects, viewport.0, viewport.1, buffs);
    }

    /// Appends the smooth XP bar gain delta pulse (with golden threshold flash on level-up) along
    /// the bottom-center XP bar track (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_xp_bar_gain_pulse(&mut self, viewport: (u32, u32), pulse: &XpBarGainPulse) {
        push_xp_bar_gain_pulse_into(&mut self.rects, viewport.0, viewport.1, pulse);
    }

    /// Appends active incoming-damage arcs from a
    /// [`crate::hud_movie::combat_feedback::DirectionalDamageArcState`] bounded ring
    /// (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_directional_damage_state(
        &mut self,
        viewport: (u32, u32),
        state: &crate::hud_movie::combat_feedback::DirectionalDamageArcState,
    ) {
        let arcs = state.to_overlay_arcs();
        push_directional_damage_into(&mut self.rects, viewport.0, viewport.1, &arcs);
    }

    /// Appends reticle low-ammo / reload flash, shield-break / recharging pulse, and low-HP
    /// heartbeat edge vignette alerts (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_vitals_alerts(
        &mut self,
        viewport: (u32, u32),
        state: &crate::hud_movie::HudVitalsAlertState,
    ) {
        push_vitals_alerts_into(&mut self.rects, viewport.0, viewport.1, state);
    }

    /// Appends the single active celebratory banner from a [`crate::hud_movie::MilestoneBannerQueue`]
    /// so simultaneous milestones never overlap (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
    pub fn push_milestone_banner(
        &mut self,
        viewport: (u32, u32),
        queue: &crate::hud_movie::MilestoneBannerQueue,
    ) {
        push_milestone_banner_into(&mut self.rects, viewport.0, viewport.1, queue);
    }
}

fn push_radar_circle_ring(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    segments: usize,
    color: [u8; 4],
) {
    if radius <= 1.0 || thickness <= 0.0 || segments == 0 {
        return;
    }
    let half_t = (thickness * 0.5).max(0.5);
    for i in 0..segments {
        let ang = (i as f64 / segments as f64) * std::f64::consts::TAU;
        let px = cx + (cos_f64(ang) as f32) * radius;
        let py = cy + (sin_f64(ang) as f32) * radius;
        out.push(Rect::new(px - half_t, py - half_t, px + half_t, py + half_t, color));
    }
}

fn push_radar_dot(out: &mut Vec<Rect>, cx: f32, cy: f32, r: f32, fill: [u8; 4], outline: [u8; 4]) {
    let o = r + 1.0;
    let inner = (r * 0.65).max(1.0);
    // Dark rounded-dot backing.
    out.push(Rect::new(cx - o, cy - inner, cx + o, cy + inner, outline));
    out.push(Rect::new(cx - inner, cy - o, cx + inner, cy + o, outline));
    // Vivid foreground dot.
    out.push(Rect::new(cx - r, cy - inner, cx + r, cy + inner, fill));
    out.push(Rect::new(cx - inner, cy - r, cx + inner, cy + r, fill));
}

fn push_radar_square(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, fill: [u8; 4], outline: [u8; 4]) {
    let o = half + 1.0;
    out.push(Rect::new(cx - o, cy - o, cx + o, cy + o, outline));
    out.push(Rect::new(cx - half, cy - half, cx + half, cy + half, fill));
    let pip = (half * 0.35).max(0.8);
    out.push(Rect::new(cx - pip, cy - pip, cx + pip, cy + pip, HUD_TEXT_MAIN));
}

fn push_radar_diamond(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, fill: [u8; 4], outline: [u8; 4]) {
    let steps = 5usize;
    let row_h = (half * 2.0) / (steps as f32);
    let mid = (steps / 2) as f32;
    for i in 0..steps {
        let dist = ((i as f32) - mid).abs() / (mid + 0.5);
        let hw = (half * (1.0 - dist)).max(1.0);
        let ry0 = cy - half + (i as f32) * row_h;
        let ry1 = ry0 + row_h + 0.25;
        out.push(Rect::new(cx - hw - 1.0, ry0 - 0.5, cx + hw + 1.0, ry1 + 0.5, outline));
        out.push(Rect::new(cx - hw, ry0, cx + hw, ry1, fill));
    }
}

fn push_radar_star(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    half: f32,
    fill: [u8; 4],
    core: [u8; 4],
    outline: [u8; 4],
) {
    let arm = (half * 0.36).max(1.0);
    let diag = (half * 0.62).max(1.4);
    out.push(Rect::new(cx - half - 1.0, cy - arm - 1.0, cx + half + 1.0, cy + arm + 1.0, outline));
    out.push(Rect::new(cx - arm - 1.0, cy - half - 1.0, cx + arm + 1.0, cy + half + 1.0, outline));
    out.push(Rect::new(cx - diag, cy - diag, cx + diag, cy + diag, fill));
    out.push(Rect::new(cx - half, cy - arm, cx + half, cy + arm, fill));
    out.push(Rect::new(cx - arm, cy - half, cx + arm, cy + half, fill));
    let pip = (arm * 0.85).max(0.9);
    out.push(Rect::new(cx - pip, cy - pip, cx + pip, cy + pip, core));
}

fn push_radar_chevron_up(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, fill: [u8; 4], outline: [u8; 4]) {
    let steps = 5usize;
    let total_h = half * 2.0;
    let row_h = total_h / (steps as f32);
    for i in 0..steps {
        let frac = (i as f32 + 0.8) / (steps as f32);
        let hw = (half * frac).max(1.0);
        let ry0 = cy - half + (i as f32) * row_h;
        let ry1 = ry0 + row_h + 0.25;
        // Notched base on the bottom rows gives an iconic directional arrowhead chevron.
        if i + 1 == steps && hw > 2.2 {
            let notch = hw * 0.42;
            out.push(Rect::new(cx - hw - 1.0, ry0 - 0.5, cx - notch + 0.5, ry1 + 0.5, outline));
            out.push(Rect::new(cx + notch - 0.5, ry0 - 0.5, cx + hw + 1.0, ry1 + 0.5, outline));
            out.push(Rect::new(cx - hw, ry0, cx - notch, ry1, fill));
            out.push(Rect::new(cx + notch, ry0, cx + hw, ry1, fill));
        } else {
            out.push(Rect::new(cx - hw - 1.0, ry0 - 0.5, cx + hw + 1.0, ry1 + 0.5, outline));
            out.push(Rect::new(cx - hw, ry0, cx + hw, ry1, fill));
        }
    }
}

fn push_radar_elevation_caret(out: &mut Vec<Rect>, cx: f32, cy: f32, up: bool, scale: f32) {
    let col = if up { MINIMAP_BLIP_ELEV_UP } else { MINIMAP_BLIP_ELEV_DOWN };
    let px = (1.3 * scale).max(1.0);
    if up {
        // Crisp 3-pixel-wide upward `^` caret.
        out.push(Rect::new(cx - px * 0.5, cy - px, cx + px * 0.5, cy, col));
        out.push(Rect::new(cx - px * 1.5, cy, cx - px * 0.5, cy + px, col));
        out.push(Rect::new(cx + px * 0.5, cy, cx + px * 1.5, cy + px, col));
    } else {
        // Crisp 3-pixel-wide downward `v` caret.
        out.push(Rect::new(cx - px * 1.5, cy - px, cx - px * 0.5, cy, col));
        out.push(Rect::new(cx + px * 0.5, cy - px, cx + px * 1.5, cy, col));
        out.push(Rect::new(cx - px * 0.5, cy, cx + px * 0.5, cy + px, col));
    }
}

/// Outward-pointing directional chevron placed along `(dir_x, dir_y)` at the minimap perimeter
/// for clamped off-radar objectives (**UNVERIFIED** host icon geometry).
fn push_radar_edge_arrow(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    dir_x: f32,
    dir_y: f32,
    start_offset: f32,
    size: f32,
    fill: [u8; 4],
    outline: [u8; 4],
) {
    let len = sqrt_f64(f64::from(dir_x) * f64::from(dir_x) + f64::from(dir_y) * f64::from(dir_y));
    if !len.is_finite() || len < 1.0e-4 || !start_offset.is_finite() || !size.is_finite() || size <= 0.0 {
        return;
    }
    let nx = (f64::from(dir_x) / len) as f32;
    let ny = (f64::from(dir_y) / len) as f32;
    let px = -ny;
    let py = nx;

    let half_px = (size * 0.24).clamp(0.75, 1.8);
    let o = half_px + 0.7;
    let tip_d = start_offset + size;
    let mid_d = start_offset + size * 0.50;
    let base_d = start_offset + size * 0.08;
    let mid_w = size * 0.42;
    let base_w = size * 0.80;

    let pts = [
        (tip_d, 0.0),
        (mid_d, -mid_w),
        (mid_d, mid_w),
        (base_d, -base_w),
        (base_d, base_w),
    ];
    for &(along, across) in &pts {
        let qx = cx + nx * along + px * across;
        let qy = cy + ny * along + py * across;
        out.push(Rect::new(qx - o, qy - o, qx + o, qy + o, outline));
    }
    for &(along, across) in &pts {
        let qx = cx + nx * along + px * across;
        let qy = cy + ny * along + py * across;
        out.push(Rect::new(qx - half_px, qy - half_px, qx + half_px, qy + half_px, fill));
    }
}

/// Teal/cyan wheel-car badge for Catch-A-Ride stations (**UNVERIFIED** host icon geometry/palette).
fn push_radar_catch_a_ride(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, outline: [u8; 4]) {
    let o = half + 1.0;
    let body_h = (half * 0.46).max(1.2);
    let cab_w = (half * 0.58).max(1.5);
    let cab_h = (half * 0.44).max(1.1);
    let wheel_r = (half * 0.30).max(0.9);
    // Outline backing for car silhouette.
    out.push(Rect::new(cx - o, cy - body_h * 0.4 - 1.0, cx + o, cy + half * 0.72 + 1.0, outline));
    out.push(Rect::new(cx - cab_w - 1.0, cy - body_h * 0.4 - cab_h - 1.0, cx + cab_w + 1.0, cy, outline));
    // Lower chassis + raised cabin.
    out.push(Rect::new(cx - half, cy - body_h * 0.4, cx + half, cy + body_h * 0.75, MINIMAP_BLIP_CATCH_A_RIDE));
    out.push(Rect::new(cx - cab_w, cy - body_h * 0.4 - cab_h, cx + cab_w, cy - body_h * 0.3, MINIMAP_BLIP_CATCH_A_RIDE));
    // Two wheel hubs at base.
    let wx = half * 0.54;
    let wy = body_h * 0.72;
    out.push(Rect::new(cx - wx - wheel_r, cy + wy - wheel_r, cx - wx + wheel_r, cy + wy + wheel_r, MINIMAP_BLIP_CATCH_A_RIDE_CORE));
    out.push(Rect::new(cx + wx - wheel_r, cy + wy - wheel_r, cx + wx + wheel_r, cy + wy + wheel_r, MINIMAP_BLIP_CATCH_A_RIDE_CORE));
}

/// Amber/gold notice board badge for Bounty Boards (**UNVERIFIED** host icon geometry/palette).
fn push_radar_bounty_board(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, outline: [u8; 4]) {
    let hw = (half * 0.86).max(2.0);
    let hh = half;
    out.push(Rect::new(cx - hw - 1.0, cy - hh - 1.0, cx + hw + 1.0, cy + hh + 1.0, outline));
    out.push(Rect::new(cx - hw, cy - hh, cx + hw, cy + hh, MINIMAP_BLIP_BOUNTY_BOARD));
    // Dark header bar + two pinned notice lines.
    let bar_h = (hh * 0.30).max(0.8);
    out.push(Rect::new(cx - hw * 0.76, cy - hh * 0.76, cx + hw * 0.76, cy - hh * 0.76 + bar_h, MINIMAP_BLIP_BOUNTY_BOARD_CORE));
    let line_h = (hh * 0.22).max(0.7);
    out.push(Rect::new(cx - hw * 0.70, cy + hh * 0.02, cx + hw * 0.70, cy + hh * 0.02 + line_h, MINIMAP_BLIP_BOUNTY_BOARD_CORE));
    out.push(Rect::new(cx - hw * 0.70, cy + hh * 0.40, cx + hw * 0.42, cy + hh * 0.40 + line_h, MINIMAP_BLIP_BOUNTY_BOARD_CORE));
}

/// Magenta/cyan silhouette badge for Quick-Change stations (**UNVERIFIED** host icon geometry/palette).
fn push_radar_quick_change(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, outline: [u8; 4]) {
    let hw = (half * 0.88).max(2.0);
    out.push(Rect::new(cx - hw - 1.0, cy - half - 1.0, cx + hw + 1.0, cy + half + 1.0, outline));
    // Cyan accent rails on left/right edges.
    let rail = (half * 0.24).max(0.8);
    out.push(Rect::new(cx - hw, cy - half, cx - hw + rail, cy + half, MINIMAP_BLIP_QUICK_CHANGE_ACCENT));
    out.push(Rect::new(cx + hw - rail, cy - half, cx + hw, cy + half, MINIMAP_BLIP_QUICK_CHANGE_ACCENT));
    // Inner dark backing.
    out.push(Rect::new(cx - hw + rail, cy - half, cx + hw - rail, cy + half, outline));
    // Magenta head + shoulders silhouette.
    let head_r = (half * 0.28).max(0.9);
    out.push(Rect::new(cx - head_r, cy - half * 0.72, cx + head_r, cy - half * 0.72 + head_r * 2.0, MINIMAP_BLIP_QUICK_CHANGE));
    let torso_w = (half * 0.48).max(1.2);
    out.push(Rect::new(cx - torso_w, cy + half * 0.04, cx + torso_w, cy + half * 0.86, MINIMAP_BLIP_QUICK_CHANGE));
}

/// Amber/orange portal chevron badge for level transitions (**UNVERIFIED** host icon geometry/palette).
fn push_radar_level_transition(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32, outline: [u8; 4]) {
    let pillar = (half * 0.28).max(0.9);
    let o = half + 1.0;
    // Portal doorway backing & amber frame.
    out.push(Rect::new(cx - o, cy - o, cx + o, cy + o, outline));
    out.push(Rect::new(cx - half, cy - half, cx - half + pillar, cy + half, MINIMAP_BLIP_LEVEL_TRANSITION));
    out.push(Rect::new(cx + half - pillar, cy - half, cx + half, cy + half, MINIMAP_BLIP_LEVEL_TRANSITION));
    out.push(Rect::new(cx - half, cy - half, cx + half, cy - half + pillar, MINIMAP_BLIP_LEVEL_TRANSITION));
    // Bright inner upward travel chevron.
    let inner_h = (half * 0.56).max(1.6);
    push_radar_chevron_up(out, cx, cy + half * 0.14, inner_h * 0.75, MINIMAP_BLIP_LOOT_CORE, MINIMAP_BLIP_LEVEL_TRANSITION);
}

/// Dark `?` glyph centered on a gold turn-in diamond (**UNVERIFIED** host icon geometry).
fn push_radar_question_glyph(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32) {
    let t = (half * 0.26).max(0.85);
    // Top bar
    out.push(Rect::new(cx - t * 1.15, cy - t * 2.15, cx + t * 1.15, cy - t * 1.25, MINIMAP_BLIP_GLYPH_DARK));
    // Right curl
    out.push(Rect::new(cx + t * 0.25, cy - t * 1.35, cx + t * 1.15, cy - t * 0.15, MINIMAP_BLIP_GLYPH_DARK));
    // Center stem
    out.push(Rect::new(cx - t * 0.45, cy - t * 0.30, cx + t * 0.45, cy + t * 0.75, MINIMAP_BLIP_GLYPH_DARK));
    // Bottom dot
    out.push(Rect::new(cx - t * 0.48, cy + t * 1.25, cx + t * 0.48, cy + t * 2.15, MINIMAP_BLIP_GLYPH_DARK));
}

/// Dark `!` glyph centered on a yellow available-mission badge (**UNVERIFIED** host icon geometry).
fn push_radar_exclamation_glyph(out: &mut Vec<Rect>, cx: f32, cy: f32, half: f32) {
    let t = (half * 0.28).max(0.85);
    // Upper stem
    out.push(Rect::new(cx - t * 0.50, cy - t * 2.05, cx + t * 0.50, cy + t * 0.55, MINIMAP_BLIP_GLYPH_DARK));
    // Bottom dot
    out.push(Rect::new(cx - t * 0.52, cy + t * 1.10, cx + t * 0.52, cy + t * 2.05, MINIMAP_BLIP_GLYPH_DARK));
}

/// Builds the top-right live rotating Borderlands-style minimap rectangles
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in layout, dimensions, radar scaling, and blip styling).
///
/// World-space convention matches `crate::frame` (UE3 left-handed: `+X` forward/North, `+Y` right, `+Z` up):
/// a blip straight ahead along `player_yaw_rad` maps to the top of the radar, to the player's right maps right,
/// and behind maps to the bottom. Non-finite blips are skipped, non-finite player state returns empty, and
/// `radar_range_uu <= 0` safely omits blip projection without dividing by zero.
pub fn rects_minimap(width: u32, height: u32, state: &MinimapOverlayState) -> Vec<Rect> {
    let mut out = Vec::new();
    push_minimap_into(&mut out, width, height, state);
    out
}

fn push_minimap_into(out: &mut Vec<Rect>, width: u32, height: u32, state: &MinimapOverlayState) {
    if !state.visible
        || width == 0
        || height == 0
        || !state.player_pos.iter().all(|v| v.is_finite())
        || !state.player_yaw_rad.is_finite()
    {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    // Match BL2's top-right radar footprint (~128px at 720p) so it clears `p1.mission` below it (UNVERIFIED).
    let map_size = (128.0 * vp_scale).round().min(w * 0.42).min(h * 0.42).max(40.0);
    let margin_right = (18.0 * vp_scale).round().min(w * 0.08);
    let margin_top = (14.0 * vp_scale).round().min(h * 0.08);

    let x1 = (w - margin_right).clamp(map_size.min(w), w);
    let x0 = (x1 - map_size).max(0.0);
    let y0 = margin_top.min((h - map_size).max(0.0));
    let y1 = (y0 + map_size).min(h);
    let actual_w = (x1 - x0).max(1.0);
    let actual_h = (y1 - y0).max(1.0);
    let cx = x0 + actual_w * 0.5;
    let cy = y0 + actual_h * 0.5;
    let half_map = actual_w.min(actual_h) * 0.5;

    let start_len = out.len();
    out.reserve(256 + state.blips.len().min(MAX_MINIMAP_BLIPS) * 18);

    // 1. Sleek translucent dark-blue ECHO slate interior + subtle radar rings & cardinal ticks.
    out.push(Rect::new(x0, y0, x1, y1, MINIMAP_BG));
    // Subtle inner dark rim inset for clean separation over bright snow or dark interiors.
    let inner_inset = (2.0 * vp_scale).clamp(1.0, 2.5);
    if actual_w > inner_inset * 2.0 + 4.0 && actual_h > inner_inset * 2.0 + 4.0 {
        push_frame_outline(
            out,
            x0 + inner_inset,
            y0 + inner_inset,
            x1 - inner_inset,
            y1 - inner_inset,
            1.0,
            MINIMAP_INNER_SHADE,
        );
    }
    // Subtle inner tactical crosshairs.
    out.push(Rect::new(x0 + 6.0, cy - 0.5, x1 - 6.0, cy + 0.5, MINIMAP_GRID));
    out.push(Rect::new(cx - 0.5, y0 + 6.0, cx + 0.5, y1 - 6.0, MINIMAP_GRID));

    // Subtle range rings (inner 50% ring + outer radar rim ring) & subtle cardinal rim ticks.
    let outer_ring_r = (half_map - 12.0 * vp_scale).max(6.0);
    let inner_ring_r = outer_ring_r * 0.52;
    push_radar_circle_ring(out, cx, cy, inner_ring_r, 1.0 * vp_scale, 36, MINIMAP_GRID);
    push_radar_circle_ring(out, cx, cy, outer_ring_r, 1.2 * vp_scale, 48, MINIMAP_RING);
    let tick_len = (4.0 * vp_scale).clamp(2.0, 5.0);
    let tick_half = (0.75 * vp_scale).clamp(0.5, 1.0);
    out.push(Rect::new(cx - tick_half, y0 + 3.0, cx + tick_half, y0 + 3.0 + tick_len, MINIMAP_RING));
    out.push(Rect::new(cx - tick_half, y1 - 3.0 - tick_len, cx + tick_half, y1 - 3.0, MINIMAP_RING));
    out.push(Rect::new(x0 + 3.0, cy - tick_half, x0 + 3.0 + tick_len, cy + tick_half, MINIMAP_RING));
    out.push(Rect::new(x1 - 3.0 - tick_len, cy - tick_half, x1 - 3.0, cy + tick_half, MINIMAP_RING));

    // Thin crisp cyan-blue BL2 ECHO border + sleek corner brackets.
    let border_t = (1.5 * vp_scale).clamp(1.0, 2.0);
    push_frame_outline(out, x0, y0, x1, y1, border_t, MINIMAP_BORDER);
    let bracket_len = (12.0 * vp_scale).min(actual_w * 0.20);
    let bracket_t = (2.0 * vp_scale).clamp(1.0, 3.0);
    // All 4 sleek luminous ECHO corner brackets.
    out.push(Rect::new(x0, y0, x0 + bracket_len, y0 + bracket_t, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x0, y0, x0 + bracket_t, y0 + bracket_len, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x1 - bracket_len, y0, x1, y0 + bracket_t, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x1 - bracket_t, y0, x1, y0 + bracket_len, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x0, y1 - bracket_t, x0 + bracket_len, y1, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x0, y1 - bracket_len, x0 + bracket_t, y1, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x1 - bracket_len, y1 - bracket_t, x1, y1, MINIMAP_CORNER_ACCENT));
    out.push(Rect::new(x1 - bracket_t, y1 - bracket_len, x1, y1, MINIMAP_CORNER_ACCENT));

    let cos_y = cos_f64(f64::from(state.player_yaw_rad));
    let sin_y = sin_f64(f64::from(state.player_yaw_rad));

    // 2. Rotated `N` north compass indicator (world +X = North).
    // When yaw = 0 (facing +X), north_fwd = 1, north_right = 0 -> top of minimap.
    let compass_r = (half_map - 9.0 * vp_scale).max(6.0);
    let north_fwd = cos_y as f32;
    let north_right = (-sin_y) as f32;
    let n_scale = (1.15 * vp_scale).clamp(0.85, 1.6);
    let n_w = text_width_5x7("N", n_scale);
    let n_h = 7.0 * n_scale;
    let pad_n = (2.5 * vp_scale).max(1.5);
    let n_min_x = x0 + n_w * 0.5 + pad_n + 1.0;
    let n_max_x = x1 - n_w * 0.5 - pad_n - 1.0;
    let n_min_y = y0 + n_h * 0.5 + pad_n + 1.0;
    let n_max_y = y1 - n_h * 0.5 - pad_n - 1.0;
    if n_min_x <= n_max_x && n_min_y <= n_max_y {
        let nx = (cx + north_right * compass_r).clamp(n_min_x, n_max_x);
        let ny = (cy - north_fwd * compass_r).clamp(n_min_y, n_max_y);
        out.push(Rect::new(
            nx - n_w * 0.5 - pad_n,
            ny - n_h * 0.5 - pad_n,
            nx + n_w * 0.5 + pad_n,
            ny + n_h * 0.5 + pad_n,
            MINIMAP_NORTH_BG,
        ));
        push_frame_outline(
            out,
            nx - n_w * 0.5 - pad_n,
            ny - n_h * 0.5 - pad_n,
            nx + n_w * 0.5 + pad_n,
            ny + n_h * 0.5 + pad_n,
            1.0,
            MINIMAP_BORDER,
        );
        push_bitmap_text(out, nx - n_w * 0.5, ny - n_h * 0.5, n_scale, "N", MINIMAP_NORTH_FG);
    }

    // 3. World-space-to-heading-rotated blips clamped smoothly to the circular radar rim.
    if state.radar_range_uu.is_finite() && state.radar_range_uu > 0.0 {
        let inv_range = 1.0 / f64::from(state.radar_range_uu);
        let blip_radius = (half_map - 14.0 * vp_scale).max(4.0);
        let mut rendered = 0usize;

        for blip in &state.blips {
            if rendered >= MAX_MINIMAP_BLIPS || out.len().saturating_sub(start_len) + 32 >= MAX_MINIMAP_RECTS {
                break;
            }
            if !blip.world_pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let dx = f64::from(blip.world_pos[0]) - f64::from(state.player_pos[0]);
            let dy = f64::from(blip.world_pos[1]) - f64::from(state.player_pos[1]);
            let dz = blip.world_pos[2] - state.player_pos[2];

            // Rotate into player's heading frame: forward = up (-screen_y), right = right (+screen_x).
            let local_fwd = dx * cos_y + dy * sin_y;
            let local_right = -dx * sin_y + dy * cos_y;
            let mut u = local_right * inv_range;
            let mut v = local_fwd * inv_range;
            if !u.is_finite() || !v.is_finite() {
                continue;
            }
            let dist = sqrt_f64(u * u + v * v);
            if !dist.is_finite() {
                continue;
            }
            let clamped = dist > 1.0;
            if clamped {
                u /= dist;
                v /= dist;
            }

            let bx = cx + (u as f32) * blip_radius;
            let by = cy - (v as f32) * blip_radius;
            let dir_x = u as f32;
            let dir_y = -(v as f32);

            let maybe_push_elev_caret = |out: &mut Vec<Rect>, offset_y: f32| {
                if dz.is_finite() && dz.abs() > MINIMAP_ELEVATION_THRESHOLD_UU {
                    let up = dz > 0.0;
                    let elev_y = if up {
                        by - offset_y - 2.6 * vp_scale
                    } else {
                        by + offset_y + 2.6 * vp_scale
                    };
                    push_radar_elevation_caret(out, bx, elev_y, up, vp_scale);
                }
            };

            match blip.kind {
                MinimapBlipKind::Enemy => {
                    let r = (3.4 * vp_scale).clamp(2.2, 5.5);
                    push_radar_dot(out, bx, by, r, MINIMAP_BLIP_ENEMY, MINIMAP_BLIP_OUTLINE);
                    maybe_push_elev_caret(out, r);
                }
                MinimapBlipKind::FriendlyNpc => {
                    let r = (3.2 * vp_scale).clamp(2.0, 5.0);
                    push_radar_dot(out, bx, by, r, MINIMAP_BLIP_FRIENDLY, MINIMAP_BLIP_OUTLINE);
                    maybe_push_elev_caret(out, r);
                }
                MinimapBlipKind::Vendor => {
                    let half = (3.6 * vp_scale).clamp(2.4, 5.5);
                    push_radar_square(out, bx, by, half, MINIMAP_BLIP_VENDOR, MINIMAP_BLIP_OUTLINE);
                }
                MinimapBlipKind::FastTravel => {
                    let half = (4.4 * vp_scale).clamp(2.8, 6.5);
                    push_radar_diamond(out, bx, by, half, MINIMAP_BLIP_FAST_TRAVEL, MINIMAP_BLIP_OUTLINE);
                    maybe_push_elev_caret(out, half);
                }
                MinimapBlipKind::MissionObjective => {
                    let half = (5.0 * vp_scale).clamp(3.2, 7.5);
                    push_radar_diamond(out, bx, by, half, MINIMAP_BLIP_OBJECTIVE, MINIMAP_BLIP_OUTLINE);
                    if clamped {
                        push_radar_edge_arrow(
                            out,
                            bx,
                            by,
                            dir_x,
                            dir_y,
                            half + 1.0 * vp_scale,
                            4.2 * vp_scale,
                            MINIMAP_BLIP_OBJECTIVE,
                            MINIMAP_BLIP_OUTLINE,
                        );
                    }
                    maybe_push_elev_caret(out, half);
                }
                MinimapBlipKind::LootRare => {
                    let half = (4.2 * vp_scale).clamp(2.6, 6.5);
                    push_radar_star(
                        out,
                        bx,
                        by,
                        half,
                        MINIMAP_BLIP_LOOT_RARE,
                        HUD_TEXT_MAIN,
                        MINIMAP_BLIP_OUTLINE,
                    );
                }
                MinimapBlipKind::LootLegendary => {
                    let half = (4.8 * vp_scale).clamp(3.0, 7.2);
                    push_radar_star(
                        out,
                        bx,
                        by,
                        half,
                        MINIMAP_BLIP_LOOT_LEGENDARY,
                        MINIMAP_BLIP_LOOT_CORE,
                        MINIMAP_BLIP_OUTLINE,
                    );
                }
                MinimapBlipKind::TurretOrCompanion => {
                    let half = (3.8 * vp_scale).clamp(2.4, 6.0);
                    push_radar_chevron_up(out, bx, by, half, MINIMAP_BLIP_COMPANION, MINIMAP_BLIP_OUTLINE);
                }
                MinimapBlipKind::CatchARide => {
                    let half = (4.2 * vp_scale).clamp(2.6, 6.4);
                    push_radar_catch_a_ride(out, bx, by, half, MINIMAP_BLIP_OUTLINE);
                    maybe_push_elev_caret(out, half);
                }
                MinimapBlipKind::BountyBoard => {
                    let half = (4.2 * vp_scale).clamp(2.6, 6.4);
                    push_radar_bounty_board(out, bx, by, half, MINIMAP_BLIP_OUTLINE);
                }
                MinimapBlipKind::QuickChange => {
                    let half = (4.2 * vp_scale).clamp(2.6, 6.4);
                    push_radar_quick_change(out, bx, by, half, MINIMAP_BLIP_OUTLINE);
                }
                MinimapBlipKind::LevelTransition => {
                    let half = (4.6 * vp_scale).clamp(2.8, 6.8);
                    push_radar_level_transition(out, bx, by, half, MINIMAP_BLIP_OUTLINE);
                    if clamped {
                        push_radar_edge_arrow(
                            out,
                            bx,
                            by,
                            dir_x,
                            dir_y,
                            half + 1.0 * vp_scale,
                            4.2 * vp_scale,
                            MINIMAP_BLIP_LEVEL_TRANSITION,
                            MINIMAP_BLIP_OUTLINE,
                        );
                    }
                }
                MinimapBlipKind::MissionTurnIn => {
                    let half = (5.0 * vp_scale).clamp(3.2, 7.5);
                    push_radar_diamond(out, bx, by, half, MINIMAP_BLIP_MISSION_TURN_IN, MINIMAP_BLIP_OUTLINE);
                    push_radar_question_glyph(out, bx, by, half);
                    if clamped {
                        push_radar_edge_arrow(
                            out,
                            bx,
                            by,
                            dir_x,
                            dir_y,
                            half + 1.0 * vp_scale,
                            4.2 * vp_scale,
                            MINIMAP_BLIP_MISSION_TURN_IN,
                            MINIMAP_BLIP_OUTLINE,
                        );
                    }
                    maybe_push_elev_caret(out, half);
                }
                MinimapBlipKind::MissionAvailable => {
                    let half = (4.8 * vp_scale).clamp(3.0, 7.2);
                    push_radar_diamond(out, bx, by, half, MINIMAP_BLIP_MISSION_AVAILABLE, MINIMAP_BLIP_OUTLINE);
                    push_radar_exclamation_glyph(out, bx, by, half);
                    if clamped {
                        push_radar_edge_arrow(
                            out,
                            bx,
                            by,
                            dir_x,
                            dir_y,
                            half + 1.0 * vp_scale,
                            4.2 * vp_scale,
                            MINIMAP_BLIP_MISSION_AVAILABLE,
                            MINIMAP_BLIP_OUTLINE,
                        );
                    }
                    maybe_push_elev_caret(out, half);
                }
            }
            rendered += 1;
        }
    }

    // 4. Centered player directional chevron pointing up (drawn last so it stays readable over nearby blips).
    let player_half = (5.6 * vp_scale).clamp(3.5, 8.5);
    push_radar_chevron_up(
        out,
        cx,
        cy,
        player_half,
        MINIMAP_PLAYER_CHEVRON,
        MINIMAP_PLAYER_OUTLINE,
    );

    // Lane UI-PARITY-C: intentionally omit any raw package-stem footer strip (`SOUTHERNSHELF_P`,
    // `SANCTUARY_P`, etc.) below the minimap so the top-right ECHO radar stays sleek and uncluttered.
    clamp_rects_from(out, start_len, w, h);
}

fn push_diagonal_tick(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    dir_x: f32,
    dir_y: f32,
    inner_r: f32,
    outer_r: f32,
    half_thick: f32,
    color: [u8; 4],
    shadow_alpha: u8,
) {
    if !(cx.is_finite()
        && cy.is_finite()
        && dir_x.is_finite()
        && dir_y.is_finite()
        && inner_r.is_finite()
        && outer_r.is_finite()
        && half_thick.is_finite()
        && half_thick > 0.0)
    {
        return;
    }
    let span = (outer_r - inner_r).max(0.0);
    if span <= 0.0 || color[3] == 0 {
        return;
    }
    let step_px = (half_thick * 0.85).clamp(0.8, 2.0);
    let steps = ((span / step_px).ceil() as usize).clamp(3, 24);
    let inv_diag = std::f32::consts::FRAC_1_SQRT_2;
    let ux = dir_x * inv_diag;
    let uy = dir_y * inv_diag;

    // Emit dark contrast shadow first, then crisp tick cells.
    if shadow_alpha > 0 {
        let shadow_col = [DAMAGE_SHADOW_RGB[0], DAMAGE_SHADOW_RGB[1], DAMAGE_SHADOW_RGB[2], shadow_alpha];
        let sh_half = half_thick + 0.85;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let r = inner_r + span * t;
            let px = cx + ux * r;
            let py = cy + uy * r;
            out.push(Rect::new(px - sh_half, py - sh_half, px + sh_half, py + sh_half, shadow_col));
        }
    }
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let r = inner_r + span * t;
        let px = cx + ux * r;
        let py = cy + uy * r;
        out.push(Rect::new(
            px - half_thick,
            py - half_thick,
            px + half_thick,
            py + half_thick,
            color,
        ));
    }
}

fn push_oriented_segment(
    out: &mut Vec<Rect>,
    ax: f32,
    ay: f32,
    ux: f32,
    uy: f32,
    length: f32,
    half_thick: f32,
    color: [u8; 4],
    shadow_alpha: u8,
) {
    if !(ax.is_finite()
        && ay.is_finite()
        && ux.is_finite()
        && uy.is_finite()
        && length.is_finite()
        && length > 0.0
        && half_thick.is_finite()
        && half_thick > 0.0)
        || color[3] == 0
    {
        return;
    }
    let step_px = (half_thick * 0.85).clamp(0.8, 2.0);
    let steps = ((length / step_px).ceil() as usize).clamp(3, 18);
    if shadow_alpha > 0 {
        let shadow_col = [DAMAGE_SHADOW_RGB[0], DAMAGE_SHADOW_RGB[1], DAMAGE_SHADOW_RGB[2], shadow_alpha];
        let sh_half = half_thick + 0.85;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let px = ax + ux * (length * t);
            let py = ay + uy * (length * t);
            out.push(Rect::new(px - sh_half, py - sh_half, px + sh_half, py + sh_half, shadow_col));
        }
    }
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = ax + ux * (length * t);
        let py = ay + uy * (length * t);
        out.push(Rect::new(
            px - half_thick,
            py - half_thick,
            px + half_thick,
            py + half_thick,
            color,
        ));
    }
}

/// Builds crisp diagonal reticle hitmarker rectangles around screen center
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
///
/// Draws 4 diagonal ticks (white on normal hit, vivid red + wider flare on `is_crit`, double-tick outer
/// accent on `is_kill`, optional elemental tint), fading smoothly by `state.alpha.clamp(0.0, 1.0)`.
pub fn rects_hitmarker(width: u32, height: u32, state: &HitmarkerOverlayState) -> Vec<Rect> {
    let mut out = Vec::new();
    push_hitmarker_into(&mut out, width, height, state);
    out
}

/// Builds differentiated reticle hitmarker rectangles for an explicit [`HitmarkerKind`]
/// (Wave 13 #3; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host stand-in presentation).
///
/// - `Normal`: white diagonal ticks (or elemental tint if provided).
/// - `Crit`: wider vivid-red diagonal ticks (+ optional inner elemental tip accent).
/// - `Shield`: electric cyan diagonal ticks with outward perpendicular chevron wings.
/// - `Blocked`: metallic grey/steel angled deflect bars perpendicular to each diagonal (suppresses kill ticks).
pub fn rects_hitmarker_with_kind(
    width: u32,
    height: u32,
    state: &HitmarkerOverlayState,
    kind: HitmarkerKind,
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_hitmarker_with_kind_into(&mut out, width, height, state, kind);
    out
}

fn push_hitmarker_into(out: &mut Vec<Rect>, width: u32, height: u32, state: &HitmarkerOverlayState) {
    push_hitmarker_with_kind_into(out, width, height, state, state.default_kind());
}

fn push_hitmarker_with_kind_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    state: &HitmarkerOverlayState,
    kind: HitmarkerKind,
) {
    if width == 0 || height == 0 || !state.alpha.is_finite() || state.alpha <= 0.0 {
        return;
    }
    let alpha_f = state.alpha.clamp(0.0, 1.0);
    let alpha_u8 = scale_alpha(255, alpha_f);
    if alpha_u8 == 0 {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let scale = (h / 720.0).clamp(0.6, 1.6);

    let elem_rgb = state.element_rgb.and_then(|rgb| {
        if rgb.iter().all(|c| c.is_finite()) {
            Some([
                linear_channel_to_srgb_u8(rgb[0]),
                linear_channel_to_srgb_u8(rgb[1]),
                linear_channel_to_srgb_u8(rgb[2]),
            ])
        } else {
            None
        }
    });

    let shadow_alpha = scale_alpha(180, alpha_f);
    let start_len = out.len();
    out.reserve(if state.is_kill { 192 } else { 144 });
    let dirs = [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
    let inv_diag = std::f32::consts::FRAC_1_SQRT_2;

    match kind {
        HitmarkerKind::Blocked => {
            // Angled metallic deflect bars tangent to each quadrant around the reticle center.
            let bar_r = 11.5 * scale;
            let bar_half_len = 5.5 * scale;
            let bar_half_thick = (1.35 * scale).max(0.95);
            let bar_col = [
                HITMARKER_BLOCKED_RGB[0],
                HITMARKER_BLOCKED_RGB[1],
                HITMARKER_BLOCKED_RGB[2],
                alpha_u8,
            ];
            let edge_col = [
                HITMARKER_BLOCKED_EDGE_RGB[0],
                HITMARKER_BLOCKED_EDGE_RGB[1],
                HITMARKER_BLOCKED_EDGE_RGB[2],
                alpha_u8,
            ];
            for (dx, dy) in dirs {
                let ux = dx * inv_diag;
                let uy = dy * inv_diag;
                // Perpendicular tangent vector.
                let tx = -uy;
                let ty = ux;
                let mid_x = cx + ux * bar_r;
                let mid_y = cy + uy * bar_r;
                let ax = mid_x - tx * bar_half_len;
                let ay = mid_y - ty * bar_half_len;
                push_oriented_segment(
                    out,
                    ax,
                    ay,
                    tx,
                    ty,
                    bar_half_len * 2.0,
                    bar_half_thick,
                    bar_col,
                    shadow_alpha,
                );
                let edge_r = bar_r + 1.8 * scale;
                let ex = cx + ux * edge_r - tx * (bar_half_len * 0.72);
                let ey = cy + uy * edge_r - ty * (bar_half_len * 0.72);
                push_oriented_segment(
                    out,
                    ex,
                    ey,
                    tx,
                    ty,
                    bar_half_len * 1.44,
                    (bar_half_thick * 0.65).max(0.75),
                    edge_col,
                    0,
                );
            }
        }
        HitmarkerKind::Shield => {
            let primary_col = [
                HITMARKER_SHIELD_RGB[0],
                HITMARKER_SHIELD_RGB[1],
                HITMARKER_SHIELD_RGB[2],
                alpha_u8,
            ];
            let chevron_col = [
                HITMARKER_SHIELD_CHEVRON_RGB[0],
                HITMARKER_SHIELD_CHEVRON_RGB[1],
                HITMARKER_SHIELD_CHEVRON_RGB[2],
                alpha_u8,
            ];
            let (inner_r, outer_r, half_thick) = (7.5 * scale, 17.5 * scale, 1.25 * scale);
            let wing_len = 4.5 * scale;
            for (dx, dy) in dirs {
                push_diagonal_tick(
                    out,
                    cx,
                    cy,
                    dx,
                    dy,
                    inner_r,
                    outer_r,
                    half_thick,
                    primary_col,
                    shadow_alpha,
                );
                // Outward perpendicular chevron wings at the tip of each shield tick.
                let ux = dx * inv_diag;
                let uy = dy * inv_diag;
                let tx = -uy;
                let ty = ux;
                let tip_x = cx + ux * outer_r;
                let tip_y = cy + uy * outer_r;
                let back_x = -ux * 0.55;
                let back_y = -uy * 0.55;
                let w1x = tx * 0.835 + back_x;
                let w1y = ty * 0.835 + back_y;
                let w2x = -tx * 0.835 + back_x;
                let w2y = -ty * 0.835 + back_y;
                push_oriented_segment(
                    out,
                    tip_x,
                    tip_y,
                    w1x,
                    w1y,
                    wing_len,
                    (half_thick * 0.8).max(0.8),
                    chevron_col,
                    0,
                );
                push_oriented_segment(
                    out,
                    tip_x,
                    tip_y,
                    w2x,
                    w2y,
                    wing_len,
                    (half_thick * 0.8).max(0.8),
                    chevron_col,
                    0,
                );
                if state.is_kill {
                    let kill_col = [
                        HITMARKER_KILL_ACCENT_RGB[0],
                        HITMARKER_KILL_ACCENT_RGB[1],
                        HITMARKER_KILL_ACCENT_RGB[2],
                        alpha_u8,
                    ];
                    push_diagonal_tick(
                        out,
                        cx,
                        cy,
                        dx,
                        dy,
                        outer_r + 3.5 * scale,
                        outer_r + 9.5 * scale,
                        (half_thick * 0.95).max(0.9),
                        kill_col,
                        shadow_alpha,
                    );
                }
            }
        }
        HitmarkerKind::Crit | HitmarkerKind::Normal => {
            let is_crit = matches!(kind, HitmarkerKind::Crit);
            let primary_rgb = if is_crit {
                HITMARKER_CRIT_RGB
            } else if let Some(elem) = elem_rgb {
                elem
            } else {
                HITMARKER_NORMAL_RGB
            };
            let primary_col = [primary_rgb[0], primary_rgb[1], primary_rgb[2], alpha_u8];

            let (inner_r, outer_r, half_thick) = if is_crit {
                (8.5 * scale, 21.5 * scale, 1.5 * scale)
            } else {
                (6.5 * scale, 14.5 * scale, 1.05 * scale)
            };

            for (dx, dy) in dirs {
                push_diagonal_tick(
                    out,
                    cx,
                    cy,
                    dx,
                    dy,
                    inner_r,
                    outer_r,
                    half_thick,
                    primary_col,
                    shadow_alpha,
                );
                // On elemental critical hits, keep primary ticks vivid red and accent the inner tip with the element tint.
                if is_crit
                    && let Some(elem) = elem_rgb
                {
                    let tip_col = [elem[0], elem[1], elem[2], alpha_u8];
                    push_diagonal_tick(
                        out,
                        cx,
                        cy,
                        dx,
                        dy,
                        inner_r,
                        inner_r + 3.5 * scale,
                        (half_thick * 0.85).max(0.8),
                        tip_col,
                        0,
                    );
                }
                // Kill confirmation double-tick outer accent.
                if state.is_kill {
                    let kill_rgb = if is_crit {
                        HITMARKER_CRIT_RGB
                    } else {
                        HITMARKER_KILL_ACCENT_RGB
                    };
                    let kill_col = [kill_rgb[0], kill_rgb[1], kill_rgb[2], alpha_u8];
                    let k_inner = outer_r + 3.5 * scale;
                    let k_outer = outer_r + 9.5 * scale;
                    push_diagonal_tick(
                        out,
                        cx,
                        cy,
                        dx,
                        dy,
                        k_inner,
                        k_outer,
                        (half_thick * 0.95).max(0.9),
                        kill_col,
                        shadow_alpha,
                    );
                }
            }
        }
    }

    if out.len().saturating_sub(start_len) > MAX_HITMARKER_RECTS {
        out.truncate(start_len + MAX_HITMARKER_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

/// Builds curved/segmented directional damage indicator chevrons around the screen-center reticle ring
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in radius, taper, and tinting).
///
/// `relative_yaw_rad`: `0` = ahead/top, `PI` = behind/bottom, `+PI/2` = right, `-PI/2` = left.
/// Shield hits tint blue-cyan; health hits tint vivid crimson red.
pub fn rects_directional_damage(width: u32, height: u32, arcs: &[DirectionalDamageArc]) -> Vec<Rect> {
    let mut out = Vec::new();
    push_directional_damage_into(&mut out, width, height, arcs);
    out
}

fn push_directional_damage_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    arcs: &[DirectionalDamageArc],
) {
    if width == 0 || height == 0 || arcs.is_empty() {
        return;
    }
    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let scale = (h / 720.0).clamp(0.55, 1.5);
    let max_ring_r = w.min(h) * 0.42;
    let ring_radius = (110.0 * scale).min(max_ring_r).max(20.0_f32.min(max_ring_r));
    let half_span_rad = 0.40_f64;

    let start_len = out.len();
    out.reserve(arcs.len().min(MAX_DIRECTIONAL_DAMAGE_ARCS) * 28);
    let mut rendered = 0usize;

    for arc in arcs {
        if rendered >= MAX_DIRECTIONAL_DAMAGE_ARCS {
            break;
        }
        if !arc.relative_yaw_rad.is_finite() || !arc.alpha.is_finite() || arc.alpha <= 0.0 {
            continue;
        }
        let alpha_f = arc.alpha.clamp(0.0, 1.0);
        let (base_rgb, core_rgb) = if arc.is_shield_hit {
            (DAMAGE_ARC_SHIELD_RGB, DAMAGE_ARC_SHIELD_CORE_RGB)
        } else {
            (DAMAGE_ARC_HEALTH_RGB, DAMAGE_ARC_HEALTH_CORE_RGB)
        };

        // 11 tapered segments sweeping the curved chevron around `ring_radius`, peaking outward at center.
        for k in -5_i32..=5_i32 {
            let t = (k as f32) / 5.0;
            let theta = f64::from(arc.relative_yaw_rad) + f64::from(t) * half_span_rad;
            let dir_x = sin_f64(theta) as f32;
            let dir_y = (-cos_f64(theta)) as f32;
            let taper = (1.0 - t.abs() * 0.68).clamp(0.28, 1.0);
            let chevron_push = (1.0 - t.abs()) * 9.0 * scale;
            let seg_r = ring_radius + chevron_push;
            let px = cx + dir_x * seg_r;
            let py = cy + dir_y * seg_r;

            let outer_half = (3.4 + 3.2 * taper) * scale;
            let outer_a = scale_alpha(220, alpha_f * taper);
            if outer_a > 0 {
                out.push(Rect::new(
                    px - outer_half,
                    py - outer_half,
                    px + outer_half,
                    py + outer_half,
                    [base_rgb[0], base_rgb[1], base_rgb[2], outer_a],
                ));
            }
            let inner_half = (outer_half * 0.48).max(1.0);
            let inner_a = scale_alpha(248, alpha_f * taper);
            if inner_a > 0 {
                out.push(Rect::new(
                    px - inner_half,
                    py - inner_half,
                    px + inner_half,
                    py + inner_half,
                    [core_rgb[0], core_rgb[1], core_rgb[2], inner_a],
                ));
            }
        }
        rendered += 1;
    }

    clamp_rects_from(out, start_len, w, h);
}

/// Returns the centered crosshair keepout rectangle `(kx0, ky0, kx1, ky1)` in screen pixels
/// covering the middle `55%` × `55%` of a `width` × `height` viewport (`0.225..=0.775` along both
/// axes; Wave 9B #5; **UNVERIFIED** host playability invariant).
pub fn screen_edge_fx_keepout_rect(width: u32, height: u32) -> (f32, f32, f32, f32) {
    let w = width as f32;
    let h = height as f32;
    let margin = (1.0 - SCREEN_EDGE_FX_CENTER_KEEPOUT_FRAC) * 0.5;
    (w * margin, h * margin, w * (1.0 - margin), h * (1.0 - margin))
}

/// Returns `true` if `rect` has positive-area overlap with the centered `55%` × `55%` crosshair
/// keepout rectangle returned by [`screen_edge_fx_keepout_rect`] (Wave 9B #5).
pub fn rect_overlaps_center_keepout(rect: &Rect, width: u32, height: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let (kx0, ky0, kx1, ky1) = screen_edge_fx_keepout_rect(width, height);
    rect.x0 < kx1 && rect.x1 > kx0 && rect.y0 < ky1 && rect.y1 > ky0
}

/// Builds animated, bounded, perimeter-only screen-edge FX rectangles for active elemental
/// afflictions (`Fire`, `Shock`, `Corrosive`, `Slag`) and Maya's Phaselock Siren radial edge
/// pulse (Wave 9B #5; AI-assisted (Antigravity / remote zuhuPC worker); all procedural aesthetics,
/// palettes, and motion curves remain **UNVERIFIED** against running `Borderlands2.exe`).
///
/// Strict invariants enforced for every call:
/// - Exact `0` rectangles when inactive or when `width < 8 || height < 8` (safe on `0x0`, `1x1`,
///   and 4K viewports).
/// - Every emitted rectangle is strictly finite, clamped to `[0..width] × [0..height]` with
///   positive area, and strictly disjoint from the centered `55%` × `55%` crosshair keepout zone.
/// - Total emitted rectangle count never exceeds [`MAX_ELEMENTAL_SCREEN_FX_RECTS`].
pub fn rects_elemental_screen_fx(
    width: u32,
    height: u32,
    state: &ElementalScreenFxState,
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_elemental_screen_fx_into(&mut out, width, height, state);
    out
}

struct ScreenEdgeFxEmitter<'a> {
    out: &'a mut Vec<Rect>,
    start_len: usize,
    w: f32,
    h: f32,
    kx0: f32,
    ky0: f32,
    kx1: f32,
    ky1: f32,
}

impl<'a> ScreenEdgeFxEmitter<'a> {
    fn new(out: &'a mut Vec<Rect>, width: u32, height: u32) -> Self {
        let (kx0, ky0, kx1, ky1) = screen_edge_fx_keepout_rect(width, height);
        Self {
            start_len: out.len(),
            out,
            w: width as f32,
            h: height as f32,
            kx0,
            ky0,
            kx1,
            ky1,
        }
    }

    fn emitted(&self) -> usize {
        self.out.len().saturating_sub(self.start_len)
    }

    fn push_rgb(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, rgb: [u8; 3], alpha: u8) {
        if self.emitted() >= MAX_ELEMENTAL_SCREEN_FX_RECTS || alpha == 0 {
            return;
        }
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return;
        }
        let (lo_x, hi_x) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (lo_y, hi_y) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        let cx0 = lo_x.clamp(0.0, self.w);
        let cx1 = hi_x.clamp(0.0, self.w);
        let cy0 = lo_y.clamp(0.0, self.h);
        let cy1 = hi_y.clamp(0.0, self.h);
        if cx1 <= cx0 || cy1 <= cy0 {
            return;
        }
        if cx0 < self.kx1 && cx1 > self.kx0 && cy0 < self.ky1 && cy1 > self.ky0 {
            return;
        }
        self.out.push(Rect::new(cx0, cy0, cx1, cy1, [rgb[0], rgb[1], rgb[2], alpha]));
    }

    fn push_bolt_segment(
        &mut self,
        ax: f32,
        ay: f32,
        bx: f32,
        by: f32,
        outer_half: f32,
        core_half: f32,
        outer_a: u8,
        core_a: u8,
    ) {
        let dx = (bx - ax).abs();
        let dy = (by - ay).abs();
        if dx >= dy {
            let x0 = ax.min(bx) - outer_half * 0.5;
            let x1 = ax.max(bx) + outer_half * 0.5;
            let my = 0.5 * (ay + by);
            self.push_rgb(x0, my - outer_half, x1, my + outer_half, FX_SHOCK_ARC_OUTER_RGB, outer_a);
            self.push_rgb(x0, my - core_half, x1, my + core_half, FX_SHOCK_ARC_CORE_RGB, core_a);
        } else {
            let y0 = ay.min(by) - outer_half * 0.5;
            let y1 = ay.max(by) + outer_half * 0.5;
            let mx = 0.5 * (ax + bx);
            self.push_rgb(mx - outer_half, y0, mx + outer_half, y1, FX_SHOCK_ARC_OUTER_RGB, outer_a);
            self.push_rgb(mx - core_half, y0, mx + core_half, y1, FX_SHOCK_ARC_CORE_RGB, core_a);
        }
    }
}

/// Deterministic pseudo-wave in `[0.0, 1.0]` built strictly from `ow_core::num::sin_f64` (rule N3).
fn fx_hash01(tick: f64, seed_a: f64, seed_b: f64) -> f32 {
    let raw = sin_f64(tick * 12.9898 + seed_a * 78.233 + seed_b * 37.719) * 43_758.5453;
    raw.rem_euclid(1.0) as f32
}

fn push_elemental_screen_fx_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    state: &ElementalScreenFxState,
) {
    if width < SCREEN_EDGE_FX_MIN_VIEWPORT_PX || height < SCREEN_EDGE_FX_MIN_VIEWPORT_PX {
        return;
    }
    let clean = state.sanitized();
    if !clean.is_active() {
        return;
    }

    let t = f64::from(clean.time_sec);
    let mut em = ScreenEdgeFxEmitter::new(out, width, height);

    let fire_i = clean.channel(ScreenFeedbackElement::Fire).intensity;
    if fire_i > ELEMENTAL_FX_CUTOFF {
        emit_fire_edge_fx(&mut em, fire_i, t);
    }
    let shock_i = clean.channel(ScreenFeedbackElement::Shock).intensity;
    if shock_i > ELEMENTAL_FX_CUTOFF {
        emit_shock_edge_fx(&mut em, shock_i, t);
    }
    let corr_i = clean.channel(ScreenFeedbackElement::Corrosive).intensity;
    if corr_i > ELEMENTAL_FX_CUTOFF {
        emit_corrosive_edge_fx(&mut em, corr_i, t);
    }
    let slag_i = clean.channel(ScreenFeedbackElement::Slag).intensity;
    if slag_i > ELEMENTAL_FX_CUTOFF {
        emit_slag_edge_fx(&mut em, slag_i, t);
    }
    if clean.phaselock.is_active() {
        emit_phaselock_siren_pulse_fx(&mut em, clean.phaselock, t);
    }
}

/// Burn (`Fire`): rising warm orange/gold flickering flame tongues along bottom & side edges
/// plus drifting upward embers (**UNVERIFIED** procedural host aesthetic).
fn emit_fire_edge_fx(em: &mut ScreenEdgeFxEmitter<'_>, intensity: f32, t: f64) {
    let (w, h) = (em.w, em.h);
    let pulse = (0.86 + 0.14 * sin_f64(t * 11.4)) as f32;
    let rim_h_outer = (h * 0.052 * (0.55 + 0.45 * intensity)).min(h * 0.065);
    let rim_h_inner = (h * 0.022 * (0.55 + 0.45 * intensity)).min(h * 0.030);
    let rim_w_outer = (w * 0.034 * (0.55 + 0.45 * intensity)).min(w * 0.045);
    let rim_w_inner = (w * 0.014 * (0.55 + 0.45 * intensity)).min(w * 0.020);

    // Warm base rim strips along bottom and lower side edges (6 rects).
    em.push_rgb(0.0, h - rim_h_outer, w, h, FX_FIRE_RIM_RGB, scale_alpha(116, intensity * pulse));
    em.push_rgb(0.0, h - rim_h_inner, w, h, FX_FIRE_OUTER_RGB, scale_alpha(154, intensity * pulse));
    em.push_rgb(0.0, h * 0.14, rim_w_outer, h, FX_FIRE_RIM_RGB, scale_alpha(96, intensity * pulse));
    em.push_rgb(0.0, h * 0.24, rim_w_inner, h, FX_FIRE_OUTER_RGB, scale_alpha(134, intensity * pulse));
    em.push_rgb(
        w - rim_w_outer,
        h * 0.14,
        w,
        h,
        FX_FIRE_RIM_RGB,
        scale_alpha(96, intensity * pulse),
    );
    em.push_rgb(
        w - rim_w_inner,
        h * 0.24,
        w,
        h,
        FX_FIRE_OUTER_RGB,
        scale_alpha(134, intensity * pulse),
    );

    // 14 bottom rising flickering flame tongues, 3 tapering heat layers each (42 rects).
    const BOTTOM_TONGUES: usize = 14;
    let slot_w = w / (BOTTOM_TONGUES as f32);
    for i in 0..BOTTOM_TONGUES {
        let fi = i as f64;
        let u = (i as f32 + 0.5) / (BOTTOM_TONGUES as f32);
        let bx = w * (0.03 + 0.94 * u);
        let w1 = 0.5 + 0.5 * sin_f64(t * 9.5 + fi * 1.73);
        let w2 = 0.5 + 0.5 * sin_f64(t * 17.3 + fi * 3.11);
        let flicker = (0.65 * w1 + 0.35 * w2) as f32;
        let edge_boost = 0.78 + 0.22 * ((u - 0.5).abs() * 2.0);
        let tongue_h = (h * (0.048 + 0.105 * flicker * edge_boost) * (0.48 + 0.52 * intensity))
            .min(h * 0.165);
        let base_w = (slot_w * (0.64 + 0.24 * flicker)).max(1.5);
        let sway = (sin_f64(t * 7.8 + fi * 2.17) as f32) * base_w * 0.32;

        let a_base = scale_alpha(168, intensity * (0.74 + 0.26 * flicker));
        let a_mid = scale_alpha(196, intensity * (0.68 + 0.32 * flicker));
        let a_tip = scale_alpha(224, intensity * (0.62 + 0.38 * flicker));

        em.push_rgb(bx - base_w * 0.50, h - tongue_h * 0.48, bx + base_w * 0.50, h, FX_FIRE_OUTER_RGB, a_base);
        let mid_x = bx + sway * 0.48;
        em.push_rgb(
            mid_x - base_w * 0.32,
            h - tongue_h * 0.80,
            mid_x + base_w * 0.32,
            h - tongue_h * 0.36,
            FX_FIRE_MID_RGB,
            a_mid,
        );
        let tip_x = bx + sway;
        em.push_rgb(
            tip_x - base_w * 0.16,
            h - tongue_h,
            tip_x + base_w * 0.16,
            h - tongue_h * 0.66,
            FX_FIRE_GOLD_RGB,
            a_tip,
        );
    }

    // 6 left + 6 right rising flame tongues along the side edges, 2 layers each (24 rects).
    const SIDE_TONGUES: usize = 6;
    for side in 0..2usize {
        let is_right = side == 1;
        for i in 0..SIDE_TONGUES {
            let fi = (side * SIDE_TONGUES + i) as f64;
            let v = (i as f32 + 0.5) / (SIDE_TONGUES as f32);
            let by = h * (0.24 + 0.70 * v);
            let f1 = 0.5 + 0.5 * sin_f64(t * 10.2 + fi * 2.29);
            let f2 = 0.5 + 0.5 * sin_f64(t * 16.4 + fi * 1.41);
            let flicker = (0.62 * f1 + 0.38 * f2) as f32;
            let reach = (w * (0.036 + 0.068 * flicker) * (0.48 + 0.52 * intensity)).min(w * 0.115);
            let flame_h = (h * (0.055 + 0.035 * flicker)).max(2.0);
            let rise = flame_h * (0.35 + 0.25 * flicker);

            let a_outer = scale_alpha(154, intensity * (0.72 + 0.28 * flicker));
            let a_core = scale_alpha(206, intensity * (0.65 + 0.35 * flicker));
            if !is_right {
                em.push_rgb(0.0, by - flame_h * 0.5, reach * 0.72, by + flame_h * 0.5, FX_FIRE_OUTER_RGB, a_outer);
                em.push_rgb(
                    reach * 0.28,
                    by - flame_h * 0.34 - rise,
                    reach,
                    by + flame_h * 0.16 - rise,
                    FX_FIRE_GOLD_RGB,
                    a_core,
                );
            } else {
                em.push_rgb(
                    w - reach * 0.72,
                    by - flame_h * 0.5,
                    w,
                    by + flame_h * 0.5,
                    FX_FIRE_OUTER_RGB,
                    a_outer,
                );
                em.push_rgb(
                    w - reach,
                    by - flame_h * 0.34 - rise,
                    w - reach * 0.28,
                    by + flame_h * 0.16 - rise,
                    FX_FIRE_GOLD_RGB,
                    a_core,
                );
            }
        }
    }

    // 10 rising glowing ember sparks cycling upward along bottom and side rims (10 rects).
    let ember_r = (w.min(h) * 0.0042).clamp(1.2, 5.0);
    for i in 0..10usize {
        let fi = i as f64;
        let speed = 0.58 + 0.14 * ((i % 4) as f64);
        let u = (t * speed + fi * 0.31).rem_euclid(1.0) as f32;
        let fade = (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0);
        let a = scale_alpha(232, intensity * fade);
        let drift = (sin_f64(t * 6.5 + fi * 2.4) as f32) * ember_r * 3.0;
        let (ex, ey) = if i < 6 {
            let bx = w * (0.08 + 0.84 * (i as f32 / 5.0)) + drift;
            let by = h - (0.018 + 0.140 * u) * h;
            (bx, by)
        } else if i < 8 {
            let bx = w * (0.025 + 0.070 * (0.5 + 0.5 * sin_f64(fi * 3.1) as f32)) + drift * 0.4;
            let by = h * (0.90 - 0.56 * u);
            (bx, by)
        } else {
            let bx = w * (0.975 - 0.070 * (0.5 + 0.5 * sin_f64(fi * 2.7) as f32)) + drift * 0.4;
            let by = h * (0.90 - 0.56 * u);
            (bx, by)
        };
        em.push_rgb(ex - ember_r, ey - ember_r, ex + ember_r, ey + ember_r, FX_FIRE_EMBER_RGB, a);
    }
}

/// Shock (`Shock`): jagged high-frequency electric-cyan lightning arcs crackling along corners
/// and screen edges (**UNVERIFIED** procedural host aesthetic).
fn emit_shock_edge_fx(em: &mut ScreenEdgeFxEmitter<'_>, intensity: f32, t: f64) {
    let (w, h) = (em.w, em.h);
    let min_dim = w.min(h);
    let tick = (t * 24.0).floor();
    let buzz = (0.76 + 0.24 * sin_f64(t * 43.0)) as f32;
    let rim_x = (w * 0.018 * (0.5 + 0.5 * intensity)).min(w * 0.024);
    let rim_y = (h * 0.018 * (0.5 + 0.5 * intensity)).min(h * 0.024);

    // Thin electric-cyan perimeter rim flash (4 rects).
    let rim_a = scale_alpha(112, intensity * buzz);
    em.push_rgb(0.0, 0.0, w, rim_y, FX_SHOCK_RIM_RGB, rim_a);
    em.push_rgb(0.0, h - rim_y, w, h, FX_SHOCK_RIM_RGB, rim_a);
    em.push_rgb(0.0, rim_y, rim_x, h - rim_y, FX_SHOCK_RIM_RGB, rim_a);
    em.push_rgb(w - rim_x, rim_y, w, h - rim_y, FX_SHOCK_RIM_RGB, rim_a);

    let outer_half = (min_dim * 0.0038).clamp(1.2, 6.0);
    let core_half = (outer_half * 0.42).clamp(0.6, 2.8);

    // 4 corner crackling lightning arcs, 6 alternating jagged segments × 2 layers each (48 rects).
    let corners: [(f32, f32, f32, f32); 4] = [
        (0.0, 0.0, 1.0, 1.0),
        (w, 0.0, -1.0, 1.0),
        (0.0, h, 1.0, -1.0),
        (w, h, -1.0, -1.0),
    ];
    for (ci, &(sx, sy, ix, iy)) in corners.iter().enumerate() {
        let cf = ci as f64;
        let surge = 0.62 + 0.38 * fx_hash01(tick, cf + 1.0, 0.5);
        let oa = scale_alpha(188, intensity * surge);
        let ca = scale_alpha(244, intensity * surge);

        let j0 = fx_hash01(tick, cf, 1.0);
        let j1 = fx_hash01(tick, cf, 2.0);
        let j2 = fx_hash01(tick, cf, 3.0);
        let j3 = fx_hash01(tick, cf, 4.0);
        let j4 = fx_hash01(tick, cf, 5.0);
        let j5 = fx_hash01(tick, cf, 6.0);

        let p0 = (sx + ix * w * 0.006, sy + iy * h * (0.112 + 0.032 * j0));
        let p1 = (sx + ix * w * (0.032 + 0.022 * j1), p0.1);
        let p2 = (p1.0, sy + iy * h * (0.072 + 0.026 * j2));
        let p3 = (sx + ix * w * (0.074 + 0.028 * j3), p2.1);
        let p4 = (p3.0, sy + iy * h * (0.030 + 0.022 * j4));
        let p5 = (sx + ix * w * (0.114 + 0.030 * j5), p4.1);
        let p6 = (p5.0, sy + iy * h * 0.006);

        let pts = [p0, p1, p2, p3, p4, p5, p6];
        for seg in 0..6usize {
            em.push_bolt_segment(
                pts[seg].0,
                pts[seg].1,
                pts[seg + 1].0,
                pts[seg + 1].1,
                outer_half,
                core_half,
                oa,
                ca,
            );
        }

        // 2 corner crackling node sparks per corner (8 rects total across 4 corners).
        let spark_r = (outer_half * 1.35).clamp(1.5, 7.5);
        let sa = scale_alpha(248, intensity * surge);
        em.push_rgb(p2.0 - spark_r, p2.1 - spark_r, p2.0 + spark_r, p2.1 + spark_r, FX_SHOCK_SPARK_RGB, sa);
        em.push_rgb(p4.0 - spark_r, p4.1 - spark_r, p4.0 + spark_r, p4.1 + spark_r, FX_SHOCK_SPARK_RGB, sa);
    }

    // 4 mid-edge lightning crackles (Top, Bottom, Left, Right), 4 jagged segments × 2 layers (32 rects).
    for edge in 0..4usize {
        let ef = (edge + 10) as f64;
        let surge = 0.56 + 0.44 * fx_hash01(tick, ef, 0.25);
        let oa = scale_alpha(172, intensity * surge);
        let ca = scale_alpha(236, intensity * surge);
        let span_shift = fx_hash01(tick, ef, 1.0);
        let d1 = 0.018 + 0.044 * fx_hash01(tick, ef, 2.0);
        let d2 = 0.022 + 0.050 * fx_hash01(tick, ef, 3.0);

        let pts: [(f32, f32); 5] = match edge {
            // Top edge
            0 => {
                let x_start = w * (0.24 + 0.28 * span_shift);
                let step = w * 0.095;
                [
                    (x_start, h * 0.005),
                    (x_start, h * d1),
                    (x_start + step, h * d1),
                    (x_start + step, h * d2),
                    (x_start + step * 2.0, h * d2),
                ]
            }
            // Bottom edge
            1 => {
                let x_start = w * (0.24 + 0.28 * span_shift);
                let step = w * 0.095;
                [
                    (x_start, h * 0.995),
                    (x_start, h * (1.0 - d1)),
                    (x_start + step, h * (1.0 - d1)),
                    (x_start + step, h * (1.0 - d2)),
                    (x_start + step * 2.0, h * (1.0 - d2)),
                ]
            }
            // Left edge
            2 => {
                let y_start = h * (0.24 + 0.28 * span_shift);
                let step = h * 0.095;
                [
                    (w * 0.005, y_start),
                    (w * d1, y_start),
                    (w * d1, y_start + step),
                    (w * d2, y_start + step),
                    (w * d2, y_start + step * 2.0),
                ]
            }
            // Right edge
            _ => {
                let y_start = h * (0.24 + 0.28 * span_shift);
                let step = h * 0.095;
                [
                    (w * 0.995, y_start),
                    (w * (1.0 - d1), y_start),
                    (w * (1.0 - d1), y_start + step),
                    (w * (1.0 - d2), y_start + step),
                    (w * (1.0 - d2), y_start + step * 2.0),
                ]
            }
        };

        for seg in 0..4usize {
            em.push_bolt_segment(
                pts[seg].0,
                pts[seg].1,
                pts[seg + 1].0,
                pts[seg + 1].1,
                outer_half * 0.92,
                core_half * 0.92,
                oa,
                ca,
            );
        }
    }
}

/// Corrosive (`Corrosive`): bubbling toxic acid-green perimeter rim wisps, rising & popping
/// bubbles, and hanging top drips (**UNVERIFIED** procedural host aesthetic).
fn emit_corrosive_edge_fx(em: &mut ScreenEdgeFxEmitter<'_>, intensity: f32, t: f64) {
    let (w, h) = (em.w, em.h);
    let min_dim = w.min(h);
    let scale_i = 0.50 + 0.50 * intensity;

    // 4 edges × 2 undulating caustic rim bands (8 rects).
    let wave_t = (0.82 + 0.18 * sin_f64(t * 3.6)) as f32;
    let wave_b = (0.82 + 0.18 * sin_f64(t * 3.6 + 1.5)) as f32;
    let wave_l = (0.82 + 0.18 * sin_f64(t * 3.6 + 3.0)) as f32;
    let wave_r = (0.82 + 0.18 * sin_f64(t * 3.6 + 4.5)) as f32;

    let top_d = (h * 0.044 * scale_i * wave_t).min(h * 0.055);
    let bot_d = (h * 0.052 * scale_i * wave_b).min(h * 0.062);
    let left_d = (w * 0.040 * scale_i * wave_l).min(w * 0.052);
    let right_d = (w * 0.040 * scale_i * wave_r).min(w * 0.052);

    let a_outer = scale_alpha(108, intensity);
    let a_inner = scale_alpha(148, intensity);
    em.push_rgb(0.0, 0.0, w, top_d, FX_CORROSIVE_SLUDGE_RGB, a_outer);
    em.push_rgb(0.0, 0.0, w, top_d * 0.45, FX_CORROSIVE_BUBBLE_RGB, a_inner);
    em.push_rgb(0.0, h - bot_d, w, h, FX_CORROSIVE_SLUDGE_RGB, a_outer);
    em.push_rgb(0.0, h - bot_d * 0.45, w, h, FX_CORROSIVE_BUBBLE_RGB, a_inner);
    em.push_rgb(0.0, top_d, left_d, h - bot_d, FX_CORROSIVE_SLUDGE_RGB, a_outer);
    em.push_rgb(0.0, top_d, left_d * 0.45, h - bot_d, FX_CORROSIVE_BUBBLE_RGB, a_inner);
    em.push_rgb(w - right_d, top_d, w, h - bot_d, FX_CORROSIVE_SLUDGE_RGB, a_outer);
    em.push_rgb(w - right_d * 0.45, top_d, w, h - bot_d, FX_CORROSIVE_BUBBLE_RGB, a_inner);

    // 12 bottom rising-and-popping toxic acid bubbles, 3 rects each (36 rects).
    for i in 0..12usize {
        let fi = i as f64;
        let speed = 0.42 + 0.11 * ((i % 4) as f64);
        let u = (t * speed + fi * 0.29).rem_euclid(1.0) as f32;
        let pop = (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0);
        let r = (min_dim * (0.008 + 0.015 * pop) * scale_i).max(1.2).min(h * 0.030);
        let ring = (r + (min_dim * 0.0022).clamp(0.8, 3.0)).min(h * 0.036);
        let bx = w * (0.05 + 0.90 * (i as f32 / 11.0))
            + (sin_f64(t * 2.6 + fi * 1.9) as f32) * r * 0.8;
        let by = h - (0.014 + 0.118 * u) * h;

        let a_ring = scale_alpha(178, intensity * pop);
        let a_body = scale_alpha(206, intensity * pop);
        let a_glint = scale_alpha(238, intensity * pop);
        em.push_rgb(bx - ring, by - ring, bx + ring, by + ring, FX_CORROSIVE_RING_RGB, a_ring);
        em.push_rgb(bx - r, by - r, bx + r, by + r, FX_CORROSIVE_BUBBLE_RGB, a_body);
        let gr = (r * 0.36).max(0.8);
        em.push_rgb(
            bx - r * 0.55,
            by - r * 0.55,
            bx - r * 0.55 + gr * 2.0,
            by - r * 0.55 + gr * 2.0,
            FX_CORROSIVE_GLINT_RGB,
            a_glint,
        );
    }

    // 6 left + 6 right side bubbling acid wisps, 2 rects each (24 rects).
    for side in 0..2usize {
        let is_right = side == 1;
        for i in 0..6usize {
            let fi = (side * 6 + i) as f64;
            let speed = 0.36 + 0.10 * ((i % 3) as f64);
            let u = (t * speed + fi * 0.37).rem_euclid(1.0) as f32;
            let pop = (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0);
            let r = (min_dim * (0.007 + 0.013 * pop) * scale_i).max(1.2).min(w * 0.026);
            let offset_x = w * (0.014 + 0.068 * (0.5 + 0.5 * sin_f64(fi * 2.1 + t * 1.8) as f32));
            let bx = if !is_right { offset_x } else { w - offset_x };
            let by = h * (0.88 - 0.68 * u);
            let a_body = scale_alpha(192, intensity * pop);
            let a_glint = scale_alpha(230, intensity * pop);
            em.push_rgb(bx - r, by - r, bx + r, by + r, FX_CORROSIVE_BUBBLE_RGB, a_body);
            let gr = (r * 0.38).max(0.8);
            em.push_rgb(
                bx - r * 0.45,
                by - r * 0.45,
                bx - r * 0.45 + gr * 1.8,
                by - r * 0.45 + gr * 1.8,
                FX_CORROSIVE_GLINT_RGB,
                a_glint,
            );
        }
    }

    // 8 top-edge hanging corrosive drips (stalk + glistening bead = 16 rects).
    for i in 0..8usize {
        let fi = i as f64;
        let cycle = (t * (0.34 + 0.07 * ((i % 3) as f64)) + fi * 0.43).rem_euclid(1.0) as f32;
        let stretch = (0.35 + 0.65 * cycle) * scale_i;
        let drip_len = (h * (0.032 + 0.074 * stretch)).min(h * 0.110);
        let stalk_half = (w * 0.0038).clamp(1.0, 5.5);
        let bead_r = (stalk_half * 1.75).clamp(1.6, 9.0);
        let dx = w * (0.07 + 0.86 * (i as f32 / 7.0));
        let fade = (1.0 - (cycle - 0.82).max(0.0) / 0.18).clamp(0.0, 1.0);
        em.push_rgb(
            dx - stalk_half,
            0.0,
            dx + stalk_half,
            drip_len,
            FX_CORROSIVE_BUBBLE_RGB,
            scale_alpha(170, intensity * fade),
        );
        em.push_rgb(
            dx - bead_r,
            drip_len - bead_r * 0.6,
            dx + bead_r,
            drip_len + bead_r * 1.1,
            FX_CORROSIVE_GLINT_RGB,
            scale_alpha(222, intensity * fade),
        );
    }
}

/// Slag (`Slag`): deep violet-purple crystal rim veins radiating inward from corners and
/// perimeter anchors (**UNVERIFIED** procedural host aesthetic).
fn emit_slag_edge_fx(em: &mut ScreenEdgeFxEmitter<'_>, intensity: f32, t: f64) {
    let (w, h) = (em.w, em.h);
    let min_dim = w.min(h);
    let scale_i = 0.50 + 0.50 * intensity;
    let pulse = (0.84 + 0.16 * sin_f64(t * 2.8)) as f32;

    // 4 edges × 2 deep violet-purple rim crystal washes (8 rects).
    let rim_x = (w * 0.044 * scale_i).min(w * 0.054);
    let rim_y = (h * 0.044 * scale_i).min(h * 0.054);
    let a_outer = scale_alpha(118, intensity * pulse);
    let a_inner = scale_alpha(154, intensity * pulse);
    em.push_rgb(0.0, 0.0, w, rim_y, FX_SLAG_RIM_RGB, a_outer);
    em.push_rgb(0.0, 0.0, w, rim_y * 0.42, FX_SLAG_CRYSTAL_RGB, a_inner);
    em.push_rgb(0.0, h - rim_y, w, h, FX_SLAG_RIM_RGB, a_outer);
    em.push_rgb(0.0, h - rim_y * 0.42, w, h, FX_SLAG_CRYSTAL_RGB, a_inner);
    em.push_rgb(0.0, rim_y, rim_x, h - rim_y, FX_SLAG_RIM_RGB, a_outer);
    em.push_rgb(0.0, rim_y, rim_x * 0.42, h - rim_y, FX_SLAG_CRYSTAL_RGB, a_inner);
    em.push_rgb(w - rim_x, rim_y, w, h - rim_y, FX_SLAG_RIM_RGB, a_outer);
    em.push_rgb(w - rim_x * 0.42, rim_y, w, h - rim_y, FX_SLAG_CRYSTAL_RGB, a_inner);

    // 4 corner faceted crystal clusters: 3 stepped shards × 2 layers each (24 rects).
    let corners: [(f32, f32, f32, f32); 4] = [
        (0.0, 0.0, 1.0, 1.0),
        (w, 0.0, -1.0, 1.0),
        (0.0, h, 1.0, -1.0),
        (w, h, -1.0, -1.0),
    ];
    for (ci, &(sx, sy, ix, iy)) in corners.iter().enumerate() {
        let cf = ci as f64;
        for step in 0..3usize {
            let sf = step as f32;
            let shimmer = (0.68 + 0.32 * sin_f64(t * 3.1 + cf * 1.57 + f64::from(sf) * 0.95)) as f32;
            let depth_x = w * (0.030 + sf * 0.036 + 0.010 * shimmer) * scale_i;
            let depth_y = h * (0.030 + sf * 0.036 + 0.010 * shimmer) * scale_i;
            let half_x = (w * (0.030 - sf * 0.007)).max(2.0);
            let half_y = (h * (0.026 - sf * 0.006)).max(2.0);
            let cx = sx + ix * depth_x.min(w * 0.132);
            let cy = sy + iy * depth_y.min(h * 0.132);

            let a_body = scale_alpha(178, intensity * shimmer);
            let a_vein = scale_alpha(224, intensity * shimmer);
            em.push_rgb(cx - half_x, cy - half_y, cx + half_x, cy + half_y, FX_SLAG_CRYSTAL_RGB, a_body);
            em.push_rgb(
                cx - half_x * 0.42,
                cy - half_y * 0.42,
                cx + half_x * 0.42,
                cy + half_y * 0.42,
                FX_SLAG_VEIN_RGB,
                a_vein,
            );
        }
    }

    // 12 perimeter crystal veins (3 Top, 3 Bottom, 3 Left, 3 Right), 3 tapered segments each (36 rects).
    let anchors = [0.22_f32, 0.50, 0.78];
    for edge in 0..4usize {
        for (ai, &anchor) in anchors.iter().enumerate() {
            let v_idx = edge * 3 + ai;
            let vf = v_idx as f64;
            let shimmer = (0.64 + 0.36 * sin_f64(t * 2.9 + vf * 1.37)) as f32;
            let max_depth_frac = (0.075 + 0.058 * shimmer) * scale_i;
            let jog_sign = if v_idx % 2 == 0 { 1.0_f32 } else { -1.0_f32 };

            for seg in 0..3usize {
                let f0 = (seg as f32) / 3.0;
                let f1 = ((seg + 1) as f32) / 3.0;
                let width_scale = 1.0 - 0.30 * (seg as f32);
                let col = if seg == 2 { FX_SLAG_VEIN_RGB } else { FX_SLAG_CRYSTAL_RGB };
                let a = scale_alpha(if seg == 2 { 222 } else { 176 }, intensity * shimmer);

                match edge {
                    // Top crystal vein jutting down
                    0 => {
                        let d0 = (h * max_depth_frac * f0).min(h * 0.145);
                        let d1 = (h * max_depth_frac * f1).min(h * 0.145);
                        let half = (w * 0.015 * width_scale).max(1.2);
                        let cx = w * anchor + jog_sign * (seg as f32) * half * 0.65;
                        em.push_rgb(cx - half, d0, cx + half, d1, col, a);
                    }
                    // Bottom crystal vein jutting up
                    1 => {
                        let d0 = (h * max_depth_frac * f0).min(h * 0.145);
                        let d1 = (h * max_depth_frac * f1).min(h * 0.145);
                        let half = (w * 0.015 * width_scale).max(1.2);
                        let cx = w * anchor + jog_sign * (seg as f32) * half * 0.65;
                        em.push_rgb(cx - half, h - d1, cx + half, h - d0, col, a);
                    }
                    // Left crystal vein jutting right
                    2 => {
                        let d0 = (w * max_depth_frac * f0).min(w * 0.145);
                        let d1 = (w * max_depth_frac * f1).min(w * 0.145);
                        let half = (h * 0.018 * width_scale).max(1.2);
                        let cy = h * anchor + jog_sign * (seg as f32) * half * 0.65;
                        em.push_rgb(d0, cy - half, d1, cy + half, col, a);
                    }
                    // Right crystal vein jutting left
                    _ => {
                        let d0 = (w * max_depth_frac * f0).min(w * 0.145);
                        let d1 = (w * max_depth_frac * f1).min(w * 0.145);
                        let half = (h * 0.018 * width_scale).max(1.2);
                        let cy = h * anchor + jog_sign * (seg as f32) * half * 0.65;
                        em.push_rgb(w - d1, cy - half, w - d0, cy + half, col, a);
                    }
                }
            }
        }
    }

    // 8 crystalline lavender glints pulsing along the perimeter veins (8 rects).
    let glint_r = (min_dim * 0.0055).clamp(1.2, 6.5);
    for i in 0..8usize {
        let fi = i as f64;
        let pulse_g = (0.5 + 0.5 * sin_f64(t * 4.4 + fi * 1.93)) as f32;
        let a = scale_alpha(236, intensity * pulse_g);
        let travel = 0.030 + 0.085 * pulse_g;
        let (gx, gy) = match i % 4 {
            0 => (w * (0.16 + 0.34 * ((i / 4) as f32)), h * travel),
            1 => (w * (0.84 - 0.34 * ((i / 4) as f32)), h * (1.0 - travel)),
            2 => (w * travel, h * (0.24 + 0.44 * ((i / 4) as f32))),
            _ => (w * (1.0 - travel), h * (0.76 - 0.44 * ((i / 4) as f32))),
        };
        em.push_rgb(gx - glint_r, gy - glint_r, gx + glint_r, gy + glint_r, FX_SLAG_GLINT_RGB, a);
    }
}

/// Phaselock Siren Pulse: rhythmic violet/magenta radial perimeter shimmer framing Maya's screen
/// while Phaselock is active (**UNVERIFIED** procedural host aesthetic).
fn emit_phaselock_siren_pulse_fx(
    em: &mut ScreenEdgeFxEmitter<'_>,
    pl: PhaselockEdgePulseState,
    t: f64,
) {
    let (w, h) = (em.w, em.h);
    let intensity = pl.intensity.clamp(0.0, 1.0);
    let breath = 0.56 + 0.44 * pl.pulse_wave.clamp(0.0, 1.0);
    let urgent = if pl.active && pl.remaining_frac > 0.0 && pl.remaining_frac < 0.25 {
        (0.86 + 0.14 * (0.5 + 0.5 * sin_f64(t * 18.0))) as f32
    } else {
        1.0
    };
    let eff = (intensity * breath * urgent).clamp(0.0, 1.0);

    // 4 edges × 2 rhythmic violet/magenta Siren perimeter frame bands (8 rects).
    let halo_x = (w * (0.022 + 0.028 * breath) * (0.5 + 0.5 * intensity)).min(w * 0.056);
    let halo_y = (h * (0.022 + 0.028 * breath) * (0.5 + 0.5 * intensity)).min(h * 0.056);
    let core_x = (halo_x * 0.42).min(w * 0.026);
    let core_y = (halo_y * 0.42).min(h * 0.026);

    let a_halo = scale_alpha(122, eff);
    let a_core = scale_alpha(168, eff);
    em.push_rgb(0.0, 0.0, w, halo_y, FX_PHASELOCK_HALO_RGB, a_halo);
    em.push_rgb(0.0, 0.0, w, core_y, FX_PHASELOCK_PULSE_RGB, a_core);
    em.push_rgb(0.0, h - halo_y, w, h, FX_PHASELOCK_HALO_RGB, a_halo);
    em.push_rgb(0.0, h - core_y, w, h, FX_PHASELOCK_PULSE_RGB, a_core);
    em.push_rgb(0.0, halo_y, halo_x, h - halo_y, FX_PHASELOCK_HALO_RGB, a_halo);
    em.push_rgb(0.0, halo_y, core_x, h - halo_y, FX_PHASELOCK_PULSE_RGB, a_core);
    em.push_rgb(w - halo_x, halo_y, w, h - halo_y, FX_PHASELOCK_HALO_RGB, a_halo);
    em.push_rgb(w - core_x, halo_y, w, h - halo_y, FX_PHASELOCK_PULSE_RGB, a_core);

    // 40 clockwise traveling radial harmonic shimmer petals (12 top, 8 right, 12 bottom, 8 left)
    // × 2 layers (magenta body + incandescent pink-violet crest = 80 rects).
    let phase_f = f64::from(pl.phase_cycle);
    let radial_wave = |ang_norm: f64| -> f32 {
        (0.5 + 0.5 * sin_f64((ang_norm * 2.0 - phase_f) * std::f64::consts::TAU + t * 2.4)) as f32
    };

    const H_SEGMENTS: usize = 12;
    const V_SEGMENTS: usize = 8;
    let h_span_w = (w * 0.88) / (H_SEGMENTS as f32);
    let v_span_h = (h * 0.76) / (V_SEGMENTS as f32);

    // Top 12 petals (`ang_norm` in `0.00..0.30`).
    for i in 0..H_SEGMENTS {
        let u = (i as f32 + 0.5) / (H_SEGMENTS as f32);
        let wave = radial_wave(0.30 * f64::from(u));
        let depth = (h * (0.022 + 0.096 * (0.35 + 0.65 * wave) * breath) * (0.45 + 0.55 * intensity))
            .min(h * 0.145);
        let cx = w * (0.06 + 0.88 * u);
        let half_w = (h_span_w * (0.28 + 0.16 * wave)).max(1.2);
        let a_body = scale_alpha(152, eff * (0.62 + 0.38 * wave));
        let a_crest = scale_alpha(228, eff * (0.55 + 0.45 * wave));
        em.push_rgb(cx - half_w, 0.0, cx + half_w, depth, FX_PHASELOCK_PULSE_RGB, a_body);
        em.push_rgb(
            cx - half_w * 0.68,
            (depth * 0.72).max(0.0),
            cx + half_w * 0.68,
            depth,
            FX_PHASELOCK_CREST_RGB,
            a_crest,
        );
    }

    // Bottom 12 petals (`ang_norm` in `0.50..0.80`, progressing right-to-left clockwise).
    for i in 0..H_SEGMENTS {
        let u = (i as f32 + 0.5) / (H_SEGMENTS as f32);
        let wave = radial_wave(0.50 + 0.30 * f64::from(1.0 - u));
        let depth = (h * (0.022 + 0.096 * (0.35 + 0.65 * wave) * breath) * (0.45 + 0.55 * intensity))
            .min(h * 0.145);
        let cx = w * (0.06 + 0.88 * u);
        let half_w = (h_span_w * (0.28 + 0.16 * wave)).max(1.2);
        let a_body = scale_alpha(152, eff * (0.62 + 0.38 * wave));
        let a_crest = scale_alpha(228, eff * (0.55 + 0.45 * wave));
        em.push_rgb(cx - half_w, h - depth, cx + half_w, h, FX_PHASELOCK_PULSE_RGB, a_body);
        em.push_rgb(
            cx - half_w * 0.68,
            h - depth,
            cx + half_w * 0.68,
            (h - depth * 0.72).min(h),
            FX_PHASELOCK_CREST_RGB,
            a_crest,
        );
    }

    // Right 8 petals (`ang_norm` in `0.30..0.50`).
    for i in 0..V_SEGMENTS {
        let v = (i as f32 + 0.5) / (V_SEGMENTS as f32);
        let wave = radial_wave(0.30 + 0.20 * f64::from(v));
        let depth = (w * (0.022 + 0.096 * (0.35 + 0.65 * wave) * breath) * (0.45 + 0.55 * intensity))
            .min(w * 0.145);
        let cy = h * (0.12 + 0.76 * v);
        let half_h = (v_span_h * (0.28 + 0.16 * wave)).max(1.2);
        let a_body = scale_alpha(152, eff * (0.62 + 0.38 * wave));
        let a_crest = scale_alpha(228, eff * (0.55 + 0.45 * wave));
        em.push_rgb(w - depth, cy - half_h, w, cy + half_h, FX_PHASELOCK_PULSE_RGB, a_body);
        em.push_rgb(
            w - depth,
            cy - half_h * 0.68,
            (w - depth * 0.72).min(w),
            cy + half_h * 0.68,
            FX_PHASELOCK_CREST_RGB,
            a_crest,
        );
    }

    // Left 8 petals (`ang_norm` in `0.80..1.00`, progressing bottom-to-top clockwise).
    for i in 0..V_SEGMENTS {
        let v = (i as f32 + 0.5) / (V_SEGMENTS as f32);
        let wave = radial_wave(0.80 + 0.20 * f64::from(1.0 - v));
        let depth = (w * (0.022 + 0.096 * (0.35 + 0.65 * wave) * breath) * (0.45 + 0.55 * intensity))
            .min(w * 0.145);
        let cy = h * (0.12 + 0.76 * v);
        let half_h = (v_span_h * (0.28 + 0.16 * wave)).max(1.2);
        let a_body = scale_alpha(152, eff * (0.62 + 0.38 * wave));
        let a_crest = scale_alpha(228, eff * (0.55 + 0.45 * wave));
        em.push_rgb(0.0, cy - half_h, depth, cy + half_h, FX_PHASELOCK_PULSE_RGB, a_body);
        em.push_rgb(
            (depth * 0.72).max(0.0),
            cy - half_h * 0.68,
            depth,
            cy + half_h * 0.68,
            FX_PHASELOCK_CREST_RGB,
            a_crest,
        );
    }

    // 4 corner radial Siren crest bursts, 3 stepped rays each (12 rects).
    let corners: [(f32, f32, f32, f32); 4] = [
        (0.0, 0.0, 1.0, 1.0),
        (w, 0.0, -1.0, 1.0),
        (0.0, h, 1.0, -1.0),
        (w, h, -1.0, -1.0),
    ];
    for (ci, &(sx, sy, ix, iy)) in corners.iter().enumerate() {
        let c_wave = radial_wave(0.25 * (ci as f64));
        for step in 0..3usize {
            let sf = step as f32;
            let reach_x = (w * (0.024 + sf * 0.036) * (0.72 + 0.28 * breath)).min(w * 0.135);
            let reach_y = (h * (0.024 + sf * 0.036) * (0.72 + 0.28 * breath)).min(h * 0.135);
            let half_x = (w * (0.018 - sf * 0.004)).max(1.4);
            let half_y = (h * (0.018 - sf * 0.004)).max(1.4);
            let cx = sx + ix * reach_x;
            let cy = sy + iy * reach_y;
            let col = if step == 2 { FX_PHASELOCK_CREST_RGB } else { FX_PHASELOCK_PULSE_RGB };
            let a = scale_alpha(if step == 2 { 236 } else { 184 }, eff * (0.65 + 0.35 * c_wave));
            em.push_rgb(cx - half_x, cy - half_y, cx + half_x, cy + half_y, col, a);
        }
    }
}

/// Builds floating `+XP` kill popups near the bottom-center XP bar and an optional celebratory
/// golden-orange `"LEVEL UP! — LEVEL {N}"` banner across upper-center screen
/// (lane WD3-MINIMAP-HITMARKER-AND-DAMAGE-INDICATORS; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in layout, rise curve, and colors).
pub fn rects_xp_and_level_up(
    width: u32,
    height: u32,
    popups: &[XpPopupEntry],
    level_up: Option<&LevelUpBannerState>,
) -> Vec<Rect> {
    rects_xp_and_level_up_above(width, height, popups, level_up, None)
}

/// Renders floating `+XP` popups and an optional `"LEVEL UP!"` banner, lifting `+XP` popups
/// cleanly above `subtitle_top_y` when a dialogue subtitle is visible (**UNVERIFIED** host layout).
pub fn rects_xp_and_level_up_above(
    width: u32,
    height: u32,
    popups: &[XpPopupEntry],
    level_up: Option<&LevelUpBannerState>,
    subtitle_top_y: Option<f32>,
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_xp_and_level_up_above_into(&mut out, width, height, popups, level_up, subtitle_top_y);
    out
}

fn push_xp_and_level_up_above_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    popups: &[XpPopupEntry],
    level_up: Option<&LevelUpBannerState>,
    subtitle_top_y: Option<f32>,
) {
    if width == 0 || height == 0 {
        return;
    }
    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.6, 1.5);
    let start_len = out.len();
    out.reserve(popups.len().min(MAX_XP_POPUPS) * 40 + if level_up.is_some() { 160 } else { 0 });

    // 1. Live-matched `<N>xp` callout (fallback when Scaleform `UI_HUD.HUD` is absent):
    //    Confirmed live in `ORACLE-LIVE-1` (`ref_xp_popup.png`, `ref_xp_popup_t2.png`,
    //    `ref_xp_popup_t3.png`, `glacial_world_truth.json` `xp_trace`):
    //    - Text format is `"<N>xp"` (no `+` prefix, no space; digits + shorter lowercase-height `xp`).
    //    - Color is pure white `#FFFFFF` with crisp dark outline (zero dark pill background box),
    //      picking up a cyan XP-bar pulse tint as it enters the bottom-center XP bar (`t >= 0.84`).
    //    - Motion: elastic pop just below crosshair (`y ≈ 53.5%`), holds across `t = 0.0..=0.50`,
    //      swoops downward into the XP bar (`y ≈ 85.5%`) across `t = 0.50..=0.86`, and fades out
    //      across `t = 0.86..=1.0`. Clamps cleanly above `subtitle_top_y` when a subtitle is shown.
    let xp_scale = (2.0 * vp_scale).clamp(1.0, 2.8);
    let xp_glyph_h = 7.0 * xp_scale;
    let xp_pad_y = 4.0 * vp_scale;
    let xp_row_h = xp_glyph_h + xp_pad_y * 2.0;
    let mut y_end = (h * 0.855).min(h - xp_row_h - 6.0).max(4.0);
    if let Some(sub_y0) = subtitle_top_y
        && sub_y0.is_finite()
    {
        let cleared = (sub_y0 - xp_row_h - 8.0 * vp_scale).max(4.0);
        y_end = y_end.min(cleared);
    }
    let y_start = (h * 0.535).clamp(4.0, y_end);

    // Collect valid visible popups and order bottom-to-top (largest `raw_y` / oldest first) so
    // older popups closer to the XP bar claim lower slots and newer popups stack strictly above
    // with zero vertical overlap regardless of staggered ages or input slice order.
    let mut visible: Vec<(usize, u32, f32, f32, u8)> = Vec::with_capacity(popups.len().min(MAX_XP_POPUPS));
    for (idx, popup) in popups.iter().enumerate() {
        if visible.len() >= MAX_XP_POPUPS {
            break;
        }
        if popup.xp_amount == 0
            || !popup.age_s.is_finite()
            || !popup.max_age_s.is_finite()
            || popup.max_age_s <= 0.0
            || popup.age_s < 0.0
            || popup.age_s > popup.max_age_s
        {
            continue;
        }
        let t = (popup.age_s / popup.max_age_s).clamp(0.0, 1.0);
        let fade = if t <= 0.86 {
            1.0
        } else {
            ((1.0 - t) / 0.14).clamp(0.0, 1.0)
        };
        let text_a = scale_alpha(255, fade);
        if text_a == 0 {
            continue;
        }
        let raw_y = if t <= 0.50 {
            y_start
        } else if t <= 0.86 {
            let u = ((t - 0.50) / 0.36).clamp(0.0, 1.0);
            y_start + (y_end - y_start) * (u * u)
        } else {
            y_end
        };
        visible.push((idx, popup.xp_amount, t, raw_y, text_a));
    }
    visible.sort_by(|a, b| {
        b.3.total_cmp(&a.3)
            .then_with(|| b.2.total_cmp(&a.2))
            .then_with(|| a.0.cmp(&b.0))
    });

    let xp_gap = 6.0 * vp_scale;
    let mut last_top_y: Option<f32> = None;
    for (_idx, xp_amount, t, raw_py0, text_a) in visible {
        let py0 = match last_top_y {
            None => raw_py0.max(4.0),
            Some(prev_top) => {
                let stacked_py0 = raw_py0.min(prev_top - xp_row_h - xp_gap);
                if stacked_py0 < 4.0 {
                    break;
                }
                stacked_py0
            }
        };
        let py1 = (py0 + xp_row_h).min(h - 2.0);
        last_top_y = Some(py0);

        // Live `xp_trace` elastic pop across F2..F9 (`t < 0.14`: scales smoothly up then settles).
        let pop_scale = if t < 0.14 {
            let phase = (t / 0.14).clamp(0.0, 1.0);
            let bump = 4.0 * phase * (1.0 - phase);
            1.0 + 0.18 * bump
        } else if t > 0.50 {
            let shrink = ((t - 0.50) / 0.36).clamp(0.0, 1.0);
            1.0 - 0.15 * shrink
        } else {
            1.0
        };
        let num_scale = (xp_scale * pop_scale).clamp(1.0, 3.2);
        let suffix_scale = (num_scale * 0.78).max(1.0);
        let num_part = format!("{xp_amount}");
        let suffix_part = "XP";
        let num_w = text_width_5x7(&num_part, num_scale);
        let suffix_w = text_width_5x7(suffix_part, suffix_scale);
        let kerning_gap = (num_scale * 0.7).clamp(1.0, 2.5);
        let total_w = num_w + kerning_gap + suffix_w;
        let num_h = 7.0 * num_scale;
        let suffix_h = 7.0 * suffix_scale;

        let fg_rgb = if t >= 0.84 {
            XP_POPUP_CYAN_RGB
        } else {
            XP_POPUP_WHITE_RGB
        };
        let fg_col = [fg_rgb[0], fg_rgb[1], fg_rgb[2], text_a];
        let outline_col = [
            DAMAGE_SHADOW_RGB[0],
            DAMAGE_SHADOW_RGB[1],
            DAMAGE_SHADOW_RGB[2],
            scale_alpha(235, f32::from(text_a) / 255.0),
        ];

        let tx = ((w - total_w) * 0.5).clamp(4.0, (w - total_w - 4.0).max(4.0));
        let ty = py0 + ((py1 - py0) - num_h) * 0.5;
        let sx = tx + num_w + kerning_gap;
        let sy = ty + (num_h - suffix_h);
        let outline_off = (num_scale * 0.55).clamp(1.0, 2.0);
        for (ox, oy) in [
            (-outline_off, 0.0),
            (outline_off, 0.0),
            (0.0, -outline_off),
            (0.0, outline_off),
        ] {
            push_bitmap_text(out, tx + ox, ty + oy, num_scale, &num_part, outline_col);
            push_bitmap_text(out, sx + ox, sy + oy, suffix_scale, suffix_part, outline_col);
        }
        push_bitmap_text(out, tx, ty, num_scale, &num_part, fg_col);
        push_bitmap_text(out, sx, sy, suffix_scale, suffix_part, fg_col);
    }

    // 2. Celebratory golden-orange "LEVEL UP! — LEVEL {N}" banner across upper-center screen.
    if let Some(lu) = level_up
        && lu.alpha.is_finite()
        && lu.alpha > 0.0
    {
        let alpha_f = lu.alpha.clamp(0.0, 1.0);
        let title_a = scale_alpha(255, alpha_f);
        if title_a > 0 {
            let title_scale = (2.4 * vp_scale).clamp(1.2, 3.4);
            let sub_scale = (1.5 * vp_scale).clamp(1.0, 2.2);
            let title_h = 7.0 * title_scale;
            let sub_h = 7.0 * sub_scale;
            let pad_x = (24.0 * vp_scale).max(10.0);
            let pad_y = (12.0 * vp_scale).max(6.0);
            let sub_gap = (8.0 * vp_scale).max(4.0);

            let title_raw = format!("LEVEL UP! — LEVEL {}", lu.new_level);
            let sub_raw = "+1 SKILL POINT";
            let max_banner_w = (w * 0.80).max(48.0);
            let title_char_w = 6.0 * title_scale;
            let max_title_chars = (((max_banner_w - pad_x * 2.0).max(title_char_w) + title_scale) / title_char_w)
                .floor()
                .max(4.0) as usize;
            let title_fit = fit_text(&title_raw, max_title_chars);
            let title_w = text_width_5x7(&title_fit, title_scale);

            let sub_w = if lu.skill_point_awarded {
                text_width_5x7(sub_raw, sub_scale)
            } else {
                0.0
            };
            let content_w = title_w.max(sub_w);
            let banner_w = (content_w + pad_x * 2.0).clamp(120.0_f32.min(max_banner_w), max_banner_w);
            let banner_h = (pad_y * 2.0
                + title_h
                + if lu.skill_point_awarded { sub_gap + sub_h } else { 0.0 })
            .min(h * 0.35);

            let bx0 = ((w - banner_w) * 0.5).max(4.0);
            let bx1 = (bx0 + banner_w).min(w - 4.0);
            let by0 = (h * 0.13).clamp(10.0, 110.0).min((h - banner_h).max(0.0));
            let by1 = (by0 + banner_h).min(h);

            let bg_col = [LEVEL_UP_BG_RGB[0], LEVEL_UP_BG_RGB[1], LEVEL_UP_BG_RGB[2], scale_alpha(228, alpha_f)];
            let gold_col = [LEVEL_UP_GOLD_RGB[0], LEVEL_UP_GOLD_RGB[1], LEVEL_UP_GOLD_RGB[2], title_a];
            let orange_col = [
                LEVEL_UP_ORANGE_RGB[0],
                LEVEL_UP_ORANGE_RGB[1],
                LEVEL_UP_ORANGE_RGB[2],
                scale_alpha(245, alpha_f),
            ];
            let skill_col = [
                LEVEL_UP_SKILL_CYAN_RGB[0],
                LEVEL_UP_SKILL_CYAN_RGB[1],
                LEVEL_UP_SKILL_CYAN_RGB[2],
                title_a,
            ];

            // Warm dark amber backdrop + iconic golden-orange double rails & decorative side wings.
            out.push(Rect::new(bx0, by0, bx1, by1, bg_col));
            out.push(Rect::new(bx0, by0, bx1, by0 + 3.0 * vp_scale, gold_col));
            out.push(Rect::new(bx0, by0 + 3.0 * vp_scale, bx1, by0 + 5.0 * vp_scale, orange_col));
            out.push(Rect::new(bx0, by1 - 3.0 * vp_scale, bx1, by1, gold_col));
            out.push(Rect::new(bx0, by1 - 5.0 * vp_scale, bx1, by1 - 3.0 * vp_scale, orange_col));
            out.push(Rect::new(bx0, by0, bx0 + 5.0 * vp_scale, by1, orange_col));
            out.push(Rect::new(bx1 - 5.0 * vp_scale, by0, bx1, by1, orange_col));

            // Stepped golden side wings flanking the banner.
            let wing_w = (26.0 * vp_scale).min((bx0 - 6.0).max(0.0)).min((w - bx1 - 6.0).max(0.0));
            if wing_w > 4.0 {
                let mid_y = (by0 + by1) * 0.5;
                let wh = (3.0 * vp_scale).max(1.5);
                out.push(Rect::new(bx0 - wing_w, mid_y - wh, bx0 - 3.0, mid_y + wh, gold_col));
                out.push(Rect::new(bx1 + 3.0, mid_y - wh, bx1 + wing_w, mid_y + wh, gold_col));
            }

            let tx = bx0 + ((bx1 - bx0) - title_w) * 0.5;
            let ty = by0 + pad_y;
            push_shadowed_bitmap_text(out, tx, ty, title_scale, &title_fit, gold_col);

            if lu.skill_point_awarded {
                let sx = bx0 + ((bx1 - bx0) - sub_w) * 0.5;
                let sy = ty + title_h + sub_gap;
                push_shadowed_bitmap_text(out, sx, sy, sub_scale, sub_raw, skill_col);
            }
        }
    }

    clamp_rects_from(out, start_len, w, h);
}

/// Emits a hollow stepped BL2-styled diamond frame centered at `(cx, cy)`
/// (lane L6-4; **UNVERIFIED** host HUD stand-in).
fn push_hollow_waypoint_diamond(
    out: &mut Vec<OverlayRect>,
    cx: f32,
    cy: f32,
    outer_half: f32,
    ring_thickness: f32,
    ring_col: [u8; 4],
    outline_col: [u8; 4],
) {
    let steps = 11usize;
    let mid = (steps / 2) as f32;
    let row_h = (outer_half * 2.0) / (steps as f32);
    let pad_o = (ring_thickness * 0.45).clamp(0.8, 1.8);
    for i in 0..steps {
        let frac = ((i as f32) - mid).abs() / (mid + 0.35);
        let hw = (outer_half * (1.0 - frac)).max(1.0);
        let ihw = (hw - ring_thickness).max(0.0);
        let ry0 = cy - outer_half + (i as f32) * row_h;
        let ry1 = ry0 + row_h + 0.25;
        if ihw <= 0.6 {
            out.push(Rect::new(cx - hw - pad_o, ry0 - 0.5, cx + hw + pad_o, ry1 + 0.5, outline_col));
            out.push(Rect::new(cx - hw, ry0, cx + hw, ry1, ring_col));
        } else {
            // Left and right slanted edges with crisp dark outline and hollow center.
            out.push(Rect::new(cx - hw - pad_o, ry0 - 0.5, cx - ihw + pad_o, ry1 + 0.5, outline_col));
            out.push(Rect::new(cx + ihw - pad_o, ry0 - 0.5, cx + hw + pad_o, ry1 + 0.5, outline_col));
            out.push(Rect::new(cx - hw, ry0, cx - ihw, ry1, ring_col));
            out.push(Rect::new(cx + ihw, ry0, cx + hw, ry1, ring_col));
        }
    }
}

/// Emits a directional edge-chevron pointing along unit vector `(ux, uy)` outside an edge-clamped
/// waypoint diamond (lane L6-4; **UNVERIFIED** host HUD stand-in).
fn push_waypoint_edge_chevron(
    out: &mut Vec<OverlayRect>,
    tip_x: f32,
    tip_y: f32,
    ux: f32,
    uy: f32,
    scale: f32,
    fill: [u8; 4],
    outline: [u8; 4],
) {
    let px = -uy;
    let py = ux;
    let segs = 5usize;
    let arm_len = 7.5 * scale;
    let dot_r = (1.6 * scale).max(1.0);
    let out_r = dot_r + 1.0;

    // Tip pip + two symmetric swept-back chevron wings.
    out.push(Rect::new(tip_x - out_r, tip_y - out_r, tip_x + out_r, tip_y + out_r, outline));
    out.push(Rect::new(tip_x - dot_r, tip_y - dot_r, tip_x + dot_r, tip_y + dot_r, fill));
    for i in 1..=segs {
        let s = (i as f32 / segs as f32) * arm_len;
        let back_x = tip_x - ux * s;
        let back_y = tip_y - uy * s;
        let spread = s * 0.78;
        for sign in [-1.0_f32, 1.0_f32] {
            let ax = back_x + px * spread * sign;
            let ay = back_y + py * spread * sign;
            out.push(Rect::new(ax - out_r, ay - out_r, ax + out_r, ay + out_r, outline));
            out.push(Rect::new(ax - dot_r, ay - dot_r, ax + dot_r, ay + dot_r, fill));
        }
    }
}

/// Renders a clean BL2-styled 3D world-space mission waypoint diamond reticle (nested hollow
/// cyan/gold diamond frame + bright center pip) at `(wp.screen_x, wp.screen_y)` when on-screen,
/// or clamped inside a `48 px` viewport margin with a directional edge-chevron indicator when
/// off-screen, plus a distance readout (`"42m"`) directly beneath it formatted via `ow_core::fmt`
/// (lane L6-4; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host HUD stand-in).
///
/// Returns an empty vector when `vp` is invalid/zero, any coordinate/distance is non-finite, or
/// `wp.distance_m < 3.0` (so the reticle never clutters close-up interaction prompts).
pub fn rects_world_waypoint_diamond(vp: [f32; 2], wp: &WorldWaypointOverlayView) -> Vec<OverlayRect> {
    let mut out = Vec::new();
    push_world_waypoint_diamond_into(&mut out, vp, wp);
    out
}

fn push_world_waypoint_diamond_into(
    out: &mut Vec<OverlayRect>,
    vp: [f32; 2],
    wp: &WorldWaypointOverlayView,
) {
    let (w, h) = (vp[0], vp[1]);
    if !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
        || !wp.screen_x.is_finite()
        || !wp.screen_y.is_finite()
        || !wp.distance_m.is_finite()
        || wp.distance_m < WORLD_WAYPOINT_MIN_DISTANCE_M
    {
        return;
    }

    let vp_scale = (h / 720.0).clamp(0.5, 2.5);
    let margin = (WORLD_WAYPOINT_EDGE_MARGIN_PX * vp_scale)
        .min(w * 0.25)
        .min(h * 0.25);
    let min_x = margin;
    let max_x = (w - margin).max(min_x);
    let min_y = margin;
    let max_y = (h - margin).max(min_y);

    let in_safe_box = wp.on_screen
        && wp.screen_x >= min_x
        && wp.screen_x <= max_x
        && wp.screen_y >= min_y
        && wp.screen_y <= max_y;

    let (cx, cy, edge_dir) = if in_safe_box {
        (wp.screen_x, wp.screen_y, None)
    } else {
        let vcx = w * 0.5;
        let vcy = h * 0.5;
        let dx = wp.screen_x - vcx;
        let dy = wp.screen_y - vcy;
        let len = sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)) as f32;
        let (ux, uy) = if len.is_finite() && len > 1e-4 {
            (dx / len, dy / len)
        } else {
            // Directly behind camera center: dock to bottom-center edge pointing down.
            (0.0, 1.0)
        };
        let half_w = (max_x - min_x) * 0.5;
        let half_h = (max_y - min_y) * 0.5;
        let tx = if ux.abs() > 1e-5 {
            half_w / ux.abs()
        } else {
            f32::INFINITY
        };
        let ty = if uy.abs() > 1e-5 {
            half_h / uy.abs()
        } else {
            f32::INFINITY
        };
        let t_edge = tx.min(ty);
        let clamped_x = if t_edge.is_finite() {
            (vcx + ux * t_edge).clamp(min_x, max_x)
        } else {
            vcx.clamp(min_x, max_x)
        };
        let clamped_y = if t_edge.is_finite() {
            (vcy + uy * t_edge).clamp(min_y, max_y)
        } else {
            max_y
        };
        (clamped_x, clamped_y, Some((ux, uy)))
    };

    let outer_half = 12.0 * vp_scale;
    let ring_t = (2.2 * vp_scale).max(1.2);
    let inner_half = (4.2 * vp_scale).max(2.0);
    let pip_half = (1.6 * vp_scale).max(1.0);

    let (ring_col, inner_col) = if wp.is_optional {
        (WORLD_WAYPOINT_OPTIONAL_CYAN, WORLD_WAYPOINT_OPTIONAL_PIP)
    } else {
        (WORLD_WAYPOINT_PRIMARY_CYAN, WORLD_WAYPOINT_PRIMARY_GOLD)
    };

    let trimmed_label = wp.label.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let est_label_rects = trimmed_label.map_or(0, |s| s.len().min(24) * 16 + 4);
    let start_len = out.len();
    out.reserve(160 + est_label_rects);

    // 1. Nested hollow BL2 diamond reticle + equatorial wing ticks + bright center pip.
    push_hollow_waypoint_diamond(
        out,
        cx,
        cy,
        outer_half,
        ring_t,
        ring_col,
        WORLD_WAYPOINT_OUTLINE,
    );

    let wing_w = (4.0 * vp_scale).max(2.0);
    let wing_h = (1.1 * vp_scale).max(0.8);
    let wing_gap = (2.0 * vp_scale).max(1.0);
    out.push(Rect::new(
        cx - outer_half - wing_gap - wing_w - 0.8,
        cy - wing_h - 0.8,
        cx - outer_half - wing_gap + 0.8,
        cy + wing_h + 0.8,
        WORLD_WAYPOINT_OUTLINE,
    ));
    out.push(Rect::new(
        cx + outer_half + wing_gap - 0.8,
        cy - wing_h - 0.8,
        cx + outer_half + wing_gap + wing_w + 0.8,
        cy + wing_h + 0.8,
        WORLD_WAYPOINT_OUTLINE,
    ));
    out.push(Rect::new(
        cx - outer_half - wing_gap - wing_w,
        cy - wing_h,
        cx - outer_half - wing_gap,
        cy + wing_h,
        ring_col,
    ));
    out.push(Rect::new(
        cx + outer_half + wing_gap,
        cy - wing_h,
        cx + outer_half + wing_gap + wing_w,
        cy + wing_h,
        ring_col,
    ));

    push_radar_diamond(out, cx, cy, inner_half, inner_col, WORLD_WAYPOINT_OUTLINE);
    out.push(Rect::new(
        cx - pip_half,
        cy - pip_half,
        cx + pip_half,
        cy + pip_half,
        WORLD_WAYPOINT_CORE_WHITE,
    ));

    // 2. Off-screen directional edge-chevron indicator pointing toward the waypoint.
    if let Some((ux, uy)) = edge_dir {
        let chev_dist = outer_half + 10.5 * vp_scale;
        push_waypoint_edge_chevron(
            out,
            cx + ux * chev_dist,
            cy + uy * chev_dist,
            ux,
            uy,
            vp_scale,
            inner_col,
            WORLD_WAYPOINT_OUTLINE,
        );
    }

    // 3. Distance readout ("42m") directly beneath the diamond using `ow_core::fmt`.
    let dist_rounded = wp.distance_m.round().max(WORLD_WAYPOINT_MIN_DISTANCE_M);
    let dist_text = format!("{}m", fmt_f(f64::from(dist_rounded), 0));
    let dist_scale = (1.35 * vp_scale).clamp(1.0, 2.4);
    let dist_w = text_width_5x7(&dist_text, dist_scale);
    let dist_h = 7.0 * dist_scale;
    let dist_pad_x = 4.5 * vp_scale;
    let dist_pad_y = 2.5 * vp_scale;
    let pill_w = dist_w + dist_pad_x * 2.0;
    let pill_h = dist_h + dist_pad_y * 2.0;

    let mut dy0 = cy + outer_half + 5.0 * vp_scale;
    if dy0 + pill_h > h - 4.0 {
        dy0 = (h - 4.0 - pill_h).max(4.0);
    }
    let dx0 = (cx - pill_w * 0.5).clamp(4.0, (w - 4.0 - pill_w).max(4.0));
    out.push(Rect::new(dx0, dy0, dx0 + pill_w, dy0 + pill_h, WORLD_WAYPOINT_DIST_BG));
    push_shadowed_bitmap_text(
        out,
        dx0 + dist_pad_x,
        dy0 + dist_pad_y,
        dist_scale,
        &dist_text,
        WORLD_WAYPOINT_DIST_TEXT,
    );

    // 4. Optional short label cleanly centered above the diamond when supplied.
    if let Some(trimmed) = trimmed_label {
        let lbl_fit = fit_text(trimmed, 24);
        let lbl_scale = (1.15 * vp_scale).clamp(0.9, 2.0);
        let lbl_w = text_width_5x7(&lbl_fit, lbl_scale);
        let lbl_h = 7.0 * lbl_scale;
        let lbl_pad_x = 4.0 * vp_scale;
        let lbl_pad_y = 2.0 * vp_scale;
        let lbl_pw = lbl_w + lbl_pad_x * 2.0;
        let lbl_ph = lbl_h + lbl_pad_y * 2.0;
        let ly0 = (cy - outer_half - 5.0 * vp_scale - lbl_ph).max(4.0);
        let lx0 = (cx - lbl_pw * 0.5).clamp(4.0, (w - 4.0 - lbl_pw).max(4.0));
        out.push(Rect::new(lx0, ly0, lx0 + lbl_pw, ly0 + lbl_ph, WORLD_WAYPOINT_DIST_BG));
        push_shadowed_bitmap_text(
            out,
            lx0 + lbl_pad_x,
            ly0 + lbl_pad_y,
            lbl_scale,
            &lbl_fit,
            WORLD_WAYPOINT_LABEL_TEXT,
        );
    }

    // Clamp every newly emitted rectangle strictly inside `[0..=w] x [0..=h]`.
    clamp_rects_from(out, start_len, w, h);
}

fn sanitize_marker_label(label: Option<&str>) -> Option<String> {
    let trimmed = label?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut s = String::new();
    for ch in trimmed.chars() {
        if ch.is_control() {
            s.push(' ');
        } else {
            s.push(ch);
        }
    }
    let normalized = s.trim();
    if normalized.is_empty() {
        None
    } else {
        Some(fit_text(normalized, WORLD_MISSION_MARKER_LABEL_MAX_CHARS).into_owned())
    }
}

fn tint_alpha(mut c: [u8; 4], alpha_factor: f32) -> [u8; 4] {
    c[3] = scale_alpha(c[3], alpha_factor);
    c
}

/// Projects a single [`WorldMissionMarker`] through `view_proj` into viewport pixels, handling
/// behind-camera targets and frustum-edge clamping safely without ever producing non-finite
/// coordinates (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host tuning).
pub fn project_world_mission_marker(
    width: u32,
    height: u32,
    view_proj: &Mat4,
    marker: &WorldMissionMarker,
) -> Option<ProjectedWorldMissionMarker> {
    if width == 0 || height == 0 {
        return None;
    }
    if !marker.world_pos.iter().all(|v| v.is_finite())
        || !marker.distance_uu.is_finite()
        || marker.distance_uu < 0.0
    {
        return None;
    }
    let c = view_proj.apply([
        marker.world_pos[0],
        marker.world_pos[1],
        marker.world_pos[2],
        1.0,
    ]);
    if !c.iter().all(|v| v.is_finite()) {
        return None;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.5, 2.5);
    let margin = (WORLD_MISSION_MARKER_EDGE_MARGIN_PX * vp_scale)
        .min(w * 0.25)
        .min(h * 0.25);
    let min_x = margin;
    let max_x = (w - margin).max(min_x);
    let min_y = margin;
    let max_y = (h - margin).max(min_y);
    let vcx = w * 0.5;
    let vcy = h * 0.5;

    let behind_camera = c[3] <= 1e-5;
    let (on_screen, raw_dx, raw_dy, raw_x, raw_y) = if behind_camera {
        // Clip-space `(c[0], -c[1])` preserves screen-space bearing without flipping left/right
        // when dividing by a negative `w`.
        (false, c[0], -c[1], vcx + c[0], vcy - c[1])
    } else {
        let nx = c[0] / c[3];
        let ny = c[1] / c[3];
        if !nx.is_finite() || !ny.is_finite() {
            return None;
        }
        let px = (nx + 1.0) * 0.5 * w;
        let py = (1.0 - ny) * 0.5 * h;
        if !px.is_finite() || !py.is_finite() {
            return None;
        }
        let inside_ndc = (-1.0..=1.0).contains(&nx) && (-1.0..=1.0).contains(&ny);
        (inside_ndc, px - vcx, py - vcy, px, py)
    };

    let in_safe_box = on_screen
        && raw_x >= min_x
        && raw_x <= max_x
        && raw_y >= min_y
        && raw_y <= max_y;

    let (base_x, base_y, clamped_to_edge, edge_dir) = if in_safe_box {
        (raw_x, raw_y, false, None)
    } else {
        let len = sqrt_f64(f64::from(raw_dx) * f64::from(raw_dx) + f64::from(raw_dy) * f64::from(raw_dy)) as f32;
        let (ux, uy) = if len.is_finite() && len > 1e-4 {
            (raw_dx / len, raw_dy / len)
        } else {
            // Directly behind camera center: dock to bottom-center edge pointing down.
            (0.0, 1.0)
        };
        let half_w = (max_x - min_x) * 0.5;
        let half_h = (max_y - min_y) * 0.5;
        let tx = if ux.abs() > 1e-5 {
            half_w / ux.abs()
        } else {
            f32::INFINITY
        };
        let ty = if uy.abs() > 1e-5 {
            half_h / uy.abs()
        } else {
            f32::INFINITY
        };
        let t_edge = tx.min(ty);
        let cx = if t_edge.is_finite() {
            (vcx + ux * t_edge).clamp(min_x, max_x)
        } else {
            vcx.clamp(min_x, max_x)
        };
        let cy = if t_edge.is_finite() {
            (vcy + uy * t_edge).clamp(min_y, max_y)
        } else {
            max_y
        };
        (cx, cy, true, Some([ux, uy]))
    };

    let dist_uu = marker.distance_uu.max(0.0);
    let dist_m = dist_uu / WORLD_MISSION_UU_PER_METER;
    let fade_span = (WORLD_MISSION_MARKER_FADE_END_UU - WORLD_MISSION_MARKER_FADE_START_UU).max(1.0);
    let fade_t = ((dist_uu - WORLD_MISSION_MARKER_FADE_START_UU) / fade_span).clamp(0.0, 1.0);
    // Smooth distance scale attenuation; nearby markers scale slightly up, distant markers shrink to floor.
    let near_boost = if dist_uu < WORLD_MISSION_MARKER_FADE_START_UU {
        let near_t = 1.0 - (dist_uu / WORLD_MISSION_MARKER_FADE_START_UU).clamp(0.0, 1.0);
        1.0 + near_t * (WORLD_MISSION_MARKER_MAX_SCALE - 1.0) * 0.5
    } else {
        1.0
    };
    let scale = (near_boost * (1.0 - fade_t) + WORLD_MISSION_MARKER_MIN_SCALE * fade_t)
        .clamp(WORLD_MISSION_MARKER_MIN_SCALE, WORLD_MISSION_MARKER_MAX_SCALE);
    let alpha_floor = match marker.kind {
        WorldMissionMarkerKind::AvailableGiver | WorldMissionMarkerKind::ReadyTurnIn => 0.45,
        WorldMissionMarkerKind::ActiveObjective | WorldMissionMarkerKind::OptionalObjective => 0.60,
    };
    let alpha = (1.0 - fade_t * (1.0 - alpha_floor)).clamp(alpha_floor, 1.0);

    let bob_offset_px = match marker.kind {
        WorldMissionMarkerKind::AvailableGiver | WorldMissionMarkerKind::ReadyTurnIn => {
            if marker.bob_phase_sec.is_finite() {
                let angle = f64::from(marker.bob_phase_sec)
                    * core::f64::consts::TAU
                    * f64::from(WORLD_MISSION_MARKER_BOB_SPEED_HZ);
                (sin_f64(angle) as f32) * WORLD_MISSION_MARKER_BOB_AMPLITUDE_PX * vp_scale
            } else {
                0.0
            }
        }
        WorldMissionMarkerKind::ActiveObjective | WorldMissionMarkerKind::OptionalObjective => 0.0,
    };

    let screen_x = base_x.clamp(min_x, max_x);
    let screen_y = (base_y + bob_offset_px).clamp(min_y, max_y);
    if !screen_x.is_finite() || !screen_y.is_finite() {
        return None;
    }

    Some(ProjectedWorldMissionMarker {
        kind: marker.kind,
        screen_x,
        screen_y,
        distance_uu: dist_uu,
        distance_m: dist_m,
        on_screen,
        behind_camera,
        clamped_to_edge,
        edge_dir,
        scale,
        alpha,
        bob_offset_px,
        label: sanitize_marker_label(marker.label.as_deref()),
    })
}

/// Projects up to [`MAX_WORLD_MISSION_MARKERS`] world-space mission markers into a shared
/// [`WorldMissionMarkerSync`] snapshot (Wave 14 #5; **UNVERIFIED** host HUD stand-in).
pub fn project_world_mission_markers(
    width: u32,
    height: u32,
    view_proj: &Mat4,
    markers: &[WorldMissionMarker],
) -> WorldMissionMarkerSync {
    let mut projected = Vec::with_capacity(markers.len().min(MAX_WORLD_MISSION_MARKERS));
    for marker in markers.iter().take(MAX_WORLD_MISSION_MARKERS) {
        if let Some(p) = project_world_mission_marker(width, height, view_proj, marker) {
            projected.push(p);
        }
    }
    WorldMissionMarkerSync { markers: projected }
}

/// Draws a bold BL2-style exclamation mark (`!`) with soft halo and dark outline centered at `(cx, cy)`
/// (Wave 14 #5; **UNVERIFIED** host stand-in geometry).
fn push_marker_exclamation(
    out: &mut Vec<OverlayRect>,
    cx: f32,
    cy: f32,
    s: f32,
    alpha: f32,
) {
    let halo = tint_alpha(WORLD_MISSION_GIVER_HALO, alpha);
    let outline = tint_alpha(WORLD_MISSION_MARKER_OUTLINE, alpha);
    let fill = tint_alpha(WORLD_MISSION_GIVER_YELLOW, alpha);
    let highlight = tint_alpha(WORLD_MISSION_GIVER_HIGHLIGHT, alpha);

    // Subtle multi-layer soft halo behind the `!` glyph for readability against bright skies.
    let halo_r = 12.0 * s;
    out.push(Rect::new(cx - halo_r * 0.75, cy - halo_r, cx + halo_r * 0.75, cy + halo_r, halo));
    out.push(Rect::new(cx - halo_r, cy - halo_r * 0.6, cx + halo_r, cy + halo_r * 0.6, halo));

    let pad = (1.8 * s).max(1.0);
    // Tapered stem (wider at top, narrower toward bottom) across 4 vertical segments.
    let top_y = cy - 11.5 * s;
    let stem_h = 13.5 * s;
    let segs = 4usize;
    let seg_h = stem_h / (segs as f32);
    for i in 0..segs {
        let t = (i as f32) / (segs as f32);
        let hw = (3.8 * (1.0 - t) + 2.1 * t) * s;
        let ry0 = top_y + (i as f32) * seg_h;
        let ry1 = ry0 + seg_h + 0.35;
        out.push(Rect::new(cx - hw - pad, ry0 - if i == 0 { pad } else { 0.0 }, cx + hw + pad, ry1 + if i + 1 == segs { pad } else { 0.0 }, outline));
    }
    // Lower circular-ish dot outline.
    let dot_cy = cy + 8.0 * s;
    let dot_r = 2.6 * s;
    out.push(Rect::new(cx - dot_r - pad, dot_cy - dot_r - pad, cx + dot_r + pad, dot_cy + dot_r + pad, outline));

    // Bright yellow tapered stem fill.
    for i in 0..segs {
        let t = (i as f32) / (segs as f32);
        let hw = (3.8 * (1.0 - t) + 2.1 * t) * s;
        let ry0 = top_y + (i as f32) * seg_h;
        let ry1 = ry0 + seg_h + 0.35;
        out.push(Rect::new(cx - hw, ry0, cx + hw, ry1, fill));
    }
    // Crisp top specular highlight bar.
    out.push(Rect::new(cx - 2.6 * s, top_y + 0.8 * s, cx + 2.6 * s, top_y + 2.6 * s, highlight));
    // Dot fill.
    out.push(Rect::new(cx - dot_r, dot_cy - dot_r, cx + dot_r, dot_cy + dot_r, fill));
}

/// Draws a bold BL2-style gold question mark (`?`) with soft halo and dark outline centered at `(cx, cy)`
/// (Wave 14 #5; **UNVERIFIED** host stand-in geometry).
fn push_marker_question(
    out: &mut Vec<OverlayRect>,
    cx: f32,
    cy: f32,
    s: f32,
    alpha: f32,
) {
    let halo = tint_alpha(WORLD_MISSION_TURN_IN_HALO, alpha);
    let outline = tint_alpha(WORLD_MISSION_MARKER_OUTLINE, alpha);
    let fill = tint_alpha(WORLD_MISSION_TURN_IN_GOLD, alpha);
    let highlight = tint_alpha(WORLD_MISSION_TURN_IN_HIGHLIGHT, alpha);

    // Subtle soft gold halo behind the `?` glyph.
    let halo_r = 13.0 * s;
    out.push(Rect::new(cx - halo_r * 0.82, cy - halo_r, cx + halo_r * 0.82, cy + halo_r, halo));
    out.push(Rect::new(cx - halo_r, cy - halo_r * 0.65, cx + halo_r, cy + halo_r * 0.65, halo));

    let pad = (1.8 * s).max(1.0);
    // Bold `?` primitives in local scaled coords `(x0, y0, x1, y1)`.
    let parts: [(f32, f32, f32, f32); 6] = [
        // Top arch bar
        (-6.2, -11.5, 6.2, -7.2),
        // Upper-left hook cap
        (-7.4, -9.2, -3.2, -4.6),
        // Upper-right descending curve
        (3.2, -9.2, 7.6, -2.0),
        // Diagonal mid shoulder turning inward
        (-2.2, -3.8, 5.4, 0.2),
        // Lower centered neck stem
        (-2.4, -0.6, 2.4, 4.0),
        // Bottom dot
        (-2.6, 6.2, 2.6, 11.2),
    ];
    // Dark outline pass first so interior fills never get bisected.
    for &(x0, y0, x1, y1) in &parts {
        out.push(Rect::new(
            cx + x0 * s - pad,
            cy + y0 * s - pad,
            cx + x1 * s + pad,
            cy + y1 * s + pad,
            outline,
        ));
    }
    // Bright gold fill pass.
    for &(x0, y0, x1, y1) in &parts {
        out.push(Rect::new(
            cx + x0 * s,
            cy + y0 * s,
            cx + x1 * s,
            cy + y1 * s,
            fill,
        ));
    }
    // Top-arch highlight accent.
    out.push(Rect::new(
        cx - 4.4 * s,
        cy - 10.6 * s,
        cx + 4.4 * s,
        cy - 8.8 * s,
        highlight,
    ));
}

/// Renders up to [`MAX_WORLD_MISSION_MARKERS`] floating 3D world-space mission markers
/// (`AvailableGiver` `!`, `ReadyTurnIn` `?`, `ActiveObjective`, and `OptionalObjective`) with
/// distance scaling/fade, subtle vertical bob on `!`/`?`, optional label & distance readout
/// (`"XXm"`), and behind-camera / frustum-edge clamping
/// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
pub fn rects_world_mission_markers(
    width: u32,
    height: u32,
    view_proj: &Mat4,
    markers: &[WorldMissionMarker],
) -> Vec<OverlayRect> {
    let mut out = Vec::new();
    push_world_mission_markers_into(&mut out, width, height, view_proj, markers);
    out
}

fn push_world_mission_markers_into(
    out: &mut Vec<OverlayRect>,
    width: u32,
    height: u32,
    view_proj: &Mat4,
    markers: &[WorldMissionMarker],
) {
    if width == 0 || height == 0 || markers.is_empty() {
        return;
    }
    let sync = project_world_mission_markers(width, height, view_proj, markers);
    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.5, 2.5);
    let start_len = out.len();

    for m in &sync.markers {
        let s = m.scale * vp_scale;
        let cx = m.screen_x;
        let cy = m.screen_y;
        let glyph_half_h = 12.5 * s;

        match m.kind {
            WorldMissionMarkerKind::AvailableGiver => {
                push_marker_exclamation(out, cx, cy, s, m.alpha);
            }
            WorldMissionMarkerKind::ReadyTurnIn => {
                push_marker_question(out, cx, cy, s, m.alpha);
            }
            WorldMissionMarkerKind::ActiveObjective => {
                let outer_half = 12.0 * s;
                let ring_t = (2.2 * s).max(1.2);
                let inner_half = (4.2 * s).max(2.0);
                let pip_half = (1.6 * s).max(1.0);
                push_hollow_waypoint_diamond(
                    out,
                    cx,
                    cy,
                    outer_half,
                    ring_t,
                    tint_alpha(WORLD_WAYPOINT_PRIMARY_CYAN, m.alpha),
                    tint_alpha(WORLD_WAYPOINT_OUTLINE, m.alpha),
                );
                push_radar_diamond(
                    out,
                    cx,
                    cy,
                    inner_half,
                    tint_alpha(WORLD_WAYPOINT_PRIMARY_GOLD, m.alpha),
                    tint_alpha(WORLD_WAYPOINT_OUTLINE, m.alpha),
                );
                out.push(Rect::new(
                    cx - pip_half,
                    cy - pip_half,
                    cx + pip_half,
                    cy + pip_half,
                    tint_alpha(WORLD_WAYPOINT_CORE_WHITE, m.alpha),
                ));
            }
            WorldMissionMarkerKind::OptionalObjective => {
                let outer_half = 11.0 * s;
                let ring_t = (2.0 * s).max(1.1);
                let inner_half = (3.8 * s).max(1.8);
                let pip_half = (1.5 * s).max(1.0);
                push_hollow_waypoint_diamond(
                    out,
                    cx,
                    cy,
                    outer_half,
                    ring_t,
                    tint_alpha(WORLD_WAYPOINT_OPTIONAL_CYAN, m.alpha),
                    tint_alpha(WORLD_WAYPOINT_OUTLINE, m.alpha),
                );
                push_radar_diamond(
                    out,
                    cx,
                    cy,
                    inner_half,
                    tint_alpha(WORLD_WAYPOINT_OPTIONAL_PIP, m.alpha),
                    tint_alpha(WORLD_WAYPOINT_OUTLINE, m.alpha),
                );
                out.push(Rect::new(
                    cx - pip_half,
                    cy - pip_half,
                    cx + pip_half,
                    cy + pip_half,
                    tint_alpha(WORLD_WAYPOINT_CORE_WHITE, m.alpha),
                ));
            }
        }

        // Edge directional chevron when clamped to frustum edge or behind camera.
        if let Some([ux, uy]) = m.edge_dir {
            let chevron_col = match m.kind {
                WorldMissionMarkerKind::AvailableGiver => tint_alpha(WORLD_MISSION_GIVER_YELLOW, m.alpha),
                WorldMissionMarkerKind::ReadyTurnIn => tint_alpha(WORLD_MISSION_TURN_IN_GOLD, m.alpha),
                WorldMissionMarkerKind::ActiveObjective => tint_alpha(WORLD_WAYPOINT_PRIMARY_GOLD, m.alpha),
                WorldMissionMarkerKind::OptionalObjective => tint_alpha(WORLD_WAYPOINT_OPTIONAL_PIP, m.alpha),
            };
            let chev_dist = glyph_half_h + 9.0 * s;
            push_waypoint_edge_chevron(
                out,
                cx + ux * chev_dist,
                cy + uy * chev_dist,
                ux,
                uy,
                s,
                chevron_col,
                tint_alpha(WORLD_MISSION_MARKER_OUTLINE, m.alpha),
            );
        }

        // Distance readout pill beneath marker ("XXm") when >= 1 m away.
        if m.distance_m >= 1.0 {
            let dist_rounded = m.distance_m.round().max(1.0);
            let dist_text = format!("{}m", fmt_f(f64::from(dist_rounded), 0));
            let dist_scale = (1.25 * s).clamp(0.95, 2.2);
            let dist_w = text_width_5x7(&dist_text, dist_scale);
            let dist_h = 7.0 * dist_scale;
            let pad_x = 4.0 * s;
            let pad_y = 2.0 * s;
            let pill_w = dist_w + pad_x * 2.0;
            let pill_h = dist_h + pad_y * 2.0;
            let dy0 = (cy + glyph_half_h + 4.5 * s).clamp(4.0, (h - 4.0 - pill_h).max(4.0));
            let dx0 = (cx - pill_w * 0.5).clamp(4.0, (w - 4.0 - pill_w).max(4.0));
            out.push(Rect::new(
                dx0,
                dy0,
                dx0 + pill_w,
                dy0 + pill_h,
                tint_alpha(WORLD_MISSION_BADGE_BG, m.alpha),
            ));
            push_shadowed_bitmap_text(
                out,
                dx0 + pad_x,
                dy0 + pad_y,
                dist_scale,
                &dist_text,
                tint_alpha(WORLD_WAYPOINT_DIST_TEXT, m.alpha),
            );
        }

        // Optional short label cleanly centered above the marker.
        if let Some(ref lbl) = m.label {
            let lbl_scale = (1.1 * s).clamp(0.85, 1.9);
            let lbl_w = text_width_5x7(lbl, lbl_scale);
            let lbl_h = 7.0 * lbl_scale;
            let pad_x = 4.0 * s;
            let pad_y = 2.0 * s;
            let pill_w = lbl_w + pad_x * 2.0;
            let pill_h = lbl_h + pad_y * 2.0;
            let ly0 = (cy - glyph_half_h - 4.5 * s - pill_h).max(4.0);
            let lx0 = (cx - pill_w * 0.5).clamp(4.0, (w - 4.0 - pill_w).max(4.0));
            let lbl_color = match m.kind {
                WorldMissionMarkerKind::AvailableGiver => WORLD_MISSION_GIVER_YELLOW,
                WorldMissionMarkerKind::ReadyTurnIn => WORLD_MISSION_TURN_IN_GOLD,
                WorldMissionMarkerKind::ActiveObjective | WorldMissionMarkerKind::OptionalObjective => {
                    WORLD_WAYPOINT_LABEL_TEXT
                }
            };
            out.push(Rect::new(
                lx0,
                ly0,
                lx0 + pill_w,
                ly0 + pill_h,
                tint_alpha(WORLD_MISSION_BADGE_BG, m.alpha),
            ));
            push_shadowed_bitmap_text(
                out,
                lx0 + pad_x,
                ly0 + pad_y,
                lbl_scale,
                lbl,
                tint_alpha(lbl_color, m.alpha),
            );
        }
    }

    clamp_rects_from(out, start_len, w, h);
}

#[derive(Debug, Clone, Copy)]
struct ScopePalette {
    rim_rgb: [u8; 3],
    accent_rgb: [u8; 3],
    pip_rgb: [u8; 3],
    segmented_rim: bool,
}

fn scope_palette(style: ScopeReticleStyle, elem_rgb: Option<[u8; 3]>) -> ScopePalette {
    match style {
        ScopeReticleStyle::StandardCrosshair => ScopePalette {
            rim_rgb: SCOPE_STANDARD_RIM_RGB,
            accent_rgb: SCOPE_STANDARD_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_STANDARD_PIP_RGB),
            segmented_rim: false,
        },
        ScopeReticleStyle::MaliwanElemental => ScopePalette {
            rim_rgb: elem_rgb.unwrap_or(SCOPE_MALIWAN_RIM_RGB),
            accent_rgb: elem_rgb.unwrap_or(SCOPE_MALIWAN_ACCENT_RGB),
            pip_rgb: elem_rgb.unwrap_or(SCOPE_MALIWAN_ACCENT_RGB),
            segmented_rim: true,
        },
        ScopeReticleStyle::HyperionTech => ScopePalette {
            rim_rgb: SCOPE_HYPERION_RIM_RGB,
            accent_rgb: SCOPE_HYPERION_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_HYPERION_RIM_RGB),
            segmented_rim: true,
        },
        ScopeReticleStyle::JakobsClassic => ScopePalette {
            rim_rgb: SCOPE_JAKOBS_RIM_RGB,
            accent_rgb: SCOPE_JAKOBS_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_JAKOBS_PIP_RGB),
            segmented_rim: false,
        },
        ScopeReticleStyle::DahlTactical => ScopePalette {
            rim_rgb: SCOPE_DAHL_RIM_RGB,
            accent_rgb: SCOPE_DAHL_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_STANDARD_PIP_RGB),
            segmented_rim: true,
        },
        ScopeReticleStyle::VladofSniper => ScopePalette {
            rim_rgb: SCOPE_VLADOF_RIM_RGB,
            accent_rgb: SCOPE_VLADOF_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_VLADOF_RIM_RGB),
            segmented_rim: false,
        },
        ScopeReticleStyle::TorgueHeavy => ScopePalette {
            rim_rgb: SCOPE_TORGUE_RIM_RGB,
            accent_rgb: SCOPE_TORGUE_ACCENT_RGB,
            pip_rgb: elem_rgb.unwrap_or(SCOPE_TORGUE_RIM_RGB),
            segmented_rim: true,
        },
    }
}

fn push_scope_ring_segments(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    segments: usize,
    segmented_gaps: bool,
    color: [u8; 4],
) {
    if radius <= 1.0 || thickness <= 0.0 || segments == 0 || color[3] == 0 {
        return;
    }
    let half_t = (thickness * 0.5).max(0.5);
    for i in 0..segments {
        // Leave sleek symmetrical quadrant gaps on tech/segmented manufacturer bezels.
        if segmented_gaps && (i % 18 == 0 || i % 18 == 17) {
            continue;
        }
        let ang = (i as f64 / segments as f64) * std::f64::consts::TAU;
        let px = cx + (cos_f64(ang) as f32) * radius;
        let py = cy + (sin_f64(ang) as f32) * radius;
        out.push(Rect::new(px - half_t, py - half_t, px + half_t, py + half_t, color));
    }
}

fn push_scope_radial_tick(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    angle_rad: f64,
    inner_r: f32,
    outer_r: f32,
    thickness: f32,
    color: [u8; 4],
) {
    let span = (outer_r - inner_r).max(0.0);
    if span <= 0.0 || thickness <= 0.0 || color[3] == 0 {
        return;
    }
    let ux = cos_f64(angle_rad) as f32;
    let uy = sin_f64(angle_rad) as f32;
    let half_t = (thickness * 0.5).max(0.5);
    let steps = ((span / half_t.max(0.8)).ceil() as usize).clamp(2, 16);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let r = inner_r + span * t;
        let px = cx + ux * r;
        let py = cy + uy * r;
        out.push(Rect::new(px - half_t, py - half_t, px + half_t, py + half_t, color));
    }
}

/// Builds a full-screen Borderlands-style circular scoped optic reticle overlay
/// (lane WE2-BL2-SCOPED-OPTIC-RETICLE-OVERLAY; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
///
/// Renders when `state.alpha.is_finite() && state.alpha > 0.01`:
/// - smooth circular viewing aperture (`radius = min(width, height) * 0.43`) carved by 64 cosine-spaced
///   horizontal scanline bands plus solid top/bottom dark housing caps (zero opaque pixels over center);
/// - manufacturer-themed inner lens rim & bezel accents ([`ScopeReticleStyle`]);
/// - precision crosshairs, duplex outer posts, 5 mil-dot stadia ticks along the lower vertical and
///   left/right horizontal axes, and a glowing dead-center aiming pip;
/// - bottom-right in-lens zoom magnification readout (`"{}.{}X"` via integer tenths) and a right-bezel
///   vertical segmented ammo gauge driven by `state.ammo_ratio.clamp(0.0, 1.0)`.
pub fn rects_scope_overlay(width: u32, height: u32, state: &ScopeOverlayState) -> Vec<Rect> {
    let mut out = Vec::new();
    push_scope_overlay_into(&mut out, width, height, state);
    out
}

fn push_scope_overlay_into(out: &mut Vec<Rect>, width: u32, height: u32, state: &ScopeOverlayState) {
    if width == 0 || height == 0 || !state.alpha.is_finite() || state.alpha <= 0.01 {
        return;
    }
    let alpha_f = state.alpha.clamp(0.0, 1.0);
    if scale_alpha(255, alpha_f) == 0 {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let radius = w.min(h) * SCOPE_APERTURE_RADIUS_FRAC;
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }

    let elem_rgb = state.element_rgb.and_then(|rgb| {
        if rgb.iter().all(|c| c.is_finite()) {
            Some([
                linear_channel_to_srgb_u8(rgb[0]),
                linear_channel_to_srgb_u8(rgb[1]),
                linear_channel_to_srgb_u8(rgb[2]),
            ])
        } else {
            None
        }
    });
    let palette = scope_palette(state.style, elem_rgb);

    let housing_col = [
        SCOPE_HOUSING_RGB[0],
        SCOPE_HOUSING_RGB[1],
        SCOPE_HOUSING_RGB[2],
        scale_alpha(246, alpha_f),
    ];
    let bevel_col = [
        SCOPE_INNER_BEVEL_RGB[0],
        SCOPE_INNER_BEVEL_RGB[1],
        SCOPE_INNER_BEVEL_RGB[2],
        scale_alpha(96, alpha_f),
    ];
    let rim_col = [
        palette.rim_rgb[0],
        palette.rim_rgb[1],
        palette.rim_rgb[2],
        scale_alpha(214, alpha_f),
    ];
    let rim_glow_col = [
        palette.rim_rgb[0],
        palette.rim_rgb[1],
        palette.rim_rgb[2],
        scale_alpha(86, alpha_f),
    ];
    let accent_col = [
        palette.accent_rgb[0],
        palette.accent_rgb[1],
        palette.accent_rgb[2],
        scale_alpha(238, alpha_f),
    ];
    let hairline_col = [
        SCOPE_HAIRLINE_RGB[0],
        SCOPE_HAIRLINE_RGB[1],
        SCOPE_HAIRLINE_RGB[2],
        scale_alpha(234, alpha_f),
    ];
    let hairline_accent_col = [
        palette.rim_rgb[0],
        palette.rim_rgb[1],
        palette.rim_rgb[2],
        scale_alpha(152, alpha_f),
    ];
    let pip_halo_col = [
        palette.pip_rgb[0],
        palette.pip_rgb[1],
        palette.pip_rgb[2],
        scale_alpha(118, alpha_f),
    ];
    let pip_col = [
        palette.pip_rgb[0],
        palette.pip_rgb[1],
        palette.pip_rgb[2],
        scale_alpha(255, alpha_f),
    ];
    let pip_core_col = [
        palette.pip_rgb[0].saturating_add(72),
        palette.pip_rgb[1].saturating_add(72),
        palette.pip_rgb[2].saturating_add(72),
        scale_alpha(255, alpha_f),
    ];

    let start_len = out.len();
    out.reserve(512);

    // 1. Dark outer scope housing vignette framing a smooth circular viewing aperture.
    // Cosine-spaced scanline bands subdivide poles finely where dx/dy is large so the lens
    // cutout stays razor-clean with zero blocky corners and zero opaque pixels over the center.
    let y_top = (cy - radius).max(0.0);
    let y_bot = (cy + radius).min(h);
    if y_top > 0.0 {
        out.push(Rect::new(0.0, 0.0, w, y_top, housing_col));
    }
    if y_bot < h {
        out.push(Rect::new(0.0, y_bot, w, h, housing_col));
    }
    let inner_bevel_r = radius * 0.962;
    let emit_bevel = radius >= 16.0 && bevel_col[3] > 0;
    for i in 0..SCOPE_APERTURE_BANDS {
        let t0 = (i as f64 / SCOPE_APERTURE_BANDS as f64) * std::f64::consts::PI;
        let t1 = ((i + 1) as f64 / SCOPE_APERTURE_BANDS as f64) * std::f64::consts::PI;
        let by0 = cy - (f64::from(radius) * cos_f64(t0)) as f32;
        let by1 = cy - (f64::from(radius) * cos_f64(t1)) as f32;
        if by1 <= by0 {
            continue;
        }
        let tm = 0.5 * (t0 + t1);
        let half_chord = (f64::from(radius) * sin_f64(tm)).max(0.0) as f32;
        let left_x1 = (cx - half_chord).max(0.0);
        let right_x0 = (cx + half_chord).min(w);
        if left_x1 > 0.0 {
            out.push(Rect::new(0.0, by0, left_x1, by1, housing_col));
        }
        if right_x0 < w {
            out.push(Rect::new(right_x0, by0, w, by1, housing_col));
        }
        if emit_bevel {
            let dy = (0.5 * (by0 + by1) - cy).abs();
            if dy < inner_bevel_r {
                let inner_sq =
                    (f64::from(inner_bevel_r) * f64::from(inner_bevel_r) - f64::from(dy) * f64::from(dy)).max(0.0);
                let inner_chord = sqrt_f64(inner_sq) as f32;
                if half_chord > inner_chord {
                    out.push(Rect::new(cx - half_chord, by0, cx - inner_chord, by1, bevel_col));
                    out.push(Rect::new(cx + inner_chord, by0, cx + half_chord, by1, bevel_col));
                }
            } else if half_chord > 0.0 {
                out.push(Rect::new(cx - half_chord, by0, cx + half_chord, by1, bevel_col));
            }
        }
    }

    if radius < 10.0 {
        clamp_rects_from(out, start_len, w, h);
        return;
    }

    let scale = (radius / 310.0).clamp(0.25, 1.8);

    // 2. Inner lens rim & manufacturer bezel accents along the aperture perimeter.
    push_scope_ring_segments(
        out,
        cx,
        cy,
        radius,
        (3.2 * scale).clamp(1.2, 4.8),
        SCOPE_RIM_SEGMENTS,
        false,
        housing_col,
    );
    let rim_r = radius * 0.984;
    push_scope_ring_segments(
        out,
        cx,
        cy,
        rim_r,
        (4.2 * scale).clamp(1.5, 6.2),
        SCOPE_RIM_SEGMENTS,
        palette.segmented_rim,
        rim_glow_col,
    );
    push_scope_ring_segments(
        out,
        cx,
        cy,
        rim_r,
        (1.8 * scale).clamp(0.9, 3.0),
        SCOPE_RIM_SEGMENTS,
        palette.segmented_rim,
        rim_col,
    );

    // Style-specific perimeter bezel telemetry accents.
    let diag_angles = [
        std::f64::consts::FRAC_PI_4,
        3.0 * std::f64::consts::FRAC_PI_4,
        5.0 * std::f64::consts::FRAC_PI_4,
        7.0 * std::f64::consts::FRAC_PI_4,
    ];
    match state.style {
        ScopeReticleStyle::HyperionTech => {
            for &ang in &diag_angles {
                push_scope_radial_tick(
                    out,
                    cx,
                    cy,
                    ang,
                    radius * 0.90,
                    radius * 0.975,
                    (2.4 * scale).clamp(1.0, 3.8),
                    accent_col,
                );
            }
            // Subtle inner geometric tech corner brackets around 0.25 * radius.
            let b_r = radius * 0.24;
            let b_len = (11.0 * scale).clamp(3.0, 18.0);
            let b_t = (1.5 * scale).clamp(0.8, 2.4);
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let bx = cx + sx * b_r;
                let by = cy + sy * b_r;
                let hx0 = if sx < 0.0 { bx } else { bx - b_len };
                let hx1 = if sx < 0.0 { bx + b_len } else { bx };
                let vy0 = if sy < 0.0 { by } else { by - b_len };
                let vy1 = if sy < 0.0 { by + b_len } else { by };
                out.push(Rect::new(hx0, by - b_t * 0.5, hx1, by + b_t * 0.5, accent_col));
                out.push(Rect::new(bx - b_t * 0.5, vy0, bx + b_t * 0.5, vy1, accent_col));
            }
        }
        ScopeReticleStyle::MaliwanElemental => {
            // Sleek secondary elemental inner rim arc highlights.
            push_scope_ring_segments(
                out,
                cx,
                cy,
                radius * 0.952,
                (1.3 * scale).clamp(0.7, 2.2),
                36,
                true,
                accent_col,
            );
            for &ang in &diag_angles {
                let px = cx + (cos_f64(ang) as f32) * (radius * 0.28);
                let py = cy + (sin_f64(ang) as f32) * (radius * 0.28);
                let dot_r = (2.0 * scale).clamp(0.9, 3.2);
                out.push(Rect::new(px - dot_r, py - dot_r, px + dot_r, py + dot_r, accent_col));
            }
        }
        ScopeReticleStyle::JakobsClassic => {
            // Classic double antique-brass perimeter ring.
            push_scope_ring_segments(
                out,
                cx,
                cy,
                radius * 0.956,
                (1.2 * scale).clamp(0.7, 2.0),
                SCOPE_RIM_SEGMENTS,
                false,
                accent_col,
            );
        }
        ScopeReticleStyle::DahlTactical => {
            // Military 30-degree tactical bezel calibration ticks.
            for k in 0..12 {
                let ang = (k as f64 / 12.0) * std::f64::consts::TAU;
                push_scope_radial_tick(
                    out,
                    cx,
                    cy,
                    ang,
                    radius * 0.935,
                    radius * 0.978,
                    (1.8 * scale).clamp(0.9, 2.8),
                    accent_col,
                );
            }
        }
        ScopeReticleStyle::VladofSniper => {
            // Crimson sniper upper/lower bezel brackets + lower-left rangefinder curve ticks.
            for &ang in &[
                -std::f64::consts::FRAC_PI_2 - 0.16,
                -std::f64::consts::FRAC_PI_2 + 0.16,
                std::f64::consts::FRAC_PI_2 - 0.16,
                std::f64::consts::FRAC_PI_2 + 0.16,
            ] {
                push_scope_radial_tick(
                    out,
                    cx,
                    cy,
                    ang,
                    radius * 0.91,
                    radius * 0.978,
                    (2.2 * scale).clamp(1.0, 3.4),
                    accent_col,
                );
            }
            for step in 1..=4 {
                let t = step as f32 / 5.0;
                let rx = cx - radius * (0.14 + 0.22 * t);
                let ry = cy + radius * (0.36 - 0.14 * t);
                let th = (1.4 * scale).clamp(0.7, 2.2);
                let tw = (5.0 * scale).clamp(2.0, 8.0);
                out.push(Rect::new(rx - tw, ry - th, rx + tw, ry + th, accent_col));
            }
        }
        ScopeReticleStyle::TorgueHeavy => {
            // Chunky hazard-amber diagonal bezel clamps.
            for &ang in &diag_angles {
                push_scope_radial_tick(
                    out,
                    cx,
                    cy,
                    ang,
                    radius * 0.885,
                    radius * 0.978,
                    (3.4 * scale).clamp(1.4, 5.2),
                    accent_col,
                );
            }
        }
        ScopeReticleStyle::StandardCrosshair => {
            for &ang in &diag_angles {
                push_scope_radial_tick(
                    out,
                    cx,
                    cy,
                    ang,
                    radius * 0.94,
                    radius * 0.978,
                    (1.5 * scale).clamp(0.8, 2.4),
                    accent_col,
                );
            }
        }
    }

    // 3. Precision crosshairs, duplex outer posts, mil-dot stadia ticks, and dead-center aiming pip.
    let center_gap = (10.0 * scale).min(radius * 0.14).max(2.0);
    let duplex_r = radius * 0.56;
    let rim_end = radius * 0.955;
    let show_ammo_gauge = radius >= 40.0;
    let right_rim_end = if show_ammo_gauge { radius * 0.72 } else { rim_end };

    let fine_half = (0.85 * scale).clamp(0.5, 1.4);
    let post_half = match state.style {
        ScopeReticleStyle::TorgueHeavy => (2.8 * scale).clamp(1.2, 4.5),
        ScopeReticleStyle::JakobsClassic => (1.9 * scale).clamp(0.9, 3.0),
        _ => (2.2 * scale).clamp(1.0, 3.6),
    };

    // Thin inner hairlines (extending from duplex transition toward center, stopping cleanly at center_gap).
    out.push(Rect::new(cx - duplex_r, cy - fine_half, cx - center_gap, cy + fine_half, hairline_col));
    out.push(Rect::new(cx + center_gap, cy - fine_half, cx + duplex_r, cy + fine_half, hairline_col));
    out.push(Rect::new(cx - fine_half, cy - duplex_r, cx + fine_half, cy - center_gap, hairline_col));
    out.push(Rect::new(cx - fine_half, cy + center_gap, cx + fine_half, cy + duplex_r, hairline_col));

    // Subtle illuminated inner hairline accent core on hi-tech/sniper optics.
    if matches!(
        state.style,
        ScopeReticleStyle::MaliwanElemental | ScopeReticleStyle::HyperionTech | ScopeReticleStyle::VladofSniper
    ) {
        let core_half = (fine_half * 0.5).max(0.4);
        out.push(Rect::new(
            cx - duplex_r,
            cy - core_half,
            cx - center_gap,
            cy + core_half,
            hairline_accent_col,
        ));
        out.push(Rect::new(
            cx + center_gap,
            cy - core_half,
            cx + duplex_r,
            cy + core_half,
            hairline_accent_col,
        ));
        out.push(Rect::new(
            cx - core_half,
            cy + center_gap,
            cx + core_half,
            cy + duplex_r,
            hairline_accent_col,
        ));
    }

    // Heavy outer duplex posts anchoring the crosshair into the aperture bezel.
    let accent_strip = (post_half * 0.42).max(0.6);
    // Left post
    out.push(Rect::new(cx - rim_end, cy - post_half, cx - duplex_r, cy + post_half, hairline_col));
    out.push(Rect::new(
        cx - rim_end,
        cy - accent_strip,
        cx - duplex_r,
        cy + accent_strip,
        hairline_accent_col,
    ));
    // Right post (stops ahead of the right-bezel ammo gauge when shown, with a rim anchor stub behind it).
    out.push(Rect::new(cx + duplex_r, cy - post_half, cx + right_rim_end, cy + post_half, hairline_col));
    out.push(Rect::new(
        cx + duplex_r,
        cy - accent_strip,
        cx + right_rim_end,
        cy + accent_strip,
        hairline_accent_col,
    ));
    if show_ammo_gauge {
        out.push(Rect::new(cx + radius * 0.89, cy - post_half, cx + rim_end, cy + post_half, hairline_col));
        out.push(Rect::new(
            cx + radius * 0.89,
            cy - accent_strip,
            cx + rim_end,
            cy + accent_strip,
            hairline_accent_col,
        ));
    }
    // Top post
    out.push(Rect::new(cx - post_half, cy - rim_end, cx + post_half, cy - duplex_r, hairline_col));
    out.push(Rect::new(
        cx - accent_strip,
        cy - rim_end,
        cx + accent_strip,
        cy - duplex_r,
        hairline_accent_col,
    ));
    // Bottom post
    out.push(Rect::new(cx - post_half, cy + duplex_r, cx + post_half, cy + rim_end, hairline_col));
    out.push(Rect::new(
        cx - accent_strip,
        cy + duplex_r,
        cx + accent_strip,
        cy + rim_end,
        hairline_accent_col,
    ));

    // Mil-dot / rangefinder stadia ticks along lower vertical and left/right horizontal axes.
    let tick_thick_half = (0.95 * scale).clamp(0.5, 1.6);
    for i in 1..=SCOPE_STADIA_TICKS {
        let frac = i as f32 / (SCOPE_STADIA_TICKS + 1) as f32;
        let dist = center_gap + (duplex_r - center_gap) * frac;
        let is_major = i % 2 == 0;
        let v_tick_half = match state.style {
            ScopeReticleStyle::VladofSniper => ((4.5 + (i as f32) * 2.4) * scale).clamp(2.0, 22.0),
            ScopeReticleStyle::TorgueHeavy => ((if is_major { 9.5 } else { 6.5 }) * scale).clamp(2.5, 16.0),
            _ => ((if is_major { 7.5 } else { 4.8 }) * scale).clamp(2.0, 14.0),
        };
        let h_tick_half = match state.style {
            ScopeReticleStyle::TorgueHeavy => ((if is_major { 8.5 } else { 5.5 }) * scale).clamp(2.0, 14.0),
            _ => ((if is_major { 6.8 } else { 4.2 }) * scale).clamp(1.8, 12.0),
        };
        let tick_col = if is_major { accent_col } else { hairline_accent_col };

        // Lower vertical axis stadia bar (dark shadow backing + crisp illuminated tick).
        let ty = cy + dist;
        out.push(Rect::new(
            cx - v_tick_half - 0.7,
            ty - tick_thick_half - 0.5,
            cx + v_tick_half + 0.7,
            ty + tick_thick_half + 0.5,
            hairline_col,
        ));
        out.push(Rect::new(
            cx - v_tick_half,
            ty - tick_thick_half,
            cx + v_tick_half,
            ty + tick_thick_half,
            tick_col,
        ));

        // Left & right horizontal axis mil-dot ticks.
        for sx in [-1.0_f32, 1.0_f32] {
            let tx = cx + sx * dist;
            out.push(Rect::new(
                tx - tick_thick_half - 0.5,
                cy - h_tick_half - 0.7,
                tx + tick_thick_half + 0.5,
                cy + h_tick_half + 0.7,
                hairline_col,
            ));
            out.push(Rect::new(
                tx - tick_thick_half,
                cy - h_tick_half,
                tx + tick_thick_half,
                cy + h_tick_half,
                tick_col,
            ));
        }
    }

    // Dead-center glowing aiming pip (soft halo + vivid core + bright center dot).
    let pip_halo_r = (3.2 * scale).clamp(1.1, 5.2);
    let pip_r = (1.65 * scale).clamp(0.75, 2.8);
    let pip_hot_r = (pip_r * 0.48).max(0.5);
    out.push(Rect::new(
        cx - pip_halo_r,
        cy - pip_halo_r,
        cx + pip_halo_r,
        cy + pip_halo_r,
        pip_halo_col,
    ));
    out.push(Rect::new(cx - pip_r, cy - pip_r, cx + pip_r, cy + pip_r, pip_col));
    out.push(Rect::new(
        cx - pip_hot_r,
        cy - pip_hot_r,
        cx + pip_hot_r,
        cy + pip_hot_r,
        pip_core_col,
    ));

    // 4. Right inner bezel sleek vertical segmented ammo gauge driven by ammo_ratio.clamp(0.0, 1.0).
    if show_ammo_gauge {
        let safe_ammo = if state.ammo_ratio.is_finite() {
            state.ammo_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut filled_segments = ((safe_ammo * (SCOPE_AMMO_SEGMENTS as f32)) + 0.5)
            .floor()
            .clamp(0.0, SCOPE_AMMO_SEGMENTS as f32) as usize;
        if safe_ammo > 0.0 && filled_segments == 0 {
            filled_segments = 1;
        }
        let filled_rgb = if safe_ammo <= 0.25 {
            SCOPE_AMMO_LOW_RGB
        } else {
            palette.rim_rgb
        };
        let seg_filled_col = [filled_rgb[0], filled_rgb[1], filled_rgb[2], scale_alpha(236, alpha_f)];
        let seg_hi_col = [
            filled_rgb[0].saturating_add(52),
            filled_rgb[1].saturating_add(52),
            filled_rgb[2].saturating_add(52),
            scale_alpha(250, alpha_f),
        ];
        let seg_empty_col = [
            SCOPE_AMMO_EMPTY_RGB[0],
            SCOPE_AMMO_EMPTY_RGB[1],
            SCOPE_AMMO_EMPTY_RGB[2],
            scale_alpha(124, alpha_f),
        ];
        let seg_frame_col = [
            SCOPE_READOUT_BG_RGB[0],
            SCOPE_READOUT_BG_RGB[1],
            SCOPE_READOUT_BG_RGB[2],
            scale_alpha(188, alpha_f),
        ];

        let gauge_r = radius * 0.81;
        let seg_w = (10.0 * scale).clamp(3.0, 15.0);
        let seg_h = (5.4 * scale).clamp(2.0, 8.8);
        let seg_pad = (1.2 * scale).clamp(0.6, 2.0);
        let hi_w = (2.0 * scale).clamp(0.8, 3.0);

        // Segment 0 sits at the bottom of the right arc (+0.46 rad) and fills upward to -0.46 rad.
        for idx in 0..SCOPE_AMMO_SEGMENTS {
            let frac = idx as f64 / (SCOPE_AMMO_SEGMENTS - 1) as f64;
            let theta = 0.46 - frac * 0.92;
            let gx = cx + (f64::from(gauge_r) * cos_f64(theta)) as f32;
            let gy = cy + (f64::from(gauge_r) * sin_f64(theta)) as f32;
            let sx0 = gx - seg_w * 0.5;
            let sx1 = gx + seg_w * 0.5;
            let sy0 = gy - seg_h * 0.5;
            let sy1 = gy + seg_h * 0.5;
            out.push(Rect::new(
                sx0 - seg_pad,
                sy0 - seg_pad,
                sx1 + seg_pad,
                sy1 + seg_pad,
                seg_frame_col,
            ));
            if idx < filled_segments {
                out.push(Rect::new(sx0, sy0, sx1, sy1, seg_filled_col));
                out.push(Rect::new(sx0, sy0, (sx0 + hi_w).min(sx1), sy1, seg_hi_col));
            } else {
                out.push(Rect::new(sx0, sy0, sx1, sy1, seg_empty_col));
            }
        }
    }

    // 5. Bottom-right inside bezel crisp zoom readout (e.g. "2.8X") formatted with integer tenths (rule N6).
    if radius >= 55.0 {
        let safe_zoom = if state.zoom_magnification.is_finite() {
            state.zoom_magnification.clamp(0.1, 99.9)
        } else {
            1.0
        };
        let tenths = ((safe_zoom * 10.0) + 0.5) as u32;
        let zoom_text = format!("{}.{}X", tenths / 10, tenths % 10);

        let z_scale = (1.55 * scale).clamp(0.95, 2.3);
        let tw = text_width_5x7(&zoom_text, z_scale);
        let th = 7.0 * z_scale;
        let pad_x = (6.0 * scale).clamp(2.5, 9.0);
        let pad_y = (3.5 * scale).clamp(1.5, 6.0);
        let pill_w = tw + pad_x * 2.0;
        let pill_h = th + pad_y * 2.0;

        let px1 = cx + radius * 0.62;
        let py1 = cy + radius * 0.57;
        let px0 = px1 - pill_w;
        let py0 = py1 - pill_h;
        let pill_bg = [
            SCOPE_READOUT_BG_RGB[0],
            SCOPE_READOUT_BG_RGB[1],
            SCOPE_READOUT_BG_RGB[2],
            scale_alpha(190, alpha_f),
        ];
        out.push(Rect::new(px0, py0, px1, py1, pill_bg));
        out.push(Rect::new(px0, py0, px1, py0 + (1.2 * scale).clamp(0.8, 2.0), rim_col));
        out.push(Rect::new(px0, py0, px0 + (2.5 * scale).clamp(1.2, 3.8), py1, rim_col));
        push_shadowed_bitmap_text(out, px0 + pad_x, py0 + pad_y, z_scale, &zoom_text, accent_col);
    }

    clamp_rects_from(out, start_len, w, h);
}

// ------------------------------------------------------------------------------------------------
// Lane STORY-D2: Borderlands 2 Freeze-Frame Boss Intro Title Cards
// ------------------------------------------------------------------------------------------------

/// Graphic-novel splash card palette theme for Borderlands-style boss introductions
/// (lane STORY-D2; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host palettes).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BossIntroCardTheme {
    /// Crimson bandit / psycho splash palette (deep ink, vivid crimson, hazard gold).
    #[default]
    CrimsonBandit,
    /// Arctic frontier beast splash palette (glacier ink, ice cyan, warning amber).
    ArcticBeast,
    /// Incendiary bandit captain splash palette (charred soot ink, searing orange, molten yellow).
    PyroCaptain,
    /// Corporate Hyperion splash palette (slate ink, Hyperion gold, crisp silver trim).
    HyperionGold,
}

/// Calibrated sRGB hex palette for a [`BossIntroCardTheme`], derived from cooked `Mati_TCText_*`
/// linear material parameters converted to sRGB (lane P3-BOSS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BossIntroHexPalette {
    pub accent_primary: &'static str,
    pub accent_secondary: &'static str,
    pub title_text: &'static str,
    pub tagline_bg: &'static str,
    pub tagline_text: &'static str,
    pub plate_bg: &'static str,
    pub ink: &'static str,
}

/// Returns the calibrated `Mati_TCText_*` sRGB hex palette for `theme`.
pub fn boss_intro_theme_hex_colors(theme: BossIntroCardTheme) -> BossIntroHexPalette {
    match theme {
        BossIntroCardTheme::ArcticBeast => BossIntroHexPalette {
            accent_primary: "#1E82FF",
            accent_secondary: "#FF6B1A",
            title_text: "#F5FAFF",
            tagline_bg: "#101B2E",
            tagline_text: "#B8D4FF",
            plate_bg: "#0F131A",
            ink: "#060608",
        },
        BossIntroCardTheme::CrimsonBandit => BossIntroHexPalette {
            accent_primary: "#FFE624",
            accent_secondary: "#FF9E1B",
            title_text: "#F7FEFF",
            tagline_bg: "#1C1612",
            tagline_text: "#FFE624",
            plate_bg: "#121214",
            ink: "#060608",
        },
        BossIntroCardTheme::PyroCaptain => BossIntroHexPalette {
            accent_primary: "#FF4B52",
            accent_secondary: "#FFD028",
            title_text: "#FAFFFC",
            tagline_bg: "#21100C",
            tagline_text: "#FFD028",
            plate_bg: "#120A08",
            ink: "#060608",
        },
        BossIntroCardTheme::HyperionGold => BossIntroHexPalette {
            accent_primary: "#FAC424",
            accent_secondary: "#5AD0FF",
            title_text: "#FFFFFF",
            tagline_bg: "#151924",
            tagline_text: "#E8EEF6",
            plate_bg: "#0E0F14",
            ink: "#060608",
        },
    }
}

/// Staged animation channels sampled from normalized boss intro progress (`0.0..=1.0`), following
/// UNVERIFIED host phase ratios (background/letterbox punch-in, staggered
/// title entrance, delayed flavor-text punch-in synced to `_FLAVORTEXT`, and crisp unified exit).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BossIntroChoreography {
    pub bg_alpha: f32,
    pub bg_punch: f32,
    pub bar_slide: f32,
    pub title_slide_in: f32,
    pub title_drift: f32,
    pub title_alpha: f32,
    pub flavor_slide_in: f32,
    pub flavor_drift: f32,
    pub flavor_alpha: f32,
    pub exit_t: f32,
    pub freeze_alpha: f32,
}

/// Evaluates [`BossIntroChoreography`] at normalized `progress` in `0.0..=1.0`.
/// Non-finite values and boundary endpoints (`<= 0.0` or `>= 1.0`) yield zeroed channels.
pub fn boss_intro_choreography(progress: f32) -> BossIntroChoreography {
    if !progress.is_finite() || progress <= 0.0 || progress >= 1.0 {
        return BossIntroChoreography::default();
    }
    let p = progress;

    let (exit_t, out_fade) = if p <= BOSS_INTRO_TEXT_OUT_START {
        (0.0, 1.0)
    } else {
        let u = ((p - BOSS_INTRO_TEXT_OUT_START) / (1.0 - BOSS_INTRO_TEXT_OUT_START)).clamp(0.0, 1.0);
        (u * u * u, 1.0 - boss_intro_smoothstep(u))
    };

    let (bg_alpha, bg_punch, bar_slide, freeze_alpha) = if p < BOSS_INTRO_BG_IN_END {
        let u = (p / BOSS_INTRO_BG_IN_END).clamp(0.0, 1.0);
        let inv = 1.0 - u;
        let ease_out = 1.0 - inv * inv * inv;
        let smooth = boss_intro_smoothstep(u);
        (smooth, ease_out, ease_out, smooth)
    } else if p <= BOSS_INTRO_TEXT_OUT_START {
        (1.0, 1.0, 1.0, 1.0)
    } else {
        let remain = (1.0 - exit_t).clamp(0.0, 1.0);
        (out_fade, remain, remain, out_fade)
    };

    let (title_slide_in, title_drift, title_alpha) = if p <= BOSS_INTRO_TITLE_START {
        (0.0, 0.0, 0.0)
    } else if p < BOSS_INTRO_TITLE_IN_END {
        let span = (BOSS_INTRO_TITLE_IN_END - BOSS_INTRO_TITLE_START).max(1e-4);
        let u = ((p - BOSS_INTRO_TITLE_START) / span).clamp(0.0, 1.0);
        let inv = 1.0 - u;
        (1.0 - inv * inv * inv, 0.0, boss_intro_smoothstep(u))
    } else if p <= BOSS_INTRO_TEXT_OUT_START {
        let span = (BOSS_INTRO_TEXT_OUT_START - BOSS_INTRO_TITLE_IN_END).max(1e-4);
        let drift = ((p - BOSS_INTRO_TITLE_IN_END) / span).clamp(0.0, 1.0);
        (1.0, drift, 1.0)
    } else {
        (1.0, 1.0, out_fade)
    };

    let (flavor_slide_in, flavor_drift, flavor_alpha) = if p <= BOSS_INTRO_FLAVOR_START {
        (0.0, 0.0, 0.0)
    } else if p < BOSS_INTRO_FLAVOR_IN_END {
        let span = (BOSS_INTRO_FLAVOR_IN_END - BOSS_INTRO_FLAVOR_START).max(1e-4);
        let u = ((p - BOSS_INTRO_FLAVOR_START) / span).clamp(0.0, 1.0);
        let inv = 1.0 - u;
        (1.0 - inv * inv * inv, 0.0, boss_intro_smoothstep(u))
    } else if p <= BOSS_INTRO_TEXT_OUT_START {
        let span = (BOSS_INTRO_TEXT_OUT_START - BOSS_INTRO_FLAVOR_IN_END).max(1e-4);
        let drift = ((p - BOSS_INTRO_FLAVOR_IN_END) / span).clamp(0.0, 1.0);
        (1.0, drift, 1.0)
    } else {
        (1.0, 1.0, out_fade)
    };

    BossIntroChoreography {
        bg_alpha,
        bg_punch,
        bar_slide,
        title_slide_in,
        title_drift,
        title_alpha,
        flavor_slide_in,
        flavor_drift,
        flavor_alpha,
        exit_t,
        freeze_alpha,
    }
}

#[derive(Debug, Clone, Copy)]
struct BossIntroPalette {
    bar_ink_rgb: [u8; 3],
    ink_bg_rgb: [u8; 3],
    accent_primary_rgb: [u8; 3],
    accent_secondary_rgb: [u8; 3],
    title_rgb: [u8; 3],
    tagline_bg_rgb: [u8; 3],
    tagline_text_rgb: [u8; 3],
}

fn boss_intro_palette(theme: BossIntroCardTheme) -> BossIntroPalette {
    match theme {
        BossIntroCardTheme::CrimsonBandit => BossIntroPalette {
            bar_ink_rgb: BOSS_BAR_INK_RGB,
            ink_bg_rgb: BOSS_CRIMSON_INK_RGB,
            accent_primary_rgb: BOSS_CRIMSON_PRIMARY_RGB,
            accent_secondary_rgb: BOSS_CRIMSON_SECONDARY_RGB,
            title_rgb: BOSS_CRIMSON_TITLE_RGB,
            tagline_bg_rgb: BOSS_CRIMSON_TAG_BG_RGB,
            tagline_text_rgb: BOSS_CRIMSON_TAG_TEXT_RGB,
        },
        BossIntroCardTheme::ArcticBeast => BossIntroPalette {
            bar_ink_rgb: BOSS_BAR_INK_RGB,
            ink_bg_rgb: BOSS_ARCTIC_INK_RGB,
            accent_primary_rgb: BOSS_ARCTIC_PRIMARY_RGB,
            accent_secondary_rgb: BOSS_ARCTIC_SECONDARY_RGB,
            title_rgb: BOSS_ARCTIC_TITLE_RGB,
            tagline_bg_rgb: BOSS_ARCTIC_TAG_BG_RGB,
            tagline_text_rgb: BOSS_ARCTIC_TAG_TEXT_RGB,
        },
        BossIntroCardTheme::PyroCaptain => BossIntroPalette {
            bar_ink_rgb: BOSS_BAR_INK_RGB,
            ink_bg_rgb: BOSS_PYRO_INK_RGB,
            accent_primary_rgb: BOSS_PYRO_PRIMARY_RGB,
            accent_secondary_rgb: BOSS_PYRO_SECONDARY_RGB,
            title_rgb: BOSS_PYRO_TITLE_RGB,
            tagline_bg_rgb: BOSS_PYRO_TAG_BG_RGB,
            tagline_text_rgb: BOSS_PYRO_TAG_TEXT_RGB,
        },
        BossIntroCardTheme::HyperionGold => BossIntroPalette {
            bar_ink_rgb: BOSS_BAR_INK_RGB,
            ink_bg_rgb: BOSS_HYPERION_INK_RGB,
            accent_primary_rgb: BOSS_HYPERION_PRIMARY_RGB,
            accent_secondary_rgb: BOSS_HYPERION_SECONDARY_RGB,
            title_rgb: BOSS_HYPERION_TITLE_RGB,
            tagline_bg_rgb: BOSS_HYPERION_TAG_BG_RGB,
            tagline_text_rgb: BOSS_HYPERION_TAG_TEXT_RGB,
        },
    }
}

/// Specification for a Borderlands-style freeze-frame boss intro splash card
/// (lane STORY-D2; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host timing & styling).
#[derive(Debug, Clone, PartialEq)]
pub struct BossIntroCardSpec {
    pub boss_id: String,
    pub title: String,
    pub tagline: String,
    pub theme: BossIntroCardTheme,
    /// Total splash duration in seconds (default `2.8` s; **UNVERIFIED** host timing).
    pub duration_sec: f32,
}

impl BossIntroCardSpec {
    pub fn new(
        boss_id: impl Into<String>,
        title: impl Into<String>,
        tagline: impl Into<String>,
        theme: BossIntroCardTheme,
    ) -> Self {
        Self {
            boss_id: boss_id.into(),
            title: title.into(),
            tagline: tagline.into(),
            theme,
            duration_sec: BOSS_INTRO_DEFAULT_DURATION_SEC,
        }
    }

    pub fn with_duration(mut self, duration_sec: f32) -> Self {
        self.duration_sec = duration_sec;
        self
    }
}

/// Built-in early-game boss intro card specs (lane STORY-D2; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-ins). Taglines default to empty (`""`) so no invented host tagline renders;
/// `BossIntroCardSpec::tagline` remains available once localized flavor text or `Tex_TCNames_*` GPU
/// compositing is wired.
pub fn early_game_boss_intro_spec(boss_key: &str) -> Option<BossIntroCardSpec> {
    match boss_key.trim().to_ascii_lowercase().as_str() {
        "knuckle_dragger" => Some(
            BossIntroCardSpec::new(
                "knuckle_dragger",
                "KNUCKLE DRAGGER",
                String::new(),
                BossIntroCardTheme::ArcticBeast,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        "sir_hammerlock" => Some(
            BossIntroCardSpec::new(
                "sir_hammerlock",
                "SIR HAMMERLOCK",
                String::new(),
                BossIntroCardTheme::HyperionGold,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        "boom_bewm" => Some(
            BossIntroCardSpec::new(
                "boom_bewm",
                "BOOM & BEWM",
                String::new(),
                BossIntroCardTheme::CrimsonBandit,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        "captain_flynt" => Some(
            BossIntroCardSpec::new(
                "captain_flynt",
                "CAPTAIN FLYNT",
                String::new(),
                BossIntroCardTheme::PyroCaptain,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        "claptrap" => Some(
            BossIntroCardSpec::new(
                "claptrap",
                "CLAPTRAP",
                String::new(),
                BossIntroCardTheme::HyperionGold,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        "maya" => Some(
            BossIntroCardSpec::new(
                "maya",
                "MAYA",
                String::new(),
                BossIntroCardTheme::ArcticBeast,
            )
            .with_duration(BOSS_TITLE_WINDOW_SEC),
        ),
        _ => None,
    }
}

/// Frame-level render view snapshot emitted by [`BossIntroCardRuntime::active_view`] and consumed by
/// [`rects_boss_intro_card`] (lane STORY-D2; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in presentation).
#[derive(Debug, Clone, PartialEq)]
pub struct BossIntroCardView {
    pub boss_id: String,
    pub title: String,
    pub tagline: String,
    pub theme: BossIntroCardTheme,
    /// Normalized playback progress in `0.0..=1.0` (`0.0..0.18` slide-in, `0.18..0.82` hold, `0.82..1.0` exit).
    pub progress: f32,
    /// Smooth `0.0..=1.0` intensity for optional combat slowdown / freeze-frame presentation during mid-card hold.
    pub freeze_alpha: f32,
}

fn boss_intro_smoothstep(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Stateful runtime driving a Borderlands-style freeze-frame boss intro splash card
/// (lane STORY-D2; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host timing & freeze curve).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BossIntroCardRuntime {
    spec: Option<BossIntroCardSpec>,
    elapsed_sec: f32,
    active: bool,
}

impl BossIntroCardRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts (or restarts) a boss intro splash card animation at `elapsed_sec = 0.0`.
    /// Non-finite or non-positive `spec.duration_sec` falls back safely to [`BOSS_INTRO_DEFAULT_DURATION_SEC`].
    pub fn trigger(&mut self, mut spec: BossIntroCardSpec) {
        if !spec.duration_sec.is_finite() || spec.duration_sec <= 0.0 {
            spec.duration_sec = BOSS_INTRO_DEFAULT_DURATION_SEC;
        }
        self.spec = Some(spec);
        self.elapsed_sec = 0.0;
        self.active = true;
    }

    /// Immediately cancels any active boss intro splash card.
    pub fn clear(&mut self) {
        self.spec = None;
        self.elapsed_sec = 0.0;
        self.active = false;
    }

    /// Advances the active splash card by `dt_sec`, ignoring non-finite or non-positive deltas and
    /// deactivating cleanly once `elapsed_sec >= duration_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        if !self.active || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let Some(spec) = self.spec.as_ref() else {
            self.active = false;
            return;
        };
        let duration = if spec.duration_sec.is_finite() && spec.duration_sec > 0.0 {
            spec.duration_sec
        } else {
            BOSS_INTRO_DEFAULT_DURATION_SEC
        };
        self.elapsed_sec += dt_sec;
        if !self.elapsed_sec.is_finite() || self.elapsed_sec >= duration {
            self.elapsed_sec = duration;
            self.active = false;
            self.spec = None;
        }
    }

    pub fn is_active(&self) -> bool {
        self.active && self.spec.is_some()
    }

    pub fn elapsed_sec(&self) -> f32 {
        self.elapsed_sec
    }

    /// Normalized progress in `0.0..=1.0` while active, or `0.0` when idle.
    pub fn progress(&self) -> f32 {
        let Some(spec) = self.spec.as_ref().filter(|_| self.active) else {
            return 0.0;
        };
        let duration = if spec.duration_sec.is_finite() && spec.duration_sec > 0.0 {
            spec.duration_sec
        } else {
            BOSS_INTRO_DEFAULT_DURATION_SEC
        };
        (self.elapsed_sec / duration).clamp(0.0, 1.0)
    }

    /// Smooth `0.0..=1.0` intensity for optional brief combat slowdown / freeze-frame presentation
    /// peaking across the mid-card hold (`0.18..=0.82`).
    pub fn freeze_frame_alpha(&self) -> f32 {
        if !self.is_active() {
            return 0.0;
        }
        let p = self.progress();
        let raw = if p < BOSS_INTRO_SLIDE_IN_END {
            boss_intro_smoothstep(p / BOSS_INTRO_SLIDE_IN_END)
        } else if p <= BOSS_INTRO_HOLD_END {
            1.0
        } else if p < 1.0 {
            1.0 - boss_intro_smoothstep((p - BOSS_INTRO_HOLD_END) / (1.0 - BOSS_INTRO_HOLD_END))
        } else {
            0.0
        };
        raw.clamp(0.0, 1.0)
    }

    /// Returns `true` on the tick where normalized playback crosses [`BOSS_INTRO_FLAVOR_START`]
    /// (`prev_progress < BOSS_INTRO_FLAVOR_START <= self.progress()`), allowing callers to fire
    /// the delayed `_FLAVORTEXT` audio sting in sync with the flavor-text punch-in.
    pub fn just_crossed_flavor_beat(&self, prev_progress: f32) -> bool {
        if !self.is_active() || !prev_progress.is_finite() || prev_progress < 0.0 {
            return false;
        }
        let cur = self.progress();
        prev_progress < BOSS_INTRO_FLAVOR_START && cur >= BOSS_INTRO_FLAVOR_START
    }

    /// Returns the current renderable view snapshot when active, or `None` when idle.
    pub fn active_view(&self) -> Option<BossIntroCardView> {
        let spec = self.spec.as_ref().filter(|_| self.active)?;
        Some(BossIntroCardView {
            boss_id: spec.boss_id.clone(),
            title: spec.title.clone(),
            tagline: spec.tagline.clone(),
            theme: spec.theme,
            progress: self.progress(),
            freeze_alpha: self.freeze_frame_alpha(),
        })
    }
}

/// Emits a slanted/stepped graphic-novel parallelogram slab built from horizontal scanline bands.
#[allow(clippy::too_many_arguments)]
fn push_slanted_slab(
    out: &mut Vec<Rect>,
    x0_top: f32,
    x1_top: f32,
    x0_bot: f32,
    x1_bot: f32,
    y0: f32,
    y1: f32,
    slices: usize,
    color: [u8; 4],
) {
    if slices == 0 || y1 <= y0 || color[3] == 0 {
        return;
    }
    let span_y = y1 - y0;
    let inv = 1.0 / (slices as f32);
    for i in 0..slices {
        let t0 = (i as f32) * inv;
        let t1 = ((i + 1) as f32) * inv;
        let tm = 0.5 * (t0 + t1);
        let lx = x0_top + (x0_bot - x0_top) * tm;
        let rx = x1_top + (x1_bot - x1_top) * tm;
        if rx > lx {
            out.push(Rect::new(lx, y0 + span_y * t0, rx, y0 + span_y * t1, color));
        }
    }
}

/// Emits bold comic-book inked drop-shadowed boss title glyphs.
#[allow(clippy::too_many_arguments)]
fn push_boss_title_text(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    scale: f32,
    text: &str,
    title_col: [u8; 4],
    ink_rgb: [u8; 3],
    accent_rgb: [u8; 3],
    alpha_f: f32,
) {
    let deep_off = (scale * 0.85).clamp(1.5, 6.0);
    let accent_off = (scale * 0.42).clamp(0.8, 3.0);
    let shadow_a = scale_alpha(232, alpha_f);
    let accent_a = scale_alpha(190, alpha_f);
    if shadow_a > 0 {
        push_bitmap_text(
            out,
            x0 + deep_off,
            y0 + deep_off,
            scale,
            text,
            [ink_rgb[0], ink_rgb[1], ink_rgb[2], shadow_a],
        );
    }
    if accent_a > 0 {
        push_bitmap_text(
            out,
            x0 + accent_off,
            y0 + accent_off,
            scale,
            text,
            [accent_rgb[0], accent_rgb[1], accent_rgb[2], accent_a],
        );
    }
    push_bitmap_text(out, x0, y0, scale, text, title_col);
}

/// Builds a Borderlands-style graphic-novel freeze-frame boss intro splash card
/// (lanes STORY-D2 & P3-BOSS; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
///
/// Renders:
/// - subtle freeze-frame comic vignette wash scaled by `view.freeze_alpha` (no vertical sidebars);
/// - 100% opaque solid matte black widescreen top and bottom letterbox bars with theme accent rules;
/// - a dramatic slanted/stepped comic-ink and `Mati_TCText_*`-calibrated accent title banner driven
///   by [`boss_intro_choreography`] (`InterpData_1` staggered title -> delayed flavor-text punch-in);
/// - a contrasting slanted tagline sub-strip entering independently at [`BOSS_INTRO_FLAVOR_START`].
///
/// Strictly clamps all emitted [`Rect`] coordinates inside `[0, width] x [0, height]` and returns an
/// empty `Vec` on zero viewport, blank title, or non-finite / out-of-range progress.
pub fn rects_boss_intro_card(width: u32, height: u32, view: &BossIntroCardView) -> Vec<Rect> {
    let mut out = Vec::new();
    push_boss_intro_card_into(&mut out, width, height, view);
    out
}

fn push_boss_intro_card_into(out: &mut Vec<Rect>, width: u32, height: u32, view: &BossIntroCardView) {
    let clean_title = view.title.trim();
    if width == 0
        || height == 0
        || clean_title.is_empty()
        || !view.progress.is_finite()
        || !(0.0..=1.0).contains(&view.progress)
    {
        return;
    }

    let choreo = boss_intro_choreography(view.progress);
    if scale_alpha(255, choreo.bg_alpha) == 0
        && scale_alpha(255, choreo.title_alpha) == 0
        && scale_alpha(255, choreo.flavor_alpha) == 0
    {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.25, 1.8);
    let palette = boss_intro_palette(view.theme);

    // 100% opaque solid matte black letterbox bars ([0.03, 0.03, 0.04, 1.0] -> [8, 8, 10, 255]).
    let bar_ink_col = [
        palette.bar_ink_rgb[0],
        palette.bar_ink_rgb[1],
        palette.bar_ink_rgb[2],
        255,
    ];
    let bar_rule_col = [
        palette.accent_primary_rgb[0],
        palette.accent_primary_rgb[1],
        palette.accent_primary_rgb[2],
        scale_alpha(252, choreo.bg_alpha),
    ];

    let title_alpha_f = choreo.title_alpha;
    let ink_bg_col = [
        palette.ink_bg_rgb[0],
        palette.ink_bg_rgb[1],
        palette.ink_bg_rgb[2],
        scale_alpha(242, title_alpha_f),
    ];
    let drop_ink_col = [
        palette.bar_ink_rgb[0],
        palette.bar_ink_rgb[1],
        palette.bar_ink_rgb[2],
        scale_alpha(206, title_alpha_f),
    ];
    let accent_primary_col = [
        palette.accent_primary_rgb[0],
        palette.accent_primary_rgb[1],
        palette.accent_primary_rgb[2],
        scale_alpha(252, title_alpha_f),
    ];
    let accent_secondary_col = [
        palette.accent_secondary_rgb[0],
        palette.accent_secondary_rgb[1],
        palette.accent_secondary_rgb[2],
        scale_alpha(246, title_alpha_f),
    ];
    let title_col = [
        palette.title_rgb[0],
        palette.title_rgb[1],
        palette.title_rgb[2],
        scale_alpha(255, title_alpha_f),
    ];

    let flavor_alpha_f = choreo.flavor_alpha;
    let tag_drop_col = [
        palette.bar_ink_rgb[0],
        palette.bar_ink_rgb[1],
        palette.bar_ink_rgb[2],
        scale_alpha(206, flavor_alpha_f),
    ];
    let tag_bg_col = [
        palette.tagline_bg_rgb[0],
        palette.tagline_bg_rgb[1],
        palette.tagline_bg_rgb[2],
        scale_alpha(244, flavor_alpha_f),
    ];
    let tag_accent_col = [
        palette.accent_secondary_rgb[0],
        palette.accent_secondary_rgb[1],
        palette.accent_secondary_rgb[2],
        scale_alpha(246, flavor_alpha_f),
    ];
    let tag_text_col = [
        palette.tagline_text_rgb[0],
        palette.tagline_text_rgb[1],
        palette.tagline_text_rgb[2],
        scale_alpha(255, flavor_alpha_f),
    ];

    let start_len = out.len();
    out.reserve(512);

    // 1. Subtle freeze-frame comic wash so the frozen boss stays readable behind the splash card.
    let freeze_f = if view.freeze_alpha.is_finite() {
        view.freeze_alpha.clamp(0.0, 1.0)
    } else {
        0.0
    } * choreo.bg_alpha;
    let wash_a = scale_alpha(40, freeze_f);
    if wash_a > 0 {
        out.push(Rect::new(
            0.0,
            0.0,
            w,
            h,
            [palette.ink_bg_rgb[0], palette.ink_bg_rgb[1], palette.ink_bg_rgb[2], wash_a],
        ));
    }

    // 2. Iconic widescreen cinematic letterbox bars (100% opaque solid matte black) with theme
    //    accent rules and crisp white inner tick (aligned with `hud_movie.rs` & cooked
    //    `Prop_TitleCard_02`; `ORACLE-LIVE-1` `ref_kd_intro.png` captured live revisit combat
    //    showing `01 Knuckle Dragger` overhead nameplate rather than the one-shot Chapter 1
    //    Matinee splash, so title-card framing remains **UNVERIFIED** live).
    let bar_h_max = h * 0.18;
    let bar_h_full = (h * BOSS_BAR_FRACTION).clamp(14.0_f32.min(bar_h_max), bar_h_max);
    let bar_h = (bar_h_full * choreo.bar_slide).clamp(0.0, h * 0.22);
    let rule_h = (3.0 * vp_scale).clamp(1.0, 4.5);
    let tick_h = (1.5 * vp_scale).clamp(0.8, 2.5);
    if bar_h >= 1.0 {
        out.push(Rect::new(0.0, 0.0, w, bar_h, bar_ink_col));
        out.push(Rect::new(0.0, h - bar_h, w, h, bar_ink_col));
        if bar_rule_col[3] > 0 {
            let eff_rule = rule_h.min(bar_h);
            out.push(Rect::new(0.0, bar_h - eff_rule, w, bar_h, bar_rule_col));
            out.push(Rect::new(0.0, h - bar_h, w, h - bar_h + eff_rule, bar_rule_col));
            let tick_a = scale_alpha(216, choreo.bg_alpha);
            if bar_h > eff_rule + tick_h && tick_a > 0 {
                let tick_col = [255, 255, 255, tick_a];
                out.push(Rect::new(0.0, bar_h - eff_rule - tick_h, w, bar_h - eff_rule, tick_col));
                out.push(Rect::new(0.0, h - bar_h + eff_rule, w, h - bar_h + eff_rule + tick_h, tick_col));
            }
        }
    }

    // 3. Oversized boss title & tagline metrics (dynamically scaled so tiny viewports never clip).
    let upper_title = clean_title.to_ascii_uppercase();
    let clean_tagline = view.tagline.trim();
    let upper_tagline = clean_tagline.to_ascii_uppercase();
    let has_tagline = !upper_tagline.is_empty();

    let pad_x = (22.0 * vp_scale).clamp(6.0, 40.0);
    let pad_y = (14.0 * vp_scale).clamp(4.0, 26.0);
    let left_stripe_w = (12.0 * vp_scale).clamp(3.0, 22.0);
    let slant_dx = (28.0 * vp_scale).clamp(8.0, 50.0);
    let flare_w = (14.0 * vp_scale).clamp(4.0, 24.0);
    let bevel_w = (5.0 * vp_scale).clamp(1.5, 9.0);
    let max_banner_w = (w * 0.68).max(64.0);
    let max_title_inner_w = (max_banner_w - left_stripe_w - pad_x * 2.0 - slant_dx * 0.6).max(24.0);

    let min_title_scale = (1.1 * vp_scale).max(1.0);
    let mut title_scale = (5.2 * vp_scale).clamp(1.6, 9.2);
    let raw_title_w = text_width_5x7(&upper_title, title_scale);
    if raw_title_w > max_title_inner_w && raw_title_w > 0.0 {
        title_scale = (title_scale * (max_title_inner_w / raw_title_w)).max(min_title_scale);
    }
    let title_char_adv = 6.0 * title_scale;
    let max_title_chars = (((max_title_inner_w + title_scale) / title_char_adv).floor().max(3.0) as usize).min(64);
    let fitted_title = fit_text(&upper_title, max_title_chars);
    let title_w = text_width_5x7(&fitted_title, title_scale);
    let title_h = 7.0 * title_scale;

    let banner_h = (title_h + pad_y * 2.0).min(h * 0.24).max(title_h + 6.0);
    let banner_w = (left_stripe_w + pad_x * 2.0 + title_w + slant_dx * 0.5).clamp((w * 0.28).min(max_banner_w), max_banner_w);

    let tag_pad_x = (14.0 * vp_scale).clamp(4.0, 26.0);
    let tag_pad_y = (6.0 * vp_scale).clamp(2.0, 12.0);
    let tag_tab_w = (8.0 * vp_scale).clamp(2.5, 14.0);
    let tag_slant_dx = (16.0 * vp_scale).clamp(5.0, 28.0);
    let max_tag_banner_w = (w * 0.62).max(56.0);
    let max_tag_inner_w = (max_tag_banner_w - tag_tab_w - tag_pad_x * 2.0 - tag_slant_dx * 0.6).max(20.0);

    let min_tag_scale = (0.95 * vp_scale).max(1.0);
    let mut tag_scale = (2.05 * vp_scale).clamp(1.0, 3.6);
    if has_tagline {
        let raw_tag_w = text_width_5x7(&upper_tagline, tag_scale);
        if raw_tag_w > max_tag_inner_w && raw_tag_w > 0.0 {
            tag_scale = (tag_scale * (max_tag_inner_w / raw_tag_w)).max(min_tag_scale);
        }
    }
    let tag_char_adv = 6.0 * tag_scale;
    let max_tag_chars = (((max_tag_inner_w + tag_scale) / tag_char_adv).floor().max(4.0) as usize).min(96);
    let fitted_tagline = if has_tagline {
        fit_text(&upper_tagline, max_tag_chars)
    } else {
        Cow::Borrowed("")
    };
    let tag_w = text_width_5x7(&fitted_tagline, tag_scale);
    let tag_h = 7.0 * tag_scale;
    let tag_strip_h = if has_tagline { tag_h + tag_pad_y * 2.0 } else { 0.0 };
    let tag_gap = if has_tagline { (5.0 * vp_scale).clamp(2.0, 9.0) } else { 0.0 };
    let total_stack_h = banner_h + tag_gap + tag_strip_h;

    // Anchor banner stack in lower-left / mid-left third safely inside the letterbox frame.
    let min_y = bar_h_full + (8.0 * vp_scale).clamp(2.0, 14.0);
    let max_y = (h - bar_h_full - total_stack_h - (10.0 * vp_scale).clamp(3.0, 18.0)).max(min_y);
    let banner_y0 = (h * 0.56).clamp(min_y, max_y);
    let banner_y1 = (banner_y0 + banner_h)
        .min(h - bar_h_full.min(h * 0.15))
        .max(banner_y0);
    if banner_y1 <= banner_y0 {
        clamp_rects_from(out, start_len, w, h);
        return;
    }

    // Staged horizontal choreography driven by `boss_intro_choreography(view.progress)`.
    let rest_x0 = (w * 0.045).clamp(6.0, 88.0);
    let off_left_x = -(banner_w + slant_dx + flare_w + 18.0 * vp_scale);
    let drift_px = choreo.title_drift * (8.0 * vp_scale).clamp(1.5, 14.0);
    let exit_shift = choreo.exit_t * (banner_w * 0.65 + rest_x0 + slant_dx);
    let banner_x0 = off_left_x + (rest_x0 - off_left_x) * choreo.title_slide_in + drift_px - exit_shift;

    // 4. Dramatic slanted/stepped comic-ink and accent title banner.
    if scale_alpha(255, title_alpha_f) > 0 {
        let left_slant = slant_dx * 0.28;
        let x0_top = banner_x0 + left_slant;
        let x0_bot = banner_x0;
        let x1_top = banner_x0 + banner_w + slant_dx;
        let x1_bot = banner_x0 + banner_w;
        let drop_off_x = (7.0 * vp_scale).clamp(2.0, 13.0);
        let drop_off_y = (6.0 * vp_scale).clamp(2.0, 11.0);

        // Offset heavy comic-ink drop-plate behind the banner.
        push_slanted_slab(
            out,
            x0_top + drop_off_x,
            x1_top + flare_w + drop_off_x,
            x0_bot + drop_off_x,
            x1_bot + flare_w + drop_off_x,
            banner_y0 + drop_off_y,
            banner_y1 + drop_off_y,
            BOSS_INTRO_SLANT_SLICES,
            drop_ink_col,
        );

        // Saturated primary accent slash extending past the slanted right cut.
        push_slanted_slab(
            out,
            x0_top - (2.0 * vp_scale).clamp(1.0, 4.0),
            x1_top + flare_w,
            x0_bot - (2.0 * vp_scale).clamp(1.0, 4.0),
            x1_bot + flare_w,
            banner_y0 - (2.0 * vp_scale).clamp(1.0, 4.0),
            banner_y1 + (2.0 * vp_scale).clamp(1.0, 4.0),
            BOSS_INTRO_SLANT_SLICES,
            accent_primary_col,
        );

        // Crisp secondary highlight slash tucked along the slanted leading edge.
        push_slanted_slab(
            out,
            x1_top - bevel_w,
            x1_top + bevel_w,
            x1_bot - bevel_w,
            x1_bot + bevel_w,
            banner_y0,
            banner_y1,
            BOSS_INTRO_SLANT_SLICES,
            accent_secondary_col,
        );

        // Main deep-ink slanted banner body.
        push_slanted_slab(
            out,
            x0_top,
            x1_top,
            x0_bot,
            x1_bot,
            banner_y0,
            banner_y1,
            BOSS_INTRO_SLANT_SLICES,
            ink_bg_col,
        );

        // Bold left anchor accent stripe + razor secondary inner edge.
        push_slanted_slab(
            out,
            x0_top,
            x0_top + left_stripe_w,
            x0_bot,
            x0_bot + left_stripe_w,
            banner_y0,
            banner_y1,
            BOSS_INTRO_SLANT_SLICES,
            accent_primary_col,
        );
        let inner_trim = (2.5 * vp_scale).clamp(1.0, 4.5);
        push_slanted_slab(
            out,
            x0_top + left_stripe_w,
            x0_top + left_stripe_w + inner_trim,
            x0_bot + left_stripe_w,
            x0_bot + left_stripe_w + inner_trim,
            banner_y0,
            banner_y1,
            BOSS_INTRO_SLANT_SLICES,
            accent_secondary_col,
        );

        // Graphic-novel kinetic speed lines trailing off the right slanted cut.
        let speed_a = scale_alpha(205, title_alpha_f);
        if speed_a > 0 {
            let speed_col = [
                palette.accent_secondary_rgb[0],
                palette.accent_secondary_rgb[1],
                palette.accent_secondary_rgb[2],
                speed_a,
            ];
            let speed_h = (2.2 * vp_scale).clamp(1.0, 4.0);
            let speed_rows = [
                (0.22_f32, 54.0_f32 * vp_scale),
                (0.50_f32, 34.0_f32 * vp_scale),
                (0.76_f32, 46.0_f32 * vp_scale),
            ];
            for (frac_y, len) in speed_rows {
                let sy = banner_y0 + (banner_y1 - banner_y0) * frac_y;
                let edge_x = (x1_top + (x1_bot - x1_top) * frac_y) + flare_w + (5.0 * vp_scale).clamp(2.0, 9.0);
                out.push(Rect::new(edge_x, sy - speed_h * 0.5, edge_x + len, sy + speed_h * 0.5, speed_col));
            }
        }

        // 5. Oversized crisp drop-shadowed boss title inside the dark ink slab.
        let title_x = x0_bot + left_stripe_w + pad_x;
        let title_y = banner_y0 + ((banner_y1 - banner_y0) - title_h) * 0.5;
        push_boss_title_text(
            out,
            title_x,
            title_y,
            title_scale,
            &fitted_title,
            title_col,
            palette.bar_ink_rgb,
            palette.accent_primary_rgb,
            title_alpha_f,
        );
    }

    // 6. Contrasting slanted tagline sub-strip punching in independently at BOSS_INTRO_FLAVOR_START.
    if has_tagline && !fitted_tagline.is_empty() && scale_alpha(255, flavor_alpha_f) > 0 {
        let tag_y0 = banner_y1 + tag_gap;
        let tag_y1 = tag_y0 + tag_strip_h;
        let tag_w_total = (tag_tab_w + tag_pad_x * 2.0 + tag_w + tag_slant_dx * 0.5)
            .clamp((w * 0.20).min(max_tag_banner_w), max_tag_banner_w);
        let tag_rest_x0 = rest_x0 + left_stripe_w * 0.85;
        let tag_off_left_x = -(tag_w_total + tag_slant_dx + 18.0 * vp_scale);
        let tag_drift_px = choreo.flavor_drift * (6.0 * vp_scale).clamp(1.0, 11.0);
        let tag_exit_shift = choreo.exit_t * (tag_w_total * 0.65 + tag_rest_x0 + tag_slant_dx);
        let tag_x0 = tag_off_left_x + (tag_rest_x0 - tag_off_left_x) * choreo.flavor_slide_in + tag_drift_px - tag_exit_shift;
        let tag_left_slant = tag_slant_dx * 0.28;
        let tx0_top = tag_x0 + tag_left_slant;
        let tx0_bot = tag_x0;
        let tx1_top = tag_x0 + tag_w_total + tag_slant_dx;
        let tx1_bot = tag_x0 + tag_w_total;
        let t_drop = (4.0 * vp_scale).clamp(1.5, 7.0);

        push_slanted_slab(
            out,
            tx0_top + t_drop,
            tx1_top + t_drop,
            tx0_bot + t_drop,
            tx1_bot + t_drop,
            tag_y0 + t_drop,
            tag_y1 + t_drop,
            BOSS_INTRO_TAG_SLANT_SLICES,
            tag_drop_col,
        );
        push_slanted_slab(
            out,
            tx0_top,
            tx1_top,
            tx0_bot,
            tx1_bot,
            tag_y0,
            tag_y1,
            BOSS_INTRO_TAG_SLANT_SLICES,
            tag_bg_col,
        );
        push_slanted_slab(
            out,
            tx0_top,
            tx0_top + tag_tab_w,
            tx0_bot,
            tx0_bot + tag_tab_w,
            tag_y0,
            tag_y1,
            BOSS_INTRO_TAG_SLANT_SLICES,
            tag_accent_col,
        );

        let tag_text_x = tx0_bot + tag_tab_w + tag_pad_x;
        let tag_text_y = tag_y0 + (tag_strip_h - tag_h) * 0.5;
        let light_tagline_text = palette.tagline_text_rgb[0] > 128
            || palette.tagline_text_rgb[1] > 128
            || palette.tagline_text_rgb[2] > 128;
        if light_tagline_text {
            push_shadowed_bitmap_text(out, tag_text_x, tag_text_y, tag_scale, &fitted_tagline, tag_text_col);
        } else {
            push_bitmap_text(out, tag_text_x, tag_text_y, tag_scale, &fitted_tagline, tag_text_col);
        }
    }

    clamp_rects_from(out, start_len, w, h);
}

// ------------------------------------------------------------------------------------------------
// Lane WF1: Native BL2 Scaleform Weapon Scope Driver (`UI_Scopes.Scopes`, Ruffle 0.7.1)
// ------------------------------------------------------------------------------------------------

/// Clean-room verification record note for [`Bl2ScopeMovieDriver`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
pub const SCOPE_MOVIE_RECORD: &str =
    "observed UI_Scopes.Scopes & UI_Scopes.Scopes_Definition in Startup.upk and WeaponScopeGFxMovie.InitializeFromWeapon in WillowGame.upk; host frame sync and fallback mappings UNVERIFIED in live game";

/// Reference stage width in pixels matching `UI_Scopes.Scopes` (`1280x720`).
pub const SCOPE_STAGE_WIDTH: u32 = 1280;

/// Reference stage height in pixels matching `UI_Scopes.Scopes` (`1280x720`).
pub const SCOPE_STAGE_HEIGHT: u32 = 720;

/// Virtual movie path used when staging `UI_Scopes.Scopes` inside [`RuffleMoviePlayer`].
pub const SCOPE_VIRTUAL_PATH: &str = "UI_Scopes/Scopes.swf";

/// Maximum pre-warm frames stepped at 24 fps while booting `UI_Scopes.Scopes`
/// (**UNVERIFIED** host bound).
pub const SCOPE_PREWARM_FRAMES: u32 = 16;

/// Settle frames stepped after boot or state changes before returning to 0-AVM1-call idle caching
/// (**UNVERIFIED** host choice).
pub const SCOPE_SETTLE_FRAMES: u8 = 4;

/// Settled open frame index in `UI_Scopes.Scopes` (root frame 1 `"in"` tweens into frame 4 `stop()`).
const SCOPE_OPEN_SETTLED_FRAME: f64 = 4.0;

/// Root frame label in `UI_Scopes.Scopes` that removes `scope` and overscan mask (frame 18 `stop()`).
const SCOPE_OFF_FRAME_LABEL: &str = "off";

/// Root frame label in `UI_Scopes.Scopes` that places `scope` (frame 1).
const SCOPE_IN_FRAME_LABEL: &str = "in";

/// Positive AVM1 `attachMovie` depth used when attaching modular scope parts onto `scope.*`
/// containers (replaces any prior instance cleanly without clobbering depth-1 overscan border).
const SCOPE_ATTACH_DEPTH: f64 = 10.0;

/// Elemental badge frame selector for `scope.housing.MyScopeHousingInstance.elemental`
/// (observed in `UI_Scopes.Scopes` and `WillowGame.upk` `WeaponScopeGFxMovie.GetElementalName`;
/// live in-game display parity is **UNVERIFIED**).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScopeElementKind {
    #[default]
    None,
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl ScopeElementKind {
    /// Frame label passed to `housing.elemental.gotoAndStop(...)` (observed in `UI_Scopes.Scopes`
    /// and `WeaponScopeGFxMovie.GetElementalName`: `"none"`, `"fire"`, `"shock"`, `"corrosive"`,
    /// `"slag"`, `"explosive"`).
    pub const fn flash_label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fire => "fire",
            Self::Shock => "shock",
            Self::Corrosive => "corrosive",
            Self::Slag => "slag",
            Self::Explosive => "explosive",
        }
    }

    /// Infers a best-effort [`ScopeElementKind`] from a linear RGB tint (`ScopeOverlayState::element_rgb`)
    /// when no explicit element enum is supplied (**UNVERIFIED** host stand-in).
    pub fn from_rgb(rgb: Option<[f32; 3]>) -> Self {
        let Some([r, g, b]) = rgb else {
            return Self::None;
        };
        if !(r.is_finite() && g.is_finite() && b.is_finite()) {
            return Self::None;
        }
        let max_c = r.max(g).max(b);
        if max_c <= 0.05 {
            return Self::None;
        }
        if g > r * 1.25 && g > b * 1.25 {
            Self::Corrosive
        } else if r > 0.45 && b > 0.45 && g < r * 0.75 {
            Self::Slag
        } else if b > r * 1.2 && b >= g * 0.9 {
            Self::Shock
        } else if r > b * 1.4 && g > 0.55 * r {
            Self::Explosive
        } else if r > g * 1.2 && r > b * 1.2 {
            Self::Fire
        } else {
            Self::None
        }
    }
}

/// Resolved `UI_Scopes.Scopes` `ExportAssets` linkage names matching
/// `WeaponScopeGFxMovie.InitializeFromWeapon` (`WillowGame.upk`) and `UI_Scopes.Scopes_Definition`
/// (`Startup.upk`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeLinkageSet {
    /// Confirmed `WeaponScopeGFxDefinition.LinkageMappings_Manufacturers` value
    /// (`"Bandit"`, `"Dahl"`, `"Hyperion"`, `"Jakobs"`, `"Maliwan"`, `"Tediore"`, `"Torgue"`, `"Vladof"`).
    pub manufacturer_linkage: &'static str,
    /// Confirmed `WeaponScopeGFxDefinition.LinkageMappings_WeaponTypes` value
    /// (`"AR"`, `"Pistol"`, `"Shotgun"`, `"SMG"`, `"Sniper"`, `"Rocket"`).
    pub weapon_type_linkage: &'static str,
    /// `housing<Manufacturer><WeaponType>` export symbol attached to `scope.housing`.
    pub housing: String,
    /// `stock<Manufacturer><WeaponType>` export symbol attached to `scope.stock` (`None` for Pistols).
    pub stock: Option<String>,
    /// `grip<Manufacturer><WeaponType>` export symbol attached to `scope.grip`.
    pub grip: String,
    /// `collateral<Manufacturer>` export symbol attached to `scope.collateral`.
    pub collateral: String,
    /// `crosshairs<Manufacturer><WeaponType>` export symbol attached to `scope.crosshairs.outer`.
    pub crosshairs: String,
}

/// Returns whether `UI_Scopes.Scopes` exports `housing`/`grip`/`crosshairs` symbols for
/// `(manufacturer_linkage, weapon_type_linkage)` (observed across all 136 `ExportAssets` entries
/// in `Startup.upk`'s `UI_Scopes.Scopes`).
fn scope_export_pair_exists(mfg: &str, wtype: &str) -> bool {
    match mfg {
        "Bandit" => matches!(wtype, "AR" | "Pistol" | "Shotgun" | "SMG" | "Rocket"),
        "Dahl" => matches!(wtype, "AR" | "Pistol" | "SMG" | "Sniper"),
        "Hyperion" => matches!(wtype, "Pistol" | "Shotgun" | "SMG" | "Sniper"),
        "Jakobs" => matches!(wtype, "AR" | "Pistol" | "Shotgun" | "Sniper"),
        "Maliwan" => matches!(wtype, "Pistol" | "SMG" | "Sniper" | "Rocket"),
        "Tediore" => matches!(wtype, "Pistol" | "Shotgun" | "SMG" | "Rocket"),
        "Torgue" => matches!(wtype, "AR" | "Pistol" | "Shotgun" | "Rocket"),
        "Vladof" => matches!(wtype, "AR" | "Pistol" | "Sniper" | "Rocket"),
        _ => false,
    }
}

/// Fallback weapon-type linkage for a manufacturer when the requested `(mfg, weapon_type)` does
/// not exist in `UI_Scopes.Scopes` (preserves the requested manufacturer's distinctive scope
/// housing & reticle aesthetic; **UNVERIFIED** host fallback).
fn fallback_weapon_type_for_manufacturer(mfg: &str, requested: &str) -> &'static str {
    let prefs: &[&str] = match requested {
        "Sniper" => &["Sniper", "AR", "SMG", "Shotgun", "Rocket", "Pistol"],
        "AR" => &["AR", "SMG", "Sniper", "Shotgun", "Pistol", "Rocket"],
        "SMG" => &["SMG", "AR", "Pistol", "Shotgun", "Sniper", "Rocket"],
        "Shotgun" => &["Shotgun", "AR", "SMG", "Pistol", "Rocket", "Sniper"],
        "Rocket" => &["Rocket", "AR", "Shotgun", "Sniper", "Pistol", "SMG"],
        _ => &["Pistol", "SMG", "AR", "Shotgun", "Sniper", "Rocket"],
    };
    for &cand in prefs {
        if scope_export_pair_exists(mfg, cand) {
            return cand;
        }
    }
    "Pistol"
}

/// Maps a [`ScopeReticleStyle`] and optional manufacturer name (including BL2 `FlashLabelName`
/// `"s_and_s"` -> `"Bandit"` and `"Tedior"` typo alias -> `"Tediore"`) to one of the 8 confirmed
/// `WeaponScopeGFxDefinition.LinkageMappings_Manufacturers` values.
pub fn scope_manufacturer_linkage(
    style: ScopeReticleStyle,
    manufacturer: Option<&str>,
) -> &'static str {
    if let Some(raw) = manufacturer {
        let lower = raw.trim().to_ascii_lowercase();
        if !lower.is_empty() {
            if lower.contains("bandit") || lower.contains("s_and_s") || lower.contains("s&s") {
                return "Bandit";
            }
            if lower.contains("dahl") {
                return "Dahl";
            }
            if lower.contains("hyperion") {
                return "Hyperion";
            }
            if lower.contains("jakobs") {
                return "Jakobs";
            }
            if lower.contains("maliwan") {
                return "Maliwan";
            }
            if lower.contains("tedior") {
                return "Tediore";
            }
            if lower.contains("torgue") {
                return "Torgue";
            }
            if lower.contains("vladof") {
                return "Vladof";
            }
        }
    }
    match style {
        ScopeReticleStyle::MaliwanElemental => "Maliwan",
        ScopeReticleStyle::HyperionTech => "Hyperion",
        ScopeReticleStyle::JakobsClassic => "Jakobs",
        ScopeReticleStyle::DahlTactical => "Dahl",
        ScopeReticleStyle::VladofSniper => "Vladof",
        ScopeReticleStyle::TorgueHeavy => "Torgue",
        ScopeReticleStyle::StandardCrosshair => "Dahl",
    }
}

/// Maps a [`WeaponFamily`] to its confirmed `WeaponScopeGFxDefinition.LinkageMappings_WeaponTypes`
/// linkage suffix (`"AR"`, `"Pistol"`, `"Shotgun"`, `"SMG"`, `"Sniper"`, `"Rocket"`).
pub const fn scope_weapon_type_linkage(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::AssaultRifle => "AR",
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::SniperRifle => "Sniper",
        WeaponFamily::Launcher => "Rocket",
    }
}

/// Resolves guaranteed-existing `UI_Scopes.Scopes` modular clip linkage names for
/// `(style, manufacturer, family)` matching `WeaponScopeGFxMovie.InitializeFromWeapon`.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
pub fn resolve_scope_linkages(
    style: ScopeReticleStyle,
    manufacturer: Option<&str>,
    family: WeaponFamily,
) -> ScopeLinkageSet {
    let mfg = scope_manufacturer_linkage(style, manufacturer);
    let requested_wt = scope_weapon_type_linkage(family);
    let wt = if scope_export_pair_exists(mfg, requested_wt) {
        requested_wt
    } else {
        fallback_weapon_type_for_manufacturer(mfg, requested_wt)
    };
    let stock = if wt == "Pistol" {
        None
    } else {
        Some(format!("stock{mfg}{wt}"))
    };
    ScopeLinkageSet {
        manufacturer_linkage: mfg,
        weapon_type_linkage: wt,
        housing: format!("housing{mfg}{wt}"),
        stock,
        grip: format!("grip{mfg}{wt}"),
        collateral: format!("collateral{mfg}"),
        crosshairs: format!("crosshairs{mfg}{wt}"),
    }
}

/// Plain-data scope movie configuration pushed into [`Bl2ScopeMovieDriver::sync_state`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (**UNVERIFIED** host config).
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeMovieConfig {
    /// Whether the native scope overlay is open (`true` -> `"in"` settled, `false` -> `"off"`).
    pub visible: bool,
    /// Procedural/manufacturer style hint used when `manufacturer` is `None`.
    pub style: ScopeReticleStyle,
    /// Optional explicit BL2 manufacturer name (e.g. `"Hyperion"`, `"Maliwan"`, `"Bandit"`, `"Tediore"`).
    pub manufacturer: Option<String>,
    /// Active weapon family (maps to `AR`/`Pistol`/`Shotgun`/`SMG`/`Sniper`/`Rocket`).
    pub weapon_family: WeaponFamily,
    /// Elemental indicator frame on `scope.housing.MyScopeHousingInstance.elemental`.
    pub element: ScopeElementKind,
    /// Reticle spread frame on `scope.crosshairs.outer.weapon` (`1..=100`, `1` = tightest).
    pub spread_frame: u32,
    /// Crosshair directional tint frame (`"white"`, `"green"`, or `"red"`).
    pub reticle_color: &'static str,
    /// Scope opacity in `0.0..=1.0` (mapped to `scope._alpha` `0..=100`).
    pub alpha: f32,
}

impl Default for ScopeMovieConfig {
    fn default() -> Self {
        Self {
            visible: false,
            style: ScopeReticleStyle::StandardCrosshair,
            manufacturer: None,
            weapon_family: WeaponFamily::SniperRifle,
            element: ScopeElementKind::None,
            spread_frame: 1,
            reticle_color: "white",
            alpha: 0.0,
        }
    }
}

impl ScopeMovieConfig {
    /// Adapts an existing procedural [`ScopeOverlayState`] plus weapon family and optional
    /// manufacturer into a [`ScopeMovieConfig`] for [`Bl2ScopeMovieDriver`].
    pub fn from_overlay_state(
        state: &ScopeOverlayState,
        weapon_family: WeaponFamily,
        manufacturer: Option<&str>,
    ) -> Self {
        let alpha = if state.alpha.is_finite() {
            state.alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            visible: alpha > 0.01,
            style: state.style,
            manufacturer: manufacturer.map(|s| s.to_string()),
            weapon_family,
            element: ScopeElementKind::from_rgb(state.element_rgb),
            spread_frame: 1,
            reticle_color: "white",
            alpha,
        }
    }
}

/// Diagnostic summary of clips discovered during [`Bl2ScopeMovieDriver::boot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScopeBootReport {
    pub has_scope: bool,
    pub has_housing: bool,
    pub has_stock: bool,
    pub has_grip: bool,
    pub has_collateral: bool,
    pub has_crosshairs: bool,
    pub has_crosshairs_outer: bool,
    pub has_feedback: bool,
}

/// Pixel transparency & reticle coverage statistics computed by [`analyze_scope_rgba_aperture`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScopeApertureStats {
    pub total_pixels: usize,
    pub transparent_pixels: usize,
    pub opaque_pixels: usize,
    /// Pixels with `alpha > 0` (scope housing, bezel, reticle marks, or tinted glass).
    pub reticle_pixels: usize,
    /// Total pixels sampled inside the central viewport aperture disc (radius = `0.20 * min(w, h)`).
    pub center_total_pixels: usize,
    /// Fully transparent (`alpha == 0`) pixels inside the central aperture disc.
    pub center_transparent_pixels: usize,
    /// Unobstructed see-through (`alpha <= 64`, either `alpha == 0` or faint BL2 lens glass tint)
    /// pixels inside the central aperture disc.
    pub center_see_through_pixels: usize,
    /// Opaque (`alpha >= 240`) pixels inside the central aperture disc.
    pub center_opaque_pixels: usize,
}

impl ScopeApertureStats {
    /// Fraction of pixels inside the central aperture disc that are fully transparent (`alpha == 0`).
    pub fn center_transparent_ratio(&self) -> f32 {
        if self.center_total_pixels == 0 {
            0.0
        } else {
            self.center_transparent_pixels as f32 / self.center_total_pixels as f32
        }
    }

    /// Fraction of pixels inside the central aperture disc that are unobstructed (`alpha <= 64`).
    pub fn center_see_through_ratio(&self) -> f32 {
        if self.center_total_pixels == 0 {
            0.0
        } else {
            self.center_see_through_pixels as f32 / self.center_total_pixels as f32
        }
    }
}

/// Analyzes an RGBA8 frame rendered by [`Bl2ScopeMovieDriver`] to quantify scope housing/reticle
/// pixels and verify that the central viewport aperture stays transparent (`alpha == 0`) over the
/// live 3D world.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
pub fn analyze_scope_rgba_aperture(rgba: &[u8], width: u32, height: u32) -> ScopeApertureStats {
    let total_pixels = (width as usize).saturating_mul(height as usize);
    if width == 0 || height == 0 || rgba.len() < total_pixels.saturating_mul(4) {
        return ScopeApertureStats::default();
    }
    let cx = (width as f32) * 0.5;
    let cy = (height as f32) * 0.5;
    let r = (width.min(height) as f32) * 0.20;
    let r_sq = r * r;

    let mut stats = ScopeApertureStats {
        total_pixels,
        ..ScopeApertureStats::default()
    };

    for y in 0..height {
        let dy = (y as f32) + 0.5 - cy;
        let dy_sq = dy * dy;
        let row_base = (y as usize) * (width as usize) * 4;
        for x in 0..width {
            let px = row_base + (x as usize) * 4;
            let a = rgba[px + 3];
            if a == 0 {
                stats.transparent_pixels += 1;
            } else {
                stats.reticle_pixels += 1;
                if a >= 240 {
                    stats.opaque_pixels += 1;
                }
            }

            let dx = (x as f32) + 0.5 - cx;
            if dx * dx + dy_sq <= r_sq {
                stats.center_total_pixels += 1;
                if a == 0 {
                    stats.center_transparent_pixels += 1;
                    stats.center_see_through_pixels += 1;
                } else if a <= 64 {
                    stats.center_see_through_pixels += 1;
                } else if a >= 240 {
                    stats.center_opaque_pixels += 1;
                }
            }
        }
    }
    stats
}

fn hash_scope_config(config: &ScopeMovieConfig) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &[u8::from(config.visible)]);
    mix(
        &mut h,
        &[match config.style {
            ScopeReticleStyle::StandardCrosshair => 1,
            ScopeReticleStyle::MaliwanElemental => 2,
            ScopeReticleStyle::HyperionTech => 3,
            ScopeReticleStyle::JakobsClassic => 4,
            ScopeReticleStyle::DahlTactical => 5,
            ScopeReticleStyle::VladofSniper => 6,
            ScopeReticleStyle::TorgueHeavy => 7,
        }],
    );
    if let Some(m) = config.manufacturer.as_deref() {
        mix(&mut h, &[1]);
        mix(&mut h, m.as_bytes());
    } else {
        mix(&mut h, &[0]);
    }
    mix(&mut h, &[0xff]);
    mix(
        &mut h,
        &[match config.weapon_family {
            WeaponFamily::AssaultRifle => 1,
            WeaponFamily::Pistol => 2,
            WeaponFamily::Shotgun => 3,
            WeaponFamily::Smg => 4,
            WeaponFamily::SniperRifle => 5,
            WeaponFamily::Launcher => 6,
        }],
    );
    mix(&mut h, config.element.flash_label().as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &config.spread_frame.to_le_bytes());
    mix(&mut h, config.reticle_color.as_bytes());
    mix(&mut h, &[0xff]);
    let alpha_bits = if config.alpha.is_finite() {
        config.alpha.clamp(0.0, 1.0).to_bits()
    } else {
        0
    };
    mix(&mut h, &alpha_bits.to_le_bytes());
    h
}

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_Scopes.Scopes`
/// (`WillowGame.WeaponScopeGFxMovie`) running inside embedded Ruffle 0.7.1 ([`RuffleMoviePlayer`]).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
///
/// Mirrors `WeaponScopeGFxMovie.InitializeFromWeapon` (`WillowGame.upk`):
/// - Transitions root between `"in"` (frame 4 settled) and `"off"` (frame 18 closed).
/// - Attaches modular `ExportAssets` clips onto `scope.housing` (`"MyScopeHousingInstance"`),
///   `scope.stock` (`"MyScopeStockInstance"`, omitted on Pistols), `scope.grip`
///   (`"MyScopeGripInstance"`), `scope.collateral` (`"MyScopeCollateralInstance"`), and
///   `scope.crosshairs.outer` (`"weapon"`).
/// - Synchronizes manufacturer accent frames on `scope.feedback`, `.bit` sub-clips, elemental badge
///   frames (`"none"`, `"fire"`, `"shock"`, `"corrosive"`, `"slag"`, `"explosive"`), and reticle
///   spread/color frames.
/// - Ensures any opaque full-frame backing plate clip (if present in a custom/synthetic movie) is
///   hidden so the center viewport aperture renders transparently (`alpha == 0`) over the live 3D
///   world; `RuffleMoviePlayer` runs with `window_mode = "transparent"` so the SWF stage background
///   never fills the center aperture.
/// - Procedural [`ScopeOverlayState`] / [`rects_scope_overlay`] remains completely intact as fallback
///   when no installed `ScopeSwfBundle` is loaded.
///
/// **Status (AGENTS.md rule 7):** Clip attachment sequence and linkage names were inspected in local
/// `Startup.upk` (`UI_Scopes.Scopes`, `UI_Scopes.Scopes_Definition`) and `WillowGame.upk`
/// (`WeaponScopeGFxMovie`); host frame-sync timings and fallback mappings are **UNVERIFIED** in the
/// running game.
pub struct Bl2ScopeMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: ScopeBootReport,
    scope_open: bool,
    active_linkages: Option<ScopeLinkageSet>,
    last_config_hash: Option<u64>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2ScopeMovieDriver {
    /// Creates a new driver bound to an already-loaded `UI_Scopes/Scopes.swf` [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            boot_report: ScopeBootReport::default(),
            scope_open: false,
            active_linkages: None,
            last_config_hash: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Loads `bundle` (`UI_Scopes/Scopes.swf` + virtual assets) into `player` with
    /// [`UiScaleMode::NoBorder`] (matching `UI_Scopes.Scopes_Definition.ScaleMode = SM_NoBorder`),
    /// boots the movie, and returns the ready [`Bl2ScopeMovieDriver`].
    pub fn load_bundle(
        player: &mut RuffleMoviePlayer,
        bundle: &ScopeSwfBundle,
    ) -> Result<Self, MovieError> {
        let swf = rewrite_swf_stage_rect(&bundle.scope_swf, SCOPE_STAGE_WIDTH, SCOPE_STAGE_HEIGHT)
            .unwrap_or_else(|_| bundle.scope_swf.clone());
        let handle = player.load_with_virtual_assets(
            &MovieDescriptor::new(SCOPE_VIRTUAL_PATH, swf),
            bundle.virtual_assets.clone(),
        )?;
        let _ = player.set_scale_mode(handle, UiScaleMode::NoBorder);
        let mut driver = Self::new(handle);
        driver.boot(player)?;
        Ok(driver)
    }

    /// Underlying [`MovieHandle`] driven by this scope movie driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once [`Self::boot`] has succeeded.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Clip availability detected during [`Self::boot`].
    pub const fn boot_report(&self) -> ScopeBootReport {
        self.boot_report
    }

    /// Active modular `ExportAssets` linkage set currently attached to `scope.*` (if open).
    pub fn active_linkages(&self) -> Option<&ScopeLinkageSet> {
        self.active_linkages.as_ref()
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or settling before returning to 0-AVM1-call idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Boots `UI_Scopes.Scopes` within [`SCOPE_PREWARM_FRAMES`], advances to settled open frame 4
    /// to probe all `scope.*` containers cleanly, strips any opaque full-frame backing plate if
    /// present, and leaves the scope closed (`"off"`) until [`Self::sync_state`] enables it.
    pub fn boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<ScopeBootReport, MovieError> {
        if self.booted {
            return Ok(self.boot_report);
        }

        let mut loaded_ok = false;
        for _ in 0..SCOPE_PREWARM_FRAMES {
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            return Err(MovieError::Backend(
                "UI_Scopes.Scopes movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        self.enter_open_frame(player)?;
        self.strip_opaque_backing_plates(player)?;

        let has_scope = self.clip_exists(player, "scope")?;
        let has_housing = has_scope && self.clip_exists(player, "scope.housing")?;
        let has_stock = has_scope && self.clip_exists(player, "scope.stock")?;
        let has_grip = has_scope && self.clip_exists(player, "scope.grip")?;
        let has_collateral = has_scope && self.clip_exists(player, "scope.collateral")?;
        let has_crosshairs = has_scope && self.clip_exists(player, "scope.crosshairs")?;
        let has_crosshairs_outer =
            has_crosshairs && self.clip_exists(player, "scope.crosshairs.outer")?;
        let has_feedback = has_scope && self.clip_exists(player, "scope.feedback")?;

        self.boot_report = ScopeBootReport {
            has_scope,
            has_housing,
            has_stock,
            has_grip,
            has_collateral,
            has_crosshairs,
            has_crosshairs_outer,
            has_feedback,
        };

        // Start cleanly closed (`"off"`) until ADS engages. Frame 18 `"off"` removes `scope` on
        // real `UI_Scopes.Scopes`; only write `scope._visible = false` if `scope` still exists so
        // AVM1 `set_variable` never creates a shadowing plain object `_root.scope = {}`.
        let _ = self.invoke_raw(
            player,
            "gotoAndStop",
            &[AsValue::String(SCOPE_OFF_FRAME_LABEL.to_string())],
        );
        let _ = player.advance(self.movie, 1.0 / 24.0)?;
        if has_scope && self.clip_exists(player, "scope")? {
            let _ = self.set_bool(player, "scope._visible", false);
        }

        self.scope_open = false;
        self.active_linkages = None;
        self.booted = true;
        self.settle_frames_remaining = SCOPE_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(self.boot_report)
    }

    /// Diff-pushes `config` into `UI_Scopes.Scopes`.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled).
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        config: &ScopeMovieConfig,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let cfg_hash = hash_scope_config(config);
        let changed = self.last_config_hash != Some(cfg_hash);
        if !changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if !changed {
            if frame_advanced {
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
            }
            return Ok(false);
        }

        self.sync_state_inner(player, config)?;
        self.last_config_hash = Some(cfg_hash);
        self.settle_frames_remaining = SCOPE_SETTLE_FRAMES;
        Ok(true)
    }

    /// Convenience wrapper synchronizing a procedural [`ScopeOverlayState`] plus weapon family and
    /// optional manufacturer name into [`Bl2ScopeMovieDriver::sync_state`].
    pub fn sync_overlay_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &ScopeOverlayState,
        weapon_family: WeaponFamily,
        manufacturer: Option<&str>,
    ) -> Result<bool, MovieError> {
        let cfg = ScopeMovieConfig::from_overlay_state(state, weapon_family, manufacturer);
        self.sync_state(player, &cfg)
    }

    /// Renders the active `UI_Scopes.Scopes` frame into Ruffle's `Rgba8Unorm` GPU texture for
    /// alpha-blended compositing over the live 3D scene.
    pub fn render_to_texture(
        &self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<wgpu::Texture, MovieError> {
        player.render_to_texture(self.movie)
    }

    /// Renders `UI_Scopes.Scopes` on `player` (GPU wgpu mode) and reads back a tightly packed
    /// `(width, height, rgba8)` frame buffer for CPU compositing or automated aperture verification.
    pub fn render_rgba(
        &self,
        player: &mut RuffleMoviePlayer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<(u32, u32, Vec<u8>), MovieError> {
        let tex = player.render_to_texture(self.movie)?;
        let size = tex.size();
        let (w, h) = (size.width, size.height);
        if w == 0 || h == 0 {
            return Err(MovieError::Backend(
                "scope render texture has zero dimensions".to_string(),
            ));
        }
        let unpadded = w.checked_mul(4).ok_or_else(|| {
            MovieError::Backend("scope texture row width overflow".to_string())
        })?;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bl2ScopeMovieDriver RGBA readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(enc.finish()));
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| MovieError::Backend(format!("scope readback channel closed: {e}")))?
            .map_err(|e| MovieError::Backend(format!("scope readback map_async failed: {e}")))?;
        let mapped = slice.get_mapped_range().map_err(|e| {
            MovieError::Backend(format!("scope readback get_mapped_range failed: {e}"))
        })?;
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for y in 0..h as usize {
            let start = y * (padded as usize);
            rgba.extend_from_slice(&mapped[start..start + (unpadded as usize)]);
        }
        drop(mapped);
        buf.unmap();
        Ok((w, h, rgba))
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn enter_open_frame(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total >= SCOPE_OPEN_SETTLED_FRAME {
            // Play `"in"` (frame 1) through frame 4 (`stop()` in `UI_Scopes.Scopes`), matching
            // `WeaponScopeGFxMovie.InitializeFromWeapon`'s `GotoAndPlay('in')` so Ruffle commits
            // frame 1's `PlaceObject2(depth=1, name='scope')` cleanly even after returning from
            // frame 18 (`"off"`).
            let _ = self.invoke_raw(
                player,
                "gotoAndPlay",
                &[AsValue::String(SCOPE_IN_FRAME_LABEL.to_string())],
            );
            for _ in 0..(SCOPE_OPEN_SETTLED_FRAME as usize) {
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
            }
        } else {
            let _ = self.invoke_raw(
                player,
                "gotoAndStop",
                &[AsValue::String(SCOPE_IN_FRAME_LABEL.to_string())],
            );
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        Ok(())
    }

    /// Strips/hides any opaque full-frame backing plate clip if present (defensive guard mirroring
    /// `pause_movie.rs`'s `TitleMenusClik` `Shape 77` handling) so the center aperture stays
    /// transparent (`alpha == 0`) over the live 3D scene.
    fn strip_opaque_backing_plates(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        for clip in [
            "backdrop",
            "bg",
            "blackout",
            "scope.backdrop",
            "scope.bg",
            "scope.blackout",
        ] {
            if self.clip_exists(player, clip)? {
                let _ = self.set_bool(player, &format!("{clip}._visible"), false);
            }
        }
        Ok(())
    }

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        config: &ScopeMovieConfig,
    ) -> Result<(), MovieError> {
        let safe_alpha = if config.alpha.is_finite() {
            config.alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !config.visible || safe_alpha <= 0.01 {
            let _ = self.invoke_raw(
                player,
                "gotoAndStop",
                &[AsValue::String(SCOPE_OFF_FRAME_LABEL.to_string())],
            );
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
            if self.boot_report.has_scope && self.clip_exists(player, "scope")? {
                let _ = self.set_bool(player, "scope._visible", false);
            }
            self.scope_open = false;
            self.active_linkages = None;
            return Ok(());
        }

        let reopening = !self.scope_open;
        if reopening {
            self.enter_open_frame(player)?;
            self.strip_opaque_backing_plates(player)?;
            self.scope_open = true;
            // Frame 18 `"off"` removes `scope` from depth 1, so reopening requires re-attaching parts.
            self.active_linkages = None;
        }

        let linkages = resolve_scope_linkages(
            config.style,
            config.manufacturer.as_deref(),
            config.weapon_family,
        );
        let need_reattach = reopening || self.active_linkages.as_ref() != Some(&linkages);
        let mfg = linkages.manufacturer_linkage;

        if need_reattach {
            if self.boot_report.has_housing {
                let _ = self.invoke_raw(
                    player,
                    "scope.housing.attachMovie",
                    &[
                        AsValue::String(linkages.housing.clone()),
                        AsValue::String("MyScopeHousingInstance".to_string()),
                        AsValue::Number(SCOPE_ATTACH_DEPTH),
                    ],
                );
            }
            if self.boot_report.has_stock {
                if let Some(stock_linkage) = linkages.stock.as_ref() {
                    let _ = self.invoke_raw(
                        player,
                        "scope.stock.attachMovie",
                        &[
                            AsValue::String(stock_linkage.clone()),
                            AsValue::String("MyScopeStockInstance".to_string()),
                            AsValue::Number(SCOPE_ATTACH_DEPTH),
                        ],
                    );
                    let _ = self.invoke_raw(
                        player,
                        "scope.stock.MyScopeStockInstance.bit.gotoAndStop",
                        &[AsValue::String(mfg.to_string())],
                    );
                } else {
                    let _ = self.invoke_raw(
                        player,
                        "scope.stock.MyScopeStockInstance.removeMovieClip",
                        &[],
                    );
                }
            }
            if self.boot_report.has_grip {
                let _ = self.invoke_raw(
                    player,
                    "scope.grip.attachMovie",
                    &[
                        AsValue::String(linkages.grip.clone()),
                        AsValue::String("MyScopeGripInstance".to_string()),
                        AsValue::Number(SCOPE_ATTACH_DEPTH),
                    ],
                );
                let _ = self.invoke_raw(
                    player,
                    "scope.grip.MyScopeGripInstance.bit.gotoAndStop",
                    &[AsValue::String(mfg.to_string())],
                );
            }
            if self.boot_report.has_collateral {
                let _ = self.invoke_raw(
                    player,
                    "scope.collateral.attachMovie",
                    &[
                        AsValue::String(linkages.collateral.clone()),
                        AsValue::String("MyScopeCollateralInstance".to_string()),
                        AsValue::Number(SCOPE_ATTACH_DEPTH),
                    ],
                );
            }
            if self.boot_report.has_crosshairs_outer {
                let _ = self.invoke_raw(
                    player,
                    "scope.crosshairs.outer.attachMovie",
                    &[
                        AsValue::String(linkages.crosshairs.clone()),
                        AsValue::String("weapon".to_string()),
                        AsValue::Number(SCOPE_ATTACH_DEPTH),
                    ],
                );
                for dir in ["up", "down", "left", "right"] {
                    let _ = self.invoke_raw(
                        player,
                        &format!("scope.crosshairs.outer.weapon.{dir}.bit.gotoAndStop"),
                        &[AsValue::String(mfg.to_string())],
                    );
                }
            }
            if self.boot_report.has_feedback {
                let _ = self.invoke_raw(
                    player,
                    "scope.feedback.gotoAndStop",
                    &[AsValue::String(mfg.to_string())],
                );
            }
            self.active_linkages = Some(linkages);
        }

        // Elemental badge frame on housing (`WeaponScopeGFxMovie.InitElemental`).
        if self.boot_report.has_housing {
            let _ = self.invoke_raw(
                player,
                "scope.housing.MyScopeHousingInstance.elemental.gotoAndStop",
                &[AsValue::String(config.element.flash_label().to_string())],
            );
        }

        // Crosshair spread frame (`1..=100`) and directional tint (`"white"` / `"green"` / `"red"`).
        if self.boot_report.has_crosshairs_outer {
            let spread = config.spread_frame.clamp(1, 100);
            let _ = self.invoke_raw(
                player,
                "scope.crosshairs.outer.weapon.gotoAndStop",
                &[AsValue::Number(f64::from(spread))],
            );
            let reticle_col = match config.reticle_color {
                "green" | "red" => config.reticle_color,
                _ => "white",
            };
            for dir in ["up", "down", "left", "right"] {
                let _ = self.invoke_raw(
                    player,
                    &format!("scope.crosshairs.outer.weapon.{dir}.gotoAndStop"),
                    &[AsValue::String(reticle_col.to_string())],
                );
            }
        }

        if self.boot_report.has_scope {
            let _ = self.set_bool(player, "scope._visible", true);
            let _ = self.set_number(player, "scope._alpha", f64::from(safe_alpha) * 100.0);
        }
        Ok(())
    }

    fn clip_exists(&mut self, player: &mut RuffleMoviePlayer, path: &str) -> Result<bool, MovieError> {
        // Real Flash `MovieClip` instances serialize to `Undefined`/`Null` directly across
        // `ExternalInterface`, so probe scalar `_name` first, then `_x`, then the object itself
        // (for synthetic plain-Object mocks), matching `Bl2PauseMovieDriver::clip_exists`.
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        if let AsValue::String(s) = player.get_variable(self.movie, &format!("{path}._name"))?
            && !s.is_empty()
        {
            return Ok(true);
        }
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        if let AsValue::Number(n) = player.get_variable(self.movie, &format!("{path}._x"))?
            && n.is_finite()
        {
            return Ok(true);
        }
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        match player.get_variable(self.movie, path)? {
            AsValue::Undefined | AsValue::Null => Ok(false),
            _ => Ok(true),
        }
    }

    fn get_number(&mut self, player: &mut RuffleMoviePlayer, path: &str) -> Result<f64, MovieError> {
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        match player.get_variable(self.movie, path)? {
            AsValue::Number(n) => Ok(n),
            _ => Ok(0.0),
        }
    }

    fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        val: bool,
    ) -> Result<(), MovieError> {
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        player.set_variable(self.movie, path, AsValue::Bool(val))
    }

    fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        val: f64,
    ) -> Result<(), MovieError> {
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        player.set_variable(self.movie, path, AsValue::Number(val))
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.avm_calls_total = self.avm_calls_total.saturating_add(1);
        player.invoke(self.movie, method, args)
    }
}

// ================================================================================================
// Wave 20 #3: Dedicated Boss Health/Shield/Status Bar (Dual Boom & Bewm!), Active Maya Kill-Skill
// Buff Icon Strip & Smooth XP Gain Delta Pulse.
//
// AI-assisted (Antigravity / Gemini Helium). Clean-room host HUD stand-ins; ALL layouts, colors,
// segment counts, skull icon pixel art, icon badges, and trail/pulse decay curves are UNVERIFIED
// against running `Borderlands2.exe`.
// ================================================================================================

/// Hard cap on simultaneous top-center boss health bars (supports dual Boom & Bewm; **UNVERIFIED**).
pub const MAX_BOSS_HEALTH_BARS: usize = 2;
/// Level delta at or above which a boss displays the red skull danger badge (`boss >= player + 3`;
/// **UNVERIFIED** native threshold).
pub const BOSS_SKULL_LEVEL_DELTA: u32 = 3;
/// Maximum sanitized Unicode scalar count stored for a boss nameplate (**UNVERIFIED** host cap).
pub const BOSS_BAR_NAME_MAX_CHARS: usize = 32;
/// Brief hold window (seconds) after taking damage before the yellow-white trail begins draining
/// (**UNVERIFIED** host tuning).
pub const BOSS_TRAIL_HOLD_SEC: f32 = 0.25;
/// Delayed yellow-white damage-drain trail speed in bar-fraction per second (**UNVERIFIED**).
pub const BOSS_TRAIL_DRAIN_PER_SEC: f32 = 0.72;
/// Maximum per-step `dt_sec` accepted by trail/pulse steppers so hitches never explode state
/// (**UNVERIFIED** host guard).
pub const BOSS_BAR_MAX_DT_SEC: f32 = 0.50;
/// Number of visual segments dividing boss shield and health bars (**UNVERIFIED** host tuning).
pub const BOSS_HEALTH_BAR_SEGMENTS: usize = 10;
/// Hard upper bound on rectangles emitted by [`rects_boss_health_bars`] (**UNVERIFIED**).
pub const BOSS_HEALTH_BAR_MAX_RECTS: usize = 768;

/// Hard cap on active kill-skill / action-skill buff icons above the XP bar (**UNVERIFIED**).
pub const MAX_HUD_BUFF_ICONS: usize = 8;
/// Maximum sanitized Unicode scalar count for a buff icon label (**UNVERIFIED** host cap).
pub const HUD_BUFF_LABEL_MAX_CHARS: usize = 20;
/// Hard upper bound on rectangles emitted by [`rects_skill_buff_strip`] (**UNVERIFIED**).
pub const HUD_BUFF_STRIP_MAX_RECTS: usize = 1024;

/// Default duration (seconds) of the smooth XP chunk gain highlight pulse (**UNVERIFIED**).
pub const XP_PULSE_DURATION_SEC: f32 = 1.25;
/// Default duration (seconds) of the golden flash when crossing a level-up threshold (**UNVERIFIED**).
pub const XP_LEVEL_UP_FLASH_DURATION_SEC: f32 = 1.50;
/// Hard upper bound on rectangles emitted by [`rects_xp_bar_gain_pulse`] (**UNVERIFIED**).
pub const XP_BAR_GAIN_PULSE_MAX_RECTS: usize = 192;

// Host stand-in palettes for Wave 20 #3 (ALL UNVERIFIED against running `Borderlands2.exe`).
const BOSS_FRAME_BG: [u8; 4] = [10, 14, 20, 228];
const BOSS_FRAME_BORDER: [u8; 4] = [128, 38, 42, 238];
const BOSS_FRAME_BORDER_SKULL: [u8; 4] = [232, 42, 42, 250];
const BOSS_TRACK_BG: [u8; 4] = [22, 24, 30, 242];
const BOSS_SEGMENT_DIVIDER: [u8; 4] = [10, 12, 16, 175];
const BOSS_HEALTH_CRIMSON: [u8; 4] = [214, 34, 42, 255];
const BOSS_SHIELD_BLUE: [u8; 4] = [54, 176, 242, 255];
const BOSS_DAMAGE_TRAIL_YELLOW_WHITE: [u8; 4] = [255, 244, 172, 238];
const BOSS_SKULL_BG: [u8; 4] = [152, 18, 22, 248];
const BOSS_SKULL_BORDER: [u8; 4] = [255, 198, 72, 250];
const BOSS_SKULL_INK: [u8; 4] = [250, 244, 238, 255];
const BOSS_CHIP_TEXT_DARK: [u8; 4] = [12, 14, 18, 255];

const BUFF_TILE_BG: [u8; 4] = [12, 18, 26, 224];
const BUFF_TILE_TRACK: [u8; 4] = [26, 32, 42, 236];
const BUFF_BADGE_BG: [u8; 4] = [18, 22, 28, 240];
const BUFF_BADGE_TEXT: [u8; 4] = [255, 236, 130, 255];
const BUFF_ICON_TEXT: [u8; 4] = [244, 248, 252, 255];

const XP_BAR_TRACK_BG: [u8; 4] = [14, 18, 26, 220];
const XP_BAR_BORDER: [u8; 4] = [62, 184, 224, 225];
const XP_BAR_FILL_CYAN: [u8; 4] = [56, 206, 244, 240];
const XP_BAR_PULSE_RGB: [u8; 3] = [235, 252, 255];
const XP_BAR_LEVEL_FLASH_RGB: [u8; 3] = [255, 212, 62];
const XP_BAR_LEVEL_BORDER_RGB: [u8; 3] = [255, 168, 36];

/// Sanitizes a HUD string: strips control chars, collapses whitespace, drops serialization
/// delimiters (`;`, `|`, `,`), and caps Unicode scalar count cleanly.
fn sanitize_hud_token_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.chars() {
        let mapped = if ch.is_control() || matches!(ch, ';' | '|' | ',') {
            ' '
        } else {
            ch
        };
        if mapped.is_whitespace() {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            if out.chars().count() >= max_chars {
                break;
            }
            out.push(mapped);
            prev_ws = false;
        }
    }
    out.trim_end().to_string()
}

/// Sanitizes a unit fraction to finite `[0.0, 1.0]`, returning `0.0` on non-finite input.
fn clamp_unit_or_zero(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// Sanitizes a delayed trail fraction to finite `[floor, 1.0]`, returning `floor` on non-finite.
fn clamp_trail_or_floor(trail: f32, floor: f32) -> f32 {
    if trail.is_finite() { trail.clamp(floor, 1.0) } else { floor }
}

/// Formats a normalized `0.0..=1.0` fraction as integer permille (`0..=1000`), N6-clean.
fn unit_frac_permille(v: f32) -> u32 {
    if !v.is_finite() { return 0; }
    (v.clamp(0.0, 1.0) * 1000.0 + 0.5).floor().clamp(0.0, 1000.0) as u32
}

/// Active elemental status affliction chip displayed on a boss health bar
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BossAfflictionKind {
    Burn,
    Shock,
    Corrode,
    Slag,
}

impl BossAfflictionKind {
    /// Full uppercase chip label (`"BURN"`, `"SHOCK"`, `"CORRODE"`, `"SLAG"`).
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Burn => "BURN",
            Self::Shock => "SHOCK",
            Self::Corrode => "CORRODE",
            Self::Slag => "SLAG",
        }
    }

    /// Compact 3-letter chip label for narrow dual-boss bars (**UNVERIFIED**).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Burn => "BRN",
            Self::Shock => "SHK",
            Self::Corrode => "COR",
            Self::Slag => "SLG",
        }
    }

    /// Host stand-in sRGB chip background color (**UNVERIFIED**).
    pub const fn color_srgb(self) -> [u8; 4] {
        match self {
            Self::Burn => STATUS_BADGE_FIRE,
            Self::Shock => STATUS_BADGE_SHK,
            Self::Corrode => STATUS_BADGE_COR,
            Self::Slag => STATUS_BADGE_SLAG,
        }
    }

    /// Host stand-in hex accent color for Scaleform consumers (**UNVERIFIED**).
    pub const fn hex_color(self) -> &'static str {
        match self {
            Self::Burn => "#F88C24",
            Self::Shock => "#44D4F8",
            Self::Corrode => "#5CE04E",
            Self::Slag => "#B862FC",
        }
    }
}

/// Returns `true` when `boss_level >= player_level + BOSS_SKULL_LEVEL_DELTA` (`+3` default;
/// **UNVERIFIED** native threshold).
pub const fn boss_bar_is_skull_danger(boss_level: u32, player_level: u32) -> bool {
    boss_level.saturating_sub(player_level) >= BOSS_SKULL_LEVEL_DELTA
}

/// Dedicated top-center boss health/shield/status bar state supporting 1–2 simultaneous bosses
/// (such as Boom & Bewm) with smooth delayed damage-drain trails and elemental affliction chips
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BossHealthBarView {
    pub display_name: String,
    pub level: u32,
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
    pub trail_frac: f32,
    pub shield_trail_frac: f32,
    pub trail_hold_sec: f32,
    pub burning: bool,
    pub electrocuted: bool,
    pub corroding: bool,
    pub slagged: bool,
    pub phaselocked: bool,
}

impl BossHealthBarView {
    /// Creates a new sanitized boss bar with `trail_frac` initialized to `health_frac` and
    /// `shield_trail_frac` initialized to `shield_frac`.
    pub fn new(
        display_name: impl Into<String>,
        level: u32,
        health_frac: f32,
        shield_frac: f32,
        has_shield: bool,
    ) -> Self {
        let h = clamp_unit_or_zero(health_frac);
        let s = if has_shield { clamp_unit_or_zero(shield_frac) } else { 0.0 };
        Self {
            display_name: sanitize_hud_token_text(&display_name.into(), BOSS_BAR_NAME_MAX_CHARS),
            level: level.max(1),
            health_frac: h,
            shield_frac: s,
            has_shield,
            trail_frac: h,
            shield_trail_frac: s,
            trail_hold_sec: 0.0,
            burning: false,
            electrocuted: false,
            corroding: false,
            slagged: false,
            phaselocked: false,
        }
    }

    /// Sets all four elemental affliction chip flags (`Burn`, `Shock`, `Corrode`, `Slag`).
    pub fn with_afflictions(
        mut self,
        burning: bool,
        electrocuted: bool,
        corroding: bool,
        slagged: bool,
    ) -> Self {
        self.burning = burning;
        self.electrocuted = electrocuted;
        self.corroding = corroding;
        self.slagged = slagged;
        self
    }

    /// Sets the optional Siren Phaselock indicator chip flag.
    pub fn with_phaselocked(mut self, phaselocked: bool) -> Self {
        self.phaselocked = phaselocked;
        self
    }

    /// Sets the delayed health damage-drain trail fraction (clamped to `[health_frac, 1.0]`).
    pub fn with_trail_frac(mut self, trail_frac: f32) -> Self {
        let h = clamp_unit_or_zero(self.health_frac);
        self.trail_frac = clamp_trail_or_floor(trail_frac, h);
        self
    }

    /// Sets the delayed shield damage-drain trail fraction (clamped to `[shield_frac, 1.0]`).
    pub fn with_shield_trail_frac(mut self, shield_trail_frac: f32) -> Self {
        let s = if self.has_shield { clamp_unit_or_zero(self.shield_frac) } else { 0.0 };
        self.shield_trail_frac = if self.has_shield { clamp_trail_or_floor(shield_trail_frac, s) } else { 0.0 };
        self
    }

    /// Returns `true` when the boss has finite positive health remaining.
    pub fn is_alive(&self) -> bool {
        self.health_frac.is_finite() && self.health_frac > 0.0
    }

    /// Returns `true` when `self.level >= player_level + BOSS_SKULL_LEVEL_DELTA`.
    pub const fn is_skull_danger(&self, player_level: u32) -> bool {
        boss_bar_is_skull_danger(self.level, player_level)
    }

    /// Returns a fully sanitized copy with finite clamped fractions and bounded nameplate text.
    pub fn sanitized(&self) -> Self {
        let h = clamp_unit_or_zero(self.health_frac);
        let s = if self.has_shield { clamp_unit_or_zero(self.shield_frac) } else { 0.0 };
        let trail = clamp_trail_or_floor(self.trail_frac, h);
        let s_trail = if self.has_shield { clamp_trail_or_floor(self.shield_trail_frac, s) } else { 0.0 };
        let hold = if self.trail_hold_sec.is_finite() { self.trail_hold_sec.clamp(0.0, 2.0) } else { 0.0 };
        Self {
            display_name: sanitize_hud_token_text(&self.display_name, BOSS_BAR_NAME_MAX_CHARS),
            level: self.level.max(1),
            health_frac: h,
            shield_frac: s,
            has_shield: self.has_shield,
            trail_frac: trail,
            shield_trail_frac: s_trail,
            trail_hold_sec: hold,
            burning: self.burning,
            electrocuted: self.electrocuted,
            corroding: self.corroding,
            slagged: self.slagged,
            phaselocked: self.phaselocked,
        }
    }

    /// Active elemental afflictions in deterministic display order (`Burn`, `Shock`, `Corrode`, `Slag`).
    pub fn active_afflictions(&self) -> Vec<BossAfflictionKind> {
        let mut out = Vec::with_capacity(4);
        if self.burning {
            out.push(BossAfflictionKind::Burn);
        }
        if self.electrocuted {
            out.push(BossAfflictionKind::Shock);
        }
        if self.corroding {
            out.push(BossAfflictionKind::Corrode);
        }
        if self.slagged {
            out.push(BossAfflictionKind::Slag);
        }
        out
    }

    /// Updates live health and shield fractions while preserving delayed yellow-white damage trails
    /// (resetting [`BOSS_TRAIL_HOLD_SEC`] when damage drops either bar, and snapping trails up on heals).
    pub fn apply_health_shield(&mut self, health_frac: f32, shield_frac: f32, has_shield: bool) {
        let prev_h = clamp_unit_or_zero(self.health_frac);
        let prev_s = if self.has_shield { clamp_unit_or_zero(self.shield_frac) } else { 0.0 };
        let prev_trail = clamp_trail_or_floor(self.trail_frac, prev_h);
        let prev_s_trail = if self.has_shield { clamp_trail_or_floor(self.shield_trail_frac, prev_s) } else { 0.0 };
        let next_h = if health_frac.is_finite() { health_frac.clamp(0.0, 1.0) } else { prev_h };
        let next_s = if has_shield && shield_frac.is_finite() { shield_frac.clamp(0.0, 1.0) } else { 0.0 };

        let took_damage = next_h + 1.0e-5 < prev_h || (has_shield && next_s + 1.0e-5 < prev_s);
        self.health_frac = next_h;
        self.shield_frac = next_s;
        self.has_shield = has_shield;
        self.trail_frac = if next_h >= prev_trail {
            next_h
        } else {
            prev_trail.max(next_h)
        };
        self.shield_trail_frac = if !has_shield {
            0.0
        } else if next_s >= prev_s_trail {
            next_s
        } else {
            prev_s_trail.max(next_s)
        };
        if took_damage {
            self.trail_hold_sec = BOSS_TRAIL_HOLD_SEC;
        }
    }

    /// Advances the delayed damage-drain trails smoothly with strict NaN/negative/hitch `dt` guards
    /// (**UNVERIFIED** decay curve).
    pub fn step_trail(&mut self, dt_sec: f32) {
        let safe_h = clamp_unit_or_zero(self.health_frac);
        let safe_s = if self.has_shield { clamp_unit_or_zero(self.shield_frac) } else { 0.0 };
        self.health_frac = safe_h;
        self.shield_frac = safe_s;
        if !self.trail_frac.is_finite() || self.trail_frac < safe_h {
            self.trail_frac = safe_h;
        } else {
            self.trail_frac = self.trail_frac.min(1.0);
        }
        if !self.has_shield {
            self.shield_trail_frac = 0.0;
        } else if !self.shield_trail_frac.is_finite() || self.shield_trail_frac < safe_s {
            self.shield_trail_frac = safe_s;
        } else {
            self.shield_trail_frac = self.shield_trail_frac.min(1.0);
        }
        if !self.trail_hold_sec.is_finite() || self.trail_hold_sec < 0.0 {
            self.trail_hold_sec = 0.0;
        }

        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let mut dt = dt_sec.min(BOSS_BAR_MAX_DT_SEC);
        if self.trail_hold_sec > 0.0 {
            if dt <= self.trail_hold_sec {
                self.trail_hold_sec -= dt;
                return;
            }
            dt -= self.trail_hold_sec;
            self.trail_hold_sec = 0.0;
        }
        let step_amt = dt * BOSS_TRAIL_DRAIN_PER_SEC;
        if self.trail_frac > safe_h {
            self.trail_frac = (self.trail_frac - step_amt).max(safe_h);
        }
        if self.has_shield && self.shield_trail_frac > safe_s {
            self.shield_trail_frac = (self.shield_trail_frac - step_amt).max(safe_s);
        }
    }

    /// Formats a deterministic, N6-clean serialized boss bar token for `_root.__ow_boss_bar`.
    pub fn to_serialized_token(&self, player_level: u32) -> String {
        let clean = self.sanitized();
        let skull = u8::from(clean.is_skull_danger(player_level));
        let has_s = u8::from(clean.has_shield);
        let aff_list: String = clean
            .active_afflictions()
            .into_iter()
            .map(BossAfflictionKind::tag)
            .collect::<Vec<_>>()
            .join(",");
        let name = if clean.display_name.is_empty() {
            "BOSS"
        } else {
            clean.display_name.as_str()
        };
        format!(
            "{name}|lv={}|sk={skull}|hp={}|ht={}|sh={has_s}|sp={}|st={}|af={aff_list}|pl={}",
            clean.level,
            unit_frac_permille(clean.health_frac),
            unit_frac_permille(clean.trail_frac),
            unit_frac_permille(clean.shield_frac),
            unit_frac_permille(clean.shield_trail_frac),
            u8::from(clean.phaselocked),
        )
    }
}

/// Compact 5x7 skull pixel art for boss skull danger badges (**UNVERIFIED** host UI stand-in).
const SKULL_GLYPH_5X7: [u8; 7] = [0b01110, 0b11111, 0b10101, 0b11111, 0b01110, 0b01010, 0b00000];

fn push_skull_danger_badge(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    size: f32,
    pixel_scale: f32,
) {
    let x1 = x0 + size;
    let y1 = y0 + size;
    out.push(Rect::new(x0, y0, x1, y1, BOSS_SKULL_BG));
    push_frame_outline(out, x0, y0, x1, y1, 1.0, BOSS_SKULL_BORDER);
    let glyph_w = 5.0 * pixel_scale;
    let glyph_h = 6.0 * pixel_scale;
    let gx = x0 + (size - glyph_w) * 0.5;
    let gy = y0 + (size - glyph_h) * 0.5;
    for (ry, &bits) in SKULL_GLYPH_5X7.iter().enumerate() {
        if bits == 0 {
            continue;
        }
        let py0 = gy + (ry as f32) * pixel_scale;
        let py1 = py0 + pixel_scale;
        let mut col = 0u8;
        while col < 5 {
            if (bits & (1u8 << (4 - col))) != 0 {
                let start = col;
                while col < 5 && (bits & (1u8 << (4 - col))) != 0 {
                    col += 1;
                }
                out.push(Rect::new(
                    gx + f32::from(start) * pixel_scale,
                    py0,
                    gx + f32::from(col) * pixel_scale,
                    py1,
                    BOSS_SKULL_INK,
                ));
            } else {
                col += 1;
            }
        }
    }
}

fn push_boss_segmented_bar(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    width: f32,
    height: f32,
    fill_frac: f32,
    trail_frac: f32,
    fill_color: [u8; 4],
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let f = clamp_unit_or_zero(fill_frac);
    let t = clamp_trail_or_floor(trail_frac, f);
    out.push(Rect::new(x0, y0, x0 + width, y0 + height, BOSS_TRACK_BG));
    if t > f {
        out.push(Rect::new(
            x0 + width * f,
            y0,
            x0 + width * t,
            y0 + height,
            BOSS_DAMAGE_TRAIL_YELLOW_WHITE,
        ));
    }
    if f > 0.0 {
        out.push(Rect::new(x0, y0, x0 + width * f, y0 + height, fill_color));
    }
    // Subtle vertical segment dividers matching BL2's segmented boss gauge look (UNVERIFIED).
    let seg_w = width / (BOSS_HEALTH_BAR_SEGMENTS as f32);
    if seg_w >= 8.0 {
        for seg in 1..BOSS_HEALTH_BAR_SEGMENTS {
            let sx = x0 + (seg as f32) * seg_w;
            out.push(Rect::new(sx - 0.5, y0, sx + 0.5, y0 + height, BOSS_SEGMENT_DIVIDER));
        }
    }
}

/// Builds top-center dedicated boss health/shield/status bar rectangles for 1–2 simultaneous bosses
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in layout, colors, and trail curves).
///
/// Skips dead (`health_frac <= 0.0`) or non-finite entries and caps output at
/// [`MAX_BOSS_HEALTH_BARS`] bars and [`BOSS_HEALTH_BAR_MAX_RECTS`] rectangles.
pub fn rects_boss_health_bars(
    width: u32,
    height: u32,
    player_level: u32,
    bosses: &[BossHealthBarView],
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_boss_health_bars_into(&mut out, width, height, player_level, bosses);
    out
}

fn push_boss_health_bars_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    player_level: u32,
    bosses: &[BossHealthBarView],
) {
    if width < 4 || height < 4 || bosses.is_empty() {
        return;
    }
    let alive: Vec<BossHealthBarView> = bosses
        .iter()
        .filter(|b| b.is_alive())
        .take(MAX_BOSS_HEALTH_BARS)
        .map(BossHealthBarView::sanitized)
        .collect();
    if alive.is_empty() {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    let is_dual = alive.len() == 2;
    let gap = if is_dual { (18.0 * vp_scale).round().max(6.0) } else { 0.0 };
    let margin_x = (12.0 * vp_scale).min(w * 0.05);
    let avail_w = (w - margin_x * 2.0 - gap).max(2.0);
    let desired_bar_w = if is_dual {
        (w * 0.34).clamp(180.0 * vp_scale, 440.0 * vp_scale)
    } else {
        (w * 0.42).clamp(280.0 * vp_scale, 560.0 * vp_scale)
    };
    let bar_frame_w = desired_bar_w.min(if is_dual { avail_w * 0.5 } else { avail_w });
    let total_w = bar_frame_w * (alive.len() as f32) + gap;
    let start_x = ((w - total_w) * 0.5).max(0.0);
    let top_y = (h * 0.032).clamp(4.0, (h * 0.12).max(4.0));

    let pad_x = (10.0 * vp_scale).max(4.0);
    let pad_y = (6.0 * vp_scale).max(3.0);
    let name_scale = (1.5 * vp_scale).clamp(1.0, 2.2);
    let name_h = 7.0 * name_scale;
    let badge_size = (name_h + 4.0 * vp_scale).clamp(10.0, 22.0);
    let shield_h = (6.0 * vp_scale).round().max(3.0);
    let health_h = (11.0 * vp_scale).round().max(5.0);
    let bar_gap = (3.0 * vp_scale).max(1.0);
    let chip_scale = (1.0 * vp_scale).clamp(0.85, 1.4);
    let chip_pad_x = (4.0 * vp_scale).max(2.0);
    let chip_pad_y = (2.0 * vp_scale).max(1.0);
    let chip_h = 7.0 * chip_scale + chip_pad_y * 2.0;

    let start_len = out.len();
    for (idx, boss) in alive.iter().enumerate() {
        if out.len().saturating_sub(start_len) >= BOSS_HEALTH_BAR_MAX_RECTS {
            break;
        }
        let fx0 = start_x + (idx as f32) * (bar_frame_w + gap);
        let fx1 = fx0 + bar_frame_w;
        let skull = boss.is_skull_danger(player_level);
        let afflictions = boss.active_afflictions();
        let has_chips = !afflictions.is_empty() || boss.phaselocked;
        let bars_h = health_h + if boss.has_shield { shield_h + bar_gap } else { 0.0 };
        let frame_h = pad_y
            + name_h.max(badge_size)
            + 5.0 * vp_scale
            + bars_h
            + if has_chips { 4.0 * vp_scale + chip_h } else { 0.0 }
            + pad_y;
        let fy0 = top_y;
        let fy1 = fy0 + frame_h;

        // Outer frame backdrop + border (brighter crimson border on skull-danger bosses).
        out.push(Rect::new(fx0, fy0, fx1, fy1, BOSS_FRAME_BG));
        let border_col = if skull {
            BOSS_FRAME_BORDER_SKULL
        } else {
            BOSS_FRAME_BORDER
        };
        push_frame_outline(out, fx0, fy0, fx1, fy1, 1.5, border_col);
        out.push(Rect::new(fx0, fy0, fx1, fy0 + 2.0, border_col));

        // Header row: optional skull badge + level badge + boss nameplate.
        let mut cursor_x = fx0 + pad_x;
        let header_mid_y = fy0 + pad_y + name_h.max(badge_size) * 0.5;
        let name_y = header_mid_y - name_h * 0.5;
        if skull {
            let skull_px = (badge_size / 8.0).max(1.0);
            push_skull_danger_badge(out, cursor_x, header_mid_y - badge_size * 0.5, badge_size, skull_px);
            cursor_x += badge_size + 6.0 * vp_scale;
        }
        let lv_text = format!("LV {}", boss.level);
        let lv_col = if skull { BOSS_SKULL_BORDER } else { VENDOR_GOLD };
        push_shadowed_bitmap_text(out, cursor_x, name_y, name_scale, &lv_text, lv_col);
        cursor_x += text_width_5x7(&lv_text, name_scale) + 8.0 * vp_scale;

        let inner_right = fx1 - pad_x;
        let avail_name_w = (inner_right - cursor_x).max(0.0);
        let char_adv = 6.0 * name_scale;
        let max_chars = ((avail_name_w + name_scale) / char_adv).floor().max(0.0) as usize;
        let name_raw = if boss.display_name.is_empty() {
            "BOSS"
        } else {
            boss.display_name.as_str()
        };
        if max_chars >= 1 {
            let fitted = fit_text(name_raw, max_chars);
            push_shadowed_bitmap_text(out, cursor_x, name_y, name_scale, &fitted, HUD_TEXT_MAIN);
        }

        // Segmented Shield (blue) + Health (crimson) bars with delayed yellow-white trails.
        let bx0 = fx0 + pad_x;
        let bw = (inner_right - bx0).max(0.0);
        let mut by = fy0 + pad_y + name_h.max(badge_size) + 5.0 * vp_scale;
        if boss.has_shield {
            push_boss_segmented_bar(
                out,
                bx0,
                by,
                bw,
                shield_h,
                boss.shield_frac,
                boss.shield_trail_frac,
                BOSS_SHIELD_BLUE,
            );
            by += shield_h + bar_gap;
        }
        push_boss_segmented_bar(
            out,
            bx0,
            by,
            bw,
            health_h,
            boss.health_frac,
            boss.trail_frac,
            BOSS_HEALTH_CRIMSON,
        );
        by += health_h + 4.0 * vp_scale;

        // Active elemental affliction chips (`Burn`/`Shock`/`Corrode`/`Slag`) + optional `LOCK`.
        if has_chips {
            let mut chip_x = bx0;
            for aff in afflictions {
                let tag = if is_dual { aff.short_tag() } else { aff.tag() };
                let cw = text_width_5x7(tag, chip_scale) + chip_pad_x * 2.0;
                if chip_x + cw > inner_right {
                    break;
                }
                let bg = aff.color_srgb();
                out.push(Rect::new(chip_x, by, chip_x + cw, by + chip_h, bg));
                push_frame_outline(out, chip_x, by, chip_x + cw, by + chip_h, 1.0, BOSS_SEGMENT_DIVIDER);
                push_bitmap_text(
                    out,
                    chip_x + chip_pad_x,
                    by + chip_pad_y,
                    chip_scale,
                    tag,
                    BOSS_CHIP_TEXT_DARK,
                );
                chip_x += cw + 4.0 * vp_scale;
            }
            if boss.phaselocked {
                let tag = "LOCK";
                let cw = text_width_5x7(tag, chip_scale) + chip_pad_x * 2.0;
                if chip_x + cw <= inner_right {
                    out.push(Rect::new(chip_x, by, chip_x + cw, by + chip_h, STATUS_BADGE_LOCK));
                    push_frame_outline(out, chip_x, by, chip_x + cw, by + chip_h, 1.0, BOSS_SEGMENT_DIVIDER);
                    push_bitmap_text(
                        out,
                        chip_x + chip_pad_x,
                        by + chip_pad_y,
                        chip_scale,
                        tag,
                        BOSS_CHIP_TEXT_DARK,
                    );
                }
            }
        }
    }

    if out.len().saturating_sub(start_len) > BOSS_HEALTH_BAR_MAX_RECTS {
        out.truncate(start_len + BOSS_HEALTH_BAR_MAX_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

/// Active Maya kill-skill and triggered buff icon kinds displayed above the XP bar
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in order, tags, and palettes).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudBuffSkillKind {
    Wreck,
    Accelerate,
    Inertia,
    KineticReflection,
    LifeTap,
    Elated,
    Reaper,
    ChainReaction,
    BlightPhoenix,
    CloudKill,
}

impl HudBuffSkillKind {
    /// Full canonical display name.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Wreck => "Wreck",
            Self::Accelerate => "Accelerate",
            Self::Inertia => "Inertia",
            Self::KineticReflection => "Kinetic Reflection",
            Self::LifeTap => "Life Tap",
            Self::Elated => "Elated",
            Self::Reaper => "Reaper",
            Self::ChainReaction => "Chain Reaction",
            Self::BlightPhoenix => "Blight Phoenix",
            Self::CloudKill => "Cloud Kill",
        }
    }

    /// Compact 3-character badge glyph rendered inside the buff icon tile (**UNVERIFIED**).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Wreck => "WRK",
            Self::Accelerate => "ACC",
            Self::Inertia => "INR",
            Self::KineticReflection => "KRF",
            Self::LifeTap => "LTP",
            Self::Elated => "ELT",
            Self::Reaper => "RPR",
            Self::ChainReaction => "CHR",
            Self::BlightPhoenix => "BPH",
            Self::CloudKill => "CLK",
        }
    }

    /// Maya skill tree owning this skill (`"Motion"`, `"Harmony"`, or `"Cataclysm"`).
    pub const fn tree_name(self) -> &'static str {
        match self {
            Self::Accelerate | Self::Inertia | Self::KineticReflection => "Motion",
            Self::Wreck | Self::LifeTap | Self::Elated => "Harmony",
            Self::Reaper | Self::ChainReaction | Self::BlightPhoenix | Self::CloudKill => "Cataclysm",
        }
    }

    /// True for kill-triggered skills (`Inertia`, `KineticReflection`, `LifeTap`, `BlightPhoenix`).
    pub const fn is_kill_skill(self) -> bool {
        matches!(
            self,
            Self::Inertia | Self::KineticReflection | Self::LifeTap | Self::BlightPhoenix
        )
    }

    /// Host stand-in tree accent sRGB color (**UNVERIFIED**).
    pub const fn accent_srgb(self) -> [u8; 4] {
        match self {
            Self::Accelerate | Self::Inertia | Self::KineticReflection => [76, 214, 255, 255],
            Self::Wreck | Self::LifeTap | Self::Elated => [108, 232, 132, 255],
            Self::Reaper | Self::ChainReaction | Self::BlightPhoenix | Self::CloudKill => [255, 138, 56, 255],
        }
    }

    /// Deterministic display sort order (Motion -> Harmony -> Cataclysm; **UNVERIFIED**).
    pub const fn sort_order(self) -> u8 {
        match self {
            Self::Accelerate => 0,
            Self::Inertia => 1,
            Self::KineticReflection => 2,
            Self::Wreck => 3,
            Self::Elated => 4,
            Self::LifeTap => 5,
            Self::Reaper => 6,
            Self::ChainReaction => 7,
            Self::BlightPhoenix => 8,
            Self::CloudKill => 9,
        }
    }

    /// Resolves a skill token name (case-insensitive, ignoring spaces/underscores) into a kind.
    pub fn from_token(token: &str) -> Option<Self> {
        let key: String = token
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "wreck" | "wrk" => Some(Self::Wreck),
            "accelerate" | "acc" => Some(Self::Accelerate),
            "inertia" | "inr" => Some(Self::Inertia),
            "kineticreflection" | "krf" => Some(Self::KineticReflection),
            "lifetap" | "ltp" => Some(Self::LifeTap),
            "elated" | "elt" => Some(Self::Elated),
            "reaper" | "rpr" => Some(Self::Reaper),
            "chainreaction" | "chr" => Some(Self::ChainReaction),
            "blightphoenix" | "bph" => Some(Self::BlightPhoenix),
            "cloudkill" | "clk" => Some(Self::CloudKill),
            _ => None,
        }
    }
}

/// Entry in the active kill-skill and action-skill buff strip rendered above the XP bar
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct HudBuffIconEntry {
    pub skill: HudBuffSkillKind,
    pub label: String,
    pub remaining_frac_01: f32,
    pub stacks: u32,
    pub rank: u32,
    pub is_active: bool,
}

impl HudBuffIconEntry {
    /// Creates an active buff icon entry with sanitized `remaining_frac_01`.
    pub fn new(skill: HudBuffSkillKind, remaining_frac_01: f32, stacks: u32, rank: u32) -> Self {
        let rem = clamp_unit_or_zero(remaining_frac_01);
        Self {
            skill,
            label: skill.display_name().to_string(),
            remaining_frac_01: rem,
            stacks,
            rank,
            is_active: rem > 0.0,
        }
    }

    /// Overrides the sanitized label string.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = sanitize_hud_token_text(&label.into(), HUD_BUFF_LABEL_MAX_CHARS);
        self
    }

    /// Explicitly toggles active visibility.
    pub fn with_active(mut self, active: bool) -> Self {
        self.is_active = active;
        self
    }

    /// Returns `true` when this buff is active with finite positive remaining fraction.
    pub fn is_visible(&self) -> bool {
        self.is_active && self.remaining_frac_01.is_finite() && self.remaining_frac_01 > 0.0
    }

    /// Returns a sanitized copy with clamped `remaining_frac_01` and bounded label.
    pub fn sanitized(&self) -> Self {
        let rem = clamp_unit_or_zero(self.remaining_frac_01);
        Self {
            skill: self.skill,
            label: sanitize_hud_token_text(&self.label, HUD_BUFF_LABEL_MAX_CHARS),
            remaining_frac_01: rem,
            stacks: self.stacks,
            rank: self.rank,
            is_active: self.is_active && rem > 0.0,
        }
    }

    /// Compact stack/rank badge text rendered on the icon corner (`xN` when `stacks > 1`, else
    /// `RN` when `rank > 0`; **UNVERIFIED** host format).
    pub fn badge_text(&self) -> Option<String> {
        if self.stacks > 1 {
            Some(format!("X{}", self.stacks.min(99)))
        } else if self.rank > 0 {
            Some(format!("R{}", self.rank.min(99)))
        } else {
            None
        }
    }
}

/// Builds the BL2-style hexagonal/square kill-skill & action-skill buff icon strip positioned
/// above the bottom-center XP bar, capped at [`MAX_HUD_BUFF_ICONS`]
/// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
pub fn rects_skill_buff_strip(width: u32, height: u32, buffs: &[HudBuffIconEntry]) -> Vec<Rect> {
    let mut out = Vec::new();
    push_skill_buff_strip_into(&mut out, width, height, buffs);
    out
}

fn push_skill_buff_strip_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    buffs: &[HudBuffIconEntry],
) {
    if width < 4 || height < 4 || buffs.is_empty() {
        return;
    }
    let visible: Vec<HudBuffIconEntry> = buffs
        .iter()
        .filter(|b| b.is_visible())
        .take(MAX_HUD_BUFF_ICONS)
        .map(HudBuffIconEntry::sanitized)
        .collect();
    if visible.is_empty() {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    let tile_size = (42.0 * vp_scale).round().clamp(24.0, 62.0);
    let gap = (8.0 * vp_scale).round().max(3.0);
    let count = visible.len() as f32;
    let total_w = tile_size * count + gap * (count - 1.0);
    let start_x = ((w - total_w) * 0.5).max(4.0);
    // Anchored cleanly above the bottom-center XP bar (`y0 ~ 0.915 * h`).
    let tile_y1 = (h * 0.892).min(h - 6.0).max(tile_size + 2.0);
    let tile_y0 = (tile_y1 - tile_size).max(2.0);
    let chamfer = (5.0 * vp_scale).round().clamp(2.0, 8.0);
    let fill_h = (5.0 * vp_scale).round().clamp(3.0, 8.0);
    let tag_scale = (1.15 * vp_scale).clamp(0.85, 1.6);
    let badge_scale = (0.9 * vp_scale).clamp(0.75, 1.25);

    let start_len = out.len();
    for (idx, buff) in visible.iter().enumerate() {
        if out.len().saturating_sub(start_len) >= HUD_BUFF_STRIP_MAX_RECTS {
            break;
        }
        let x0 = start_x + (idx as f32) * (tile_size + gap);
        let x1 = x0 + tile_size;
        let accent = buff.skill.accent_srgb();

        // Chamfered hexagonal/square BL2-style buff tile backing (3 overlapping rects).
        out.push(Rect::new(x0 + chamfer, tile_y0, x1 - chamfer, tile_y1, BUFF_TILE_BG));
        out.push(Rect::new(x0, tile_y0 + chamfer, x1, tile_y1 - chamfer, BUFF_TILE_BG));
        // Outer accent frame bars emphasizing top/sides/bottom without covering chamfered corners.
        out.push(Rect::new(x0 + chamfer, tile_y0, x1 - chamfer, tile_y0 + 2.0, accent));
        out.push(Rect::new(x0 + chamfer, tile_y1 - 1.5, x1 - chamfer, tile_y1, accent));
        out.push(Rect::new(x0, tile_y0 + chamfer, x0 + 2.0, tile_y1 - chamfer, accent));
        out.push(Rect::new(x1 - 2.0, tile_y0 + chamfer, x1, tile_y1 - chamfer, accent));

        // Centered 3-character skill glyph tag (`WRK`, `ACC`, `INR`, ...).
        let tag = buff.skill.short_tag();
        let tw = text_width_5x7(tag, tag_scale);
        let th = 7.0 * tag_scale;
        let tx = x0 + (tile_size - tw) * 0.5;
        let ty = tile_y0 + ((tile_size - fill_h - 4.0 * vp_scale) - th) * 0.5 + 1.0;
        push_shadowed_bitmap_text(out, tx, ty, tag_scale, tag, BUFF_ICON_TEXT);

        // Live `remaining_frac_01` timer drain bar along bottom interior of the tile.
        let bar_x0 = x0 + 4.0 * vp_scale;
        let bar_x1 = x1 - 4.0 * vp_scale;
        let bar_w = (bar_x1 - bar_x0).max(2.0);
        let bar_y1 = tile_y1 - 3.0 * vp_scale;
        let bar_y0 = bar_y1 - fill_h;
        out.push(Rect::new(bar_x0, bar_y0, bar_x1, bar_y1, BUFF_TILE_TRACK));
        let rem = clamp_unit_or_zero(buff.remaining_frac_01);
        if rem > 0.0 {
            out.push(Rect::new(bar_x0, bar_y0, bar_x0 + bar_w * rem, bar_y1, accent));
        }

        // Stack/rank badge pill on the top-right corner (`x3`, `R5`).
        if let Some(badge) = buff.badge_text() {
            let bw = text_width_5x7(&badge, badge_scale) + 4.0 * vp_scale;
            let bh = 7.0 * badge_scale + 3.0 * vp_scale;
            let bx1 = x1 + 2.0 * vp_scale;
            let bx0 = bx1 - bw;
            let by0 = (tile_y0 - 3.0 * vp_scale).max(0.0);
            let by1 = by0 + bh;
            out.push(Rect::new(bx0, by0, bx1, by1, BUFF_BADGE_BG));
            push_frame_outline(out, bx0, by0, bx1, by1, 1.0, accent);
            push_bitmap_text(
                out,
                bx0 + 2.0 * vp_scale,
                by0 + 1.5 * vp_scale,
                badge_scale,
                &badge,
                BUFF_BADGE_TEXT,
            );
        }
    }

    if out.len().saturating_sub(start_len) > HUD_BUFF_STRIP_MAX_RECTS {
        out.truncate(start_len + HUD_BUFF_STRIP_MAX_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

/// Smooth XP bar gain delta pulse state highlighting recently gained XP chunks and triggering a
/// golden flash when crossing a level-up threshold (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct XpBarGainPulse {
    pub prev_xp_frac_01: f32,
    pub curr_xp_frac_01: f32,
    pub last_xp_gain: u32,
    pub age_sec: f32,
    pub duration_sec: f32,
    pub level_up_flash_age_sec: f32,
    pub level_up_flash_duration_sec: f32,
    pub level_up_active: bool,
    pub new_level: u32,
}

impl Default for XpBarGainPulse {
    fn default() -> Self {
        Self::new()
    }
}

impl XpBarGainPulse {
    /// Creates an idle XP bar gain pulse state.
    pub fn new() -> Self {
        Self {
            prev_xp_frac_01: 0.0,
            curr_xp_frac_01: 0.0,
            last_xp_gain: 0,
            age_sec: XP_PULSE_DURATION_SEC,
            duration_sec: XP_PULSE_DURATION_SEC,
            level_up_flash_age_sec: XP_LEVEL_UP_FLASH_DURATION_SEC,
            level_up_flash_duration_sec: XP_LEVEL_UP_FLASH_DURATION_SEC,
            level_up_active: false,
            new_level: 1,
        }
    }

    /// Triggers a smooth delta pulse from `prev_frac` to `new_frac`, optionally firing the golden
    /// level-up threshold flash when `crossed_level_up` is true.
    pub fn trigger_gain(
        &mut self,
        prev_frac: f32,
        new_frac: f32,
        xp_amount: u32,
        crossed_level_up: bool,
        new_level: u32,
    ) {
        let p = clamp_unit_or_zero(prev_frac);
        let c = clamp_unit_or_zero(new_frac);
        self.prev_xp_frac_01 = if crossed_level_up { 0.0 } else { p.min(c) };
        self.curr_xp_frac_01 = c;
        self.last_xp_gain = xp_amount;
        self.age_sec = 0.0;
        self.duration_sec = if self.duration_sec.is_finite() && self.duration_sec > 0.0 {
            self.duration_sec
        } else {
            XP_PULSE_DURATION_SEC
        };
        if crossed_level_up {
            self.level_up_active = true;
            self.level_up_flash_age_sec = 0.0;
            self.level_up_flash_duration_sec = if self.level_up_flash_duration_sec.is_finite()
                && self.level_up_flash_duration_sec > 0.0
            {
                self.level_up_flash_duration_sec
            } else {
                XP_LEVEL_UP_FLASH_DURATION_SEC
            };
            self.new_level = new_level.max(1);
        }
    }

    /// Advances pulse and golden level-up flash timers with NaN/negative/hitch `dt` guards.
    pub fn step(&mut self, dt_sec: f32) {
        if !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            self.duration_sec = XP_PULSE_DURATION_SEC;
        }
        if !self.level_up_flash_duration_sec.is_finite()
            || self.level_up_flash_duration_sec <= 0.0
        {
            self.level_up_flash_duration_sec = XP_LEVEL_UP_FLASH_DURATION_SEC;
        }
        if !self.age_sec.is_finite() || self.age_sec < 0.0 {
            self.age_sec = self.duration_sec;
        }
        if !self.level_up_flash_age_sec.is_finite() || self.level_up_flash_age_sec < 0.0 {
            self.level_up_flash_age_sec = self.level_up_flash_duration_sec;
            self.level_up_active = false;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt = dt_sec.min(BOSS_BAR_MAX_DT_SEC);
        self.age_sec = (self.age_sec + dt).min(self.duration_sec);
        if self.level_up_active {
            self.level_up_flash_age_sec =
                (self.level_up_flash_age_sec + dt).min(self.level_up_flash_duration_sec);
            if self.level_up_flash_age_sec >= self.level_up_flash_duration_sec {
                self.level_up_active = false;
            }
        }
    }

    /// Smooth quadratic ease-out intensity (`1.0 -> 0.0`) for the recent XP gain delta highlight
    /// (**UNVERIFIED** decay curve).
    pub fn pulse_intensity(&self) -> f32 {
        if self.last_xp_gain == 0
            || !self.age_sec.is_finite()
            || !self.duration_sec.is_finite()
            || self.duration_sec <= 0.0
            || self.age_sec >= self.duration_sec
        {
            return 0.0;
        }
        let t = (self.age_sec / self.duration_sec).clamp(0.0, 1.0);
        let inv = 1.0 - t;
        inv * inv
    }

    /// Smooth golden flash intensity (`1.0 -> 0.0`) when crossing a level-up threshold
    /// (**UNVERIFIED** decay curve).
    pub fn level_up_flash_intensity(&self) -> f32 {
        if !self.level_up_active
            || !self.level_up_flash_age_sec.is_finite()
            || !self.level_up_flash_duration_sec.is_finite()
            || self.level_up_flash_duration_sec <= 0.0
            || self.level_up_flash_age_sec >= self.level_up_flash_duration_sec
        {
            return 0.0;
        }
        let t = (self.level_up_flash_age_sec / self.level_up_flash_duration_sec).clamp(0.0, 1.0);
        let inv = 1.0 - t;
        inv * inv
    }

    /// Returns `true` while either the XP chunk pulse or golden level-up flash is visible.
    pub fn is_active(&self) -> bool {
        self.pulse_intensity() > 0.0 || self.level_up_flash_intensity() > 0.0
    }

    /// Clamped `[start, end]` chunk fraction on `0.0..=1.0` highlighted by the pulse.
    pub fn chunk_span(&self) -> (f32, f32) {
        let end = clamp_unit_or_zero(self.curr_xp_frac_01);
        let start = if self.prev_xp_frac_01.is_finite() { self.prev_xp_frac_01.clamp(0.0, end) } else { 0.0 };
        (start, end)
    }

    /// Returns a sanitized copy with finite clamped fields.
    pub fn sanitized(&self) -> Self {
        let (start, end) = self.chunk_span();
        let dur = if self.duration_sec.is_finite() && self.duration_sec > 0.0 {
            self.duration_sec
        } else {
            XP_PULSE_DURATION_SEC
        };
        let lu_dur = if self.level_up_flash_duration_sec.is_finite()
            && self.level_up_flash_duration_sec > 0.0
        {
            self.level_up_flash_duration_sec
        } else {
            XP_LEVEL_UP_FLASH_DURATION_SEC
        };
        Self {
            prev_xp_frac_01: start,
            curr_xp_frac_01: end,
            last_xp_gain: self.last_xp_gain,
            age_sec: if self.age_sec.is_finite() {
                self.age_sec.clamp(0.0, dur)
            } else {
                dur
            },
            duration_sec: dur,
            level_up_flash_age_sec: if self.level_up_flash_age_sec.is_finite() {
                self.level_up_flash_age_sec.clamp(0.0, lu_dur)
            } else {
                lu_dur
            },
            level_up_flash_duration_sec: lu_dur,
            level_up_active: self.level_up_active,
            new_level: self.new_level.max(1),
        }
    }
}

/// Builds bottom-center XP bar gain pulse rectangles (and golden level-up flash when crossing a
/// level-up threshold) (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
pub fn rects_xp_bar_gain_pulse(width: u32, height: u32, pulse: &XpBarGainPulse) -> Vec<Rect> {
    let mut out = Vec::new();
    push_xp_bar_gain_pulse_into(&mut out, width, height, pulse);
    out
}

fn push_xp_bar_gain_pulse_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    pulse: &XpBarGainPulse,
) {
    if width < 4 || height < 4 {
        return;
    }
    let clean = pulse.sanitized();
    let pulse_i = clean.pulse_intensity();
    let flash_i = clean.level_up_flash_intensity();
    if pulse_i <= 0.0 && flash_i <= 0.0 {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    let bar_w = (w * 0.42).clamp(220.0 * vp_scale, 640.0 * vp_scale).min(w - 16.0).max(2.0);
    let bar_h = (10.0 * vp_scale).round().clamp(5.0, 16.0);
    let x0 = ((w - bar_w) * 0.5).max(0.0);
    let x1 = x0 + bar_w;
    let y0 = (h * 0.918).min(h - bar_h - 4.0).max(2.0);
    let y1 = y0 + bar_h;
    let start_len = out.len();

    // Base XP bar track + border.
    out.push(Rect::new(x0, y0, x1, y1, XP_BAR_TRACK_BG));
    let border_col = if flash_i > 0.0 {
        [
            XP_BAR_LEVEL_BORDER_RGB[0],
            XP_BAR_LEVEL_BORDER_RGB[1],
            XP_BAR_LEVEL_BORDER_RGB[2],
            scale_alpha(250, 0.5 + 0.5 * flash_i),
        ]
    } else {
        XP_BAR_BORDER
    };
    push_frame_outline(out, x0, y0, x1, y1, 1.0, border_col);

    // Current XP fill.
    let (span_start, span_end) = clean.chunk_span();
    if span_end > 0.0 {
        out.push(Rect::new(x0, y0 + 1.0, x0 + bar_w * span_end, y1 - 1.0, XP_BAR_FILL_CYAN));
    }

    // Highlighted recently gained XP chunk pulse with smooth decay.
    if pulse_i > 0.0 {
        let p_alpha = scale_alpha(245, pulse_i);
        if p_alpha > 0 && span_end > span_start {
            out.push(Rect::new(
                x0 + bar_w * span_start,
                y0,
                x0 + bar_w * span_end,
                y1,
                [XP_BAR_PULSE_RGB[0], XP_BAR_PULSE_RGB[1], XP_BAR_PULSE_RGB[2], p_alpha],
            ));
        }
        // Subtle expanding white-cyan shimmer line above the gained chunk.
        let glow_h = (2.0 * vp_scale).max(1.0);
        let glow_a = scale_alpha(180, pulse_i);
        if glow_a > 0 && span_end > span_start {
            out.push(Rect::new(
                x0 + bar_w * span_start,
                (y0 - glow_h - 1.0).max(0.0),
                x0 + bar_w * span_end,
                (y0 - 1.0).max(0.0),
                [XP_BAR_PULSE_RGB[0], XP_BAR_PULSE_RGB[1], XP_BAR_PULSE_RGB[2], glow_a],
            ));
        }
    }

    // Golden flash across the entire XP bar when crossing a level-up threshold.
    if flash_i > 0.0 {
        let flash_a = scale_alpha(235, flash_i);
        if flash_a > 0 {
            out.push(Rect::new(
                x0,
                y0,
                x1,
                y1,
                [
                    XP_BAR_LEVEL_FLASH_RGB[0],
                    XP_BAR_LEVEL_FLASH_RGB[1],
                    XP_BAR_LEVEL_FLASH_RGB[2],
                    flash_a,
                ],
            ));
            let halo = (3.0 * vp_scale).max(1.0);
            let halo_a = scale_alpha(150, flash_i);
            if halo_a > 0 {
                let halo_col = [XP_BAR_LEVEL_BORDER_RGB[0], XP_BAR_LEVEL_BORDER_RGB[1], XP_BAR_LEVEL_BORDER_RGB[2], halo_a];
                push_frame_outline(out, (x0 - halo).max(0.0), (y0 - halo).max(0.0), (x1 + halo).min(w), (y1 + halo).min(h), 1.5, halo_col);
            }
            let badge_scale = (1.15 * vp_scale).clamp(0.85, 1.5);
            let label = format!("LVL {}", clean.new_level);
            let lw = text_width_5x7(&label, badge_scale);
            let lh = 7.0 * badge_scale;
            let lx = (x1 - lw).max(x0);
            let ly = (y0 - lh - 4.0 * vp_scale).max(0.0);
            push_shadowed_bitmap_text(
                out,
                lx,
                ly,
                badge_scale,
                &label,
                [
                    XP_BAR_LEVEL_FLASH_RGB[0],
                    XP_BAR_LEVEL_FLASH_RGB[1],
                    XP_BAR_LEVEL_FLASH_RGB[2],
                    scale_alpha(255, flash_i.max(0.35)),
                ],
            );
        }
    }

    if out.len().saturating_sub(start_len) > XP_BAR_GAIN_PULSE_MAX_RECTS {
        out.truncate(start_len + XP_BAR_GAIN_PULSE_MAX_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

// ===========================================================================
// Wave 24 #3 — Combat HUD Feedback Rect Builders (UNVERIFIED host stand-in)
// ===========================================================================

/// Hard upper bound on rectangles emitted by [`rects_vitals_alerts`] (Wave 24 #3; **UNVERIFIED**).
pub const VITALS_ALERTS_MAX_RECTS: usize = 256;
/// Hard upper bound on rectangles emitted by [`rects_milestone_banner`] (Wave 24 #3; **UNVERIFIED**).
pub const MILESTONE_BANNER_MAX_RECTS: usize = 512;

const VITALS_LOW_AMMO_RGB: [u8; 3] = [255, 190, 42];
const VITALS_RELOAD_RGB: [u8; 3] = [242, 62, 52];
const VITALS_SHIELD_BREAK_RGB: [u8; 3] = [246, 86, 56];
const VITALS_SHIELD_RECHARGE_RGB: [u8; 3] = [62, 206, 255];
const VITALS_LOW_HP_VIGNETTE_RGB: [u8; 3] = [196, 18, 24];

/// Builds directional incoming-damage arc quads directly from a
/// [`crate::hud_movie::combat_feedback::DirectionalDamageArcState`] ring
/// (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
pub fn rects_directional_damage_state(
    width: u32,
    height: u32,
    state: &crate::hud_movie::combat_feedback::DirectionalDamageArcState,
) -> Vec<Rect> {
    let arcs = state.to_overlay_arcs();
    rects_directional_damage(width, height, &arcs)
}

/// Builds reticle low-ammo / reload flash, shield-break / recharging pulse indicators, and a
/// perimeter-only low-HP heartbeat vignette (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
pub fn rects_vitals_alerts(
    width: u32,
    height: u32,
    state: &crate::hud_movie::HudVitalsAlertState,
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_vitals_alerts_into(&mut out, width, height, state);
    out
}

fn push_vitals_alerts_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    state: &crate::hud_movie::HudVitalsAlertState,
) {
    if width < 8 || height < 8 || !state.any_active() {
        return;
    }
    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    let start_len = out.len();

    // Perimeter-only low-HP heartbeat vignette keeping the center crosshair keepout clear.
    let hp_alpha_f = state.low_hp_vignette_alpha();
    if hp_alpha_f > 0.0 {
        let edge_h = (h * 0.14).clamp(6.0, 96.0);
        let edge_w = (w * 0.12).clamp(6.0, 96.0);
        let outer_a = scale_alpha(255, hp_alpha_f);
        let inner_a = scale_alpha(255, hp_alpha_f * 0.45);
        if outer_a > 0 {
            let c_out = [
                VITALS_LOW_HP_VIGNETTE_RGB[0],
                VITALS_LOW_HP_VIGNETTE_RGB[1],
                VITALS_LOW_HP_VIGNETTE_RGB[2],
                outer_a,
            ];
            let band = (edge_h * 0.45).max(2.0);
            let side = (edge_w * 0.45).max(2.0);
            out.push(Rect::new(0.0, 0.0, w, band, c_out));
            out.push(Rect::new(0.0, h - band, w, h, c_out));
            out.push(Rect::new(0.0, band, side, h - band, c_out));
            out.push(Rect::new(w - side, band, w, h - band, c_out));
            if inner_a > 0 {
                let c_in = [
                    VITALS_LOW_HP_VIGNETTE_RGB[0],
                    VITALS_LOW_HP_VIGNETTE_RGB[1],
                    VITALS_LOW_HP_VIGNETTE_RGB[2],
                    inner_a,
                ];
                out.push(Rect::new(side, band, w - side, edge_h, c_in));
                out.push(Rect::new(side, h - edge_h, w - side, h - band, c_in));
                out.push(Rect::new(side, edge_h, edge_w, h - edge_h, c_in));
                out.push(Rect::new(w - edge_w, edge_h, w - side, h - edge_h, c_in));
            }
        }
    }

    // Reticle shield-break warning brackets or shield-recharging shimmer brackets.
    let sb_alpha = state.shield_break_pulse_alpha();
    let sr_alpha = state.shield_recharging_pulse_alpha();
    if sb_alpha > 0.0 || sr_alpha > 0.0 {
        let (rgb, a_f) = if sb_alpha >= sr_alpha {
            (VITALS_SHIELD_BREAK_RGB, sb_alpha)
        } else {
            (VITALS_SHIELD_RECHARGE_RGB, sr_alpha)
        };
        let alpha_u8 = scale_alpha(235, a_f);
        if alpha_u8 > 0 {
            let half_gap = (42.0 * vp_scale).min(w * 0.25);
            let brk_h = (30.0 * vp_scale).min(h * 0.16);
            let thick = (3.0 * vp_scale).max(1.5);
            let col = [rgb[0], rgb[1], rgb[2], alpha_u8];
            out.push(Rect::new(cx - half_gap - thick, cy - brk_h * 0.5, cx - half_gap, cy + brk_h * 0.5, col));
            out.push(Rect::new(cx + half_gap, cy - brk_h * 0.5, cx + half_gap + thick, cy + brk_h * 0.5, col));
        }
    }

    // Low-ammo or empty-magazine reload prompt cleanly below the center reticle.
    if let Some(prompt) = state.reticle_prompt_text() {
        let (rgb, pulse_a) = if state.reload_flash_active {
            (VITALS_RELOAD_RGB, state.reload_flash_alpha())
        } else {
            (VITALS_LOW_AMMO_RGB, state.low_ammo_pulse_alpha())
        };
        let fg_a = scale_alpha(255, pulse_a);
        let bg_a = scale_alpha(190, pulse_a);
        if fg_a > 0 {
            let text_scale = (1.15 * vp_scale).clamp(0.80, 1.50);
            let tw = text_width_5x7(prompt, text_scale);
            let th = 7.0 * text_scale;
            let pad_x = 6.0 * vp_scale;
            let pad_y = 3.0 * vp_scale;
            let box_w = (tw + pad_x * 2.0).min(w - 8.0);
            let box_h = (th + pad_y * 2.0).min(h - 8.0);
            let bx0 = (cx - box_w * 0.5).max(2.0);
            let by0 = (cy + 34.0 * vp_scale).min(h - box_h - 4.0).max(2.0);
            out.push(Rect::new(bx0, by0, bx0 + box_w, by0 + box_h, [10, 14, 20, bg_a]));
            push_frame_outline(out, bx0, by0, bx0 + box_w, by0 + box_h, 1.0, [rgb[0], rgb[1], rgb[2], fg_a]);
            push_shadowed_bitmap_text(
                out,
                bx0 + (box_w - tw) * 0.5,
                by0 + (box_h - th) * 0.5,
                text_scale,
                prompt,
                [rgb[0], rgb[1], rgb[2], fg_a],
            );
        }
    }

    if out.len().saturating_sub(start_len) > VITALS_ALERTS_MAX_RECTS {
        out.truncate(start_len + VITALS_ALERTS_MAX_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

/// Builds the single active celebratory milestone banner from a
/// [`crate::hud_movie::MilestoneBannerQueue`] so simultaneous milestones never collide
/// (Wave 24 #3; **UNVERIFIED** host HUD stand-in).
pub fn rects_milestone_banner(
    width: u32,
    height: u32,
    queue: &crate::hud_movie::MilestoneBannerQueue,
) -> Vec<Rect> {
    let mut out = Vec::new();
    push_milestone_banner_into(&mut out, width, height, queue);
    out
}

fn push_milestone_banner_into(
    out: &mut Vec<Rect>,
    width: u32,
    height: u32,
    queue: &crate::hud_movie::MilestoneBannerQueue,
) {
    if width < 16 || height < 16 {
        return;
    }
    let Some(active) = queue.active() else {
        return;
    };
    let alpha_f = active.alpha();
    if alpha_f <= 0.0 {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let vp_scale = (h / 720.0).clamp(0.55, 1.5);
    let banner_w = (w * 0.36)
        .clamp(240.0 * vp_scale, 520.0 * vp_scale)
        .min((w - 20.0).max(0.0));
    let banner_h = (62.0 * vp_scale)
        .clamp(40.0, 96.0)
        .min((h - 12.0).max(0.0));
    if banner_w <= 0.0 || banner_h <= 0.0 {
        return;
    }
    let x0 = ((w - banner_w) * 0.5).max(2.0);
    let y0 = (h * 0.14).min(h - banner_h - 4.0).max(2.0);
    let x1 = x0 + banner_w;
    let y1 = y0 + banner_h;
    let start_len = out.len();

    let bg = active.kind.bg_srgb();
    let accent = active.kind.accent_srgb();
    let bg_col = [bg[0], bg[1], bg[2], scale_alpha(bg[3], alpha_f)];
    let accent_col = [accent[0], accent[1], accent[2], scale_alpha(accent[3], alpha_f)];
    let text_main = [248, 250, 252, scale_alpha(255, alpha_f)];
    let text_sub = [208, 218, 228, scale_alpha(235, alpha_f)];

    out.push(Rect::new(x0, y0, x1, y1, bg_col));
    let bar_h = (3.0 * vp_scale).max(2.0);
    out.push(Rect::new(x0, y0, x1, y0 + bar_h, accent_col));
    push_frame_outline(out, x0, y0, x1, y1, 1.0, accent_col);

    // Remaining lifetime progress bar along the bottom edge of the banner.
    let remain_frac = clamp_unit_or_zero(1.0 - active.progress());
    if remain_frac > 0.0 {
        let prog_h = (2.5 * vp_scale).max(1.5);
        out.push(Rect::new(x0, y1 - prog_h, x0 + banner_w * remain_frac, y1, accent_col));
    }

    let tag_scale = (0.95 * vp_scale).clamp(0.70, 1.30);
    let title_scale = (1.30 * vp_scale).clamp(0.85, 1.85);
    let sub_scale = (0.85 * vp_scale).clamp(0.65, 1.15);

    let tag = active.kind.tag_label();
    let tag_w = text_width_5x7(tag, tag_scale);
    let tag_y = y0 + (6.0 * vp_scale);
    push_shadowed_bitmap_text(out, (x0 + (banner_w - tag_w) * 0.5).max(x0 + 4.0), tag_y, tag_scale, tag, accent_col);

    if !active.title.is_empty() {
        let title_w = text_width_5x7(&active.title, title_scale);
        let title_y = tag_y + 7.0 * tag_scale + 4.0 * vp_scale;
        push_shadowed_bitmap_text(
            out,
            (x0 + (banner_w - title_w) * 0.5).max(x0 + 4.0),
            title_y,
            title_scale,
            &active.title,
            text_main,
        );
        if !active.subtitle.is_empty() {
            let sub_w = text_width_5x7(&active.subtitle, sub_scale);
            let sub_y = title_y + 7.0 * title_scale + 3.0 * vp_scale;
            if sub_y + 7.0 * sub_scale < y1 - 3.0 {
                push_shadowed_bitmap_text(
                    out,
                    (x0 + (banner_w - sub_w) * 0.5).max(x0 + 4.0),
                    sub_y,
                    sub_scale,
                    &active.subtitle,
                    text_sub,
                );
            }
        }
    }

    if out.len().saturating_sub(start_len) > MILESTONE_BANNER_MAX_RECTS {
        out.truncate(start_len + MILESTONE_BANNER_MAX_RECTS);
    }
    clamp_rects_from(out, start_len, w, h);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{perspective_reverse_z_infinite, view_matrix};
    use ow_core::units::Rotator;

    fn vp() -> Mat4 {
        let p = perspective_reverse_z_infinite(43.0, 16.0 / 9.0, 10.0).unwrap();
        p.mul(&view_matrix([0.0; 3], Rotator::default()).unwrap())
    }

    fn shot(impact: Option<[f32; 3]>, age: u64, this_frame: bool, known: bool) -> ShotView {
        ShotView { impact, age_steps: age, this_frame, damage_known: known }
    }

    #[test]
    fn the_crosshair_and_the_placeholder_are_always_there() {
        let r = rects(1280, 720, None, &vp());
        assert_eq!(r.len(), 6);
        assert!(r[0].x0 < 640.0 && r[1].x1 > 640.0 && r[2].y0 < 360.0);
        assert!(rects(0, 720, None, &vp()).is_empty());
    }

    #[test]
    fn a_fresh_shot_flashes_and_marks_its_impact_ahead() {
        let r = rects(1280, 720, Some(&shot(Some([1000.0, 0.0, 0.0]), 0, true, true)), &vp());
        assert!(r.iter().any(|x| x.srgb == FLASH));
        let marker = r.iter().find(|x| x.srgb == HIT).expect("a marker");
        // Straight ahead of the eye: the centre of the screen.
        assert!(((marker.x0 + marker.x1) / 2.0 - 640.0).abs() < 0.01 && ((marker.y0 + marker.y1) / 2.0 - 360.0).abs() < 0.01);
        // NotYet damage is orange; behind the eye, or too old, no marker.
        let r = rects(1280, 720, Some(&shot(Some([1000.0, 0.0, 0.0]), 5, false, false)), &vp());
        assert!(r.iter().any(|x| x.srgb == NOT_YET) && !r.iter().any(|x| x.srgb == FLASH));
        assert_eq!(rects(1280, 720, Some(&shot(Some([-1000.0, 0.0, 0.0]), 0, false, true)), &vp()).len(), 6);
        assert_eq!(rects(1280, 720, Some(&shot(Some([1000.0, 0.0, 0.0]), MARKER_STEPS, false, true)), &vp()).len(), 6);
    }

    #[test]
    fn painting_clips_to_the_image() {
        let mut px = vec![0u8; 4 * 4 * 4];
        paint(&mut px, 4, 4, &[Rect::new(-5.0, 1.0, 2.0, 2.0, [9, 8, 7, 255]), Rect::new(3.0, 3.0, 99.0, 99.0, WHITE)]);
        assert_eq!(&px[(4 + 0) * 4..(4 + 0) * 4 + 4], &[9, 8, 7, 255]);
        assert_eq!(&px[(4 + 1) * 4..(4 + 1) * 4 + 4], &[9, 8, 7, 255]);
        assert_eq!(&px[(4 + 2) * 4..(4 + 2) * 4 + 4], &[0, 0, 0, 0]);
        assert_eq!(&px[(3 * 4 + 3) * 4..(3 * 4 + 3) * 4 + 4], &WHITE);
        // A short buffer is left alone.
        let mut short = vec![0u8; 3];
        paint(&mut short, 4, 4, &[Rect::new(0.0, 0.0, 4.0, 4.0, WHITE)]);
        assert_eq!(short, vec![0, 0, 0]);
    }

    #[test]
    fn rects_first_person_gated_suppresses_overlay_when_bl2_hud_active() {
        let loadout_hud = LoadoutHudView {
            slot_index: 0,
            slot_count: 4,
            title: "Synth Pistol".to_string(),
            manufacturer: "Vladof".to_string(),
            weapon_type: "Pistol".to_string(),
            weapon_family: crate::loadout::WeaponFamily::Pistol,
            rarity_name: "Rare".to_string(),
            rarity_color: [0.2, 0.56, 0.96],
            ammo_in_clip: Some(12),
            ammo_clip_size: Some(12),
            ammo_reserve: Some(210),
            reloading: false,
            crosshair_bloom: 0.0,
            phaselock_label: "Phaselock READY".to_string(),
            phaselock: crate::sim::PhaselockHudState::default(),
        };
        let suppressed = rects_first_person_gated(
            1280,
            720,
            None,
            None,
            Some(&loadout_hud),
            true,
            true,
            false,
            &vp(),
        );
        assert!(
            suppressed.is_empty(),
            "fallback bitmap HUD and duplicate crosshair must be suppressed when BL2 HUD is active"
        );
        let shown = rects_first_person_gated(
            1280,
            720,
            None,
            None,
            Some(&loadout_hud),
            true,
            true,
            true,
            &vp(),
        );
        assert!(shown.len() > 20, "fallback overlay must still render when --no-ui / fallback is active");
    }

    #[test]
    fn wave39_crosshair_bloom_long_title_and_pack_nan_guard() {
        let make_lh = |bloom: f32, title: String, slot_index: usize| LoadoutHudView {
            slot_index,
            slot_count: 4,
            title,
            manufacturer: "Maliwan".to_string(),
            weapon_type: "SMG".to_string(),
            weapon_family: crate::loadout::WeaponFamily::Smg,
            rarity_name: "Rare".to_string(),
            rarity_color: [0.2, 0.56, 0.96],
            ammo_in_clip: Some(24),
            ammo_clip_size: Some(32),
            ammo_reserve: Some(240),
            reloading: false,
            crosshair_bloom: bloom,
            phaselock_label: "Phaselock READY".to_string(),
            phaselock: crate::sim::PhaselockHudState::default(),
        };
        let shot = shot(Some([1000.0, 0.0, 0.0]), 0, true, true);
        let hud = HudSnapshot {
            health: Some(20.0),
            max_health: Some(100.0),
            shield: Some(50.0),
            max_shield: Some(100.0),
            down_phase: DownPhase::Alive,
            target_prompt: None,
            ..HudSnapshot::default()
        };

        let tight = rects_first_person(1280, 720, Some(&shot), Some(&hud), Some(&make_lh(0.0, "Pistol".to_string(), 0)), true, true, &vp());
        let bloomed = rects_first_person(1280, 720, Some(&shot), Some(&hud), Some(&make_lh(1.0, "Pistol".to_string(), 0)), true, true, &vp());
        let nan_bloom = rects_first_person(1280, 720, Some(&shot), Some(&hud), Some(&make_lh(f32::NAN, "Pistol".to_string(), 0)), true, true, &vp());
        assert_valid_overlay_bounds(&tight, 1280, 720);
        assert_valid_overlay_bounds(&bloomed, 1280, 720);
        assert_valid_overlay_bounds(&nan_bloom, 1280, 720);
        assert!(bloomed[0].x1 < tight[0].x1, "crosshair_bloom=1.0 should widen inner gap");
        assert_eq!(nan_bloom[0], tight[0], "NaN crosshair_bloom should fall back to 0.0 gap");

        // Long weapon title + overflowing slot_index + tiny/4K viewports remain strictly clamped.
        let long_title = "VeryLongSyntheticWeaponTitle".repeat(6);
        let overflow = make_lh(0.5, long_title, usize::MAX);
        for (w, h) in [(1280, 720), (3840, 2160), (64, 48), (8, 8), (1, 1), (0, 0)] {
            let out = rects_first_person(w, h, Some(&shot), Some(&hud), Some(&overflow), true, true, &vp());
            assert_valid_overlay_bounds(&out, w, h);
        }

        // pack_overlay_rects_into must skip non-finite and zero/negative-area rects cleanly.
        let mut staging = Vec::new();
        let verts = pack_overlay_rects_into(
            &mut staging,
            (1280, 720),
            &[
                Rect::new(f32::NAN, 0.0, 10.0, 10.0, WHITE),
                Rect::new(0.0, f32::INFINITY, 10.0, 10.0, WHITE),
                Rect::new(20.0, 20.0, 20.0, 30.0, WHITE),
                Rect::new(30.0, 10.0, 10.0, 20.0, WHITE),
                Rect::new(10.0, 10.0, 20.0, 20.0, WHITE),
            ],
            false,
        );
        assert_eq!(verts, 6, "only the 1 valid finite positive-area rect may be packed");
    }

    #[test]
    fn rects_interact_prompt_renders_keycap_and_centered_banner() {
        let banner = rects_interact_prompt(1280, 720, "[E] Open Door");
        assert!(banner.len() > 15, "expected backdrop + keycap + bitmap glyphs");
        assert!(banner.iter().any(|r| r.srgb == PROMPT_BANNER_BG));
        assert!(banner.iter().any(|r| r.srgb == PROMPT_KEYCAP_BG));
        // Centered horizontally in the lower-center third of the screen.
        let bg = banner[0];
        let mid_x = 0.5 * (bg.x0 + bg.x1);
        let mid_y = 0.5 * (bg.y0 + bg.y1);
        assert!((mid_x - 640.0).abs() < 1.0, "expected centered x, got {mid_x}");
        assert!(mid_y > 420.0 && mid_y < 560.0, "expected lower-center y, got {mid_y}");
        assert!(rects_interact_prompt(1280, 720, "   ").is_empty());
        assert!(rects_interact_prompt(0, 720, "[E] Open Door").is_empty());
    }

    #[test]
    fn rects_vendor_overlay_renders_tabs_rows_wallet_and_toast() {
        use crate::vendors::{VendorOverlayView, VendorRowView, VendorTab};

        let featured = VendorRowView {
            title: "Rare Vladof Pistol".to_string(),
            subtitle: "LV 8 VLADOF PISTOL | DMG 34 MAG 14".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color: [0.20, 0.56, 0.96],
            price: 208,
            currency_symbol: "$".to_string(),
            featured: true,
            sold_out: false,
            affordable: true,
        };
        let mut view = VendorOverlayView {
            vendor_name: "Marcus Munitions".to_string(),
            shop_kind_label: "WEAPONS".to_string(),
            tab: VendorTab::Buy,
            selected_index: 0,
            player_money: 250,
            countdown_text: "19:45".to_string(),
            featured: Some(featured.clone()),
            rows: vec![
                featured,
                VendorRowView {
                    title: "Uncommon Jakobs Shotgun".to_string(),
                    subtitle: "LV 8 JAKOBS SHOTGUN | DMG 82 MAG 2".to_string(),
                    rarity_name: "Uncommon".to_string(),
                    rarity_color: [0.24, 0.86, 0.34],
                    price: 156,
                    currency_symbol: "$".to_string(),
                    featured: false,
                    sold_out: false,
                    affordable: true,
                },
            ],
            toast: Some("Bought Uncommon Jakobs Shotgun for $156".to_string()),
            toast_is_error: false,
        };

        let buy_rects = rects_vendor_overlay(1280, 720, &view);
        assert!(buy_rects.len() > 200, "expected full Borderlands vendor panel + glyphs");
        assert!(buy_rects.len() <= GPU_MAX_RECTS, "vendor rects must fit within GPU_MAX_RECTS");
        assert!(buy_rects.iter().any(|r| r.srgb == VENDOR_SCRIM));
        assert!(buy_rects.iter().any(|r| r.srgb == VENDOR_PANEL_BG));
        assert!(buy_rects.iter().any(|r| r.srgb == VENDOR_GOLD));
        assert!(buy_rects.iter().any(|r| r.srgb == VENDOR_TOAST_OK_BG));

        // SELL tab + error toast also render cleanly and stay deterministic.
        view.tab = VendorTab::Sell;
        view.toast = Some("Not enough cash!".to_string());
        view.toast_is_error = true;
        let sell_rects = rects_vendor_overlay(1280, 720, &view);
        assert!(sell_rects.iter().any(|r| r.srgb == VENDOR_TOAST_ERR_BG));
        assert_eq!(sell_rects, rects_vendor_overlay(1280, 720, &view));

        // Tiny viewport refuses cleanly without panicking.
        assert!(rects_vendor_overlay(160, 120, &view).is_empty());
    }

    #[test]
    fn rects_inventory_overlay_renders_normal_and_compare_views_within_gpu_budget() {
        use crate::inventory::InventoryState;
        use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
        use crate::weapon::WeaponStats;

        let mk = |title: &str, maker: &str, fam: WeaponFamily, rarity: &str, dmg: f64, clip: i32| {
            let mut ws = WeaponStats::new(dmg, 0.2, Some(1.0), Some(3000.0));
            ws.clip_size = Some(clip);
            ws.initial_clip = Some(clip);
            ws.reload_time = Some(1.8);
            ws.spread_degrees = 1.4;
            LoadoutSlot::new(title, maker, fam, rarity, 8, ws, GestaltParts::default())
        };
        let lo = PlayLoadout::new(vec![
            mk("Resolute Dart", "Vladof", WeaponFamily::Pistol, "Rare", 42.0, 18),
            mk("Plasma Caster", "Maliwan", WeaponFamily::Smg, "Epic", 36.0, 34),
            mk("Coach Gun", "Jakobs", WeaponFamily::Shotgun, "Uncommon", 24.0, 2),
            mk("Rifleman", "Dahl", WeaponFamily::AssaultRifle, "Common", 31.0, 24),
        ]);
        let mut extra_ws = WeaponStats::new(62.0, 0.25, Some(1.0), Some(4200.0));
        extra_ws.clip_size = Some(10);
        extra_ws.initial_clip = Some(10);
        extra_ws.reload_time = Some(1.4);
        extra_ws.spread_degrees = 0.6;
        let extra = LoadoutSlot::new(
            "Dastardly Iron",
            "Jakobs",
            WeaponFamily::Pistol,
            "Epic",
            8,
            extra_ws,
            GestaltParts::default(),
        );
        let mut inv = InventoryState::with_starter_items(8, vec![extra]);
        let _ = inv.open(Some(0));
        inv.cycle_mark(true, lo.len());
        inv.set_toast("EQUIPPED FAVORITE", false);
        let normal_view = inv
            .build_overlay_view(
                Some(&lo),
                1_250,
                10,
                8,
                &[156, 270, 210, 60, 54, 9],
                &[210, 360, 280, 80, 72, 12],
            )
            .unwrap();

        let standalone = rects_inventory_overlay(1280, 720, &normal_view, false);
        assert!(standalone.len() > 500, "expected rich ECHO inventory rects");
        assert!(
            standalone.len() <= GPU_MAX_RECTS,
            "normal inventory rects {} must fit in GPU_MAX_RECTS {}",
            standalone.len(),
            GPU_MAX_RECTS
        );
        assert!(standalone.iter().any(|r| r.srgb == INV_SCRIM));
        assert!(standalone.iter().any(|r| r.srgb == INV_FAV_BG));

        // Native StatusMenu mode suppresses ALL custom 5x7 panels, cards, and swap/toast banners.
        assert!(
            rects_inventory_overlay(1280, 720, &normal_view, true).is_empty(),
            "native StatusMenu mode must emit zero homemade 5x7 rects even with toast active"
        );
        let mut swap_view = normal_view.clone();
        swap_view.pending_swap_label = Some("SWAP ITEM -> WEAPON SLOT 1".to_string());
        assert!(
            rects_inventory_overlay(1280, 720, &swap_view, true).is_empty(),
            "native StatusMenu mode must emit zero homemade 5x7 rects during pending swap"
        );

        // Verify fallback 2x2 gear grid uses BL2's column-major order:
        // Shield (4) TL, GrenadeMod (5) BL, ClassMod (6) TR, Relic (7) BR.
        let selected_gear_center = |cursor: usize| -> (f32, f32) {
            let mut v = normal_view.clone();
            v.focus = InventoryPanelFocus::Equipped;
            v.equipped_cursor = cursor;
            let rects = rects_inventory_overlay(1280, 720, &v, false);
            let cell = rects
                .iter()
                .find(|r| r.srgb == INV_ROW_SELECTED && r.y0 > 300.0 && (r.x1 - r.x0) < 220.0)
                .expect("selected gear cell rect");
            (0.5 * (cell.x0 + cell.x1), 0.5 * (cell.y0 + cell.y1))
        };
        let (shield_x, shield_y) = selected_gear_center(4);
        let (grenade_x, grenade_y) = selected_gear_center(5);
        let (class_x, class_y) = selected_gear_center(6);
        let (relic_x, relic_y) = selected_gear_center(7);
        assert!((shield_x - grenade_x).abs() < 1.0 && shield_y < grenade_y, "Shield TL above Grenade BL");
        assert!((class_x - relic_x).abs() < 1.0 && class_y < relic_y, "ClassMod TR above Relic BR");
        assert!(shield_x < class_x && (shield_y - class_y).abs() < 1.0, "Shield TL left of ClassMod TR");
        assert!(grenade_x < relic_x && (grenade_y - relic_y).abs() < 1.0, "Grenade BL left of Relic BR");

        // Standalone fallback compare mode renders side-by-side green compare frame + both green better and red worse arrows!
        inv.switch_panel();
        inv.toggle_compare();
        let compare_view = inv
            .build_overlay_view(
                Some(&lo),
                1_250,
                10,
                8,
                &[156, 270, 210, 60, 54, 9],
                &[210, 360, 280, 80, 72, 12],
            )
            .unwrap();
        assert!(compare_view.compare_active && compare_view.compare_card.is_some());
        let cmp_rects = rects_inventory_overlay(1280, 720, &compare_view, false);
        assert!(
            cmp_rects.len() <= GPU_MAX_RECTS,
            "full compare view rects {} must fit inside GPU_MAX_RECTS {}",
            cmp_rects.len(),
            GPU_MAX_RECTS
        );
        assert!(cmp_rects.iter().any(|r| r.srgb == INV_COMPARE_GREEN));
        assert!(cmp_rects.iter().any(|r| r.srgb == INV_ARROW_BETTER));
        assert!(cmp_rects.iter().any(|r| r.srgb == INV_ARROW_WORSE));

        // Tiny viewport refuses cleanly without panicking.
        assert!(rects_inventory_overlay(200, 150, &compare_view, false).is_empty());
    }

    fn assert_valid_overlay_bounds(rects: &[OverlayRect], width: u32, height: u32) {
        let (w, h) = (width as f32, height as f32);
        for r in rects {
            assert!(
                r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
                "non-finite rect {r:?}"
            );
            assert!(
                r.x0 >= 0.0 && r.x0 < r.x1 && r.x1 <= w,
                "invalid x bounds {r:?} for width {w}"
            );
            assert!(
                r.y0 >= 0.0 && r.y0 < r.y1 && r.y1 <= h,
                "invalid y bounds {r:?} for height {h}"
            );
        }
    }

    #[test]
    fn rects_down_state_overlay_covers_all_phases_ratios_and_bounds() {
        // Alive without Second Wind or zero viewport returns empty.
        assert!(rects_down_state_overlay(1280, 720, DownPhase::Alive, None, false).is_empty());
        assert!(rects_down_state_overlay(1280, 720, DownPhase::Alive, Some(0.5), false).is_empty());
        assert!(rects_down_state_overlay(0, 720, DownPhase::Downed, Some(0.5), false).is_empty());
        assert!(rects_down_state_overlay(1280, 0, DownPhase::Downed, Some(0.5), false).is_empty());

        // Downed renders FFYL banner + scaled progress bar; NaN/Inf/out-of-range ratios stay safe.
        let full = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(1.0), false);
        let half = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(0.5), false);
        let zero = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(0.0), false);
        let nan = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(f32::NAN), false);
        let inf = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(f32::INFINITY), false);
        let over = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(2.5), false);
        let neg = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(-1.0), false);

        for set in [&full, &half, &zero, &nan, &inf, &over, &neg] {
            assert!(set.len() > 20, "expected FFYL banner + bar + glyphs");
            assert_valid_overlay_bounds(set, 1280, 720);
            assert!(set.iter().any(|r| r.srgb == DOWN_FFYL_BAR_BG));
        }

        let fill_w = |rs: &[OverlayRect]| -> Option<f32> {
            rs.iter().find(|r| r.srgb == DOWN_FFYL_BAR_FILL).map(|r| r.x1 - r.x0)
        };
        let w_full = fill_w(&full).expect("full bar fill");
        let w_half = fill_w(&half).expect("half bar fill");
        let w_over = fill_w(&over).expect("clamped over-1 bar fill");
        assert!((w_half - w_full * 0.5).abs() < 1.0, "half={w_half} full={w_full}");
        assert!((w_over - w_full).abs() < 1e-3, "over={w_over} full={w_full}");
        assert_eq!(fill_w(&zero), None);
        assert_eq!(fill_w(&nan), None);
        assert_eq!(fill_w(&inf), None);
        assert_eq!(fill_w(&neg), None);

        // Centered horizontally.
        let bg = full[0];
        assert!(((bg.x0 + bg.x1) * 0.5 - 640.0).abs() < 1.0);

        // BleedingOut and Respawning emit empty rects (no fake "NEW-U RECONSTRUCTION..." banner
        // over Death Camera, cobalt-blue New-U wormhole tunnel, or 3rd-person Player_ReRez).
        for phase in [DownPhase::BleedingOut, DownPhase::Respawning] {
            let rs = rects_down_state_overlay(1280, 720, phase, None, false);
            assert!(rs.is_empty(), "phase {phase:?} must not draw a fake placeholder banner");
        }

        // Alive + second_wind_active emits Second Wind banner.
        let sw = rects_down_state_overlay(1280, 720, DownPhase::Alive, None, true);
        assert!(sw.len() > 20);
        assert_valid_overlay_bounds(&sw, 1280, 720);
        assert!(sw.iter().any(|r| r.srgb == DOWN_SW_BORDER));

        // Small viewport still clamps cleanly within bounds.
        let tiny = rects_down_state_overlay(160, 90, DownPhase::Downed, Some(0.6), false);
        assert!(!tiny.is_empty());
        assert_valid_overlay_bounds(&tiny, 160, 90);
    }

    #[test]
    fn rects_status_toast_renders_top_center_strip_and_clamps_bounds() {
        assert!(rects_status_toast(1280, 720, "").is_empty());
        assert!(rects_status_toast(1280, 720, "   \t\n").is_empty());
        assert!(rects_status_toast(0, 720, "MISSION ACCEPTED").is_empty());
        assert!(rects_status_toast(1280, 0, "MISSION ACCEPTED").is_empty());

        let toast = rects_status_toast(1280, 720, "MISSION ACCEPTED: SYNTH");
        assert!(toast.len() > 20);
        assert_valid_overlay_bounds(&toast, 1280, 720);
        assert!(toast.iter().any(|r| r.srgb == TOAST_BG));
        assert!(toast.iter().any(|r| r.srgb == TOAST_ACCENT));

        // Top-center and non-overlapping with the down-state banner below it.
        let toast_bg = toast[0];
        let down = rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(0.75), false);
        let down_bg = down[0];
        assert!(((toast_bg.x0 + toast_bg.x1) * 0.5 - 640.0).abs() < 1.0);
        assert!(toast_bg.y1 < down_bg.y0, "toast {toast_bg:?} must stay above down banner {down_bg:?}");

        // Long toast on a narrow viewport fits and clamps strictly inside bounds.
        let long = rects_status_toast(
            240,
            160,
            "VERY LONG SYNTHETIC STATUS TOAST MESSAGE THAT MUST TRUNCATE CLEANLY INSIDE VIEWPORT",
        );
        assert!(!long.is_empty());
        assert_valid_overlay_bounds(&long, 240, 160);
    }

    #[test]
    fn rects_reconstruction_notice_overlay_renders_only_when_native_hud_absent() {
        // Suppressed whenever native BL2 HUD movie is active.
        assert!(
            rects_reconstruction_notice_overlay(
                1280,
                720,
                "Reconstruction",
                "Station reconstruction complete. Fee charged: $70.",
                70,
                930,
                true,
            )
            .is_empty()
        );
        // Suppressed for blank text or tiny viewport.
        assert!(rects_reconstruction_notice_overlay(1280, 720, "  ", "", 70, 930, false).is_empty());
        assert!(
            rects_reconstruction_notice_overlay(160, 120, "Reconstruction", "Synth body", 70, 930, false)
                .is_empty()
        );

        // Fallback mode renders left-side ECHO card + bottom-right gold cash + bold red -$70 readout.
        let with_fee = rects_reconstruction_notice_overlay(
            1280,
            720,
            "Reconstruction",
            "Station reconstruction complete. Fee charged: $70.",
            70,
            930,
            false,
        );
        assert!(with_fee.len() > 60, "expected card + wrapped glyphs + cash/fee readouts");
        assert_valid_overlay_bounds(&with_fee, 1280, 720);
        assert!(with_fee.iter().any(|r| r.srgb == DOWN_NEWU_BORDER));
        assert!(with_fee.iter().any(|r| r.srgb == VENDOR_GOLD));
        assert!(with_fee.iter().any(|r| r.srgb == INV_ARROW_WORSE));
        // Card stays on left half of screen.
        let card_bg = with_fee[0];
        assert!(card_bg.x1 < 640.0, "expected left-side card, got {card_bg:?}");

        // Fee == 0 omits the red -$0 error badge while keeping card + cash balance.
        let waived = rects_reconstruction_notice_overlay(
            1280,
            720,
            "Reconstruction",
            "Station reconstruction complete. Fee waived.",
            0,
            0,
            false,
        );
        assert!(waived.len() > 40);
        assert_valid_overlay_bounds(&waived, 1280, 720);
        assert!(!waived.iter().any(|r| r.srgb == INV_ARROW_WORSE));
    }

    #[test]
    fn rects_floating_damage_numbers_projects_drifts_fades_crits_and_caps() {
        let matrix = vp();
        let kinetic = [250, 250, 250, 255];

        // Visible in-front hit projects near screen center with valid viewport bounds.
        let fresh = FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, kinetic, false, false, 0.0);
        let r_fresh = rects_floating_damage_numbers(1280, 720, &matrix, &[fresh]);
        assert!(r_fresh.len() > 10, "expected shadowed bitmap digits");
        assert_valid_overlay_bounds(&r_fresh, 1280, 720);
        let avg_y = |rs: &[Rect]| -> f32 {
            let sum: f32 = rs.iter().map(|r| 0.5 * (r.y0 + r.y1)).sum();
            sum / (rs.len() as f32)
        };
        let avg_x: f32 = r_fresh.iter().map(|r| 0.5 * (r.x0 + r.x1)).sum::<f32>() / (r_fresh.len() as f32);
        assert!((avg_x - 640.0).abs() < 6.0, "expected centered x near 640, got {avg_x}");
        assert!((avg_y(&r_fresh) - 360.0).abs() < 6.0, "expected fresh y near 360");

        // Upward drift over age_sec: strictly higher (smaller y) as age advances.
        let mid = FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, kinetic, false, false, 0.45);
        let late = FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, kinetic, false, false, 1.0);
        let r_mid = rects_floating_damage_numbers(1280, 720, &matrix, &[mid]);
        let r_late = rects_floating_damage_numbers(1280, 720, &matrix, &[late]);
        assert!(avg_y(&r_mid) < avg_y(&r_fresh) - 10.0, "expected mid popup to drift upward");
        assert!(avg_y(&r_late) < avg_y(&r_mid) - 5.0, "expected late popup to drift further upward");

        // Smooth alpha fade over final 0.35 s (0.85..=1.2).
        let max_alpha = |rs: &[Rect]| -> u8 { rs.iter().map(|r| r.srgb[3]).max().unwrap_or(0) };
        let r_fading = rects_floating_damage_numbers(
            1280,
            720,
            &matrix,
            &[FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, kinetic, false, false, 1.12)],
        );
        assert_eq!(max_alpha(&r_fresh), 255);
        assert_eq!(max_alpha(&r_mid), 255);
        let a_late = max_alpha(&r_late);
        let a_fading = max_alpha(&r_fading);
        assert!(a_late > 0 && a_late < 255, "expected partial fade at 1.0 s, got {a_late}");
        assert!(a_fading > 0 && a_fading < a_late, "expected deeper fade at 1.12 s, got {a_fading} vs {a_late}");

        // Critical popup adds CRITICAL banner + gold text + larger digit scale; DoT uses smaller scale.
        let crit = FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, [255, 224, 72, 255], true, false, 0.2);
        let dot = FloatingDamageView::new([800.0, 0.0, 0.0], 148.4, [248, 140, 36, 255], false, true, 0.2);
        let r_crit = rects_floating_damage_numbers(1280, 720, &matrix, &[crit]);
        let r_dot = rects_floating_damage_numbers(1280, 720, &matrix, &[dot]);
        assert_valid_overlay_bounds(&r_crit, 1280, 720);
        assert_valid_overlay_bounds(&r_dot, 1280, 720);
        assert!(
            r_crit.len() > r_fresh.len() + 20,
            "critical popup must emit extra CRITICAL banner + glyph rects ({} vs {})",
            r_crit.len(),
            r_fresh.len()
        );
        assert!(r_crit.iter().any(|r| r.srgb[0] == CRIT_BANNER_FILL_RGB[0] && r.srgb[1] == CRIT_BANNER_FILL_RGB[1]));
        let span_y = |rs: &[Rect]| -> f32 {
            let min_y = rs.iter().map(|r| r.y0).fold(f32::INFINITY, f32::min);
            let max_y = rs.iter().map(|r| r.y1).fold(f32::NEG_INFINITY, f32::max);
            max_y - min_y
        };
        assert!(span_y(&r_dot) < span_y(&r_fresh), "DoT digits should be smaller than normal hit");

        // Behind-camera, NaN/Inf, negative age, expired (> 1.2 s), and zero viewport are rejected.
        let rejected = [
            FloatingDamageView::new([-800.0, 0.0, 0.0], 50.0, kinetic, false, false, 0.1),
            FloatingDamageView::new([f32::NAN, 0.0, 0.0], 50.0, kinetic, false, false, 0.1),
            FloatingDamageView::new([800.0, 0.0, f32::INFINITY], 50.0, kinetic, false, false, 0.1),
            FloatingDamageView::new([800.0, 0.0, 0.0], f32::NAN, kinetic, false, false, 0.1),
            FloatingDamageView::new([800.0, 0.0, 0.0], 50.0, kinetic, false, false, -0.05),
            FloatingDamageView::new([800.0, 0.0, 0.0], 50.0, kinetic, false, false, 1.25),
            FloatingDamageView::new([800.0, 0.0, 0.0], 50.0, kinetic, false, false, f32::NAN),
        ];
        assert!(rects_floating_damage_numbers(1280, 720, &matrix, &rejected).is_empty());
        assert!(rects_floating_damage_numbers(0, 720, &matrix, &[fresh]).is_empty());
        assert!(rects_floating_damage_numbers(1280, 0, &matrix, &[fresh]).is_empty());

        // 64-event cap: 90 visible events produce identical output to the first 64 events.
        let many: Vec<FloatingDamageView> = (0..90)
            .map(|i| {
                let y = ((i % 9) as f32 - 4.0) * 20.0;
                FloatingDamageView::new([900.0, y, 0.0], 25.0 + (i as f32), kinetic, false, false, 0.15)
            })
            .collect();
        let r_64 = rects_floating_damage_numbers(1280, 720, &matrix, &many[..64]);
        let r_90 = rects_floating_damage_numbers(1280, 720, &matrix, &many);
        assert_eq!(r_90, r_64, "rendered floating damage popups must cap at 64 events");
        assert!(r_90.len() <= GPU_MAX_RECTS);
    }

    #[test]
    fn rects_enemy_health_bars_renders_bars_proportions_badges_and_caps() {
        let matrix = vp();

        // Full health + full shield vs partial health (50%) + partial shield (25%).
        let full_bar = OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Target Alpha", 8, 1.0, 1.0, true);
        let partial_bar = OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Target Alpha", 8, 0.5, 0.25, true);
        let r_full = rects_enemy_health_bars(1280, 720, &matrix, &[full_bar]);
        let r_partial = rects_enemy_health_bars(1280, 720, &matrix, &[partial_bar]);
        assert!(r_full.len() > 25);
        assert_valid_overlay_bounds(&r_full, 1280, 720);
        assert_valid_overlay_bounds(&r_partial, 1280, 720);

        let full_hp = r_full.iter().find(|r| r.srgb == ENEMY_HEALTH_FILL).expect("full health fill");
        let full_sh = r_full.iter().find(|r| r.srgb == ENEMY_SHIELD_FILL).expect("full shield fill");
        let part_hp = r_partial.iter().find(|r| r.srgb == ENEMY_HEALTH_FILL).expect("partial health fill");
        let part_sh = r_partial.iter().find(|r| r.srgb == ENEMY_SHIELD_FILL).expect("partial shield fill");
        // Shield bar renders above health bar.
        assert!(full_sh.y1 < full_hp.y0, "shield bar {full_sh:?} must sit above health bar {full_hp:?}");
        // Fill widths match fractions.
        let full_hp_w = full_hp.x1 - full_hp.x0;
        let full_sh_w = full_sh.x1 - full_sh.x0;
        let part_hp_w = part_hp.x1 - part_hp.x0;
        let part_sh_w = part_sh.x1 - part_sh.x0;
        assert!((part_hp_w - full_hp_w * 0.5).abs() < 0.5, "part_hp={part_hp_w} full_hp={full_hp_w}");
        assert!((part_sh_w - full_sh_w * 0.25).abs() < 0.5, "part_sh={part_sh_w} full_sh={full_sh_w}");

        // Without shield, no cyan shield fill is emitted.
        let no_shield = OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Target Beta", 5, 0.8, 0.5, false);
        let r_no_shield = rects_enemy_health_bars(1280, 720, &matrix, &[no_shield]);
        assert!(r_no_shield.iter().any(|r| r.srgb == ENEMY_HEALTH_FILL));
        assert!(!r_no_shield.iter().any(|r| r.srgb == ENEMY_SHIELD_FILL));

        // All 5 elemental/status badges render beside the bar frame with distinct colors.
        let mut status_bar = OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Target Gamma", 12, 0.75, 0.5, true);
        status_bar.slagged = true;
        status_bar.burning = true;
        status_bar.electrocuted = true;
        status_bar.corroding = true;
        status_bar.phaselocked = true;
        let r_status = rects_enemy_health_bars(1280, 720, &matrix, &[status_bar]);
        assert_valid_overlay_bounds(&r_status, 1280, 720);
        let frame = r_status.iter().find(|r| r.srgb == ENEMY_BAR_FRAME_BG).expect("frame bg");
        for badge_col in [
            STATUS_BADGE_SLAG,
            STATUS_BADGE_FIRE,
            STATUS_BADGE_SHK,
            STATUS_BADGE_COR,
            STATUS_BADGE_LOCK,
        ] {
            let badge = r_status
                .iter()
                .find(|r| r.srgb == badge_col)
                .expect("expected status badge rect");
            assert!(badge.x0 >= frame.x1, "badge {badge:?} must sit right of frame {frame:?}");
        }

        // Dead (health <= 0), behind-camera, non-finite inputs, and zero viewport are rejected.
        let rejected = [
            OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Dead Unit", 4, 0.0, 0.0, false),
            OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Neg Unit", 4, -0.2, 0.0, false),
            OverheadEnemyBarView::new([-700.0, 0.0, 20.0], "Behind Unit", 4, 0.9, 0.5, true),
            OverheadEnemyBarView::new([f32::NAN, 0.0, 20.0], "NaN Pos", 4, 0.9, 0.5, true),
            OverheadEnemyBarView::new([700.0, 0.0, 20.0], "NaN HP", 4, f32::NAN, 0.5, true),
            OverheadEnemyBarView::new([700.0, 0.0, 20.0], "Inf SH", 4, 0.9, f32::INFINITY, true),
        ];
        assert!(rects_enemy_health_bars(1280, 720, &matrix, &rejected).is_empty());
        assert!(rects_enemy_health_bars(0, 720, &matrix, &[OverheadEnemyBarView::new([700.0, 0.0, 0.0], "A", 1, 1.0, 0.0, false)]).is_empty());

        // 24-bar cap: 36 visible bars produce identical output to the first 24 bars.
        let many: Vec<OverheadEnemyBarView> = (0..36)
            .map(|i| {
                let y = ((i % 6) as f32 - 2.5) * 35.0;
                OverheadEnemyBarView::new([900.0, y, 25.0], format!("Unit {i}"), 7, 0.65, 0.5, true)
            })
            .collect();
        let r_24 = rects_enemy_health_bars(1280, 720, &matrix, &many[..24]);
        let r_36 = rects_enemy_health_bars(1280, 720, &matrix, &many);
        assert_eq!(r_36, r_24, "rendered overhead enemy bars must cap at 24");
        assert!(r_36.len() <= GPU_MAX_RECTS);
    }

    #[test]
    fn dialog_subtitle_view_preserves_speaker_line_and_remaining_sec() {
        let sub = DialogSubtitleView::new("Synth Speaker", "Check the perimeter relay station.", 3.5);
        assert_eq!(sub.speaker, "Synth Speaker");
        assert_eq!(sub.line, "Check the perimeter relay station.");
        assert!((sub.remaining_sec - 3.5).abs() < 1e-6);
    }

    fn centroid_of(rects: &[Rect], pred: impl Fn(&Rect) -> bool) -> (f32, f32) {
        let mut sx = 0.0_f32;
        let mut sy = 0.0_f32;
        let mut n = 0usize;
        for r in rects {
            if pred(r) {
                sx += 0.5 * (r.x0 + r.x1);
                sy += 0.5 * (r.y0 + r.y1);
                n += 1;
            }
        }
        assert!(n > 0, "expected at least one matching rect for centroid");
        (sx / (n as f32), sy / (n as f32))
    }

    #[test]
    fn wd3_minimap_heading_rotation_clamping_elevation_and_nan_safety() {
        let base_state = |yaw: f32, blips: Vec<MinimapBlip>| MinimapOverlayState {
            visible: true,
            player_pos: [0.0, 0.0, 0.0],
            player_yaw_rad: yaw,
            radar_range_uu: 1000.0,
            area_label: "Synth Outpost".to_string(),
            blips,
        };

        // Hidden, zero viewport, or non-finite player state returns empty.
        let mut hidden = base_state(0.0, Vec::new());
        hidden.visible = false;
        assert!(rects_minimap(1280, 720, &hidden).is_empty());
        assert!(rects_minimap(0, 720, &base_state(0.0, Vec::new())).is_empty());
        assert!(rects_minimap(1280, 0, &base_state(0.0, Vec::new())).is_empty());
        let mut nan_player = base_state(0.0, Vec::new());
        nan_player.player_pos = [f32::NAN, 0.0, 0.0];
        assert!(rects_minimap(1280, 720, &nan_player).is_empty());
        assert!(rects_minimap(1280, 720, &base_state(f32::INFINITY, Vec::new())).is_empty());

        // Top-right corner placement (~168x168 at 1280x720) with centered player chevron and rotated N indicator.
        let empty = base_state(0.0, Vec::new());
        let mut renderer = OverlayRenderer::new();
        renderer.push_minimap((1280, 720), &empty);
        let base_rects = renderer.into_rects();
        assert_eq!(base_rects, rects_minimap(1280, 720, &empty));
        assert_valid_overlay_bounds(&base_rects, 1280, 720);
        let bg = base_rects[0];
        assert_eq!(bg.srgb, MINIMAP_BG);
        assert!(bg.x0 > 1050.0 && bg.x1 <= 1280.0, "expected top-right x, got {bg:?}");
        assert!(bg.y0 >= 10.0 && bg.y1 < 220.0, "expected top-right y, got {bg:?}");
        assert!(((bg.x1 - bg.x0) - 128.0).abs() <= 1.0, "expected ~128px width, got {bg:?}");
        assert!(((bg.y1 - bg.y0) - 128.0).abs() <= 1.0, "expected ~128px height, got {bg:?}");
        assert!(bg.y1 <= 146.0, "minimap bottom ({}) must clear p1.mission tracker below it", bg.y1);
        let cx = 0.5 * (bg.x0 + bg.x1);
        let cy = 0.5 * (bg.y0 + bg.y1);

        let (px, py) = centroid_of(&base_rects, |r| r.srgb == MINIMAP_PLAYER_CHEVRON);
        assert!((px - cx).abs() < 2.0 && (py - cy).abs() < 2.0, "player chevron must sit at minimap center");

        // North badge (`N`) rotates around rim with player yaw: 0 -> top, +PI/2 -> left, PI -> bottom.
        let (n0_x, n0_y) = centroid_of(&base_rects, |r| r.srgb == MINIMAP_NORTH_FG);
        assert!((n0_x - cx).abs() < 2.0 && n0_y < cy - 40.0, "N should be at top for yaw=0");
        let r_east = rects_minimap(1280, 720, &base_state(std::f32::consts::FRAC_PI_2, Vec::new()));
        let (ne_x, ne_y) = centroid_of(&r_east, |r| r.srgb == MINIMAP_NORTH_FG);
        assert!(ne_x < cx - 40.0 && (ne_y - cy).abs() < 2.0, "N should rotate left for yaw=+PI/2");
        let r_south = rects_minimap(1280, 720, &base_state(std::f32::consts::PI, Vec::new()));
        let (ns_x, ns_y) = centroid_of(&r_south, |r| r.srgb == MINIMAP_NORTH_FG);
        assert!((ns_x - cx).abs() < 2.0 && ns_y > cy + 40.0, "N should rotate bottom for yaw=PI");

        // Heading rotation at yaw=0 (+X ahead -> top, +Y right -> right, -X behind -> bottom, -Y left -> left).
        let blip_at = |pos: [f32; 3], kind: MinimapBlipKind| MinimapBlip {
            world_pos: pos,
            kind,
            host_label: None,
        };
        let ahead_rects = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([500.0, 0.0, 0.0], MinimapBlipKind::Enemy)]),
        );
        let (ax, ay) = centroid_of(&ahead_rects, |r| r.srgb == MINIMAP_BLIP_ENEMY);
        assert!((ax - cx).abs() < 1.5 && ay < cy - 20.0, "ahead blip must map to top ({ax}, {ay})");

        let right_rects = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([0.0, 500.0, 0.0], MinimapBlipKind::Vendor)]),
        );
        let (rx, ry) = centroid_of(&right_rects, |r| r.srgb == MINIMAP_BLIP_VENDOR);
        assert!(rx > cx + 20.0 && (ry - cy).abs() < 1.5, "right blip must map right ({rx}, {ry})");

        let behind_rects = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([-500.0, 0.0, 0.0], MinimapBlipKind::FastTravel)]),
        );
        let (bx, by) = centroid_of(&behind_rects, |r| r.srgb == MINIMAP_BLIP_FAST_TRAVEL);
        assert!((bx - cx).abs() < 1.5 && by > cy + 20.0, "behind blip must map to bottom ({bx}, {by})");

        // Rotating player to face +Y (yaw = +PI/2) puts [0, +500, 0] straight ahead (top) and [-500, 0, 0] right.
        let turned_ahead = rects_minimap(
            1280,
            720,
            &base_state(
                std::f32::consts::FRAC_PI_2,
                vec![
                    blip_at([0.0, 500.0, 0.0], MinimapBlipKind::Enemy),
                    blip_at([-500.0, 0.0, 0.0], MinimapBlipKind::Vendor),
                ],
            ),
        );
        let (tax, tay) = centroid_of(&turned_ahead, |r| r.srgb == MINIMAP_BLIP_ENEMY);
        let (trx, try_) = centroid_of(&turned_ahead, |r| r.srgb == MINIMAP_BLIP_VENDOR);
        assert!((tax - cx).abs() < 1.5 && tay < cy - 20.0, "turned ahead blip must map to top");
        assert!(trx > cx + 20.0 && (try_ - cy).abs() < 1.5, "turned right blip must map right");

        // Rim clamping: out-of-range blip clamps to radar rim strictly inside the minimap frame.
        let far_rects = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([12_000.0, 0.0, 0.0], MinimapBlipKind::MissionObjective)]),
        );
        assert_valid_overlay_bounds(&far_rects, 1280, 720);
        let (fx, fy) = centroid_of(&far_rects, |r| r.srgb == MINIMAP_BLIP_OBJECTIVE);
        assert!((fx - cx).abs() < 1.5, "clamped ahead objective stays centered x");
        assert!(fy > bg.y0 + 4.0 && fy < ay, "clamped far blip sits near top rim inside frame");

        // Enemy elevation indicators (`|dz| > 180 UU` -> `^` above or `v` below; `|dz| <= 180 UU` -> none).
        let level_enemy = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([400.0, 0.0, 120.0], MinimapBlipKind::Enemy)]),
        );
        assert!(!level_enemy.iter().any(|r| r.srgb == MINIMAP_BLIP_ELEV_UP || r.srgb == MINIMAP_BLIP_ELEV_DOWN));

        let high_enemy = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([400.0, 0.0, 260.0], MinimapBlipKind::Enemy)]),
        );
        let (_, dot_hi_y) = centroid_of(&high_enemy, |r| r.srgb == MINIMAP_BLIP_ENEMY);
        let (_, up_y) = centroid_of(&high_enemy, |r| r.srgb == MINIMAP_BLIP_ELEV_UP);
        assert!(up_y < dot_hi_y, "elevation-up caret must sit above enemy dot");
        assert!(!high_enemy.iter().any(|r| r.srgb == MINIMAP_BLIP_ELEV_DOWN));

        let low_enemy = rects_minimap(
            1280,
            720,
            &base_state(0.0, vec![blip_at([400.0, 0.0, -260.0], MinimapBlipKind::Enemy)]),
        );
        let (_, dot_lo_y) = centroid_of(&low_enemy, |r| r.srgb == MINIMAP_BLIP_ENEMY);
        let (_, dn_y) = centroid_of(&low_enemy, |r| r.srgb == MINIMAP_BLIP_ELEV_DOWN);
        assert!(dn_y > dot_lo_y, "elevation-down caret must sit below enemy dot");
        assert!(!low_enemy.iter().any(|r| r.srgb == MINIMAP_BLIP_ELEV_UP));

        // All 8 blip kinds render distinct colors, and NaN/Inf blips + non-positive radar ranges stay safe.
        let all_kinds = rects_minimap(
            1280,
            720,
            &base_state(
                0.0,
                vec![
                    blip_at([300.0, 0.0, 0.0], MinimapBlipKind::Enemy),
                    blip_at([250.0, 250.0, 0.0], MinimapBlipKind::FriendlyNpc),
                    blip_at([0.0, 350.0, 0.0], MinimapBlipKind::Vendor),
                    blip_at([-250.0, 250.0, 0.0], MinimapBlipKind::FastTravel),
                    blip_at([-350.0, 0.0, 0.0], MinimapBlipKind::MissionObjective),
                    blip_at([-250.0, -250.0, 0.0], MinimapBlipKind::LootRare),
                    blip_at([0.0, -350.0, 0.0], MinimapBlipKind::LootLegendary),
                    blip_at([250.0, -250.0, 0.0], MinimapBlipKind::TurretOrCompanion),
                    blip_at([f32::NAN, 100.0, 0.0], MinimapBlipKind::Enemy),
                    blip_at([100.0, f32::INFINITY, 0.0], MinimapBlipKind::LootLegendary),
                ],
            ),
        );
        assert_valid_overlay_bounds(&all_kinds, 1280, 720);
        for expected_col in [
            MINIMAP_BLIP_ENEMY,
            MINIMAP_BLIP_FRIENDLY,
            MINIMAP_BLIP_VENDOR,
            MINIMAP_BLIP_FAST_TRAVEL,
            MINIMAP_BLIP_OBJECTIVE,
            MINIMAP_BLIP_LOOT_RARE,
            MINIMAP_BLIP_LOOT_LEGENDARY,
            MINIMAP_BLIP_COMPANION,
        ] {
            assert!(
                all_kinds.iter().any(|r| r.srgb == expected_col),
                "expected blip color {expected_col:?}"
            );
        }

        // `radar_range_uu <= 0` or NaN does not panic and safely omits blip dots.
        for bad_range in [0.0, -500.0, f32::NAN, f32::INFINITY] {
            let mut st = base_state(0.0, vec![blip_at([200.0, 0.0, 0.0], MinimapBlipKind::Enemy)]);
            st.radar_range_uu = bad_range;
            let rs = rects_minimap(1280, 720, &st);
            assert_valid_overlay_bounds(&rs, 1280, 720);
            assert!(!rs.iter().any(|r| r.srgb == MINIMAP_BLIP_ENEMY));
        }

        // Tiny/narrow non-zero viewports never panic in `f32::clamp` for the `N` compass badge.
        for (tw, th) in [(1, 1), (8, 8), (16, 1080), (1920, 12)] {
            let st = base_state(0.4, vec![blip_at([200.0, 100.0, 0.0], MinimapBlipKind::Enemy)]);
            let rs = rects_minimap(tw, th, &st);
            assert_valid_overlay_bounds(&rs, tw, th);
        }
    }

    #[test]
    fn ui_parity_c_minimap_omits_raw_package_footer_banner_and_stays_inside_frame() {
        let with_pkg_stem = MinimapOverlayState {
            visible: true,
            player_pos: [0.0, 0.0, 0.0],
            player_yaw_rad: 0.25,
            radar_range_uu: 1200.0,
            area_label: "SOUTHERNSHELF_P".to_string(),
            blips: vec![
                MinimapBlip {
                    world_pos: [350.0, 120.0, 0.0],
                    kind: MinimapBlipKind::Enemy,
                    host_label: None,
                },
                MinimapBlip {
                    world_pos: [-200.0, 300.0, 0.0],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: None,
                },
            ],
        };
        let mut without_label = with_pkg_stem.clone();
        without_label.area_label.clear();

        let rects_with = rects_minimap(1280, 720, &with_pkg_stem);
        let rects_empty = rects_minimap(1280, 720, &without_label);
        assert_eq!(
            rects_with, rects_empty,
            "raw package-stem area_label must not add a blocky footer strip below the minimap"
        );
        let bg = rects_with[0];
        assert_eq!(bg.srgb, MINIMAP_BG);
        for r in &rects_with {
            assert!(
                r.x0 >= bg.x0 - 0.5 && r.x1 <= bg.x1 + 0.5 && r.y0 >= bg.y0 - 0.5 && r.y1 <= bg.y1 + 0.5,
                "every sleek minimap quad must stay inside the radar frame {bg:?}, got {r:?}"
            );
        }
    }

    #[test]
    fn wd3_hitmarker_normal_crit_kill_element_and_alpha_fade() {
        let mk = |alpha: f32, is_crit: bool, is_kill: bool, element_rgb: Option<[f32; 3]>| HitmarkerOverlayState {
            alpha,
            is_crit,
            is_kill,
            element_rgb,
        };

        // Zero/negative/NaN alpha or zero viewport returns empty.
        assert!(rects_hitmarker(1280, 720, &mk(0.0, false, false, None)).is_empty());
        assert!(rects_hitmarker(1280, 720, &mk(-0.2, true, true, None)).is_empty());
        assert!(rects_hitmarker(1280, 720, &mk(f32::NAN, false, false, None)).is_empty());
        assert!(rects_hitmarker(0, 720, &mk(1.0, false, false, None)).is_empty());

        let mut renderer = OverlayRenderer::new();
        renderer.push_hitmarker((1280, 720), &mk(1.0, false, false, None));
        let normal = renderer.into_rects();
        assert_valid_overlay_bounds(&normal, 1280, 720);
        // White diagonal ticks present symmetrically in all 4 quadrants around (640, 360).
        let normal_ticks: Vec<&Rect> = normal
            .iter()
            .filter(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == HITMARKER_NORMAL_RGB)
            .collect();
        assert!(normal_ticks.len() >= 16);
        assert!(normal_ticks.iter().any(|r| r.x1 < 640.0 && r.y1 < 360.0));
        assert!(normal_ticks.iter().any(|r| r.x0 > 640.0 && r.y1 < 360.0));
        assert!(normal_ticks.iter().any(|r| r.x1 < 640.0 && r.y0 > 360.0));
        assert!(normal_ticks.iter().any(|r| r.x0 > 640.0 && r.y0 > 360.0));

        let max_radial = |rs: &[Rect]| -> f32 {
            rs.iter()
                .map(|r| {
                    let dx = (0.5 * (r.x0 + r.x1) - 640.0).abs();
                    let dy = (0.5 * (r.y0 + r.y1) - 360.0).abs();
                    dx.max(dy)
                })
                .fold(0.0_f32, f32::max)
        };

        // Crit hit: vivid red + wider flare than normal hit.
        let crit = rects_hitmarker(1280, 720, &mk(1.0, true, false, None));
        assert_valid_overlay_bounds(&crit, 1280, 720);
        assert!(crit.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == HITMARKER_CRIT_RGB));
        assert!(
            max_radial(&crit) > max_radial(&normal) + 3.0,
            "crit hitmarker must have wider flare than normal ({} vs {})",
            max_radial(&crit),
            max_radial(&normal)
        );

        // Kill hit: double-tick outer accent adds extra quads and wider reach.
        let kill = rects_hitmarker(1280, 720, &mk(1.0, false, true, None));
        assert_valid_overlay_bounds(&kill, 1280, 720);
        assert!(kill.len() > normal.len() + 20, "kill double-tick must emit additional accent ticks");
        assert!(max_radial(&kill) > max_radial(&normal) + 4.0);
        assert!(kill.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == HITMARKER_KILL_ACCENT_RGB));

        // Optional elemental tint tints normal ticks; NaN element falls back cleanly.
        let corrosive = rects_hitmarker(1280, 720, &mk(1.0, false, false, Some([0.05, 0.9, 0.05])));
        assert_valid_overlay_bounds(&corrosive, 1280, 720);
        assert!(corrosive.iter().any(|r| r.srgb[1] > 200 && r.srgb[1] > r.srgb[0] && r.srgb[1] > r.srgb[2]));
        let nan_elem = rects_hitmarker(1280, 720, &mk(1.0, false, false, Some([f32::NAN, 0.5, 0.5])));
        assert_valid_overlay_bounds(&nan_elem, 1280, 720);
        assert!(nan_elem.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == HITMARKER_NORMAL_RGB));

        // Smooth alpha fade and clamping above 1.0.
        let half = rects_hitmarker(1280, 720, &mk(0.5, false, false, None));
        let over = rects_hitmarker(1280, 720, &mk(2.5, false, false, None));
        let max_a = |rs: &[Rect]| rs.iter().map(|r| r.srgb[3]).max().unwrap_or(0);
        assert_eq!(max_a(&normal), 255);
        assert_eq!(max_a(&over), 255);
        let a_half = max_a(&half);
        assert!((120..=136).contains(&a_half), "expected ~128 alpha at 0.5, got {a_half}");
    }

    #[test]
    fn wd3_directional_damage_cardinal_placement_and_shield_vs_health() {
        // Empty, zero viewport, or invalid arcs produce empty output.
        assert!(rects_directional_damage(1280, 720, &[]).is_empty());
        let bad_arcs = [
            DirectionalDamageArc { relative_yaw_rad: f32::NAN, alpha: 1.0, is_shield_hit: false },
            DirectionalDamageArc { relative_yaw_rad: 0.0, alpha: 0.0, is_shield_hit: false },
            DirectionalDamageArc { relative_yaw_rad: 0.0, alpha: -0.5, is_shield_hit: true },
            DirectionalDamageArc { relative_yaw_rad: 0.0, alpha: f32::INFINITY, is_shield_hit: false },
        ];
        assert!(rects_directional_damage(1280, 720, &bad_arcs).is_empty());
        assert!(
            rects_directional_damage(
                0,
                720,
                &[DirectionalDamageArc { relative_yaw_rad: 0.0, alpha: 1.0, is_shield_hit: false }]
            )
            .is_empty()
        );

        let eval_dir = |yaw: f32, is_shield: bool| -> Vec<Rect> {
            let mut r = OverlayRenderer::new();
            r.push_directional_damage(
                (1280, 720),
                &[DirectionalDamageArc {
                    relative_yaw_rad: yaw,
                    alpha: 0.9,
                    is_shield_hit: is_shield,
                }],
            );
            let out = r.into_rects();
            assert_valid_overlay_bounds(&out, 1280, 720);
            out
        };

        // 0 = ahead/top, PI = behind/bottom, +PI/2 = right, -PI/2 = left around ~110px radius.
        let front = eval_dir(0.0, false);
        let back = eval_dir(std::f32::consts::PI, false);
        let right = eval_dir(std::f32::consts::FRAC_PI_2, true);
        let left = eval_dir(-std::f32::consts::FRAC_PI_2, true);

        let (fx, fy) = centroid_of(&front, |_| true);
        let (bx, by) = centroid_of(&back, |_| true);
        let (rx, ry) = centroid_of(&right, |_| true);
        let (lx, ly) = centroid_of(&left, |_| true);

        assert!((fx - 640.0).abs() < 2.0 && fy < 360.0 - 95.0 && fy > 360.0 - 135.0, "front=({fx},{fy})");
        assert!((bx - 640.0).abs() < 2.0 && by > 360.0 + 95.0 && by < 360.0 + 135.0, "back=({bx},{by})");
        assert!(rx > 640.0 + 95.0 && rx < 640.0 + 135.0 && (ry - 360.0).abs() < 2.0, "right=({rx},{ry})");
        assert!(lx < 640.0 - 95.0 && lx > 640.0 - 135.0 && (ly - 360.0).abs() < 2.0, "left=({lx},{ly})");

        // Health hits are vivid crimson red; shield hits are blue-cyan.
        assert!(front.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == DAMAGE_ARC_HEALTH_RGB));
        assert!(!front.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == DAMAGE_ARC_SHIELD_RGB));
        assert!(right.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == DAMAGE_ARC_SHIELD_RGB));
        assert!(!right.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == DAMAGE_ARC_HEALTH_RGB));

        // Cap at MAX_DIRECTIONAL_DAMAGE_ARCS.
        let many: Vec<DirectionalDamageArc> = (0..24)
            .map(|i| DirectionalDamageArc {
                relative_yaw_rad: (i as f32) * 0.25,
                alpha: 0.8,
                is_shield_hit: i % 2 == 0,
            })
            .collect();
        assert_eq!(
            rects_directional_damage(1280, 720, &many),
            rects_directional_damage(1280, 720, &many[..MAX_DIRECTIONAL_DAMAGE_ARCS])
        );
    }

    #[test]
    fn wd3_xp_popups_and_level_up_banner_geometry_rise_and_fade() {
        // Empty or invalid inputs return empty.
        assert!(rects_xp_and_level_up(1280, 720, &[], None).is_empty());
        let bad_popups = [
            XpPopupEntry { xp_amount: 0, age_s: 0.2, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 120, age_s: -0.1, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 120, age_s: 2.0, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 120, age_s: f32::NAN, max_age_s: 1.5 },
            XpPopupEntry { xp_amount: 120, age_s: 0.2, max_age_s: 0.0 },
        ];
        let hidden_lu = LevelUpBannerState { new_level: 9, alpha: 0.0, skill_point_awarded: true };
        assert!(rects_xp_and_level_up(1280, 720, &bad_popups, Some(&hidden_lu)).is_empty());
        assert!(rects_xp_and_level_up(0, 720, &[XpPopupEntry { xp_amount: 50, age_s: 0.1, max_age_s: 1.5 }], None).is_empty());

        // Live-matched `<N>xp` callout (`ORACLE-LIVE-1` `ref_xp_popup.png`/`t2`/`t3` & `xp_trace`):
        // starts below screen center (`y ≈ 385`), holds white with crisp outline, swoops downward
        // toward bottom-center XP bar (`y ≈ 616`), and fades with cyan bar-absorption tint after 0.86.
        let fresh = XpPopupEntry { xp_amount: 250, age_s: 0.05, max_age_s: 1.5 };
        let mid = XpPopupEntry { xp_amount: 250, age_s: 1.08, max_age_s: 1.5 }; // t = 0.72 (mid-swoop)
        let late = XpPopupEntry { xp_amount: 250, age_s: 1.38, max_age_s: 1.5 }; // t = 0.92 (bar absorb + fade)

        let r_fresh = rects_xp_and_level_up(1280, 720, &[fresh], None);
        let r_mid = rects_xp_and_level_up(1280, 720, &[mid], None);
        let r_late = rects_xp_and_level_up(1280, 720, &[late], None);
        for rs in [&r_fresh, &r_mid, &r_late] {
            assert!(rs.len() > 15);
            assert_valid_overlay_bounds(rs, 1280, 720);
            assert!(rs.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == DAMAGE_SHADOW_RGB));
        }
        assert!(r_fresh.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == XP_POPUP_WHITE_RGB));
        assert!(r_mid.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == XP_POPUP_WHITE_RGB));
        assert!(r_late.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == XP_POPUP_CYAN_RGB));
        let (fx, fy) = centroid_of(&r_fresh, |_| true);
        let (_, my) = centroid_of(&r_mid, |_| true);
        let (_, ly) = centroid_of(&r_late, |_| true);
        assert!(
            (fx - 640.0).abs() < 6.0 && (370.0..430.0).contains(&fy),
            "expected fresh XP popup just below screen center, got ({fx:?}, {fy:?})"
        );
        assert!(
            my > fy + 40.0 && ly > my + 40.0,
            "XP popup must swoop downward toward the bottom XP bar (fy={fy:?}, my={my:?}, ly={ly:?})"
        );
        let max_a = |rs: &[Rect]| rs.iter().map(|r| r.srgb[3]).max().unwrap_or(0);
        assert_eq!(max_a(&r_fresh), 255);
        assert_eq!(max_a(&r_mid), 255);
        assert!(max_a(&r_late) > 0 && max_a(&r_late) < 255, "late XP popup must fade smoothly");

        // When a bottom subtitle is active, XP popups stay cleanly above `subtitle_top_y`.
        let sub_top = 560.0_f32;
        let r_cleared = rects_xp_and_level_up_above(1280, 720, &[late], None, Some(sub_top));
        assert!(!r_cleared.is_empty());
        assert_valid_overlay_bounds(&r_cleared, 1280, 720);
        let max_y1 = r_cleared.iter().map(|r| r.y1).fold(0.0_f32, f32::max);
        assert!(
            max_y1 < sub_top,
            "XP popup bottom ({max_y1:?}) must clear active subtitle top ({sub_top:?})"
        );

        // Golden-orange "LEVEL UP!" banner across upper-center; skill_point_awarded adds "+1 SKILL POINT".
        let lu_no_sp = LevelUpBannerState { new_level: 10, alpha: 1.0, skill_point_awarded: false };
        let lu_with_sp = LevelUpBannerState { new_level: 10, alpha: 1.0, skill_point_awarded: true };
        let r_no_sp = rects_xp_and_level_up(1280, 720, &[], Some(&lu_no_sp));
        let r_with_sp = rects_xp_and_level_up(1280, 720, &[], Some(&lu_with_sp));
        assert_valid_overlay_bounds(&r_no_sp, 1280, 720);
        assert_valid_overlay_bounds(&r_with_sp, 1280, 720);
        let bg_no_sp = r_no_sp[0];
        let bg_with_sp = r_with_sp[0];
        assert!((0.5 * (bg_with_sp.x0 + bg_with_sp.x1) - 640.0).abs() < 1.5);
        assert!(bg_with_sp.y0 < 140.0 && bg_with_sp.y1 < 260.0, "level-up banner must sit in upper-center");
        assert!(
            (bg_with_sp.y1 - bg_with_sp.y0) > (bg_no_sp.y1 - bg_no_sp.y0) + 6.0,
            "skill point line must expand banner height"
        );
        assert!(r_with_sp.len() > r_no_sp.len() + 20);
        assert!(r_with_sp.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == LEVEL_UP_GOLD_RGB));
        assert!(r_with_sp.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == LEVEL_UP_ORANGE_RGB));
        assert!(r_with_sp.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == LEVEL_UP_SKILL_CYAN_RGB));
        assert!(!r_no_sp.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == LEVEL_UP_SKILL_CYAN_RGB));

        // Combined OverlayRenderer pass stays strictly inside viewport and GPU_MAX_RECTS.
        let bundle = XpBannerOverlayState {
            popups: vec![fresh, mid],
            level_up: Some(lu_with_sp),
        };
        let mut renderer = OverlayRenderer::new();
        renderer.push_xp_and_level_up((1280, 720), &bundle.popups, bundle.level_up.as_ref());
        assert_valid_overlay_bounds(renderer.rects(), 1280, 720);
        assert!(renderer.len() <= GPU_MAX_RECTS);
    }

    #[test]
    fn l6_4_xp_popups_staggered_ages_have_strictly_zero_vertical_overlap() {
        // Every combination of staggered `(age_a, age_b)` and 3-way `(0.0, 0.1, 0.9)` in any
        // slice order must emit clean shadowed floating text (ZERO dark pill boxes) with strictly
        // disjoint vertical glyph bands (0 px overlap).
        let extract_text_bands = |rects: &[Rect]| -> Vec<(f32, f32)> {
            let mut spans: Vec<(f32, f32)> = rects.iter().map(|r| (r.y0, r.y1)).collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut bands: Vec<(f32, f32)> = Vec::new();
            for (y0, y1) in spans {
                if let Some(last) = bands.last_mut()
                    && y0 <= last.1 + 2.0
                {
                    last.1 = last.1.max(y1);
                } else {
                    bands.push((y0, y1));
                }
            }
            bands
        };

        let cases: &[(&str, Vec<XpPopupEntry>)] = &[
            (
                "staggered_0.05_0.35",
                vec![
                    XpPopupEntry { xp_amount: 40, age_s: 0.05, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 50, age_s: 0.35, max_age_s: 1.5 },
                ],
            ),
            (
                "staggered_0.35_0.05_reversed",
                vec![
                    XpPopupEntry { xp_amount: 50, age_s: 0.35, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 40, age_s: 0.05, max_age_s: 1.5 },
                ],
            ),
            (
                "equal_ages_0.10_0.10",
                vec![
                    XpPopupEntry { xp_amount: 45, age_s: 0.10, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 60, age_s: 0.10, max_age_s: 1.5 },
                ],
            ),
            (
                "triple_0.0_0.1_0.9",
                vec![
                    XpPopupEntry { xp_amount: 25, age_s: 0.0, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 40, age_s: 0.1, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 90, age_s: 0.9, max_age_s: 1.5 },
                ],
            ),
            (
                "triple_0.9_0.1_0.0_reversed",
                vec![
                    XpPopupEntry { xp_amount: 90, age_s: 0.9, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 40, age_s: 0.1, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 25, age_s: 0.0, max_age_s: 1.5 },
                ],
            ),
            (
                "quad_dense_stagger",
                vec![
                    XpPopupEntry { xp_amount: 10, age_s: 0.42, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 20, age_s: 0.02, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 30, age_s: 0.18, max_age_s: 1.5 },
                    XpPopupEntry { xp_amount: 40, age_s: 0.77, max_age_s: 1.5 },
                ],
            ),
        ];

        for &(label, ref popups) in cases {
            let rects = rects_xp_and_level_up(1280, 720, popups, None);
            assert_valid_overlay_bounds(&rects, 1280, 720);
            assert!(
                !rects.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == XP_POPUP_BG_RGB),
                "case {label}: XP popups must render clean floating text without dark pill boxes"
            );
            let bands = extract_text_bands(&rects);
            assert_eq!(
                bands.len(),
                popups.len(),
                "case {label}: expected {} disjoint text bands, got {:?}",
                popups.len(),
                bands
            );
            for pair in bands.windows(2) {
                let upper = pair[0];
                let lower = pair[1];
                let gap = lower.0 - upper.1;
                assert!(
                    gap >= 3.5,
                    "case {label}: XP popup text bands overlapped or crowded! upper=[{:?}..{:?}], lower=[{:?}..{:?}], gap={gap:?}",
                    upper.0,
                    upper.1,
                    lower.0,
                    lower.1
                );
            }
        }
    }

    #[test]
    fn w7_2_overlay_pack_rects_reuses_staging_buffer_without_reallocating() {
        let mut staging = Vec::new();
        let batch_large: Vec<Rect> = (0..32)
            .map(|i| Rect::new(i as f32, 10.0, (i + 8) as f32, 24.0, [200, 220, 255, 255]))
            .collect();
        let count_large = pack_overlay_rects_into(&mut staging, (1280, 720), &batch_large, false);
        assert_eq!(count_large, 32 * 6);
        assert_eq!(staging.len(), 32 * 6 * VERTEX as usize);
        let ptr_after_first = staging.as_ptr();
        let cap_after_first = staging.capacity();

        // Subsequent equal or smaller frames reuse the exact same heap allocation (zero realloc).
        let count_small = pack_overlay_rects_into(&mut staging, (1280, 720), &batch_large[..12], true);
        assert_eq!(count_small, 12 * 6);
        assert_eq!(staging.len(), 12 * 6 * VERTEX as usize);
        assert_eq!(staging.as_ptr(), ptr_after_first);
        assert_eq!(staging.capacity(), cap_after_first);

        // Empty or zero-size input clears cleanly without freeing capacity.
        assert_eq!(pack_overlay_rects_into(&mut staging, (1280, 720), &[], false), 0);
        assert!(staging.is_empty());
        assert_eq!(staging.as_ptr(), ptr_after_first);
    }

    #[test]
    fn l6_4_world_waypoint_diamond_on_screen_off_screen_and_guards() {
        let vp = [1280.0_f32, 720.0_f32];

        // 1. Guards: `< 3.0 m`, negative distance, non-finite inputs, and zero/non-finite viewport emit empty.
        let invalid_cases = [
            WorldWaypointOverlayView {
                screen_x: 640.0,
                screen_y: 360.0,
                distance_m: 2.99,
                on_screen: true,
                label: None,
                is_optional: false,
            },
            WorldWaypointOverlayView {
                screen_x: 640.0,
                screen_y: 360.0,
                distance_m: -5.0,
                on_screen: true,
                label: None,
                is_optional: false,
            },
            WorldWaypointOverlayView {
                screen_x: f32::NAN,
                screen_y: 360.0,
                distance_m: 42.0,
                on_screen: true,
                label: None,
                is_optional: false,
            },
            WorldWaypointOverlayView {
                screen_x: 640.0,
                screen_y: f32::INFINITY,
                distance_m: 42.0,
                on_screen: true,
                label: None,
                is_optional: false,
            },
            WorldWaypointOverlayView {
                screen_x: 640.0,
                screen_y: 360.0,
                distance_m: f32::NAN,
                on_screen: true,
                label: None,
                is_optional: false,
            },
        ];
        for bad in &invalid_cases {
            assert!(
                rects_world_waypoint_diamond(vp, bad).is_empty(),
                "expected empty rects for invalid/too-close waypoint {bad:?}"
            );
        }
        let valid_wp = WorldWaypointOverlayView {
            screen_x: 640.0,
            screen_y: 300.0,
            distance_m: 42.0,
            on_screen: true,
            label: None,
            is_optional: false,
        };
        assert!(rects_world_waypoint_diamond([0.0, 720.0], &valid_wp).is_empty());
        assert!(rects_world_waypoint_diamond([1280.0, f32::NAN], &valid_wp).is_empty());

        // 2. On-screen centered diamond + distance readout ("42m") directly beneath it.
        let on_rects = rects_world_waypoint_diamond(vp, &valid_wp);
        assert!(on_rects.len() > 40, "expected diamond + distance rects, got {}", on_rects.len());
        assert_valid_overlay_bounds(&on_rects, 1280, 720);
        assert!(on_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_PRIMARY_CYAN));
        assert!(on_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_PRIMARY_GOLD));
        assert!(on_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_CORE_WHITE));
        assert!(on_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_DIST_TEXT));

        let (diam_cx, diam_cy) = centroid_of(&on_rects, |r| r.srgb == WORLD_WAYPOINT_PRIMARY_CYAN);
        assert!(
            (diam_cx - 640.0).abs() < 1.5 && (diam_cy - 300.0).abs() < 1.5,
            "on-screen diamond must center at (640, 300), got ({diam_cx}, {diam_cy})"
        );
        let (dist_cx, dist_cy) = centroid_of(&on_rects, |r| r.srgb == WORLD_WAYPOINT_DIST_TEXT);
        assert!(
            (dist_cx - 640.0).abs() < 2.0 && dist_cy > 312.0,
            "distance readout must sit centered directly below diamond, got ({dist_cx}, {dist_cy})"
        );

        // Optional waypoint uses optional cyan palette and optional label adds label rects above diamond.
        let opt_wp = WorldWaypointOverlayView {
            screen_x: 420.0,
            screen_y: 260.0,
            distance_m: 18.4,
            on_screen: true,
            label: Some("RELAY BEACON".to_string()),
            is_optional: true,
        };
        let opt_rects = rects_world_waypoint_diamond(vp, &opt_wp);
        assert_valid_overlay_bounds(&opt_rects, 1280, 720);
        assert!(opt_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_OPTIONAL_CYAN));
        assert!(opt_rects.iter().any(|r| r.srgb == WORLD_WAYPOINT_LABEL_TEXT));
        let (_, lbl_cy) = centroid_of(&opt_rects, |r| r.srgb == WORLD_WAYPOINT_LABEL_TEXT);
        assert!(lbl_cy < 248.0, "optional label must sit above diamond, got y={lbl_cy}");

        // 3. Off-screen waypoint clamps cleanly inside the 48 px margin with a directional chevron.
        let off_right = WorldWaypointOverlayView {
            screen_x: 2400.0,
            screen_y: 360.0,
            distance_m: 85.0,
            on_screen: false,
            label: None,
            is_optional: false,
        };
        let off_rects = rects_world_waypoint_diamond(vp, &off_right);
        assert_valid_overlay_bounds(&off_rects, 1280, 720);
        let (off_cx, off_cy) = centroid_of(&off_rects, |r| r.srgb == WORLD_WAYPOINT_PRIMARY_CYAN);
        assert!(
            (off_cx - (1280.0 - WORLD_WAYPOINT_EDGE_MARGIN_PX)).abs() < 2.0
                && (off_cy - 360.0).abs() < 2.0,
            "off-right waypoint must clamp to 48px right margin, got ({off_cx}, {off_cy})"
        );
        // Directional chevron emits gold rects strictly to the right of the clamped diamond center.
        let max_gold_x = off_rects
            .iter()
            .filter(|r| r.srgb == WORLD_WAYPOINT_PRIMARY_GOLD)
            .map(|r| r.x1)
            .fold(0.0_f32, f32::max);
        assert!(
            max_gold_x > off_cx + 18.0,
            "off-right directional chevron must extend rightward past diamond (max_gold_x={max_gold_x}, cx={off_cx})"
        );

        // Behind-camera dead-center (`on_screen: false`) docks cleanly to bottom-center edge.
        let behind = WorldWaypointOverlayView {
            screen_x: 640.0,
            screen_y: 360.0,
            distance_m: 31.0,
            on_screen: false,
            label: None,
            is_optional: false,
        };
        let behind_rects = rects_world_waypoint_diamond(vp, &behind);
        assert_valid_overlay_bounds(&behind_rects, 1280, 720);
        let (b_cx, b_cy) = centroid_of(&behind_rects, |r| r.srgb == WORLD_WAYPOINT_PRIMARY_CYAN);
        assert!(
            (b_cx - 640.0).abs() < 2.0 && (b_cy - (720.0 - WORLD_WAYPOINT_EDGE_MARGIN_PX)).abs() < 2.0,
            "behind-camera waypoint must dock at bottom-center 48px margin, got ({b_cx}, {b_cy})"
        );

        // 4. Scales proportionally with viewport height (720p vs 1440p) and matches OverlayDrawList helper.
        let wp_1440 = WorldWaypointOverlayView {
            screen_x: 1280.0,
            screen_y: 600.0,
            distance_m: 42.0,
            on_screen: true,
            label: None,
            is_optional: false,
        };
        let r_1440 = rects_world_waypoint_diamond([2560.0, 1440.0], &wp_1440);
        assert_valid_overlay_bounds(&r_1440, 2560, 1440);
        let span_y = |rs: &[Rect]| -> f32 {
            let mut y0 = f32::INFINITY;
            let mut y1 = f32::NEG_INFINITY;
            for r in rs.iter().filter(|r| r.srgb == WORLD_WAYPOINT_PRIMARY_CYAN) {
                y0 = y0.min(r.y0);
                y1 = y1.max(r.y1);
            }
            y1 - y0
        };
        let h_720 = span_y(&on_rects);
        let h_1440 = span_y(&r_1440);
        assert!(
            h_1440 > h_720 * 1.85,
            "1440p diamond must scale cleanly with viewport height (720p={h_720}, 1440p={h_1440})"
        );

        let mut list = OverlayDrawList::new();
        list.push_world_waypoint_diamond(vp, &valid_wp);
        assert_eq!(list.rects(), on_rects.as_slice());
    }

    #[test]
    fn we2_scope_style_manufacturer_mapping_and_state_default() {
        assert_eq!(ScopeReticleStyle::default(), ScopeReticleStyle::StandardCrosshair);
        assert_eq!(ScopeReticleStyle::from_manufacturer("Maliwan"), ScopeReticleStyle::MaliwanElemental);
        assert_eq!(ScopeReticleStyle::from_manufacturer("  maliwan  "), ScopeReticleStyle::MaliwanElemental);
        assert_eq!(ScopeReticleStyle::from_manufacturer("HYPERION"), ScopeReticleStyle::HyperionTech);
        assert_eq!(ScopeReticleStyle::from_manufacturer("Jakobs"), ScopeReticleStyle::JakobsClassic);
        assert_eq!(ScopeReticleStyle::from_manufacturer("dahl tactical"), ScopeReticleStyle::DahlTactical);
        assert_eq!(ScopeReticleStyle::from_manufacturer("Vladof"), ScopeReticleStyle::VladofSniper);
        assert_eq!(ScopeReticleStyle::from_manufacturer("TORGUE"), ScopeReticleStyle::TorgueHeavy);
        assert_eq!(ScopeReticleStyle::from_manufacturer("Tediore"), ScopeReticleStyle::StandardCrosshair);
        assert_eq!(ScopeReticleStyle::from_manufacturer("Bandit"), ScopeReticleStyle::StandardCrosshair);
        assert_eq!(ScopeReticleStyle::from_manufacturer(""), ScopeReticleStyle::StandardCrosshair);

        let def = ScopeOverlayState::default();
        assert_eq!(def.alpha, 0.0);
        assert_eq!(def.zoom_magnification, 1.0);
        assert_eq!(def.style, ScopeReticleStyle::StandardCrosshair);
        assert_eq!(def.element_rgb, None);
        assert_eq!(def.ammo_ratio, 1.0);
    }

    #[test]
    fn we2_scope_overlay_empty_on_invalid_alpha_or_zero_viewport() {
        assert!(rects_scope_overlay(1280, 720, &ScopeOverlayState::default()).is_empty());
        for bad_alpha in [0.0, 0.005, 0.01, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let st = ScopeOverlayState {
                alpha: bad_alpha,
                zoom_magnification: 2.8,
                style: ScopeReticleStyle::HyperionTech,
                element_rgb: None,
                ammo_ratio: 0.75,
            };
            assert!(
                rects_scope_overlay(1280, 720, &st).is_empty(),
                "expected empty for alpha={bad_alpha}"
            );
        }
        let active = ScopeOverlayState {
            alpha: 1.0,
            zoom_magnification: 3.5,
            style: ScopeReticleStyle::VladofSniper,
            element_rgb: None,
            ammo_ratio: 1.0,
        };
        assert!(rects_scope_overlay(0, 720, &active).is_empty());
        assert!(rects_scope_overlay(1280, 0, &active).is_empty());
        assert!(rects_scope_overlay(0, 0, &active).is_empty());
    }

    #[test]
    fn we2_scope_overlay_circular_aperture_clear_center_and_dark_corners() {
        let state = ScopeOverlayState {
            alpha: 1.0,
            zoom_magnification: 2.8,
            style: ScopeReticleStyle::StandardCrosshair,
            element_rgb: None,
            ammo_ratio: 0.8,
        };
        let mut renderer = OverlayRenderer::new();
        renderer.push_scope_overlay((1280, 720), &state);
        let rs = renderer.into_rects();
        assert_eq!(rs, rects_scope_overlay(1280, 720, &state));
        assert_valid_overlay_bounds(&rs, 1280, 720);
        assert!(rs.len() <= GPU_MAX_RECTS);

        let contains = |r: &Rect, x: f32, y: f32| r.x0 <= x && x <= r.x1 && r.y0 <= y && y <= r.y1;
        let is_dark_housing = |r: &Rect| {
            [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_HOUSING_RGB && r.srgb[3] >= 200
        };

        // All 4 outer corners must be covered by the opaque dark scope housing.
        for (px, py) in [(4.0, 4.0), (1276.0, 4.0), (4.0, 716.0), (1276.0, 716.0)] {
            assert!(
                rs.iter().any(|r| is_dark_housing(r) && contains(r, px, py)),
                "outer corner ({px}, {py}) must be covered by dark scope housing"
            );
        }

        // Center aperture around (640, 360) must have ZERO opaque dark housing covering it.
        let (cx, cy) = (640.0_f32, 360.0_f32);
        for (px, py) in [
            (cx, cy),
            (cx - 40.0, cy - 40.0),
            (cx + 40.0, cy - 40.0),
            (cx - 40.0, cy + 40.0),
            (cx + 40.0, cy + 40.0),
            (cx - 120.0, cy - 120.0),
            (cx + 120.0, cy - 120.0),
            (cx - 120.0, cy + 120.0),
            (cx, cy - 180.0),
        ] {
            assert!(
                !rs.iter().any(|r| is_dark_housing(r) && contains(r, px, py)),
                "center aperture point ({px}, {py}) must not be covered by opaque dark vignette"
            );
        }

        // Glowing aiming pip sits right at dead center (cx, cy).
        assert!(
            rs.iter().any(|r| {
                [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_STANDARD_PIP_RGB
                    && r.srgb[3] == 255
                    && contains(r, cx, cy)
            }),
            "expected glowing aiming pip at dead center ({cx}, {cy})"
        );

        // Smooth circular aperture uses >= 48 horizontal scanline housing strips on each side.
        let housing_count = rs.iter().filter(|r| is_dark_housing(r)).count();
        assert!(
            housing_count >= 96,
            "expected smooth scanline aperture housing (>=96 strips), got {housing_count}"
        );
    }

    #[test]
    fn we2_scope_overlay_all_seven_styles_ammo_zoom_and_element_tint() {
        let styles = [
            (ScopeReticleStyle::StandardCrosshair, SCOPE_STANDARD_RIM_RGB),
            (ScopeReticleStyle::MaliwanElemental, SCOPE_MALIWAN_RIM_RGB),
            (ScopeReticleStyle::HyperionTech, SCOPE_HYPERION_RIM_RGB),
            (ScopeReticleStyle::JakobsClassic, SCOPE_JAKOBS_RIM_RGB),
            (ScopeReticleStyle::DahlTactical, SCOPE_DAHL_RIM_RGB),
            (ScopeReticleStyle::VladofSniper, SCOPE_VLADOF_RIM_RGB),
            (ScopeReticleStyle::TorgueHeavy, SCOPE_TORGUE_RIM_RGB),
        ];
        for (style, expected_rim) in styles {
            let st = ScopeOverlayState {
                alpha: 1.0,
                zoom_magnification: 4.2,
                style,
                element_rgb: None,
                ammo_ratio: 0.7,
            };
            let rs = rects_scope_overlay(1280, 720, &st);
            assert!(!rs.is_empty(), "style {style:?} must emit rects");
            assert_valid_overlay_bounds(&rs, 1280, 720);
            assert!(rs.len() <= GPU_MAX_RECTS);
            assert!(
                rs.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == expected_rim),
                "style {style:?} should include manufacturer rim tint {expected_rim:?}"
            );
        }

        // Maliwan elemental tint overrides default aqua with green corrosive tint; NaN falls back cleanly.
        let maliwan_corrosive = rects_scope_overlay(
            1280,
            720,
            &ScopeOverlayState {
                alpha: 1.0,
                zoom_magnification: 5.0,
                style: ScopeReticleStyle::MaliwanElemental,
                element_rgb: Some([0.05, 0.92, 0.08]),
                ammo_ratio: 1.0,
            },
        );
        assert_valid_overlay_bounds(&maliwan_corrosive, 1280, 720);
        assert!(
            maliwan_corrosive
                .iter()
                .any(|r| r.srgb[1] > 210 && r.srgb[1] > r.srgb[0] && r.srgb[1] > r.srgb[2])
        );
        let maliwan_nan_elem = rects_scope_overlay(
            1280,
            720,
            &ScopeOverlayState {
                alpha: 1.0,
                zoom_magnification: 5.0,
                style: ScopeReticleStyle::MaliwanElemental,
                element_rgb: Some([f32::NAN, 0.5, 0.5]),
                ammo_ratio: 1.0,
            },
        );
        assert_valid_overlay_bounds(&maliwan_nan_elem, 1280, 720);
        assert!(
            maliwan_nan_elem
                .iter()
                .any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_MALIWAN_RIM_RGB)
        );

        // Right-bezel segmented ammo gauge responds cleanly to ammo_ratio and low-ammo warning.
        let mk_ammo = |ratio: f32| {
            rects_scope_overlay(
                1280,
                720,
                &ScopeOverlayState {
                    alpha: 1.0,
                    zoom_magnification: 2.8,
                    style: ScopeReticleStyle::HyperionTech,
                    element_rgb: None,
                    ammo_ratio: ratio,
                },
            )
        };
        let full = mk_ammo(1.0);
        let half = mk_ammo(0.5);
        let low = mk_ammo(0.15);
        let empty = mk_ammo(0.0);
        for rs in [&full, &half, &low, &empty] {
            assert_valid_overlay_bounds(rs, 1280, 720);
        }
        let empty_tracks = |rs: &[Rect]| {
            rs.iter()
                .filter(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_AMMO_EMPTY_RGB)
                .count()
        };
        assert_eq!(empty_tracks(&full), 0);
        assert_eq!(empty_tracks(&half), 5);
        assert_eq!(empty_tracks(&empty), SCOPE_AMMO_SEGMENTS);
        assert!(low.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_AMMO_LOW_RGB));
        assert!(!full.iter().any(|r| [r.srgb[0], r.srgb[1], r.srgb[2]] == SCOPE_AMMO_LOW_RGB));

        // Partial alpha smoothly dims housing and reticle rects; extreme zoom/ammo values stay finite.
        let dim = rects_scope_overlay(
            1280,
            720,
            &ScopeOverlayState {
                alpha: 0.5,
                zoom_magnification: f32::NAN,
                style: ScopeReticleStyle::DahlTactical,
                element_rgb: None,
                ammo_ratio: f32::INFINITY,
            },
        );
        assert_valid_overlay_bounds(&dim, 1280, 720);
        let max_a = dim.iter().map(|r| r.srgb[3]).max().unwrap_or(0);
        assert!((120..=136).contains(&max_a), "expected ~128 max alpha at 0.5, got {max_a}");
    }

    #[test]
    fn we2_scope_overlay_tiny_and_narrow_viewports_never_panic() {
        let viewports = [(1, 1), (8, 8), (16, 1080), (1920, 12), (48, 48), (120, 120), (320, 240)];
        let states = [
            ScopeOverlayState {
                alpha: 1.0,
                zoom_magnification: 2.8,
                style: ScopeReticleStyle::HyperionTech,
                element_rgb: Some([0.2, 0.8, 1.0]),
                ammo_ratio: 0.65,
            },
            ScopeOverlayState {
                alpha: 1.5,
                zoom_magnification: f32::INFINITY,
                style: ScopeReticleStyle::TorgueHeavy,
                element_rgb: Some([f32::NEG_INFINITY, 0.0, 1.0]),
                ammo_ratio: -2.0,
            },
            ScopeOverlayState {
                alpha: 0.25,
                zoom_magnification: -4.0,
                style: ScopeReticleStyle::VladofSniper,
                element_rgb: None,
                ammo_ratio: f32::NAN,
            },
        ];
        for (tw, th) in viewports {
            for st in &states {
                let rs = rects_scope_overlay(tw, th, st);
                assert_valid_overlay_bounds(&rs, tw, th);
                assert!(rs.len() <= GPU_MAX_RECTS);
            }
        }
    }

    // --------------------------------------------------------------------------------------------
    // Lane STORY-D2: Freeze-Frame Boss Intro Title Cards unit tests (synthetic fixtures)
    // --------------------------------------------------------------------------------------------

    #[test]
    fn boss_intro_card_runtime_lifecycle_dt_safety_and_freeze_alpha() {
        let mut rt = BossIntroCardRuntime::new();
        assert!(!rt.is_active());
        assert!(rt.active_view().is_none());
        assert_eq!(rt.freeze_frame_alpha(), 0.0);
        assert_eq!(rt.progress(), 0.0);

        // Stepping while idle is a safe no-op.
        rt.step(0.5);
        assert!(!rt.is_active());

        let spec = BossIntroCardSpec::new(
            "synth_iron_warden",
            "IRON WARDEN",
            "SYNTHETIC ARENA GUARDIAN",
            BossIntroCardTheme::HyperionGold,
        )
        .with_duration(2.0);
        rt.trigger(spec);
        assert!(rt.is_active());
        assert_eq!(rt.elapsed_sec(), 0.0);
        assert_eq!(rt.progress(), 0.0);
        assert_eq!(rt.freeze_frame_alpha(), 0.0);

        // Non-finite and non-positive deltas must be ignored cleanly.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, -0.001, 0.0] {
            rt.step(bad_dt);
            assert!(rt.is_active());
            assert_eq!(rt.elapsed_sec(), 0.0);
        }

        // Slide-in phase (0.0..0.18 of 2.0s = 0.0..0.36s): freeze_frame_alpha rises smoothly within [0, 1].
        rt.step(0.10);
        let a_in_1 = rt.freeze_frame_alpha();
        rt.step(0.10);
        let a_in_2 = rt.freeze_frame_alpha();
        assert!(a_in_1 > 0.0 && a_in_1 < a_in_2 && a_in_2 < 1.0);

        // Mid-card hold phase (0.18..0.82 of 2.0s = 0.36..1.64s): peak freeze intensity 1.0.
        rt.step(0.80); // elapsed = 1.00s, progress = 0.50
        assert!(rt.is_active());
        assert!((rt.progress() - 0.50).abs() < 1e-5);
        assert!((rt.freeze_frame_alpha() - 1.0).abs() < 1e-5);
        let view = rt.active_view().expect("active boss intro view during hold");
        assert_eq!(view.boss_id, "synth_iron_warden");
        assert_eq!(view.title, "IRON WARDEN");
        assert_eq!(view.tagline, "SYNTHETIC ARENA GUARDIAN");
        assert_eq!(view.theme, BossIntroCardTheme::HyperionGold);
        assert!((view.progress - 0.50).abs() < 1e-5);
        assert!((view.freeze_alpha - 1.0).abs() < 1e-5);

        // Fade/slide-out phase (0.82..1.0 of 2.0s = 1.64..2.00s): freeze_frame_alpha decays smoothly to 0.
        rt.step(0.75); // elapsed = 1.75s, progress = 0.875
        let a_out_1 = rt.freeze_frame_alpha();
        rt.step(0.15); // elapsed = 1.90s, progress = 0.95
        let a_out_2 = rt.freeze_frame_alpha();
        assert!(a_out_1 < 1.0 && a_out_1 > a_out_2 && a_out_2 > 0.0);

        // Reaching duration auto-completes cleanly.
        rt.step(0.15);
        assert!(!rt.is_active());
        assert!(rt.active_view().is_none());
        assert_eq!(rt.freeze_frame_alpha(), 0.0);

        // Invalid spec durations (NaN / <= 0) fall back safely to BOSS_INTRO_DEFAULT_DURATION_SEC.
        for bad_dur in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            rt.trigger(
                BossIntroCardSpec::new(
                    "synth_fallback",
                    "SYNTH BOSS",
                    "TEST",
                    BossIntroCardTheme::CrimsonBandit,
                )
                .with_duration(bad_dur),
            );
            assert!(rt.is_active());
            rt.step(BOSS_INTRO_DEFAULT_DURATION_SEC * 0.5);
            assert!(rt.is_active());
            assert!((rt.progress() - 0.5).abs() < 1e-4);
            rt.clear();
            assert!(!rt.is_active());
        }
    }

    #[test]
    fn rects_boss_intro_card_viewport_clamping_rejection_and_mid_hold_geometry() {
        let base_view = BossIntroCardView {
            boss_id: "synth_colossus".to_string(),
            title: "CHROME COLOSSUS".to_string(),
            tagline: "HEAVY SYNTHETIC BOSS STAND-IN".to_string(),
            theme: BossIntroCardTheme::CrimsonBandit,
            progress: 0.50,
            freeze_alpha: 1.0,
        };

        // Zero viewports, blank title, and non-finite or out-of-range progress return empty.
        assert!(rects_boss_intro_card(0, 720, &base_view).is_empty());
        assert!(rects_boss_intro_card(1280, 0, &base_view).is_empty());
        assert!(rects_boss_intro_card(0, 0, &base_view).is_empty());

        let mut blank_title = base_view.clone();
        blank_title.title = "   ".to_string();
        assert!(rects_boss_intro_card(1280, 720, &blank_title).is_empty());

        for bad_p in [-0.01, 1.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad_view = base_view.clone();
            bad_view.progress = bad_p;
            assert!(rects_boss_intro_card(1280, 720, &bad_view).is_empty());
        }

        // Start/end boundaries (0.0 and 1.0) have zero visibility alpha and emit no stray quads.
        let mut at_zero = base_view.clone();
        at_zero.progress = 0.0;
        assert!(rects_boss_intro_card(1280, 720, &at_zero).is_empty());
        let mut at_one = base_view.clone();
        at_one.progress = 1.0;
        assert!(rects_boss_intro_card(1280, 720, &at_one).is_empty());

        // Viewport clamping across 1280x720, 1920x1080, and tiny 320x180 for all themes & animation phases.
        let themes = [
            BossIntroCardTheme::CrimsonBandit,
            BossIntroCardTheme::ArcticBeast,
            BossIntroCardTheme::PyroCaptain,
            BossIntroCardTheme::HyperionGold,
        ];
        for (vw, vh) in [(1280u32, 720u32), (1920, 1080), (320, 180)] {
            for theme in themes {
                for &(prog, freeze) in &[(0.09_f32, 0.5_f32), (0.50, 1.0), (0.91, 0.5)] {
                    let v = BossIntroCardView {
                        boss_id: "synth_colossus".to_string(),
                        title: "CHROME COLOSSUS & CO".to_string(),
                        tagline: "HEAVY SYNTHETIC BOSS STAND-IN".to_string(),
                        theme,
                        progress: prog,
                        freeze_alpha: freeze,
                    };
                    let rects = rects_boss_intro_card(vw, vh, &v);
                    assert!(
                        rects.len() > 40,
                        "expected cinematic bars + slanted banner + title/tagline glyphs"
                    );
                    assert!(
                        rects.len() <= GPU_MAX_RECTS,
                        "boss intro card rect count must stay within GPU_MAX_RECTS"
                    );
                    assert_valid_overlay_bounds(&rects, vw, vh);
                }
            }
        }

        // Mid-hold at 1280x720 produces top & bottom letterbox bars and lower-left/mid-left banner geometry.
        let hold_rects = rects_boss_intro_card(1280, 720, &base_view);
        assert!(hold_rects.len() > 80);
        assert_valid_overlay_bounds(&hold_rects, 1280, 720);
        assert!(
            hold_rects.iter().any(|r| r.y0 == 0.0 && r.x0 == 0.0 && r.x1 == 1280.0 && r.y1 > 40.0),
            "expected top widescreen letterbox bar"
        );
        assert!(
            hold_rects.iter().any(|r| r.y1 == 720.0 && r.x0 == 0.0 && r.x1 == 1280.0 && r.y0 < 680.0),
            "expected bottom widescreen letterbox bar"
        );
        assert!(
            hold_rects
                .iter()
                .any(|r| r.y0 > 300.0 && r.y1 < 640.0 && r.x0 < 200.0 && r.srgb[0] == BOSS_CRIMSON_PRIMARY_RGB[0]),
            "expected lower-left/mid-left slanted accent banner geometry"
        );

        // Blank tagline and non-finite freeze_alpha remain safe and clamped.
        let no_tag_view = BossIntroCardView {
            boss_id: "synth_solo".to_string(),
            title: "SOLO TITAN".to_string(),
            tagline: "   ".to_string(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.50,
            freeze_alpha: f32::NAN,
        };
        let no_tag_rects = rects_boss_intro_card(1280, 720, &no_tag_view);
        assert!(no_tag_rects.len() > 50);
        assert_valid_overlay_bounds(&no_tag_rects, 1280, 720);

        // OverlayRenderer::push_boss_intro_card matches rects_boss_intro_card identically.
        let mut renderer = OverlayRenderer::new();
        renderer.push_boss_intro_card((1280, 720), &base_view);
        assert_eq!(renderer.rects(), hold_rects.as_slice());

        // Regression: tiny (1x1, 64x64, 77x77), 4K (3840x2160), and extreme ultrawide viewports,
        // plus oversized/non-ASCII title & tagline strings, never panic or exceed GPU_MAX_RECTS.
        let extreme_view = BossIntroCardView {
            boss_id: "synth_extreme".to_string(),
            title: format!("{} \u{00C9}\u{2605} MEGA", "A".repeat(400)),
            tagline: format!("{} \u{2014} TAG", "B".repeat(600)),
            theme: BossIntroCardTheme::HyperionGold,
            progress: 0.50,
            freeze_alpha: 1.0,
        };
        for &(vw, vh) in &[(1_u32, 1_u32), (64, 64), (77, 77), (3840, 2160), (20000, 720)] {
            let rects = rects_boss_intro_card(vw, vh, &extreme_view);
            assert!(
                rects.len() <= GPU_MAX_RECTS,
                "viewport {vw}x{vh} exceeded GPU_MAX_RECTS ({})",
                rects.len()
            );
            assert_valid_overlay_bounds(&rects, vw, vh);
        }

        // Re-triggering BossIntroCardRuntime mid-playback cleanly replaces spec and resets progress.
        let mut retrigger_rt = BossIntroCardRuntime::new();
        retrigger_rt.trigger(BossIntroCardSpec::new(
            "synth_first",
            "FIRST BOSS",
            "INITIAL",
            BossIntroCardTheme::CrimsonBandit,
        ));
        retrigger_rt.step(1.2);
        assert!(retrigger_rt.is_active());
        assert!(retrigger_rt.progress() > 0.4);
        retrigger_rt.trigger(BossIntroCardSpec::new(
            "synth_second",
            "SECOND BOSS",
            "OVERRIDE",
            BossIntroCardTheme::PyroCaptain,
        ));
        assert!(retrigger_rt.is_active());
        assert_eq!(retrigger_rt.elapsed_sec(), 0.0);
        assert_eq!(retrigger_rt.active_view().unwrap().boss_id, "synth_second");
    }

    #[test]
    fn early_game_boss_intro_spec_lookup_handles_early_bosses_and_unknown_keys() {
        let kd = early_game_boss_intro_spec("knuckle_dragger").expect("knuckle_dragger spec");
        assert_eq!(kd.boss_id, "knuckle_dragger");
        assert_eq!(kd.theme, BossIntroCardTheme::ArcticBeast);
        assert!(!kd.title.trim().is_empty());
        assert!(kd.tagline.is_empty(), "early boss intro must not invent host tagline text");
        assert_eq!(kd.duration_sec, BOSS_TITLE_WINDOW_SEC);

        let hl = early_game_boss_intro_spec("sir_hammerlock").expect("sir_hammerlock spec");
        assert_eq!(hl.boss_id, "sir_hammerlock");
        assert_eq!(hl.theme, BossIntroCardTheme::HyperionGold);
        assert!(!hl.title.trim().is_empty());
        assert!(hl.tagline.is_empty(), "early boss intro must not invent host tagline text");
        assert!((hl.duration_sec - BOSS_TITLE_WINDOW_SEC).abs() < 1e-6);

        let bb = early_game_boss_intro_spec("boom_bewm").expect("boom_bewm spec");
        assert_eq!(bb.boss_id, "boom_bewm");
        assert_eq!(bb.theme, BossIntroCardTheme::CrimsonBandit);
        assert!(!bb.title.trim().is_empty());
        assert!(bb.tagline.is_empty(), "early boss intro must not invent host tagline text");
        assert!((bb.duration_sec - BOSS_TITLE_WINDOW_SEC).abs() < 1e-6);

        let cf = early_game_boss_intro_spec("captain_flynt").expect("captain_flynt spec");
        assert_eq!(cf.boss_id, "captain_flynt");
        assert_eq!(cf.theme, BossIntroCardTheme::PyroCaptain);
        assert!(!cf.title.trim().is_empty());
        assert!(cf.tagline.is_empty(), "early boss intro must not invent host tagline text");
        assert!((cf.duration_sec - BOSS_TITLE_WINDOW_SEC).abs() < 1e-6);

        // Case-insensitive and whitespace-trimmed lookup works cleanly.
        assert_eq!(early_game_boss_intro_spec("  Knuckle_Dragger "), Some(kd));
        assert_eq!(early_game_boss_intro_spec("  Sir_Hammerlock "), Some(hl));
        assert_eq!(early_game_boss_intro_spec("BOOM_BEWM"), Some(bb));
        assert_eq!(early_game_boss_intro_spec("Captain_Flynt"), Some(cf));

        // Unknown keys return None.
        assert!(early_game_boss_intro_spec("").is_none());
        assert!(early_game_boss_intro_spec("   ").is_none());
        assert!(early_game_boss_intro_spec("synth_unknown_boss").is_none());
        assert!(early_game_boss_intro_spec("unregistered_encounter").is_none());
    }

    #[test]
    fn title_pose_advances_only_during_entrance() {
        assert_eq!(boss_title_pose_time(f32::NAN), BOSS_TITLE_POSE_START_SEC);
        assert_eq!(boss_title_pose_time(0.0), BOSS_TITLE_POSE_START_SEC);
        let held = boss_title_pose_time(BOSS_INTRO_TITLE_IN_END);
        assert!(held > boss_title_pose_time(BOSS_INTRO_TITLE_START));
        assert_eq!(held, boss_title_pose_time(0.95));
        assert!((held - (BOSS_TITLE_POSE_START_SEC + 0.4)).abs() < 0.001);
    }

    #[test]
    fn boss_intro_choreography_matches_host_stages_and_bounds() {

        // Endpoints and non-finite inputs produce zeroed choreography.
        for edge in [-0.5, 0.0, 1.0, 1.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(boss_intro_choreography(edge), BossIntroChoreography::default());
        }

        // Before title start (0.02 < 0.043): background/bars punching in, title & flavor still hidden.
        let c_bg = boss_intro_choreography(0.02);
        assert!(c_bg.bg_alpha > 0.0 && c_bg.bg_alpha < 1.0);
        assert!(c_bg.bg_punch > 0.0 && c_bg.bar_slide > 0.0);
        assert_eq!(c_bg.title_alpha, 0.0);
        assert_eq!(c_bg.title_slide_in, 0.0);
        assert_eq!(c_bg.flavor_alpha, 0.0);
        assert_eq!(c_bg.flavor_slide_in, 0.0);
        assert_eq!(c_bg.exit_t, 0.0);

        // During title slide-in (0.065 in 0.043..0.086): title rising, flavor still hidden.
        let c_title_in = boss_intro_choreography(0.065);
        assert!(c_title_in.title_alpha > 0.0 && c_title_in.title_alpha < 1.0);
        assert!(c_title_in.title_slide_in > 0.0 && c_title_in.title_slide_in < 1.0);
        assert_eq!(c_title_in.flavor_alpha, 0.0);

        // After title settled but before flavor beat (0.20 in 0.086..0.301): title full, flavor still 0.
        let c_pre_flavor = boss_intro_choreography(0.20);
        assert_eq!(c_pre_flavor.bg_alpha, 1.0);
        assert_eq!(c_pre_flavor.bar_slide, 1.0);
        assert_eq!(c_pre_flavor.title_alpha, 1.0);
        assert_eq!(c_pre_flavor.title_slide_in, 1.0);
        assert!(c_pre_flavor.title_drift > 0.0 && c_pre_flavor.title_drift < 1.0);
        assert_eq!(c_pre_flavor.flavor_alpha, 0.0);
        assert_eq!(c_pre_flavor.flavor_slide_in, 0.0);

        // During flavor punch-in (0.32 in 0.301..0.339): flavor rises rapidly.
        let c_flavor_in = boss_intro_choreography(0.32);
        assert!(c_flavor_in.flavor_alpha > 0.0 && c_flavor_in.flavor_alpha < 1.0);
        assert!(c_flavor_in.flavor_slide_in > 0.0 && c_flavor_in.flavor_slide_in < 1.0);

        // Hold phase (0.60 in 0.339..0.946): everything settled, both drifting smoothly.
        let c_hold = boss_intro_choreography(0.60);
        assert_eq!(c_hold.bg_alpha, 1.0);
        assert_eq!(c_hold.bar_slide, 1.0);
        assert_eq!(c_hold.title_alpha, 1.0);
        assert_eq!(c_hold.flavor_alpha, 1.0);
        assert_eq!(c_hold.freeze_alpha, 1.0);
        assert!(c_hold.title_drift > c_pre_flavor.title_drift);
        assert!(c_hold.flavor_drift > 0.0 && c_hold.flavor_drift < 1.0);
        assert_eq!(c_hold.exit_t, 0.0);

        // Unified exit (0.97 > 0.946): exit_t increases, alphas decay cleanly.
        let c_exit = boss_intro_choreography(0.97);
        assert!(c_exit.exit_t > 0.0 && c_exit.exit_t < 1.0);
        assert!(c_exit.bg_alpha > 0.0 && c_exit.bg_alpha < 1.0);
        assert!(c_exit.title_alpha > 0.0 && c_exit.title_alpha < 1.0);
        assert!(c_exit.flavor_alpha > 0.0 && c_exit.flavor_alpha < 1.0);
        assert!(c_exit.bar_slide > 0.0 && c_exit.bar_slide < 1.0);
    }

    #[test]
    fn boss_intro_runtime_just_crossed_flavor_beat_fires_once() {
        let mut rt = BossIntroCardRuntime::new();
        assert!(!rt.just_crossed_flavor_beat(0.0));

        rt.trigger(
            BossIntroCardSpec::new(
                "synth_matinee_boss",
                "SYNTH MATINEE",
                "DELAYED FLAVOR BEAT",
                BossIntroCardTheme::ArcticBeast,
            )
            .with_duration(BOSS_INTRO_MATINEE_DURATION_SEC),
        );

        let mut crossed = 0usize;
        for _ in 0..300 {
            if !rt.is_active() {
                break;
            }
            let prev = rt.progress();
            rt.step(1.0 / 60.0);
            if rt.just_crossed_flavor_beat(prev) {
                crossed += 1;
                assert!(prev < BOSS_INTRO_FLAVOR_START);
                assert!(rt.progress() >= BOSS_INTRO_FLAVOR_START);
            }
        }
        assert_eq!(crossed, 1, "flavor beat must fire exactly once across matinee playback");

        // Non-finite or negative prev_progress is rejected cleanly.
        rt.trigger(
            BossIntroCardSpec::new(
                "synth_matinee_boss",
                "SYNTH MATINEE",
                "DELAYED FLAVOR BEAT",
                BossIntroCardTheme::PyroCaptain,
            )
            .with_duration(BOSS_INTRO_MATINEE_DURATION_SEC),
        );
        rt.step(BOSS_INTRO_MATINEE_DURATION_SEC * 0.5);
        assert!(!rt.just_crossed_flavor_beat(f32::NAN));
        assert!(!rt.just_crossed_flavor_beat(-0.1));
        assert!(!rt.just_crossed_flavor_beat(BOSS_INTRO_FLAVOR_START));
        assert!(rt.just_crossed_flavor_beat(0.0));
    }

    #[test]
    fn boss_intro_theme_hex_colors_match_calibrated_mati_tctext_palettes() {
        let arctic = boss_intro_theme_hex_colors(BossIntroCardTheme::ArcticBeast);
        assert_eq!(arctic.accent_primary, "#1E82FF");
        assert_eq!(arctic.accent_secondary, "#FF6B1A");
        assert_eq!(arctic.title_text, "#F5FAFF");
        assert_eq!(arctic.tagline_text, "#B8D4FF");
        assert_eq!(arctic.plate_bg, "#0F131A");
        assert_eq!(arctic.tagline_bg, "#101B2E");
        assert_eq!(arctic.ink, "#060608");

        let crimson = boss_intro_theme_hex_colors(BossIntroCardTheme::CrimsonBandit);
        assert_eq!(crimson.accent_primary, "#FFE624");
        assert_eq!(crimson.accent_secondary, "#FF9E1B");
        assert_eq!(crimson.title_text, "#F7FEFF");
        assert_eq!(crimson.tagline_text, "#FFE624");
        assert_eq!(crimson.plate_bg, "#121214");
        assert_eq!(crimson.tagline_bg, "#1C1612");
        assert_eq!(crimson.ink, "#060608");

        let pyro = boss_intro_theme_hex_colors(BossIntroCardTheme::PyroCaptain);
        assert_eq!(pyro.accent_primary, "#FF4B52");
        assert_eq!(pyro.accent_secondary, "#FFD028");
        assert_eq!(pyro.title_text, "#FAFFFC");
        assert_eq!(pyro.tagline_text, "#FFD028");
        assert_eq!(pyro.plate_bg, "#120A08");
        assert_eq!(pyro.tagline_bg, "#21100C");
        assert_eq!(pyro.ink, "#060608");

        let hyperion = boss_intro_theme_hex_colors(BossIntroCardTheme::HyperionGold);
        assert_eq!(hyperion.accent_primary, "#FAC424");
        assert_eq!(hyperion.accent_secondary, "#5AD0FF");
        assert_eq!(hyperion.title_text, "#FFFFFF");
        assert_eq!(hyperion.tagline_text, "#E8EEF6");
        assert_eq!(hyperion.plate_bg, "#0E0F14");
        assert_eq!(hyperion.tagline_bg, "#151924");
        assert_eq!(hyperion.ink, "#060608");
    }

    #[test]
    fn rects_boss_intro_card_has_solid_opaque_letterbox_zero_sidebars_and_staggered_flavor() {
        let make_view = |progress: f32| BossIntroCardView {
            boss_id: "synth_frost_warden".to_string(),
            title: "FROST WARDEN".to_string(),
            tagline: "SYNTHETIC DELAYED TAGLINE".to_string(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress,
            freeze_alpha: 1.0,
        };

        // 1. Mid-hold: top & bottom letterbox bars are 100% opaque solid matte black (alpha == 255)
        //    and there are ZERO stray full-height vertical sidebars on left/right edges.
        let hold = rects_boss_intro_card(1280, 720, &make_view(0.55));
        let top_bar = hold
            .iter()
            .find(|r| r.x0 == 0.0 && r.x1 == 1280.0 && r.y0 == 0.0 && r.y1 > 40.0 && r.y1 < 200.0)
            .expect("expected full-width top letterbox bar");
        let bot_bar = hold
            .iter()
            .find(|r| r.x0 == 0.0 && r.x1 == 1280.0 && r.y1 == 720.0 && r.y0 > 520.0 && r.y0 < 680.0)
            .expect("expected full-width bottom letterbox bar");
        assert_eq!(top_bar.srgb, [8, 8, 10, 255], "top letterbox bar must be 100% opaque matte black");
        assert_eq!(bot_bar.srgb, [8, 8, 10, 255], "bottom letterbox bar must be 100% opaque matte black");

        let has_vertical_sidebar = hold.iter().any(|r| {
            let full_h = r.y0 <= 1.0 && r.y1 >= 719.0;
            let narrow_edge = (r.x0 <= 1.0 && r.x1 <= 100.0) || (r.x0 >= 1180.0 && r.x1 >= 1279.0);
            full_h && narrow_edge
        });
        assert!(
            !has_vertical_sidebar,
            "boss intro card must emit zero vertical edge sidebars"
        );

        // 2. Staggered entrance: at progress 0.15 (after title in, before BOSS_INTRO_FLAVOR_START),
        //    title is visible while tagline strip has not entered yet, so mid-hold emits strictly more rects.
        let pre_flavor = rects_boss_intro_card(1280, 720, &make_view(0.15));
        assert!(pre_flavor.len() > 80, "title banner + opaque letterbox bars present at 0.15");
        assert!(
            hold.len() > pre_flavor.len() + 30,
            "delayed flavor tagline should add slab + glyph rects after BOSS_INTRO_FLAVOR_START"
        );
    }

    #[test]
    fn w7_4_critical_health_warning_triangle_and_thin_subtitle_stroke() {
        // 1. Critical health threshold (`<= 25%` HP while alive) boundary validation.
        assert!(is_critical_health_frac(10.0, 80.0));
        assert!(is_critical_health_frac(25.0, 100.0));
        assert!(!is_critical_health_frac(26.0, 100.0));
        assert!(!is_critical_health_frac(0.0, 100.0));
        assert!(!is_critical_health_frac(f32::NAN, 100.0));

        // 2. Fallback HUD overlay mirrors red warning triangle right of health bar ONLY when `<= 25%` HP.
        let vp = Mat4 {
            cols: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let mut hud_crit = HudSnapshot::default();
        hud_crit.health = Some(10.0);
        hud_crit.max_health = Some(80.0);
        let r_crit = rects_with_hud(1280, 720, None, Some(&hud_crit), &vp);
        assert_valid_overlay_bounds(&r_crit, 1280, 720);
        let tri_rects: Vec<&Rect> = r_crit
            .iter()
            .filter(|r| r.srgb == CRITICAL_HEALTH_TRIANGLE_FILL)
            .collect();
        assert!(
            tri_rects.len() >= 5,
            "critical 10/80 HP must emit red warning triangle rects, got {}",
            tri_rects.len()
        );
        let hp_bg = r_crit
            .iter()
            .find(|r| r.srgb == BAR_BG)
            .expect("health bar background");
        assert!(
            tri_rects.iter().all(|r| r.x0 > hp_bg.x1),
            "critical-health red warning triangle must sit to the right of the health bar"
        );
        // First-person HUD path with status bars also mirrors the red warning triangle.
        let r_crit_fp = rects_first_person(1280, 720, None, Some(&hud_crit), None, true, true, &vp);
        assert!(
            r_crit_fp
                .iter()
                .any(|r| r.srgb == CRITICAL_HEALTH_TRIANGLE_FILL),
            "first-person fallback HUD with status bars must mirror critical-health triangle"
        );

        let mut hud_ok = HudSnapshot::default();
        hud_ok.health = Some(60.0);
        hud_ok.max_health = Some(80.0);
        let r_ok = rects_with_hud(1280, 720, None, Some(&hud_ok), &vp);
        assert!(
            !r_ok.iter().any(|r| r.srgb == CRITICAL_HEALTH_TRIANGLE_FILL),
            "healthy 60/80 HP must not show critical-health warning triangle"
        );
    }
}

#[cfg(test)]
mod wf1_scope_driver_tests {
    use super::*;

    // Minimal synthetic AVM1 SWF builder (zero game payloads; AGENTS.md rule 9).
    const OP_END: u8 = 0x00;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_INIT_OBJECT: u8 = 0x43;
    const OP_GET_MEMBER: u8 = 0x4E;
    const OP_SET_MEMBER: u8 = 0x4F;
    const OP_PUSH: u8 = 0x96;
    const OP_DEFINE_FUNCTION: u8 = 0x9B;

    fn push_str(out: &mut Vec<u8>, s: &str) {
        out.push(OP_PUSH);
        let len = (1 + s.len() + 1) as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.push(0);
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    fn push_int(out: &mut Vec<u8>, n: i32) {
        out.push(OP_PUSH);
        out.extend_from_slice(&5u16.to_le_bytes());
        out.push(7);
        out.extend_from_slice(&n.to_le_bytes());
    }

    fn push_bool(out: &mut Vec<u8>, b: bool) {
        out.push(OP_PUSH);
        out.extend_from_slice(&2u16.to_le_bytes());
        out.push(5);
        out.push(u8::from(b));
    }

    fn init_child(out: &mut Vec<u8>, parent: &[&str], name: &str) {
        push_str(out, "_root");
        out.push(OP_GET_VAR);
        for seg in parent {
            push_str(out, seg);
            out.push(OP_GET_MEMBER);
        }
        push_str(out, name);
        push_int(out, 0);
        out.push(OP_INIT_OBJECT);
        out.push(OP_SET_MEMBER);
    }

    fn set_bool_prop(out: &mut Vec<u8>, parent: &[&str], prop: &str, val: bool) {
        push_str(out, "_root");
        out.push(OP_GET_VAR);
        for seg in parent {
            push_str(out, seg);
            out.push(OP_GET_MEMBER);
        }
        push_str(out, prop);
        push_bool(out, val);
        out.push(OP_SET_MEMBER);
    }

    fn define_recorder(
        out: &mut Vec<u8>,
        owner: &[&str],
        method: &str,
        params: &[&str],
        record_pairs: &[(&str, &str)],
    ) {
        let mut body = Vec::new();
        for &(root_key, param_name) in record_pairs {
            push_str(&mut body, "_root");
            body.push(OP_GET_VAR);
            push_str(&mut body, root_key);
            push_str(&mut body, param_name);
            body.push(OP_GET_VAR);
            body.push(OP_SET_MEMBER);
        }
        body.push(OP_END);

        let mut hdr = Vec::new();
        hdr.push(0); // anonymous function
        hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
        for p in params {
            hdr.extend_from_slice(p.as_bytes());
            hdr.push(0);
        }
        hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

        push_str(out, "_root");
        out.push(OP_GET_VAR);
        for seg in owner {
            push_str(out, seg);
            out.push(OP_GET_MEMBER);
        }
        push_str(out, method);
        out.push(OP_DEFINE_FUNCTION);
        out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
        out.extend_from_slice(&hdr);
        out.extend_from_slice(&body);
        out.push(OP_SET_MEMBER);
    }

    fn encode_swf_tag(code: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if body.len() < 0x3F {
            let word = (code << 6) | (body.len() as u16);
            out.extend_from_slice(&word.to_le_bytes());
        } else {
            let word = (code << 6) | 0x3F;
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        }
        out.extend_from_slice(body);
        out
    }

    /// Builds a synthetic AVM1 SWF exposing the `scope.*` clip hierarchy and recorder hooks
    /// mirroring `UI_Scopes.Scopes`, including an optional opaque `scope.backdrop` clip to verify
    /// that [`Bl2ScopeMovieDriver`] hides any backing plate.
    fn build_synthetic_scope_swf(include_backdrop: bool) -> Vec<u8> {
        let mut asm = Vec::new();
        init_child(&mut asm, &[], "scope");
        set_bool_prop(&mut asm, &["scope"], "_visible", true);
        init_child(&mut asm, &["scope"], "housing");
        init_child(&mut asm, &["scope", "housing"], "MyScopeHousingInstance");
        init_child(
            &mut asm,
            &["scope", "housing", "MyScopeHousingInstance"],
            "elemental",
        );
        init_child(&mut asm, &["scope"], "stock");
        init_child(&mut asm, &["scope", "stock"], "MyScopeStockInstance");
        init_child(&mut asm, &["scope", "stock", "MyScopeStockInstance"], "bit");
        init_child(&mut asm, &["scope"], "grip");
        init_child(&mut asm, &["scope", "grip"], "MyScopeGripInstance");
        init_child(&mut asm, &["scope", "grip", "MyScopeGripInstance"], "bit");
        init_child(&mut asm, &["scope"], "collateral");
        init_child(&mut asm, &["scope"], "crosshairs");
        init_child(&mut asm, &["scope", "crosshairs"], "outer");
        init_child(&mut asm, &["scope", "crosshairs", "outer"], "weapon");
        for dir in ["up", "down", "left", "right"] {
            init_child(&mut asm, &["scope", "crosshairs", "outer", "weapon"], dir);
            init_child(
                &mut asm,
                &["scope", "crosshairs", "outer", "weapon", dir],
                "bit",
            );
            define_recorder(
                &mut asm,
                &["scope", "crosshairs", "outer", "weapon", dir],
                "gotoAndStop",
                &["col"],
                &[("rec_reticle_color", "col")],
            );
            define_recorder(
                &mut asm,
                &["scope", "crosshairs", "outer", "weapon", dir, "bit"],
                "gotoAndStop",
                &["mfg"],
                &[("rec_crosshair_bit_mfg", "mfg")],
            );
        }
        init_child(&mut asm, &["scope"], "feedback");
        if include_backdrop {
            init_child(&mut asm, &["scope"], "backdrop");
            set_bool_prop(&mut asm, &["scope", "backdrop"], "_visible", true);
        }

        define_recorder(
            &mut asm,
            &["scope", "housing"],
            "attachMovie",
            &["id", "name", "depth"],
            &[("rec_housing_id", "id"), ("rec_housing_name", "name")],
        );
        define_recorder(
            &mut asm,
            &["scope", "housing", "MyScopeHousingInstance", "elemental"],
            "gotoAndStop",
            &["el"],
            &[("rec_elemental", "el")],
        );
        define_recorder(
            &mut asm,
            &["scope", "stock"],
            "attachMovie",
            &["id", "name", "depth"],
            &[("rec_stock_id", "id")],
        );
        define_recorder(
            &mut asm,
            &["scope", "stock", "MyScopeStockInstance"],
            "removeMovieClip",
            &[],
            &[],
        );
        define_recorder(
            &mut asm,
            &["scope", "stock", "MyScopeStockInstance", "bit"],
            "gotoAndStop",
            &["mfg"],
            &[("rec_stock_bit", "mfg")],
        );
        define_recorder(
            &mut asm,
            &["scope", "grip"],
            "attachMovie",
            &["id", "name", "depth"],
            &[("rec_grip_id", "id")],
        );
        define_recorder(
            &mut asm,
            &["scope", "grip", "MyScopeGripInstance", "bit"],
            "gotoAndStop",
            &["mfg"],
            &[("rec_grip_bit", "mfg")],
        );
        define_recorder(
            &mut asm,
            &["scope", "collateral"],
            "attachMovie",
            &["id", "name", "depth"],
            &[("rec_collateral_id", "id")],
        );
        define_recorder(
            &mut asm,
            &["scope", "crosshairs", "outer"],
            "attachMovie",
            &["id", "name", "depth"],
            &[("rec_crosshairs_id", "id")],
        );
        define_recorder(
            &mut asm,
            &["scope", "crosshairs", "outer", "weapon"],
            "gotoAndStop",
            &["f"],
            &[("rec_spread_frame", "f")],
        );
        define_recorder(
            &mut asm,
            &["scope", "feedback"],
            "gotoAndStop",
            &["mfg"],
            &[("rec_feedback_mfg", "mfg")],
        );
        asm.push(OP_END);

        let mut tags = Vec::new();
        // Frame 1: label "in" + DoAction init + ShowFrame
        tags.extend_from_slice(&encode_swf_tag(43, b"in\0"));
        tags.extend_from_slice(&encode_swf_tag(12, &asm));
        tags.extend_from_slice(&encode_swf_tag(1, &[]));
        // Frames 2..=4: ShowFrame
        for _ in 0..3 {
            tags.extend_from_slice(&encode_swf_tag(1, &[]));
        }
        // Frame 5: label "off" + ShowFrame
        tags.extend_from_slice(&encode_swf_tag(43, b"off\0"));
        tags.extend_from_slice(&encode_swf_tag(1, &[]));
        tags.extend_from_slice(&encode_swf_tag(0, &[]));

        let mut body = Vec::new();
        body.push(0x00); // empty RECT
        body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24 fps
        body.extend_from_slice(&5u16.to_le_bytes()); // 5 frames
        body.extend_from_slice(&tags);

        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(9);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn scope_linkage_resolution_covers_all_styles_manufacturers_and_families() {
        let styles = [
            ScopeReticleStyle::StandardCrosshair,
            ScopeReticleStyle::MaliwanElemental,
            ScopeReticleStyle::HyperionTech,
            ScopeReticleStyle::JakobsClassic,
            ScopeReticleStyle::DahlTactical,
            ScopeReticleStyle::VladofSniper,
            ScopeReticleStyle::TorgueHeavy,
        ];
        let families = [
            WeaponFamily::AssaultRifle,
            WeaponFamily::Pistol,
            WeaponFamily::Shotgun,
            WeaponFamily::Smg,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];
        for style in styles {
            for family in families {
                let set = resolve_scope_linkages(style, None, family);
                assert!(
                    scope_export_pair_exists(set.manufacturer_linkage, set.weapon_type_linkage),
                    "resolved pair ({}, {}) for ({style:?}, {family:?}) must exist in UI_Scopes.Scopes",
                    set.manufacturer_linkage,
                    set.weapon_type_linkage
                );
                assert_eq!(
                    set.housing,
                    format!("housing{}{}", set.manufacturer_linkage, set.weapon_type_linkage)
                );
                assert_eq!(
                    set.grip,
                    format!("grip{}{}", set.manufacturer_linkage, set.weapon_type_linkage)
                );
                assert_eq!(set.collateral, format!("collateral{}", set.manufacturer_linkage));
                assert_eq!(
                    set.crosshairs,
                    format!("crosshairs{}{}", set.manufacturer_linkage, set.weapon_type_linkage)
                );
                if set.weapon_type_linkage == "Pistol" {
                    assert!(set.stock.is_none(), "Pistols must not attach a stock clip");
                } else {
                    assert_eq!(
                        set.stock.as_deref(),
                        Some(
                            format!(
                                "stock{}{}",
                                set.manufacturer_linkage, set.weapon_type_linkage
                            )
                            .as_str()
                        )
                    );
                }
            }
        }

        // Explicit manufacturer name overrides style and handles BL2 `s_and_s` & `Tedior` aliases.
        let s_and_s = resolve_scope_linkages(
            ScopeReticleStyle::StandardCrosshair,
            Some("s_and_s"),
            WeaponFamily::AssaultRifle,
        );
        assert_eq!(s_and_s.manufacturer_linkage, "Bandit");
        assert_eq!(s_and_s.housing, "housingBanditAR");
        assert_eq!(s_and_s.stock.as_deref(), Some("stockBanditAR"));

        let tedior = resolve_scope_linkages(
            ScopeReticleStyle::StandardCrosshair,
            Some("SMG_Sight_Tedior"),
            WeaponFamily::Smg,
        );
        assert_eq!(tedior.manufacturer_linkage, "Tediore");
        assert_eq!(tedior.housing, "housingTedioreSMG");

        // Unsupported combo (Torgue Sniper) keeps Torgue manufacturer and falls back to valid Torgue scope.
        let torgue_sniper = resolve_scope_linkages(
            ScopeReticleStyle::TorgueHeavy,
            Some("Torgue"),
            WeaponFamily::SniperRifle,
        );
        assert_eq!(torgue_sniper.manufacturer_linkage, "Torgue");
        assert!(scope_export_pair_exists("Torgue", torgue_sniper.weapon_type_linkage));
        assert_eq!(torgue_sniper.housing, "housingTorgueAR");

        // Pistol never attaches stock.
        let hyp_pistol = resolve_scope_linkages(
            ScopeReticleStyle::HyperionTech,
            Some("Hyperion"),
            WeaponFamily::Pistol,
        );
        assert_eq!(hyp_pistol.housing, "housingHyperionPistol");
        assert!(hyp_pistol.stock.is_none());
    }

    #[test]
    fn scope_element_kind_labels_and_rgb_inference_are_safe() {
        assert_eq!(ScopeElementKind::None.flash_label(), "none");
        assert_eq!(ScopeElementKind::Fire.flash_label(), "fire");
        assert_eq!(ScopeElementKind::Shock.flash_label(), "shock");
        assert_eq!(ScopeElementKind::Corrosive.flash_label(), "corrosive");
        assert_eq!(ScopeElementKind::Slag.flash_label(), "slag");
        assert_eq!(ScopeElementKind::Explosive.flash_label(), "explosive");

        assert_eq!(ScopeElementKind::from_rgb(None), ScopeElementKind::None);
        assert_eq!(
            ScopeElementKind::from_rgb(Some([f32::NAN, 0.5, 0.5])),
            ScopeElementKind::None
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.0, 0.0, 0.0])),
            ScopeElementKind::None
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.95, 0.2, 0.05])),
            ScopeElementKind::Fire
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.1, 0.4, 0.98])),
            ScopeElementKind::Shock
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.08, 0.92, 0.1])),
            ScopeElementKind::Corrosive
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.75, 0.15, 0.95])),
            ScopeElementKind::Slag
        );
        assert_eq!(
            ScopeElementKind::from_rgb(Some([0.98, 0.80, 0.12])),
            ScopeElementKind::Explosive
        );
    }

    #[test]
    fn analyze_scope_rgba_aperture_measures_transparent_center_and_opaque_housing() {
        // Zero / short buffers return default safely.
        assert_eq!(analyze_scope_rgba_aperture(&[], 0, 0), ScopeApertureStats::default());
        assert_eq!(
            analyze_scope_rgba_aperture(&[0u8; 8], 10, 10),
            ScopeApertureStats::default()
        );

        // Synthetic 100x100 frame: transparent center aperture (r <= 35), opaque dark housing outside.
        let (w, h) = (100u32, 100u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32) + 0.5 - 50.0;
                let dy = (y as f32) + 0.5 - 50.0;
                if dx * dx + dy * dy > 35.0 * 35.0 {
                    let idx = ((y * w + x) * 4) as usize;
                    rgba[idx..idx + 4].copy_from_slice(&[12, 14, 18, 255]);
                }
            }
        }
        let stats = analyze_scope_rgba_aperture(&rgba, w, h);
        assert_eq!(stats.total_pixels, 10_000);
        assert!(stats.reticle_pixels > 5_000);
        assert!(stats.center_total_pixels > 1_000);
        assert_eq!(stats.center_transparent_pixels, stats.center_total_pixels);
        assert_eq!(stats.center_opaque_pixels, 0);
        assert!((stats.center_transparent_ratio() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn bl2_scope_movie_driver_boots_syncs_strips_backdrop_diff_skips_and_reopens_headlessly() {
        let swf = build_synthetic_scope_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(SCOPE_VIRTUAL_PATH, swf))
            .expect("load synthetic scope SWF");

        let mut driver = Bl2ScopeMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("boot synthetic scope SWF");
        assert!(driver.is_booted());
        assert!(report.has_scope);
        assert!(report.has_housing);
        assert!(report.has_stock);
        assert!(report.has_grip);
        assert!(report.has_collateral);
        assert!(report.has_crosshairs);
        assert!(report.has_crosshairs_outer);
        assert!(report.has_feedback);

        // Any opaque backing plate (`scope.backdrop`) must be hidden during boot.
        assert_eq!(
            player.get_variable(handle, "scope.backdrop._visible").unwrap(),
            AsValue::Bool(false)
        );
        // Starts closed on boot.
        assert_eq!(
            player.get_variable(handle, "scope._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Open Hyperion Shock Sniper scope.
        let mut cfg = ScopeMovieConfig {
            visible: true,
            style: ScopeReticleStyle::HyperionTech,
            manufacturer: Some("Hyperion".to_string()),
            weapon_family: WeaponFamily::SniperRifle,
            element: ScopeElementKind::Shock,
            spread_frame: 12,
            reticle_color: "green",
            alpha: 1.0,
        };
        assert!(driver.sync_state(&mut player, &cfg).unwrap());
        assert_eq!(
            player.get_variable(handle, "scope._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "scope._alpha").unwrap(),
            AsValue::Number(100.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_housing_id").unwrap(),
            AsValue::String("housingHyperionSniper".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_stock_id").unwrap(),
            AsValue::String("stockHyperionSniper".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_grip_id").unwrap(),
            AsValue::String("gripHyperionSniper".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_collateral_id").unwrap(),
            AsValue::String("collateralHyperion".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_crosshairs_id").unwrap(),
            AsValue::String("crosshairsHyperionSniper".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_feedback_mfg").unwrap(),
            AsValue::String("Hyperion".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_elemental").unwrap(),
            AsValue::String("shock".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_spread_frame").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_reticle_color").unwrap(),
            AsValue::String("green".to_string())
        );
        assert_eq!(
            driver.active_linkages().map(|l| l.housing.as_str()),
            Some("housingHyperionSniper")
        );

        // Settle and verify 0 AVM1 calls on idle ticks.
        for _ in 0..usize::from(SCOPE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &cfg).unwrap());
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(!driver.sync_state(&mut player, &cfg).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled scope driver must issue 0 AVM1 calls"
        );

        // Close scope -> hidden & active_linkages cleared.
        cfg.visible = false;
        assert!(driver.sync_state(&mut player, &cfg).unwrap());
        assert_eq!(
            player.get_variable(handle, "scope._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert!(driver.active_linkages().is_none());

        // Reopen via procedural `ScopeOverlayState` adapter on Maliwan Pistol.
        let overlay_st = ScopeOverlayState {
            alpha: 0.85,
            zoom_magnification: 3.4,
            style: ScopeReticleStyle::MaliwanElemental,
            element_rgb: Some([0.08, 0.92, 0.1]),
            ammo_ratio: 0.75,
        };
        assert!(driver
            .sync_overlay_state(&mut player, &overlay_st, WeaponFamily::Pistol, Some("Maliwan"))
            .unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_housing_id").unwrap(),
            AsValue::String("housingMaliwanPistol".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_elemental").unwrap(),
            AsValue::String("corrosive".to_string())
        );
        assert!(driver.active_linkages().unwrap().stock.is_none());
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Startup.upk and renders UI_Scopes.Scopes via wgpu Ruffle"]
    fn real_install_bl2_scope_movie_driver_renders_reticle_with_transparent_center_aperture() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let game_root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");

        let bundle = ow_assets::swf_movie::prepare_scope_swf_bundle(&game_root)
            .expect("prepare_scope_swf_bundle must succeed on real install");

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            },
        ))
        .or_else(|_| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
                ..Default::default()
            }))
        })
        .expect("wgpu adapter required for scope render test");
        let (device, queue) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("WF1 UI_Scopes.Scopes verification"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            },
        ))
        .expect("wgpu device");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (SCOPE_STAGE_WIDTH, SCOPE_STAGE_HEIGHT);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu");

        let mut driver = Bl2ScopeMovieDriver::load_bundle(&mut player, &bundle)
            .expect("Bl2ScopeMovieDriver::load_bundle");
        let report = driver.boot_report();
        assert!(report.has_scope, "real UI_Scopes.Scopes must have scope clip");
        assert!(report.has_housing, "real UI_Scopes.Scopes must have scope.housing");
        assert!(report.has_stock, "real UI_Scopes.Scopes must have scope.stock");
        assert!(report.has_grip, "real UI_Scopes.Scopes must have scope.grip");
        assert!(report.has_collateral, "real UI_Scopes.Scopes must have scope.collateral");
        assert!(report.has_crosshairs_outer, "real UI_Scopes.Scopes must have scope.crosshairs.outer");
        assert!(report.has_feedback, "real UI_Scopes.Scopes must have scope.feedback");

        // Test representative BL2 scopes across multiple manufacturers & weapon families.
        let cases = [
            (
                "Hyperion Sniper (Shock)",
                ScopeMovieConfig {
                    visible: true,
                    style: ScopeReticleStyle::HyperionTech,
                    manufacturer: Some("Hyperion".to_string()),
                    weapon_family: WeaponFamily::SniperRifle,
                    element: ScopeElementKind::Shock,
                    spread_frame: 1,
                    reticle_color: "white",
                    alpha: 1.0,
                },
            ),
            (
                "Maliwan Sniper (Corrosive)",
                ScopeMovieConfig {
                    visible: true,
                    style: ScopeReticleStyle::MaliwanElemental,
                    manufacturer: Some("Maliwan".to_string()),
                    weapon_family: WeaponFamily::SniperRifle,
                    element: ScopeElementKind::Corrosive,
                    spread_frame: 1,
                    reticle_color: "white",
                    alpha: 1.0,
                },
            ),
            (
                "Jakobs Sniper (None)",
                ScopeMovieConfig {
                    visible: true,
                    style: ScopeReticleStyle::JakobsClassic,
                    manufacturer: Some("Jakobs".to_string()),
                    weapon_family: WeaponFamily::SniperRifle,
                    element: ScopeElementKind::None,
                    spread_frame: 1,
                    reticle_color: "white",
                    alpha: 1.0,
                },
            ),
            (
                "Dahl AR (Fire)",
                ScopeMovieConfig {
                    visible: true,
                    style: ScopeReticleStyle::DahlTactical,
                    manufacturer: Some("Dahl".to_string()),
                    weapon_family: WeaponFamily::AssaultRifle,
                    element: ScopeElementKind::Fire,
                    spread_frame: 1,
                    reticle_color: "white",
                    alpha: 1.0,
                },
            ),
            (
                "Vladof Sniper (Slag)",
                ScopeMovieConfig {
                    visible: true,
                    style: ScopeReticleStyle::VladofSniper,
                    manufacturer: Some("Vladof".to_string()),
                    weapon_family: WeaponFamily::SniperRifle,
                    element: ScopeElementKind::Slag,
                    spread_frame: 1,
                    reticle_color: "white",
                    alpha: 1.0,
                },
            ),
        ];

        for (label, cfg) in &cases {
            driver.sync_state(&mut player, cfg).expect("sync scope state");
            for _ in 0..2 {
                let _ = player.advance(driver.movie(), 1.0 / 24.0).expect("advance");
            }
            let (rw, rh, rgba) = driver
                .render_rgba(&mut player, &device, &queue)
                .expect("render_rgba");
            assert_eq!((rw, rh), (w, h));
            let stats = analyze_scope_rgba_aperture(&rgba, rw, rh);
            let center_pct_bp =
                (stats.center_transparent_pixels * 10_000) / stats.center_total_pixels.max(1);
            let center_st_bp =
                (stats.center_see_through_pixels * 10_000) / stats.center_total_pixels.max(1);
            let center_op_bp =
                (stats.center_opaque_pixels * 10_000) / stats.center_total_pixels.max(1);
            println!(
                "WF1 SCOPE [{label}]: total={} reticle={} opaque={} center_a0={}/{} ({}.{:02}%) center_see_through={}.{:02}% center_opaque={} ({}.{:02}%)",
                stats.total_pixels,
                stats.reticle_pixels,
                stats.opaque_pixels,
                stats.center_transparent_pixels,
                stats.center_total_pixels,
                center_pct_bp / 100,
                center_pct_bp % 100,
                center_st_bp / 100,
                center_st_bp % 100,
                stats.center_opaque_pixels,
                center_op_bp / 100,
                center_op_bp % 100,
            );
            assert!(
                stats.reticle_pixels > 50_000,
                "scope [{label}] must render visible scope housing & reticle pixels, got {}",
                stats.reticle_pixels
            );
            // Center viewport aperture must expose fully-transparent (`alpha == 0`) glass pixels,
            // stay overwhelmingly see-through (`alpha <= 64` >= 85%, allowing BL2's subtle tinted
            // glass vignette on Jakobs/Hyperion), and never have an opaque backing plate (`< 5%`).
            assert!(
                stats.center_transparent_pixels > 0,
                "scope [{label}] must have transparent (alpha == 0) center aperture pixels, got 0"
            );
            assert!(
                stats.center_see_through_ratio() >= 0.85,
                "scope [{label}] center aperture must stay >= 85% see-through over live 3D world, got {}.{:02}%",
                center_st_bp / 100,
                center_st_bp % 100
            );
            assert!(
                (stats.center_opaque_pixels as f32 / stats.center_total_pixels.max(1) as f32) < 0.05,
                "scope [{label}] center aperture must not be blocked by an opaque backing plate (opaque={}.{:02}%)",
                center_op_bp / 100,
                center_op_bp % 100
            );
        }

        // Closing the scope (`visible = false` -> `"off"`) must leave the entire frame 100% transparent.
        driver
            .sync_state(&mut player, &ScopeMovieConfig::default())
            .expect("close scope");
        let _ = player.advance(driver.movie(), 1.0 / 24.0).expect("advance");
        let (cw, ch, closed_rgba) = driver
            .render_rgba(&mut player, &device, &queue)
            .expect("render closed scope");
        let closed_stats = analyze_scope_rgba_aperture(&closed_rgba, cw, ch);
        println!(
            "WF1 SCOPE [Closed]: total={} transparent={} reticle={}",
            closed_stats.total_pixels, closed_stats.transparent_pixels, closed_stats.reticle_pixels
        );
        assert_eq!(
            closed_stats.reticle_pixels, 0,
            "closed scope must leave 0 visible pixels over 3D world"
        );
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu validation errors: {:?}",
            errors.lock().unwrap()
        );
    }

    #[test]
    fn wa3_overlay_renderer_direct_push_matches_rects_helpers_without_clobbering_prefix() {
        let wp = WorldWaypointOverlayView {
            screen_x: 640.0,
            screen_y: 360.0,
            distance_m: 42.0,
            on_screen: true,
            label: Some("Synth Objective".to_string()),
            is_optional: false,
        };
        let mm = MinimapOverlayState {
            visible: true,
            player_pos: [0.0, 0.0, 0.0],
            player_yaw_rad: 0.25,
            radar_range_uu: 3000.0,
            area_label: String::new(),
            blips: vec![MinimapBlip {
                world_pos: [1200.0, 400.0, 0.0],
                kind: MinimapBlipKind::MissionObjective,
                host_label: None,
            }],
        };
        let hm = HitmarkerOverlayState {
            alpha: 0.8,
            is_crit: true,
            is_kill: false,
            element_rgb: None,
        };
        let prefix = Rect::new(1.0, 2.0, 10.0, 12.0, [255, 255, 255, 255]);

        let mut list = OverlayRenderer::with_capacity(512);
        list.push_rect(prefix);
        list.push_world_waypoint_diamond([1280.0, 720.0], &wp);
        list.push_minimap((1280, 720), &mm);
        list.push_hitmarker((1280, 720), &hm);

        let mut expected = vec![prefix];
        expected.extend(rects_world_waypoint_diamond([1280.0, 720.0], &wp));
        expected.extend(rects_minimap(1280, 720, &mm));
        expected.extend(rects_hitmarker(1280, 720, &hm));

        assert_eq!(list.rects(), expected.as_slice());

        // `fit_text` borrows zero-alloc when fitting and truncates with `...` when overflowing.
        assert!(matches!(fit_text("Synth Short", 24), Cow::Borrowed("Synth Short")));
        assert_eq!(fit_text("Synth Overflowing Label Text", 10).as_ref(), "Synth O...");
    }

    #[test]
    fn wave9_elemental_screen_fx_keepout_bounds_motion_and_inactive_zero_rects() {
        // Inactive state emits exact 0 rects.
        assert!(rects_elemental_screen_fx(1280, 720, &ElementalScreenFxState::inactive()).is_empty());

        // Degenerate tiny / zero viewports emit 0 rects safely without panic.
        let full = ElementalScreenFxState::inactive()
            .with_element(ScreenFeedbackElement::Fire, 1.0, 1.0)
            .with_element(ScreenFeedbackElement::Shock, 1.0, 1.0)
            .with_element(ScreenFeedbackElement::Corrosive, 1.0, 1.0)
            .with_element(ScreenFeedbackElement::Slag, 1.0, 1.0)
            .with_phaselock(1.0, 0.8, 0.25)
            .with_time_sec(0.42);
        for (w, h) in [(0, 0), (0, 720), (1280, 0), (1, 1), (4, 4)] {
            assert!(rects_elemental_screen_fx(w, h, &full).is_empty());
        }

        // Combined all-4-elements + Phaselock stays strictly bounded and clears middle 55% x 55%.
        for (w, h) in [(1280, 720), (3840, 2160)] {
            let rs = rects_elemental_screen_fx(w, h, &full);
            assert!(!rs.is_empty());
            assert!(rs.len() <= MAX_ELEMENTAL_SCREEN_FX_RECTS);
            for r in &rs {
                assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
                assert!(r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w as f32 && r.y1 <= h as f32);
                assert!(r.x1 > r.x0 && r.y1 > r.y0);
                assert!(!rect_overlaps_center_keepout(r, w, h));
            }
        }

        // OverlayRenderer::push_elemental_screen_fx matches rects_elemental_screen_fx without clobbering prefix.
        let prefix = Rect::new(2.0, 2.0, 6.0, 6.0, [255, 255, 255, 255]);
        let mut renderer = OverlayRenderer::with_capacity(512);
        renderer.push_rect(prefix);
        renderer.push_elemental_screen_fx((1280, 720), &full);
        let mut expected = vec![prefix];
        expected.extend(rects_elemental_screen_fx(1280, 720, &full));
        assert_eq!(renderer.rects(), expected.as_slice());
    }
}
