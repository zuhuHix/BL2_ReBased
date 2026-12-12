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

use ow_core::num::pow_f64;

use crate::down::DownPhase;
use crate::frame::Mat4;
use crate::inventory::{
    BACKPACK_VISIBLE_ROWS, CompareArrow, GearSlotKind, InventoryItemCardView, InventoryOverlayView,
    InventoryPanelFocus, ItemMark,
};
use crate::sim::{HudSnapshot, LoadoutHudView, ShotView};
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

const SUBTITLE_BG: [u8; 4] = [10, 14, 20, 208];
const SUBTITLE_BORDER: [u8; 4] = [68, 204, 238, 220];
const SUBTITLE_SPEAKER: [u8; 4] = [250, 204, 52, 255];
const SUBTITLE_TEXT: [u8; 4] = [244, 246, 250, 255];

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
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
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
    let fitted_label: String = if label.chars().count() > max_label_chars {
        if max_label_chars >= 4 {
            let mut s: String = label.chars().take(max_label_chars - 3).collect();
            s.push_str("...");
            s
        } else {
            label.chars().take(max_label_chars).collect()
        }
    } else {
        label.to_string()
    };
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
    let x0 = (cx - banner_w * 0.5).max(8.0);
    let x1 = (cx + banner_w * 0.5).min(w - 8.0);
    let y0 = (cy - banner_h * 0.5).max(8.0);
    let y1 = (cy + banner_h * 0.5).min(h - 8.0);

    let mut out = Vec::with_capacity(64);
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
    out
}

fn fit_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars >= 4 {
        let mut s: String = text.chars().take(max_chars - 3).collect();
        s.push_str("...");
        s
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn clamp_rects_to_viewport(rects: &mut Vec<OverlayRect>, width: u32, height: u32) {
    let (w, h) = (width as f32, height as f32);
    rects.retain_mut(|r| {
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            return false;
        }
        r.x0 = r.x0.clamp(0.0, w);
        r.x1 = r.x1.clamp(0.0, w);
        r.y0 = r.y0.clamp(0.0, h);
        r.y1 = r.y1.clamp(0.0, h);
        r.x1 > r.x0 && r.y1 > r.y0
    });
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
        }
    }
}

/// Projects world-space floating combat damage numbers and critical hit popups into screen rectangles
/// (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host stand-in dimensions, rise curve, fade curve, and critical banner styling).
///
/// Skips non-finite inputs, behind-camera or off-screen points, and events outside `0.0..=1.2` seconds;
/// caps rendered events at 64.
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
        if rendered >= MAX_FLOATING_DAMAGE_EVENTS {
            break;
        }
        if !ev.amount.is_finite()
            || !ev.age_sec.is_finite()
            || ev.age_sec < 0.0
            || ev.age_sec > FLOATING_DAMAGE_LIFETIME_SEC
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

        // Smooth ease-out upward float in screen pixels over 0.0..=1.2 s (UNVERIFIED host stand-in).
        let t = (ev.age_sec / FLOATING_DAMAGE_LIFETIME_SEC).clamp(0.0, 1.0);
        let rise = rise_max * (t * (2.0 - t));

        let num_scale = if ev.is_critical {
            3.0 * vp_scale
        } else if ev.is_dot {
            1.5 * vp_scale
        } else {
            2.2 * vp_scale
        };
        let digits = (ev.amount.round().max(1.0) as u64).to_string();
        let digits_w = text_width_5x7(&digits, num_scale);
        let digits_h = 7.0 * num_scale;
        let dx = px - digits_w * 0.5;
        let dy = py - rise - digits_h * 0.5;
        let text_col = [ev.color_srgb[0], ev.color_srgb[1], ev.color_srgb[2], alpha];

        if ev.is_critical {
            let crit_text = "CRITICAL";
            let crit_scale = 1.6 * vp_scale;
            let crit_w = text_width_5x7(crit_text, crit_scale);
            let crit_h = 7.0 * crit_scale;
            let pad_x = 5.0 * vp_scale;
            let pad_y = 2.5 * vp_scale;
            let gap = 4.0 * vp_scale;
            let bx0 = px - (crit_w * 0.5 + pad_x);
            let bx1 = px + (crit_w * 0.5 + pad_x);
            let by1 = dy - gap;
            let by0 = by1 - (crit_h + pad_y * 2.0);

            let banner_fill = [
                CRIT_BANNER_FILL_RGB[0],
                CRIT_BANNER_FILL_RGB[1],
                CRIT_BANNER_FILL_RGB[2],
                scale_alpha(228, fade),
            ];
            let banner_gold = [
                CRIT_BANNER_GOLD_RGB[0],
                CRIT_BANNER_GOLD_RGB[1],
                CRIT_BANNER_GOLD_RGB[2],
                scale_alpha(255, fade),
            ];
            out.push(Rect::new(bx0, by0, bx1, by1, banner_fill));
            push_frame_outline(&mut out, bx0, by0, bx1, by1, 1.5, banner_gold);
            push_shadowed_bitmap_text(&mut out, px - crit_w * 0.5, by0 + pad_y, crit_scale, crit_text, banner_gold);
        }

        push_shadowed_bitmap_text(&mut out, dx, dy, num_scale, &digits, text_col);
        rendered += 1;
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

