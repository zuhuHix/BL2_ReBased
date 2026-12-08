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
use crate::sim::{HudSnapshot, LoadoutHudView, ShotView};
use crate::vendors::{VendorOverlayView, VendorTab};

/// How long the impact marker stays, simulation steps (2 s at 1/60 s).
pub const MARKER_STEPS: u64 = 120;
/// Legacy cap for basic debug rects (kept for existing callers/tests).
pub const MAX_RECTS: usize = 24;
/// GPU vertex buffer capacity in rectangles, large enough for compact 5x7 bitmap HUD text and vendor shop overlay.
const GPU_MAX_RECTS: usize = 24_576;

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
    {
        let c = view_proj.apply([p[0], p[1], p[2], 1.0]);
        if c[3] > 0.0 {
            let (nx, ny) = (c[0] / c[3], c[1] / c[3]);
            if (-1.0..=1.0).contains(&nx) && (-1.0..=1.0).contains(&ny) {
                let (px, py) = ((nx + 1.0) / 2.0 * w, (1.0 - ny) / 2.0 * h);
                let colour = if shot.damage_known { HIT } else { NOT_YET };
                out.push(Rect::new(px - 4.0, py - 4.0, px + 4.0, py + 4.0, colour));
            }
        }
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
}