/// Builds a translucent bottom-center Borderlands-style speaker + subtitle banner positioned above the
/// bottom XP bar (lane WB1-FLOATING-DAMAGE-ENEMY-BARS-AND-SUBTITLES; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host UI stand-in layout, dimensions, colors, and fade).
///
/// Wraps `subtitle.line` cleanly across up to 2 lines and returns an empty `Vec` when `line.trim().is_empty()`,
/// `remaining_sec <= 0.0` (or non-finite), or either viewport dimension is `0`.
pub fn rects_dialog_subtitle(width: u32, height: u32, subtitle: &DialogSubtitleView) -> Vec<Rect> {
    let line_trimmed = subtitle.line.trim();
    if width == 0
        || height == 0
        || line_trimmed.is_empty()
        || !subtitle.remaining_sec.is_finite()
        || subtitle.remaining_sec <= 0.0
    {
        return Vec::new();
    }
    let (w, h) = (width as f32, height as f32);
    let scale: f32 = if width >= 960 {
        1.6
    } else if width >= 480 {
        1.25
    } else {
        1.0
    };
    let speaker_scale = (scale * 0.9).max(1.0);
    let char_adv = 6.0 * scale;
    let speaker_char_adv = 6.0 * speaker_scale;
    let line_h = 7.0 * scale;
    let speaker_h = 7.0 * speaker_scale;
    let line_gap = (5.0 * (scale / 1.6)).max(3.0);
    let pad_x = (16.0 * (scale / 1.6)).max(6.0);
    let pad_y = (8.0 * (scale / 1.6)).max(4.0);

    let side_margin = (w * 0.04).clamp(4.0, 24.0).min(w * 0.25);
    let max_panel_w = (w - side_margin * 2.0).min(860.0).min(w * 0.78).max(1.0);
    let inner_max_w = (max_panel_w - pad_x * 2.0).max(char_adv);
    let max_chars = ((inner_max_w + scale) / char_adv).floor().max(1.0) as usize;

    let mut wrapped = wrap_lines(line_trimmed, max_chars, 2);
    if wrapped.is_empty() {
        return Vec::new();
    }
    // Append ellipsis on line 2 if additional words were dropped past the 2-line limit.
    let rendered_words: usize = wrapped.iter().map(|l| l.split_whitespace().count()).sum();
    let total_words = line_trimmed.split_whitespace().count();
    if total_words > rendered_words
        && let Some(last) = wrapped.last_mut()
        && max_chars >= 4
    {
        if last.chars().count() + 3 <= max_chars {
            last.push_str("...");
        } else {
            let trimmed_tail: String = last.chars().take(max_chars - 3).collect();
            *last = format!("{trimmed_tail}...");
        }
    }

    let speaker_trimmed = subtitle.speaker.trim();
    let speaker_fitted = if speaker_trimmed.is_empty() {
        None
    } else {
        let max_sp_chars = ((inner_max_w + speaker_scale) / speaker_char_adv).floor().max(1.0) as usize;
        Some(fit_text(&format!("{speaker_trimmed}:"), max_sp_chars))
    };

    let mut content_w: f32 = 0.0;
    if let Some(sp) = speaker_fitted.as_deref() {
        content_w = content_w.max(text_width_5x7(sp, speaker_scale));
    }
    for line in &wrapped {
        content_w = content_w.max(text_width_5x7(line, scale));
    }

    let min_panel_w = (w * 0.24).min(max_panel_w);
    let banner_w = (content_w + pad_x * 2.0).clamp(min_panel_w, max_panel_w);
    let speaker_block_h = if speaker_fitted.is_some() {
        speaker_h + line_gap
    } else {
        0.0
    };
    let lines_block_h = (wrapped.len() as f32) * line_h + ((wrapped.len().saturating_sub(1)) as f32) * line_gap;
    let banner_h = (pad_y * 2.0 + speaker_block_h + lines_block_h).min(h);

    // Keep ~11% bottom clearance so the strip sits cleanly above the bottom XP bar (UNVERIFIED host stand-in).
    let bottom_clearance = (h * 0.11).clamp(16.0, 96.0).min((h - banner_h).max(0.0));
    let y1 = (h - bottom_clearance).clamp(banner_h.min(h), h);
    let y0 = (y1 - banner_h).max(0.0);
    let x0 = ((w - banner_w) * 0.5).max(0.0);
    let x1 = (x0 + banner_w).min(w);

    let fade = if subtitle.remaining_sec < 0.25 {
        (subtitle.remaining_sec / 0.25).clamp(0.15, 1.0)
    } else {
        1.0
    };
    let bg_col = [SUBTITLE_BG[0], SUBTITLE_BG[1], SUBTITLE_BG[2], scale_alpha(SUBTITLE_BG[3], fade)];
    let border_col = [
        SUBTITLE_BORDER[0],
        SUBTITLE_BORDER[1],
        SUBTITLE_BORDER[2],
        scale_alpha(SUBTITLE_BORDER[3], fade),
    ];
    let speaker_col = [
        SUBTITLE_SPEAKER[0],
        SUBTITLE_SPEAKER[1],
        SUBTITLE_SPEAKER[2],
        scale_alpha(SUBTITLE_SPEAKER[3], fade),
    ];
    let text_col = [
        SUBTITLE_TEXT[0],
        SUBTITLE_TEXT[1],
        SUBTITLE_TEXT[2],
        scale_alpha(SUBTITLE_TEXT[3], fade),
    ];

    let mut out = Vec::with_capacity(96);
    out.push(Rect::new(x0, y0, x1, y1, bg_col));
    out.push(Rect::new(x0, y0, x1, y0 + 1.5, border_col));
    out.push(Rect::new(x0, y1 - 1.5, x1, y1, border_col));
    out.push(Rect::new(x0, y0, x0 + 3.0, y1, speaker_col));

    let mut cy = y0 + pad_y;
    if let Some(sp) = speaker_fitted.as_deref() {
        let sp_w = text_width_5x7(sp, speaker_scale);
        let sp_x = x0 + ((x1 - x0) - sp_w) * 0.5;
        push_bitmap_text(&mut out, sp_x, cy, speaker_scale, sp, speaker_col);
        cy += speaker_h + line_gap;
    }
    for line in &wrapped {
        let lw = text_width_5x7(line, scale);
        let lx = x0 + ((x1 - x0) - lw) * 0.5;
        push_bitmap_text(&mut out, lx, cy, scale, line, text_col);
        cy += line_h + line_gap;
    }

    clamp_rects_to_viewport(&mut out, width, height);
    out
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
    let mut lines = Vec::new();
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
                current = fit_text(word, max_chars);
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
/// - Omits the legacy grey placeholder gun rectangle and 2D flash box whenever `has_3d_viewmodel` is true.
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
    if width == 0 || height == 0 {
        return Vec::new();
    }
    if !has_3d_viewmodel && loadout_hud.is_none() {
        return if include_status_bars {
            rects_with_hud(width, height, shot, hud, view_proj)
        } else {
            rects(width, height, shot, view_proj)
        };
    }

    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut out = vec![
        // Subtle crisp center crosshair (4 ticks).
        Rect::new(cx - 8.0, cy - 1.0, cx - 3.0, cy + 1.0, WHITE),
        Rect::new(cx + 3.0, cy - 1.0, cx + 8.0, cy + 1.0, WHITE),
        Rect::new(cx - 1.0, cy - 8.0, cx + 1.0, cy - 3.0, WHITE),
        Rect::new(cx - 1.0, cy + 3.0, cx + 1.0, cy + 8.0, WHITE),
    ];

    if !has_3d_viewmodel {
        out.push(Rect::new(0.62 * w, 0.80 * h, 0.82 * w, h, BODY));
        out.push(Rect::new(0.58 * w, 0.76 * h, 0.66 * w, 0.82 * h, BARREL));
        if shot.is_some_and(|s| s.this_frame) {
            out.push(Rect::new(0.555 * w, 0.725 * h, 0.595 * w, 0.775 * h, FLASH));
        }
    }

    if include_status_bars
        && let Some(hud) = hud
    {
        let bar_w = (w * 0.18).clamp(80.0, 240.0);
        let x0 = (w * 0.03).clamp(12.0, 48.0);
        let mut y = h - (h * 0.05).clamp(20.0, 48.0);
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
            lh.slot_index + 1,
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
        let px1 = w - margin;
        let px0 = (px1 - panel_w).max(margin);
        let py1 = h - margin;
        let py0 = (py1 - panel_h).max(margin);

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
        push_bitmap_text(&mut out, tx, ty1, scale, &line1, HUD_TEXT_MAIN);
        push_bitmap_text(&mut out, tx, ty2, scale, &line2_ammo, HUD_TEXT_SUB);
        let pl_x = tx + (line2_ammo.chars().count() as f32) * 6.0 * scale;
        let pl_color = if lh.phaselock_label.contains("ACTIVE") {
            HUD_PHASELOCK_ACTIVE
        } else if lh.phaselock_label.contains("CD") {
            HUD_PHASELOCK_CD
        } else {
            HUD_PHASELOCK_READY
        };
        push_bitmap_text(&mut out, pl_x, ty2, scale, &line2_pl, pl_color);
    }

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
    let (w, h) = (width as f32, height as f32);
    let bar_w = (w * 0.18).clamp(80.0, 240.0);
    let x0 = (w * 0.03).clamp(12.0, 48.0);
    let mut y = h - (h * 0.05).clamp(20.0, 48.0);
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
    out
}

/// The overlay of a `width` x `height` frame (module documentation).
pub fn rects(width: u32, height: u32, shot: Option<&ShotView>, view_proj: &Mat4) -> Vec<Rect> {
    let (w, h) = (width as f32, height as f32);
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut out = vec![
        Rect::new(cx - 9.0, cy - 1.0, cx - 3.0, cy + 1.0, WHITE),
        Rect::new(cx + 3.0, cy - 1.0, cx + 9.0, cy + 1.0, WHITE),
        Rect::new(cx - 1.0, cy - 9.0, cx + 1.0, cy - 3.0, WHITE),
        Rect::new(cx - 1.0, cy + 3.0, cx + 1.0, cy + 9.0, WHITE),
        // The weapon placeholder: a body at the lower right and a barrel toward the centre.
        Rect::new(0.62 * w, 0.80 * h, 0.82 * w, h, BODY),
        Rect::new(0.58 * w, 0.76 * h, 0.66 * w, 0.82 * h, BARREL),
    ];
    let Some(shot) = shot else { return out };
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

/// The overlay's pipeline and vertex buffer.
pub struct Overlay {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    srgb_target: bool,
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
        Overlay { pipeline, vertices, srgb_target: format.is_srgb() }
    }

    /// Draws `rects` over `target` (`size` pixels), keeping what is there.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        rects: &[Rect],
    ) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        if size.0 == 0 || size.1 == 0 || rects.is_empty() {
            return;
        }
        let mut bytes = Vec::with_capacity(rects.len().min(GPU_MAX_RECTS) * 6 * VERTEX as usize);
        for r in rects.iter().take(GPU_MAX_RECTS) {
            let colour = [
                if self.srgb_target { linear(r.srgb[0]) } else { f32::from(r.srgb[0]) / 255.0 },
                if self.srgb_target { linear(r.srgb[1]) } else { f32::from(r.srgb[1]) / 255.0 },
                if self.srgb_target { linear(r.srgb[2]) } else { f32::from(r.srgb[2]) / 255.0 },
                f32::from(r.srgb[3]) / 255.0,
            ];
            let (x0, x1) = (r.x0 / w * 2.0 - 1.0, r.x1 / w * 2.0 - 1.0);
            let (y0, y1) = (1.0 - r.y0 / h * 2.0, 1.0 - r.y1 / h * 2.0);
            for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
                for v in [x, y, colour[0], colour[1], colour[2], colour[3]] {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        let count = (bytes.len() as u64 / VERTEX) as u32;
        queue.write_buffer(&self.vertices, 0, &bytes);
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
    fn rects_dialog_subtitle_centers_above_xp_bar_wraps_and_rejects_empty_or_expired() {
        // Empty, whitespace-only, expired, NaN, and zero viewport return empty.
        assert!(rects_dialog_subtitle(1280, 720, &DialogSubtitleView::new("Synth NPC", "", 2.0)).is_empty());
        assert!(rects_dialog_subtitle(1280, 720, &DialogSubtitleView::new("Synth NPC", "   \t", 2.0)).is_empty());
        assert!(rects_dialog_subtitle(1280, 720, &DialogSubtitleView::new("Synth NPC", "Synthetic line.", 0.0)).is_empty());
        assert!(rects_dialog_subtitle(1280, 720, &DialogSubtitleView::new("Synth NPC", "Synthetic line.", -1.0)).is_empty());
        assert!(rects_dialog_subtitle(1280, 720, &DialogSubtitleView::new("Synth NPC", "Synthetic line.", f32::NAN)).is_empty());
        assert!(rects_dialog_subtitle(0, 720, &DialogSubtitleView::new("Synth NPC", "Synthetic line.", 2.0)).is_empty());
        assert!(rects_dialog_subtitle(1280, 0, &DialogSubtitleView::new("Synth NPC", "Synthetic line.", 2.0)).is_empty());

        // Single-line subtitle: centered bottom-center strip above bottom XP bar and below interact prompt.
        let short = DialogSubtitleView::new("Synth Speaker", "Check the perimeter relay station.", 3.5);
        let r_short = rects_dialog_subtitle(1280, 720, &short);
        assert!(r_short.len() > 25, "expected subtitle backdrop + speaker + text glyphs");
        assert_valid_overlay_bounds(&r_short, 1280, 720);
        let bg = r_short[0];
        let mid_x = 0.5 * (bg.x0 + bg.x1);
        assert!((mid_x - 640.0).abs() < 1.0, "expected centered x near 640, got {mid_x}");
        let prompt_bg = rects_interact_prompt(1280, 720, "[E] Talk")[0];
        assert!(bg.y0 > prompt_bg.y1, "subtitle {bg:?} must stay below interact prompt {prompt_bg:?}");
        assert!(bg.y1 < 720.0 * 0.92, "subtitle {bg:?} must stay above the bottom XP bar");

        // Long line wraps across 2 lines (strictly taller strip) and stays strictly inside viewport bounds.
        let long = DialogSubtitleView::new(
            "Synth Speaker",
            "This is a long synthetic dialog line designed to exceed the single line horizontal budget and wrap cleanly onto a second line without overflowing the screen.",
            2.5,
        );
        let r_long = rects_dialog_subtitle(1280, 720, &long);
        assert_valid_overlay_bounds(&r_long, 1280, 720);
        let long_bg = r_long[0];
        assert!(
            (long_bg.y1 - long_bg.y0) > (bg.y1 - bg.y0) + 8.0,
            "wrapped 2-line subtitle should be taller than 1-line subtitle"
        );
        assert!(long_bg.y1 < 720.0 * 0.92);

        // Narrow viewport and empty speaker stay strictly within viewport bounds.
        let r_narrow = rects_dialog_subtitle(320, 180, &long);
        assert!(!r_narrow.is_empty());
        assert_valid_overlay_bounds(&r_narrow, 320, 180);

        let no_speaker = DialogSubtitleView::new("", "Ambient broadcast without speaker prefix.", 1.5);
        let r_no_sp = rects_dialog_subtitle(1280, 720, &no_speaker);
        assert!(!r_no_sp.is_empty());
        assert_valid_overlay_bounds(&r_no_sp, 1280, 720);
    }
}
