//! Owner: lane L6-5. Runtime loader and lightweight `wgpu` compositor for cooked Borderlands 2
//! `Prop_TitleCard_02` graphic-novel boss intro title cards (`Tex_TCNames_*`, `Tex_TCBackgrounds_*`,
//! `Tex_TCBackground`, `Mati_TCText_*A/B`, and `Mati_TitleCard_*`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status:**
//! - **Observed read-only from installed cooked UPKs** (`Glacial_Dynamic.upk`,
//!   `SouthernShelf_Dynamic.upk`):
//!   - `Prop_TitleCard_02.Textures.Tex_TCNames_<Boss>` (`1024x1024`, `PF_DXT1`, `Textures.tfc`):
//!     channel-packed title + official flavor-text artwork split vertically by `p_TopBottom`
//!     (`v in [0.0, 0.5]` = boss name art; `v in [0.5, 1.0]` = official flavor-text art).
//!   - `Master_TCTextOverlay.Opacity` reads `p_mask.B` (`MaskB = 1`, `Desc = "blue channel
//!     ( transparancy )"`), `G` carries hand-painted grayscale fill/ink linework + bright
//!     tape/bevel patch highlights (`p_patchColor`), and `R` carries a secondary color mask
//!     (`p_colorb`, unused / zero on single-layer boss titles such as Knuckle Dragger, Boom &
//!     Bewm, and Captain Flynt; non-zero on two-tone banners such as Marcus).
//!   - `Mati_TCText_*A/B` supply `p_mask`, `p_TopBottom`, `p_Rotate`, `p_colora`, `p_colorb`,
//!     `p_colorc`, and `p_patchColor`; `Mati_TitleCard_*` supply `p_background`
//!     (`Tex_TCBackgrounds_<Boss>`, `1024x512`) and `p_SplatColor`.
//!   - `Prop_TitleCard_02.Textures.Tex_TCBackground` (`1024x512`, `PF_DXT1`) carries directional
//!     gradients in `R`/`B` and hand-painted brush/splat grunge masks in `G`.
//! - **UNVERIFIED in the running game:** the host `Master_TCTextOverlay` / `Master_TitleCard`
//!   fragment shading approximations (tone curve, HDR rolloff, torn splat-edge falloff, DXT1
//!   silhouette alpha smoothstep ramp `smoothstep(0.14, 0.32, m.b)` and un-premultiplied RGB edge
//!   recovery), screen quad placement/aspect scaling, and kinetic slide/creep curves remain host
//!   approximations until confirmed against the running game.
//! - Zero game textures, bytes, or flavor strings are embedded in this repository; all assets are
//!   decoded dynamically at runtime from the player's own installed packages (AGENTS.md rules 1 & 11).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ow_assets::texture::read_texture;
use ow_core::install;
use ow_core::num::{cos_f64, pow_f64, sin_f64};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::overlay::{
    BOSS_BAR_FRACTION, BOSS_INTRO_BG_IN_END, BOSS_INTRO_FLAVOR_IN_END, BOSS_INTRO_FLAVOR_START,
    BOSS_INTRO_TEXT_OUT_START, BOSS_INTRO_TITLE_IN_END, BOSS_INTRO_TITLE_START, BossIntroCardView,
};

/// Standard tagged-property byte offset on cooked UE3 `Texture2D` / `MaterialInstanceConstant`
/// exports (4-byte `NetIndex` header before the tagged property stream).
const COOKED_PROPERTY_OFFSET: usize = 4;

/// Authentic `InterpData_1` title-art comic slant angle in degrees (counter-clockwise upward to
/// the right; **UNVERIFIED** sign/framing calibration).
pub const TITLE_SLANT_DEG: f32 = -5.56;

/// Authentic `InterpData_1` flavor-art comic slant angle in degrees (counter-clockwise upward to
/// the right; **UNVERIFIED** sign/framing calibration).
pub const FLAVOR_SLANT_DEG: f32 = -8.11;

/// Lower smoothstep edge for DXT1 silhouette mask alpha suppression (**UNVERIFIED** host
/// anti-aliasing calibration; Flaw #26a). DXT1 4x4 block compression bleeds dark grey values
/// (`0.05..0.14`) into black transparent margins; values `<= 0.14` are clamped strictly to `0.0`.
pub const DXT1_MASK_ALPHA_MIN: f32 = 0.14;

/// Upper smoothstep edge for DXT1 silhouette mask alpha saturation (**UNVERIFIED** host
/// anti-aliasing calibration; Flaw #26a). Transitions smoothly across `0.14..0.32` without jagged
/// 1-bit fringes and reaches full opacity (`1.0` / `255`) at `>= 0.32`.
pub const DXT1_MASK_ALPHA_MAX: f32 = 0.32;

/// Default `Master_TCTextOverlay` parameter values observed on cooked `Glacial_Dynamic.upk`.
const DEFAULT_COLOR_A: [f32; 4] = [1.0, 0.95, 0.90, 1.0];
const DEFAULT_COLOR_B: [f32; 4] = [0.036_463_5, 1.0, 0.0, 1.0];
const DEFAULT_COLOR_C: [f32; 4] = [0.415_319_1, 0.915_730_4, 0.601_390_2, 1.0];
const DEFAULT_PATCH_COLOR: [f32; 4] = [0.995_112_6, 1.0, 0.990_225_2, 1.0];
const DEFAULT_GRAD_COLOR: [f32; 4] = [1.471_519_1, 1.189_941_6, 0.683_033, 1.0];
const DEFAULT_ROTATE: f32 = 0.6736;
const DEFAULT_SPLAT_COLOR: [f32; 4] = [0.0, 0.214_432, 1.0, 1.0];

/// Decoded RGBA8 pixel buffer for one runtime-loaded cooked `Prop_TitleCard_02` `Texture2D`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedRgbaTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl DecodedRgbaTexture {
    /// Constructs a validated RGBA8 texture buffer (`None` if dimensions are zero or byte count
    /// does not equal `width * height * 4`).
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if width == 0 || height == 0 || rgba.len() != expected {
            return None;
        }
        Some(Self { width, height, rgba })
    }

    /// Counts pixels in row range `y0..y1` whose blue channel (the `Master_TCTextOverlay` opacity
    /// mask) exceeds `min_b`.
    pub fn count_blue_mask_pixels(&self, y0: u32, y1: u32, min_b: u8) -> usize {
        let row_start = y0.min(self.height) as usize;
        let row_end = y1.min(self.height) as usize;
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return 0;
        };
        if row_bytes == 0 || row_start >= row_end {
            return 0;
        }
        let mut count = 0usize;
        for y in row_start..row_end {
            let Some(byte_start) = y.checked_mul(row_bytes) else {
                break;
            };
            let Some(byte_end) = byte_start.checked_add(row_bytes) else {
                break;
            };
            let Some(row) = self.rgba.get(byte_start..byte_end) else {
                break;
            };
            for px in row.chunks_exact(4) {
                if px[2] > min_b {
                    count += 1;
                }
            }
        }
        count
    }

    /// Counts pixels in row range `y0..y1` whose decoded `Master_TCTextOverlay` alpha is above
    /// `min_alpha` (`0.0..=1.0`).
    pub fn count_decoded_alpha_pixels(
        &self,
        y0: u32,
        y1: u32,
        params: &TcTextOverlayParams,
        min_alpha: f32,
    ) -> usize {
        if !min_alpha.is_finite() {
            return 0;
        }
        let row_start = y0.min(self.height) as usize;
        let row_end = y1.min(self.height) as usize;
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return 0;
        };
        if row_bytes == 0 || row_start >= row_end {
            return 0;
        }
        let mut count = 0usize;
        for y in row_start..row_end {
            let Some(byte_start) = y.checked_mul(row_bytes) else {
                break;
            };
            let Some(byte_end) = byte_start.checked_add(row_bytes) else {
                break;
            };
            let Some(row) = self.rgba.get(byte_start..byte_end) else {
                break;
            };
            for px in row.chunks_exact(4) {
                let decoded = decode_tctext_pixel([px[0], px[1], px[2]], params);
                if decoded[3] > min_alpha {
                    count += 1;
                }
            }
        }
        count
    }

    /// Derives a clean straight-alpha RGBA8 cutout from a black-keyed DXT1 texture (such as
    /// `Tex_TCBackgrounds_*`), suppressing dark DXT1 compression bleed (`<= 0.14`) to alpha `0`,
    /// smoothing edges across `0.14..0.32`, and un-premultiplying fringe RGB (**UNVERIFIED**).
    pub fn bake_dxt1_luma_cutout(&self) -> Self {
        let mut out = vec![0u8; self.rgba.len()];
        for (src, dst) in self.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            let rgb = [src[0], src[1], src[2]];
            let peak = f32::from(rgb[0].max(rgb[1]).max(rgb[2])) / 255.0;
            let alpha_u8 = eval_dxt1_mask_alpha_u8(peak);
            if alpha_u8 == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let clean = unpremultiply_dxt1_edge_rgb(rgb, peak);
                dst.copy_from_slice(&[clean[0], clean[1], clean[2], alpha_u8]);
            }
        }
        Self {
            width: self.width,
            height: self.height,
            rgba: out,
        }
    }

    /// Derives a clean straight-alpha RGBA8 texture from a DXT1 mask-packed texture where the blue
    /// channel encodes silhouette opacity (`smoothstep(0.14, 0.32, m.b)` + un-premultiplied RGB
    /// edge recovery; **UNVERIFIED**).
    pub fn bake_dxt1_blue_mask_alpha(&self) -> Self {
        let mut out = vec![0u8; self.rgba.len()];
        for (src, dst) in self.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            let rgb = [src[0], src[1], src[2]];
            let mask_b = f32::from(src[2]) / 255.0;
            let alpha_u8 = eval_dxt1_mask_alpha_u8(mask_b);
            if alpha_u8 == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let clean = unpremultiply_dxt1_edge_rgb(rgb, mask_b);
                dst.copy_from_slice(&[clean[0], clean[1], clean[2], alpha_u8]);
            }
        }
        Self {
            width: self.width,
            height: self.height,
            rgba: out,
        }
    }
}

/// Cooked `Master_TCTextOverlay` / `Mati_TCText_*` material parameters for either the top half
/// (`p_TopBottom = 0.0`, boss name art) or bottom half (`p_TopBottom = 1.0`, flavor-text art).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TcTextOverlayParams {
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub color_c: [f32; 4],
    pub has_color_c_override: bool,
    pub patch_color: [f32; 4],
    pub grad_color: [f32; 4],
    pub top_bottom: f32,
    pub rotate: f32,
}

impl Default for TcTextOverlayParams {
    fn default() -> Self {
        Self {
            color_a: DEFAULT_COLOR_A,
            color_b: DEFAULT_COLOR_B,
            color_c: DEFAULT_COLOR_C,
            has_color_c_override: false,
            patch_color: DEFAULT_PATCH_COLOR,
            grad_color: DEFAULT_GRAD_COLOR,
            top_bottom: 0.0,
            rotate: DEFAULT_ROTATE,
        }
    }
}

impl TcTextOverlayParams {
    /// Default parameters configured for the bottom half (`p_TopBottom = 1.0`, flavor-text art).
    pub fn default_flavor() -> Self {
        Self {
            top_bottom: 1.0,
            ..Self::default()
        }
    }
}

/// Cooked `Master_TitleCard` / `Mati_TitleCard_*` backdrop parameters (`p_SplatColor`, `p_fade`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TcBackgroundParams {
    pub splat_color: [f32; 4],
    pub fade: f32,
}

impl Default for TcBackgroundParams {
    fn default() -> Self {
        Self {
            splat_color: DEFAULT_SPLAT_COLOR,
            fade: 1.0,
        }
    }
}

/// Complete runtime-decoded `Prop_TitleCard_02` asset bundle for one boss.
#[derive(Debug, Clone)]
pub struct CookedBossTitleCardAssets {
    pub boss_slug: String,
    pub names_texture: DecodedRgbaTexture,
    pub background_texture: Option<DecodedRgbaTexture>,
    pub shared_grunge_texture: Option<DecodedRgbaTexture>,
    /// Optional `Tiling_Smoke_Scroller_256_Dif` dissolve noise texture (`Master_TitleCard`; falls
    /// back cleanly to `shared_grunge_texture` `Tex_TCBackground.r` when absent).
    pub smoke_noise_texture: Option<DecodedRgbaTexture>,
    pub title_params: TcTextOverlayParams,
    pub flavor_params: TcTextOverlayParams,
    pub background_params: TcBackgroundParams,
    pub source_package: String,
}

/// Pure `InterpData_1` (`4.65 s`) kinetic choreography state evaluated from `t_norm in [0.0, 1.0]`
/// (**UNVERIFIED** host easing/offset calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleCardChoreography {
    pub bar_height_frac: f32,
    pub backdrop_alpha: f32,
    pub backdrop_offset_x: f32,
    pub title_alpha: f32,
    pub title_offset_x: f32,
    pub title_slant_deg: f32,
    pub title_visible: bool,
    pub flavor_alpha: f32,
    pub flavor_offset_x: f32,
    pub flavor_scale: f32,
    pub flavor_slant_deg: f32,
    pub flavor_visible: bool,
}

/// Evaluates smoothstep `t^2 * (3 - 2t)` on `[edge0, edge1]`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() <= 1.0e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_in_quad(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u
}

/// Computes `InterpData_1` (`4.65 s`) title-card choreography from normalized progress `t_norm`:
/// - `0.000..0.086` (`0.00..0.40 s`): comic backdrop fade-in + `11.5%` top/bottom matte-black bars.
/// - `0.043..0.086` (`0.20..0.40 s`): title art slams in horizontally at `~5.56 deg`, then creeps
///   `~6.5%` across the hold.
/// - `0.301..0.339` (`1.40..1.575 s`): flavor art punches in rapidly at `~8.11 deg`, then creeps
///   `~3.0%` across the hold.
/// - `0.946..1.000` (`4.40..4.65 s`): synchronized snap-out.
pub fn compute_choreography(progress: f32) -> TitleCardChoreography {
    let t = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if t <= 0.0 || t >= 1.0 {
        return TitleCardChoreography {
            bar_height_frac: 0.0,
            backdrop_alpha: 0.0,
            backdrop_offset_x: -0.14,
            title_alpha: 0.0,
            title_offset_x: -0.55,
            title_slant_deg: TITLE_SLANT_DEG,
            title_visible: false,
            flavor_alpha: 0.0,
            flavor_offset_x: -0.45,
            flavor_scale: 1.14,
            flavor_slant_deg: FLAVOR_SLANT_DEG,
            flavor_visible: false,
        };
    }

    let exit_t = if t > BOSS_INTRO_TEXT_OUT_START {
        ((t - BOSS_INTRO_TEXT_OUT_START) / (1.0 - BOSS_INTRO_TEXT_OUT_START)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let exit_ease = ease_in_quad(exit_t);
    let exit_keep = (1.0 - exit_ease).clamp(0.0, 1.0);

    let bg_in = smoothstep(0.0, BOSS_INTRO_BG_IN_END, t);
    let bar_height_frac = BOSS_BAR_FRACTION * bg_in * exit_keep;
    let backdrop_alpha = bg_in * exit_keep;
    let backdrop_offset_x = -0.14 * (1.0 - ease_out_cubic(bg_in)) - 0.18 * exit_ease;

    let (title_alpha, title_offset_x) = if t < BOSS_INTRO_TITLE_START {
        (0.0, -0.55)
    } else {
        let in_u = ((t - BOSS_INTRO_TITLE_START)
            / (BOSS_INTRO_TITLE_IN_END - BOSS_INTRO_TITLE_START))
            .clamp(0.0, 1.0);
        let slam = ease_out_cubic(in_u);
        let hold_u = if t > BOSS_INTRO_TITLE_IN_END {
            ((t - BOSS_INTRO_TITLE_IN_END)
                / (BOSS_INTRO_TEXT_OUT_START - BOSS_INTRO_TITLE_IN_END))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alpha = (in_u * 2.5).clamp(0.0, 1.0) * exit_keep;
        let offset_x = -0.55 * (1.0 - slam) + 0.065 * hold_u - 0.45 * exit_ease;
        (alpha, offset_x)
    };

    let (flavor_alpha, flavor_offset_x, flavor_scale) = if t < BOSS_INTRO_FLAVOR_START {
        (0.0, -0.45, 1.14)
    } else {
        let in_u = ((t - BOSS_INTRO_FLAVOR_START)
            / (BOSS_INTRO_FLAVOR_IN_END - BOSS_INTRO_FLAVOR_START))
            .clamp(0.0, 1.0);
        let punch = ease_out_cubic(in_u);
        let hold_u = if t > BOSS_INTRO_FLAVOR_IN_END {
            ((t - BOSS_INTRO_FLAVOR_IN_END)
                / (BOSS_INTRO_TEXT_OUT_START - BOSS_INTRO_FLAVOR_IN_END))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alpha = (in_u * 2.5).clamp(0.0, 1.0) * exit_keep;
        let offset_x = -0.45 * (1.0 - punch) + 0.030 * hold_u - 0.40 * exit_ease;
        let scale = 1.0 + 0.14 * (1.0 - punch);
        (alpha, offset_x, scale)
    };

    TitleCardChoreography {
        bar_height_frac,
        backdrop_alpha,
        backdrop_offset_x,
        title_alpha,
        title_offset_x,
        title_slant_deg: TITLE_SLANT_DEG,
        title_visible: title_alpha > 0.01,
        flavor_alpha,
        flavor_offset_x,
        flavor_scale,
        flavor_slant_deg: FLAVOR_SLANT_DEG,
        flavor_visible: flavor_alpha > 0.01,
    }
}

/// Maximum accepted per-frame step for [`BossTitleCardTimeline::advance`] (seconds).
const MAX_TIMELINE_DT_SEC: f32 = 0.25;

/// Bounded state machine phase for boss intro splash title cards (`UNVERIFIED` host timing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BossTitleCardPhase {
    Idle,
    SlideIn,
    Hold,
    SlideOut,
    Done,
}

/// Evaluated visual & pacing snapshot from [`BossTitleCardTimeline::snapshot`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossTitleCardTimelineSnapshot {
    pub phase: BossTitleCardPhase,
    /// Normalized progress across the full active sequence (`0.0..=1.0`).
    pub progress_01: f32,
    /// Horizontal slide offset in normalized screen width units (`0.0` = settled center-left).
    pub slide_offset_x: f32,
    /// Opacity of the comic ink frame & letterbox bars (`0.0..=1.0`).
    pub ink_frame_alpha: f32,
    /// Overall card/text opacity (`0.0..=1.0`).
    pub card_alpha: f32,
    /// Slight freeze-frame slow-motion weight (`0.0..=1.0`, `UNVERIFIED` host pacing).
    pub slow_mo_weight: f32,
    /// True while the timeline is actively animating (`SlideIn`, `Hold`, or `SlideOut`).
    pub is_active: bool,
}

/// Bounded `Idle -> SlideIn -> Hold -> SlideOut -> Done` state machine for boss intro splash
/// title cards (`UNVERIFIED` host durations and easing curves).
#[derive(Debug, Clone, PartialEq)]
pub struct BossTitleCardTimeline {
    phase: BossTitleCardPhase,
    elapsed_sec: f32,
    slide_in_sec: f32,
    hold_sec: f32,
    slide_out_sec: f32,
    boss_slug: String,
    peak_slow_mo_weight: f32,
}

impl Default for BossTitleCardTimeline {
    fn default() -> Self {
        Self::new(0.35, 3.80, 0.35)
    }
}

impl BossTitleCardTimeline {
    /// Constructs a timeline with bounded positive phase durations (`UNVERIFIED` host defaults).
    pub fn new(slide_in_sec: f32, hold_sec: f32, slide_out_sec: f32) -> Self {
        let clamp_dur = |d: f32, fallback: f32| {
            if d.is_finite() && d >= 0.05 {
                d.min(10.0)
            } else {
                fallback
            }
        };
        Self {
            phase: BossTitleCardPhase::Idle,
            elapsed_sec: 0.0,
            slide_in_sec: clamp_dur(slide_in_sec, 0.35),
            hold_sec: clamp_dur(hold_sec, 3.80),
            slide_out_sec: clamp_dur(slide_out_sec, 0.35),
            boss_slug: String::new(),
            peak_slow_mo_weight: 0.82,
        }
    }

    /// Triggers the timeline from `SlideIn` for the given boss identifier or cooked asset stem.
    pub fn trigger(&mut self, boss_key: &str) {
        self.boss_slug = normalize_boss_slug(boss_key);
        self.elapsed_sec = 0.0;
        self.phase = BossTitleCardPhase::SlideIn;
    }

    /// Resets the timeline back to `Idle` and clears elapsed time and boss slug.
    pub fn reset(&mut self) {
        self.phase = BossTitleCardPhase::Idle;
        self.elapsed_sec = 0.0;
        self.boss_slug.clear();
    }

    /// Immediately finishes an active sequence, landing in `Done`.
    pub fn skip_to_done(&mut self) {
        self.elapsed_sec = self.total_duration_sec();
        self.phase = BossTitleCardPhase::Done;
    }

    /// Total duration of `SlideIn + Hold + SlideOut` in seconds.
    pub fn total_duration_sec(&self) -> f32 {
        self.slide_in_sec + self.hold_sec + self.slide_out_sec
    }

    pub fn phase(&self) -> BossTitleCardPhase {
        self.phase
    }

    pub fn elapsed_sec(&self) -> f32 {
        self.elapsed_sec
    }

    pub fn boss_slug(&self) -> &str {
        &self.boss_slug
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.phase,
            BossTitleCardPhase::SlideIn
                | BossTitleCardPhase::Hold
                | BossTitleCardPhase::SlideOut
        )
    }

    pub fn is_done(&self) -> bool {
        self.phase == BossTitleCardPhase::Done
    }

    /// Advances the timeline by a bounded, NaN/Inf/negative-guarded `dt_sec`.
    pub fn advance(&mut self, dt_sec: f32) -> BossTitleCardTimelineSnapshot {
        if !self.is_active() {
            return self.snapshot();
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.snapshot();
        }
        let step = dt_sec.min(MAX_TIMELINE_DT_SEC);
        let total = self.total_duration_sec();
        self.elapsed_sec = (self.elapsed_sec + step).min(total);
        self.phase = if self.elapsed_sec < self.slide_in_sec {
            BossTitleCardPhase::SlideIn
        } else if self.elapsed_sec < self.slide_in_sec + self.hold_sec {
            BossTitleCardPhase::Hold
        } else if self.elapsed_sec < total {
            BossTitleCardPhase::SlideOut
        } else {
            BossTitleCardPhase::Done
        };
        self.snapshot()
    }

    /// Evaluates the current frame's slide offset, ink-frame alpha, card alpha, and slow-mo weight.
    pub fn snapshot(&self) -> BossTitleCardTimelineSnapshot {
        let total = self.total_duration_sec().max(0.001);
        let progress_01 = (self.elapsed_sec / total).clamp(0.0, 1.0);
        let hold_end = self.slide_in_sec + self.hold_sec;

        match self.phase {
            BossTitleCardPhase::Idle => BossTitleCardTimelineSnapshot {
                phase: BossTitleCardPhase::Idle,
                progress_01: 0.0,
                slide_offset_x: -0.60,
                ink_frame_alpha: 0.0,
                card_alpha: 0.0,
                slow_mo_weight: 0.0,
                is_active: false,
            },
            BossTitleCardPhase::SlideIn => {
                let u = (self.elapsed_sec / self.slide_in_sec).clamp(0.0, 1.0);
                let ease = ease_out_cubic(u);
                BossTitleCardTimelineSnapshot {
                    phase: BossTitleCardPhase::SlideIn,
                    progress_01,
                    slide_offset_x: -0.60 * (1.0 - ease),
                    ink_frame_alpha: smoothstep(0.0, 1.0, u),
                    card_alpha: ease,
                    slow_mo_weight: (self.peak_slow_mo_weight * ease).clamp(0.0, 1.0),
                    is_active: true,
                }
            }
            BossTitleCardPhase::Hold => {
                let u = ((self.elapsed_sec - self.slide_in_sec) / self.hold_sec).clamp(0.0, 1.0);
                // Slight forward creep during hold (`UNVERIFIED` host pacing).
                let creep = 0.04 * u;
                // Keep strong freeze-frame weight early, easing gently near the end of Hold.
                let slow_taper = 1.0 - 0.15 * smoothstep(0.75, 1.0, u);
                BossTitleCardTimelineSnapshot {
                    phase: BossTitleCardPhase::Hold,
                    progress_01,
                    slide_offset_x: creep,
                    ink_frame_alpha: 1.0,
                    card_alpha: 1.0,
                    slow_mo_weight: (self.peak_slow_mo_weight * slow_taper).clamp(0.0, 1.0),
                    is_active: true,
                }
            }
            BossTitleCardPhase::SlideOut => {
                let u = ((self.elapsed_sec - hold_end) / self.slide_out_sec).clamp(0.0, 1.0);
                let exit = ease_in_quad(u);
                let keep = (1.0 - exit).clamp(0.0, 1.0);
                BossTitleCardTimelineSnapshot {
                    phase: BossTitleCardPhase::SlideOut,
                    progress_01,
                    slide_offset_x: 0.04 + 0.52 * exit,
                    ink_frame_alpha: keep,
                    card_alpha: keep,
                    slow_mo_weight: (self.peak_slow_mo_weight * 0.85 * keep).clamp(0.0, 1.0),
                    is_active: true,
                }
            }
            BossTitleCardPhase::Done => BossTitleCardTimelineSnapshot {
                phase: BossTitleCardPhase::Done,
                progress_01: 1.0,
                slide_offset_x: 0.56,
                ink_frame_alpha: 0.0,
                card_alpha: 0.0,
                slow_mo_weight: 0.0,
                is_active: false,
            },
        }
    }
}

/// Own-words clean-room descriptor entry for a first-hour boss title card (`UNVERIFIED`).
///
/// Aligns canonical slug with cooked `Prop_TitleCard_02` texture stems while holding zero
/// verbatim Gearbox flavor taglines (`AGENTS.md` rule 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BossDescriptor {
    pub slug: &'static str,
    pub display_name: &'static str,
    /// Neutral own-words subtitle (NOT a copied game tagline).
    pub neutral_subtitle: &'static str,
    /// Expected cooked `Tex_TCNames_*` texture stem inside `Prop_TitleCard_02.Textures`.
    pub cooked_names_texture: &'static str,
    /// Expected cooked `Tex_TCBackgrounds_*` texture stem inside `Prop_TitleCard_02.Textures`.
    pub cooked_bg_texture: &'static str,
    /// Primary map package where this encounter appears.
    pub region_map: &'static str,
}

/// Clean-room first-hour boss descriptor table (`UNVERIFIED` host descriptors).
pub const FIRST_HOUR_BOSS_DESCRIPTORS: &[BossDescriptor] = &[
    BossDescriptor {
        slug: "knuckle_dragger",
        display_name: "Knuckle Dragger",
        neutral_subtitle: "Glacial ridge bullymong encounter",
        cooked_names_texture: "Tex_TCNames_Knuckledragger",
        cooked_bg_texture: "Tex_TCBackgrounds_Knuckledragger",
        region_map: "Glacial_P",
    },
    BossDescriptor {
        slug: "boom_bewm",
        display_name: "Boom & Bewm",
        neutral_subtitle: "Southern Shelf artillery duo",
        cooked_names_texture: "Tex_TCNames_BoomBoom",
        cooked_bg_texture: "Tex_TCBackgrounds_BoomBoom",
        region_map: "SouthernShelf_P",
    },
    BossDescriptor {
        slug: "captain_flynt",
        display_name: "Captain Flynt",
        neutral_subtitle: "Ship deck bandit commander",
        cooked_names_texture: "Tex_TCNames_CaptainFlint",
        cooked_bg_texture: "Tex_TCBackgrounds_CaptainFlint",
        region_map: "SouthernShelf_P",
    },
    BossDescriptor {
        slug: "bad_maw",
        display_name: "Bad Maw",
        neutral_subtitle: "Bloodshot gatekeeper encounter",
        cooked_names_texture: "Tex_TCNames_BadMaw",
        cooked_bg_texture: "Tex_TCBackgrounds_BadMaw",
        region_map: "Ice_P",
    },
    BossDescriptor {
        slug: "savage_lee",
        display_name: "Savage Lee",
        neutral_subtitle: "Marrowfield raider encounter",
        cooked_names_texture: "Tex_TCNames_SavageLee",
        cooked_bg_texture: "Tex_TCBackgrounds_SavageLee",
        region_map: "Ice_P",
    },
    BossDescriptor {
        slug: "boll",
        display_name: "Boll",
        neutral_subtitle: "Divide canyon skirmisher",
        cooked_names_texture: "Tex_TCNames_Boll",
        cooked_bg_texture: "Tex_TCBackgrounds_Boll",
        region_map: "Ice_P",
    },
    BossDescriptor {
        slug: "midge_mong",
        display_name: "Midgemong",
        neutral_subtitle: "Frozen bay bullymong pair",
        cooked_names_texture: "Tex_TCNames_Midgemong",
        cooked_bg_texture: "Tex_TCBackgrounds_Midgemong",
        region_map: "SouthernShelfBoss_P",
    },
    BossDescriptor {
        slug: "doc_mercy",
        display_name: "Doc Mercy",
        neutral_subtitle: "Canyon cavern nomad encounter",
        cooked_names_texture: "Tex_TCNames_DocMercy",
        cooked_bg_texture: "Tex_TCBackgrounds_DocMercy",
        region_map: "Ice_P",
    },
];

/// Clean-room first-hour character title-card descriptor table (`UNVERIFIED` host descriptors;
/// zero verbatim Gearbox flavor text, `AGENTS.md` rule 1).
pub const FIRST_HOUR_CHARACTER_DESCRIPTORS: &[BossDescriptor] = &[
    BossDescriptor {
        slug: "sir_hammerlock",
        display_name: "Sir Hammerlock",
        neutral_subtitle: "Frontier naturalist and field scholar",
        cooked_names_texture: "Tex_TCNames_Hammerlockr",
        cooked_bg_texture: "Tex_TCBackgrounds_Hammerlockr",
        region_map: "SouthernShelf_P",
    },
    BossDescriptor {
        slug: "claptrap",
        display_name: "Claptrap",
        neutral_subtitle: "Windshear steward unit",
        cooked_names_texture: "Tex_TCNames_Claptrap",
        cooked_bg_texture: "Tex_TCBackgrounds_Claptrap",
        region_map: "Glacial_P",
    },
    BossDescriptor {
        slug: "moxxi",
        display_name: "Moxxi",
        neutral_subtitle: "Sanctuary lounge proprietor",
        cooked_names_texture: "Tex_TCNames_Moxxi",
        cooked_bg_texture: "Tex_TCBackgrounds_Moxxi",
        region_map: "Sanctuary_P",
    },
    BossDescriptor {
        slug: "marcus",
        display_name: "Marcus",
        neutral_subtitle: "Sanctuary munitions merchant",
        cooked_names_texture: "Tex_TCNames_Marcus",
        cooked_bg_texture: "Tex_TCBackgrounds_Marcus",
        region_map: "Sanctuary_P",
    },
    BossDescriptor {
        slug: "zed",
        display_name: "Dr. Zed",
        neutral_subtitle: "Sanctuary field clinic medic",
        cooked_names_texture: "Tex_TCNames_DrZed",
        cooked_bg_texture: "Tex_TCBackgrounds_DrZed",
        region_map: "Sanctuary_P",
    },
    BossDescriptor {
        slug: "scooter",
        display_name: "Scooter",
        neutral_subtitle: "Sanctuary garage mechanic",
        cooked_names_texture: "Tex_TCNames_Scooter",
        cooked_bg_texture: "Tex_TCBackgrounds_Scooter",
        region_map: "Sanctuary_P",
    },
];

/// Looks up a first-hour [`BossDescriptor`] by boss name, alias, or cooked asset stem.
pub fn lookup_boss_descriptor(raw: &str) -> Option<&'static BossDescriptor> {
    let slug = normalize_boss_slug(raw);
    if slug.is_empty() {
        return None;
    }
    FIRST_HOUR_BOSS_DESCRIPTORS
        .iter()
        .find(|d| d.slug == slug)
}

/// Looks up a first-hour character [`BossDescriptor`] (Sir Hammerlock, Claptrap, Moxxi, Marcus,
/// Dr. Zed, Scooter) by name, alias, or cooked asset stem (`UNVERIFIED`).
pub fn lookup_character_descriptor(raw: &str) -> Option<&'static BossDescriptor> {
    let slug = normalize_boss_slug(raw);
    if slug.is_empty() {
        return None;
    }
    FIRST_HOUR_CHARACTER_DESCRIPTORS
        .iter()
        .find(|d| d.slug == slug)
}

/// Looks up any first-hour title-card descriptor across both [`FIRST_HOUR_BOSS_DESCRIPTORS`] and
/// [`FIRST_HOUR_CHARACTER_DESCRIPTORS`] (`UNVERIFIED`).
pub fn lookup_first_hour_titlecard_descriptor(raw: &str) -> Option<&'static BossDescriptor> {
    lookup_boss_descriptor(raw).or_else(|| lookup_character_descriptor(raw))
}

/// Minimum/maximum finite texture aspect ratio accepted by [`sanitize_titlecard_aspect`]
/// (`UNVERIFIED` host crop guard).
pub const TITLECARD_MIN_ASPECT: f32 = 0.25;
pub const TITLECARD_MAX_ASPECT: f32 = 4.0;
pub const TITLECARD_DEFAULT_ASPECT: f32 = 2.0;

/// Strict right-edge normalized screen X limit keeping left-column title-card art clear of the
/// right-half 3D boss/character silhouette (`UNVERIFIED` host framing).
pub const TITLECARD_LEFT_COLUMN_MAX_X_NORM: f32 = 0.48;

/// Sanitizes an arbitrary texture aspect ratio into `[0.25, 4.0]`, replacing `NaN`, `±Inf`, or
/// non-positive inputs with [`TITLECARD_DEFAULT_ASPECT`] (`UNVERIFIED`).
pub fn sanitize_titlecard_aspect(raw_aspect: f32) -> f32 {
    if raw_aspect.is_finite() && raw_aspect > 0.0 {
        raw_aspect.clamp(TITLECARD_MIN_ASPECT, TITLECARD_MAX_ASPECT)
    } else {
        TITLECARD_DEFAULT_ASPECT
    }
}

/// Bounded screen-space quad rect and UV crop range computed by [`compute_titlecard_layout`]
/// (`UNVERIFIED` host framing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleCardQuadRect {
    pub center_x_px: f32,
    pub center_y_px: f32,
    pub half_w_px: f32,
    pub half_h_px: f32,
    pub uv_u0: f32,
    pub uv_v0: f32,
    pub uv_u1: f32,
    pub uv_v1: f32,
    pub slant_deg: f32,
    pub alpha: f32,
    pub visible: bool,
}

impl TitleCardQuadRect {
    /// Axis-aligned horizontal screen bounds `(min_x_px, max_x_px)` accounting for `slant_deg`.
    pub fn rotated_x_bounds(&self) -> (f32, f32) {
        let rad = f64::from(if self.slant_deg.is_finite() {
            self.slant_deg
        } else {
            0.0
        })
        .to_radians();
        let c = cos_f64(rad).abs() as f32;
        let s = sin_f64(rad).abs() as f32;
        let ext_x = self.half_w_px * c + self.half_h_px * s;
        (self.center_x_px - ext_x, self.center_x_px + ext_x)
    }
}

/// Finite-guarded viewport layout for one boss/character title-card frame (`UNVERIFIED` host
/// framing calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleCardLayout {
    pub viewport_w: u32,
    pub viewport_h: u32,
    pub bar_height_px: f32,
    pub backdrop: TitleCardQuadRect,
    pub title: TitleCardQuadRect,
    pub flavor: TitleCardQuadRect,
}

/// Computes a finite-guarded, aspect-clamped, left-column-bounded title-card layout for the given
/// viewport and normalized choreography progress (`UNVERIFIED` host framing). Returns `None` for
/// zero-sized viewports.
pub fn compute_titlecard_layout(
    viewport_w: u32,
    viewport_h: u32,
    progress: f32,
    names_aspect: f32,
    backdrop_aspect: f32,
) -> Option<TitleCardLayout> {
    if viewport_w == 0 || viewport_h == 0 {
        return None;
    }
    let w = viewport_w as f32;
    let h = viewport_h as f32;
    let choreo = compute_choreography(progress);
    let safe_names_aspect = sanitize_titlecard_aspect(names_aspect);
    let safe_bg_aspect = sanitize_titlecard_aspect(backdrop_aspect);
    let max_left_x = w * TITLECARD_LEFT_COLUMN_MAX_X_NORM;

    // Backdrop quad with bounded aspect height and clamped UV crop `[0.0, 1.0]`.
    let bg_hw = (0.30 * w).min(max_left_x);
    let bg_hh = ((bg_hw * 2.0) / safe_bg_aspect * 0.5).min(0.28 * h);
    let bg_cx = (0.28 + choreo.backdrop_offset_x) * w;
    let bg_cy = 0.62 * h;
    let backdrop = TitleCardQuadRect {
        center_x_px: bg_cx.clamp(-w, max_left_x),
        center_y_px: bg_cy.clamp(0.0, h),
        half_w_px: bg_hw.max(1.0),
        half_h_px: bg_hh.max(1.0),
        uv_u0: 0.0,
        uv_v0: 0.0,
        uv_u1: 1.0,
        uv_v1: 1.0,
        slant_deg: 0.0,
        alpha: choreo.backdrop_alpha.clamp(0.0, 1.0),
        visible: choreo.backdrop_alpha > 0.002,
    };

    // Helper clamping rotated left-column title/flavor quads so their right edge never crosses
    // `TITLECARD_LEFT_COLUMN_MAX_X_NORM` at steady hold.
    let fit_text_quad = |base_w: f32,
                         max_h: f32,
                         cx_raw: f32,
                         cy_raw: f32,
                         v0: f32,
                         v1: f32,
                         slant_deg: f32,
                         alpha: f32,
                         visible: bool| {
        let safe_w = base_w.max(1.0).min(w * 0.44);
        let safe_h = (safe_w / safe_names_aspect).clamp(1.0, max_h.max(1.0));
        let mut rect = TitleCardQuadRect {
            center_x_px: cx_raw.clamp(-w, max_left_x),
            center_y_px: cy_raw.clamp(0.0, h),
            half_w_px: safe_w * 0.5,
            half_h_px: safe_h * 0.5,
            uv_u0: 0.0,
            uv_v0: v0.clamp(0.0, 1.0),
            uv_u1: 1.0,
            uv_v1: v1.clamp(0.0, 1.0),
            slant_deg,
            alpha: alpha.clamp(0.0, 1.0),
            visible,
        };
        let (_, max_x) = rect.rotated_x_bounds();
        if max_x > max_left_x {
            rect.center_x_px -= max_x - max_left_x;
        }
        rect
    };

    let title = fit_text_quad(
        0.39 * w,
        0.42 * h,
        (0.205 + choreo.title_offset_x) * w,
        0.525 * h,
        0.0,
        0.5,
        choreo.title_slant_deg,
        choreo.title_alpha,
        choreo.title_visible,
    );
    let safe_flavor_scale = if choreo.flavor_scale.is_finite() {
        choreo.flavor_scale.clamp(0.5, 1.5)
    } else {
        1.0
    };
    let flavor = fit_text_quad(
        0.35 * safe_flavor_scale * w,
        0.36 * h,
        (0.235 + choreo.flavor_offset_x) * w,
        0.705 * h,
        0.5,
        1.0,
        choreo.flavor_slant_deg,
        choreo.flavor_alpha,
        choreo.flavor_visible,
    );
    let bar_height_px = (choreo.bar_height_frac * h).clamp(0.0, h * 0.25);

    Some(TitleCardLayout {
        viewport_w,
        viewport_h,
        bar_height_px,
        backdrop,
        title,
        flavor,
    })
}

/// Deterministic fallback banner metadata used when cooked `Prop_TitleCard_02` textures are not
/// present (e.g. synthetic runs or missing optional UPKs; **UNVERIFIED** host fallback, zero
/// verbatim Gearbox flavor text).
#[derive(Debug, Clone, PartialEq)]
pub struct TitleCardFallbackBanner {
    pub slug: String,
    pub display_name: String,
    pub neutral_subtitle: String,
    pub is_boss: bool,
    pub cooked_names_texture: String,
    pub cooked_bg_texture: String,
    pub region_map: String,
    pub accent_rgba: [f32; 4],
    pub uses_fallback: bool,
}

/// Resolves deterministic [`TitleCardFallbackBanner`] metadata for any boss, character, or
/// arbitrary synthetic identifier without panicking on empty or non-ASCII inputs (`UNVERIFIED`).
pub fn resolve_titlecard_fallback_banner(raw: &str) -> TitleCardFallbackBanner {
    let slug = normalize_boss_slug(raw);
    if let Some(desc) = FIRST_HOUR_BOSS_DESCRIPTORS.iter().find(|d| d.slug == slug) {
        return TitleCardFallbackBanner {
            slug: desc.slug.to_string(),
            display_name: desc.display_name.to_string(),
            neutral_subtitle: desc.neutral_subtitle.to_string(),
            is_boss: true,
            cooked_names_texture: desc.cooked_names_texture.to_string(),
            cooked_bg_texture: desc.cooked_bg_texture.to_string(),
            region_map: desc.region_map.to_string(),
            accent_rgba: [1.0, 0.42, 0.12, 1.0],
            uses_fallback: true,
        };
    }
    if let Some(desc) = FIRST_HOUR_CHARACTER_DESCRIPTORS
        .iter()
        .find(|d| d.slug == slug)
    {
        return TitleCardFallbackBanner {
            slug: desc.slug.to_string(),
            display_name: desc.display_name.to_string(),
            neutral_subtitle: desc.neutral_subtitle.to_string(),
            is_boss: false,
            cooked_names_texture: desc.cooked_names_texture.to_string(),
            cooked_bg_texture: desc.cooked_bg_texture.to_string(),
            region_map: desc.region_map.to_string(),
            accent_rgba: [0.28, 0.72, 0.96, 1.0],
            uses_fallback: true,
        };
    }

    let safe_slug = if slug.is_empty() {
        "unknown_encounter".to_string()
    } else {
        slug
    };
    let display_name = if raw.trim().is_empty() {
        "Unknown Encounter".to_string()
    } else {
        raw.trim().chars().take(64).collect()
    };
    TitleCardFallbackBanner {
        slug: safe_slug,
        display_name,
        neutral_subtitle: "Fallback title-card banner (cooked texture unavailable)".to_string(),
        is_boss: false,
        cooked_names_texture: String::new(),
        cooked_bg_texture: String::new(),
        region_map: "Glacial_P".to_string(),
        accent_rgba: [0.85, 0.85, 0.88, 1.0],
        uses_fallback: true,
    }
}

fn sanitize_non_neg_finite(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn sanitize_finite_color4(c: [f32; 4], max_ch: f32) -> [f32; 4] {
    let lim = if max_ch.is_finite() && max_ch > 0.0 {
        max_ch
    } else {
        1.0
    };
    [
        sanitize_non_neg_finite(c[0]).min(lim),
        sanitize_non_neg_finite(c[1]).min(lim),
        sanitize_non_neg_finite(c[2]).min(lim),
        sanitize_non_neg_finite(c[3]).min(1.0),
    ]
}

/// Evaluates the anti-aliased DXT1 silhouette mask alpha ramp
/// (`smoothstep(0.14, 0.32, mask_channel)`; **UNVERIFIED** host calibration, Flaw #26a):
/// - `<= 0.14` (or non-finite): strictly `0.0` (suppresses DXT1 block-compression dark-grey bleed)
/// - `0.23` (midpoint): `0.5` (smooth cubic anti-aliased edge transition)
/// - `>= 0.32`: strictly `1.0` (full opacity without crunchy 1-bit stair-stepping)
pub fn eval_dxt1_mask_alpha(mask_channel: f32) -> f32 {
    if !mask_channel.is_finite() {
        return 0.0;
    }
    smoothstep(DXT1_MASK_ALPHA_MIN, DXT1_MASK_ALPHA_MAX, mask_channel)
}

/// Quantizes [`eval_dxt1_mask_alpha`] to an 8-bit alpha value (`0..=255`; **UNVERIFIED**).
pub fn eval_dxt1_mask_alpha_u8(mask_channel: f32) -> u8 {
    ((eval_dxt1_mask_alpha(mask_channel) * 255.0) + 0.5)
        .floor()
        .clamp(0.0, 255.0) as u8
}

/// Evaluates the anti-aliased DXT1 cutout alpha for a black-keyed sRGB backdrop pixel
/// (`Tex_TCBackgrounds_*`, mirroring [`BACKDROP_SHADER`]; **UNVERIFIED**).
pub fn eval_backdrop_strip_alpha(raw_srgb_rgb: [u8; 3]) -> f32 {
    let peak = f32::from(raw_srgb_rgb[0].max(raw_srgb_rgb[1]).max(raw_srgb_rgb[2])) / 255.0;
    eval_dxt1_mask_alpha(peak)
}

/// Recovers clean un-premultiplied sRGB edge color for a DXT1 cutout pixel blended against a black
/// background (`0, 0, 0`), zeroing RGB when `mask_coverage` is suppressed (`<= 0.14`) and dividing
/// by bounded coverage (`[0.14, 1.0]`) across the anti-aliased transition (**UNVERIFIED**).
pub fn unpremultiply_dxt1_edge_rgb(raw_srgb_rgb: [u8; 3], mask_coverage: f32) -> [u8; 3] {
    if !mask_coverage.is_finite() || eval_dxt1_mask_alpha(mask_coverage) <= 0.0001 {
        return [0, 0, 0];
    }
    let inv_cov = 1.0 / mask_coverage.clamp(DXT1_MASK_ALPHA_MIN, 1.0);
    [
        ((f32::from(raw_srgb_rgb[0]) * inv_cov) + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8,
        ((f32::from(raw_srgb_rgb[1]) * inv_cov) + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8,
        ((f32::from(raw_srgb_rgb[2]) * inv_cov) + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8,
    ]
}

/// CPU reference implementation of `Master_TCTextOverlay` with clean DXT1 alpha-mask suppression
/// and un-premultiplied edge recovery (mirrored 1:1 in [`TCTEXT_SHADER`]; base equation from
/// `RefShaderCache-PC-D3D-SM3.upk` in `RE-Shader-1`, DXT1 smoothstep ramp and edge recovery
/// **UNVERIFIED**):
/// - `opacity = smoothstep(0.14, 0.32, m.b)`
/// - `inv_cov = 1.0 / clamp(m.b, 0.14, 1.0)`; `mr = clamp(m.r * inv_cov, 0, 1)`; `mg = clamp(m.g * inv_cov, 0, 1)`
/// - `base = mix(mr * color_c, mix(color_a, color_b, mr), mg)`
/// - `patch_w = clamp(8.0 * mg^8, 0.0, 1.0)`
/// - `emissive = min(mix(base, patch_color, patch_w), 4.0)`
///
/// Returns linear HDR `[r, g, b, opacity]` with RGB clamped to `[0.0, 4.0]` and opacity in `[0.0, 1.0]`.
pub fn decode_tctext_pixel(raw_rgb: [u8; 3], params: &TcTextOverlayParams) -> [f32; 4] {
    let r = f32::from(raw_rgb[0]) / 255.0;
    let g = f32::from(raw_rgb[1]) / 255.0;
    let b = f32::from(raw_rgb[2]) / 255.0;

    let opacity = eval_dxt1_mask_alpha(b);
    if opacity <= 0.0001 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Un-premultiply color channels by sampled mask coverage so DXT1 block interpolation or linear
    // filtering against black background texels (`B = 0`) never introduces dark halo fringes.
    let inv_cov = 1.0 / b.clamp(DXT1_MASK_ALPHA_MIN, 1.0);
    let mr = (r * inv_cov).clamp(0.0, 1.0);
    let mg = (g * inv_cov).clamp(0.0, 1.0);

    let g2 = mg * mg;
    let g4 = g2 * g2;
    let patch_w = (8.0 * g4 * g4).clamp(0.0, 1.0);

    let mut out = [0.0f32; 3];
    for i in 0..3 {
        let ca = sanitize_non_neg_finite(params.color_a[i]);
        let cb = sanitize_non_neg_finite(params.color_b[i]);
        let cc = sanitize_non_neg_finite(params.color_c[i]);
        let pc = sanitize_non_neg_finite(params.patch_color[i]);
        let ab = ca + (cb - ca) * mr;
        let base = (mr * cc) + (ab - mr * cc) * mg;
        let emissive = base + (pc - base) * patch_w;
        out[i] = if emissive.is_finite() {
            emissive.clamp(0.0, 4.0)
        } else {
            0.0
        };
    }

    [out[0], out[1], out[2], opacity]
}

/// CPU reference implementation of the compiled D3D9 `Master_TitleCard` backdrop dissolve equation
/// (mirrored 1:1 in [`BACKDROP_SHADER`]; disassembled from `RefShaderCache-PC-D3D-SM3.upk` in
/// `RE-Shader-1`, live in-game verification **UNVERIFIED**):
/// `opacity = clamp(p_fade * 4.7 + 0.3 - noise_r, 0.0, 1.0)`.
pub fn eval_titlecard_dissolve_opacity(p_fade: f32, noise_r: f32) -> f32 {
    if !p_fade.is_finite() || !noise_r.is_finite() {
        return 0.0;
    }
    (p_fade * 4.7 + 0.3 - noise_r).clamp(0.0, 1.0)
}

/// CPU reference mirror of [`BACKDROP_SHADER`]'s right-edge fade mask (**UNVERIFIED** host framing):
/// keeps the painted grunge panel intact on the left (`x_norm <= 0.32`), fades smoothly across
/// `0.38..0.47` with organic grunge breakup, and guarantees strict `0.0` at `x_norm >= 0.47` so
/// zero backdrop haze overlaps center-right boss framing (`x_norm ~ 0.49..0.85`).
pub fn eval_backdrop_right_fade(x_norm: f32, uv_x: f32, g_mask: f32) -> f32 {
    if !x_norm.is_finite() || !uv_x.is_finite() || !g_mask.is_finite() {
        return 0.0;
    }
    let g = g_mask.clamp(0.0, 1.0);
    let grunge_edge = 1.0 - smoothstep(0.32, 0.45, x_norm - g * 0.06);
    let screen_right_fade = 1.0 - smoothstep(0.38, 0.47, x_norm);
    let quad_right_fade = 1.0 - smoothstep(0.84, 0.99, uv_x);
    grunge_edge * screen_right_fade * quad_right_fade
}

/// Normalizes a boss identifier or cooked `Prop_TitleCard_02` asset suffix (`KnuckleDragger`,
/// `Knuckledragger`, `BoomBoom`, `CaptainFlint`, `Flynt`, `SirHammerlock`, `HammerLock`,
/// `"knuckle_dragger"`, etc.) into a canonical lowercase boss slug.
pub fn normalize_boss_slug(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let compact: String = trimmed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match compact.as_str() {
        "knuckledragger" | "kd" => return "knuckle_dragger".to_string(),
        "boomboom" | "boombewm" | "boomandbewm" | "boom" | "bewm" => {
            return "boom_bewm".to_string();
        }
        "captainflint" | "captainflynt" | "flynt" | "flint" => {
            return "captain_flynt".to_string();
        }
        "sirhammerlock" | "hammerlock" | "hammerlockr" => return "sir_hammerlock".to_string(),
        "claptrap" | "cl4ptp" | "cl4ptr4p" | "interplanetaryninjassassinclaptrap" => {
            return "claptrap".to_string();
        }
        "moxxi" | "madmoxxi" => return "moxxi".to_string(),
        "marcus" | "marcuskincaid" => return "marcus".to_string(),
        "zed" | "drzed" | "doctorzed" => return "zed".to_string(),
        "scooter" => return "scooter".to_string(),
        "maya" | "siren" => return "maya".to_string(),
        "badmaw" | "badmaw2" => return "bad_maw".to_string(),
        "midgemong" => return "midge_mong".to_string(),
        "docmercy" => return "doc_mercy".to_string(),
        "assassinwot" => return "assassin_wot".to_string(),
        "assassinoney" => return "assassin_oney".to_string(),
        "assassinreeth" => return "assassin_reeth".to_string(),
        "assassinrouf" => return "assassin_rouf".to_string(),
        "madmike" => return "mad_mike".to_string(),
        "w4rd3n" | "warden" => return "warden".to_string(),
        "wilhelm" => return "wilhelm".to_string(),
        _ => {}
    }

    // Generic CamelCase / separator -> lowercase snake_case normalization.
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut prev_is_lower_or_digit = false;
    let mut last_was_sep = true;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_is_lower_or_digit && !last_was_sep {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_is_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            last_was_sep = false;
        } else if !last_was_sep {
            out.push('_');
            prev_is_lower_or_digit = false;
            last_was_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Resolves either a Borderlands 2 install root (`.../Borderlands 2`) or a direct
/// `CookedPCConsole` directory to the usable cooked package folder.
pub fn resolve_cooked_dir(root_or_cooked: &Path) -> Option<PathBuf> {
    if !root_or_cooked.is_dir() {
        return None;
    }
    if let Ok(Some(cooked)) = install::cooked_folder(root_or_cooked) {
        return Some(cooked);
    }
    if install::resolve_child(root_or_cooked, "Core.upk")
        .ok()
        .flatten()
        .is_some()
        || install::resolve_child(root_or_cooked, "Glacial_Dynamic.upk")
            .ok()
            .flatten()
            .is_some()
        || install::resolve_child(root_or_cooked, "Startup.upk")
            .ok()
            .flatten()
            .is_some()
    {
        return Some(root_or_cooked.to_path_buf());
    }
    None
}

/// Extracts the base map stem from a map name (`"Glacial_P"` -> `"Glacial"`,
/// `"SouthernShelf_P.upk"` -> `"SouthernShelf"`).
fn map_stem_for_dynamic(map_name: &str) -> Option<String> {
    let mut stem = map_name.trim();
    if stem.is_empty() {
        return None;
    }
    if let Some(s) = stem.rsplit(['/', '\\']).next() {
        stem = s;
    }
    if let Some(s) = stem.strip_suffix(".upk").or_else(|| stem.strip_suffix(".UPK")) {
        stem = s;
    }
    if let Some(s) = stem
        .strip_suffix("_Dynamic")
        .or_else(|| stem.strip_suffix("_dynamic"))
    {
        stem = s;
    }
    if let Some(s) = stem.strip_suffix("_P").or_else(|| stem.strip_suffix("_p")) {
        stem = s;
    }
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

/// Known map dynamic package hints for early-campaign bosses so lazy lookup hits on the very first
/// package without scanning all `*_Dynamic.upk` files.
fn preferred_dynamic_packages_for_boss(boss_slug: &str) -> &'static [&'static str] {
    match boss_slug {
        "knuckle_dragger" => &["Glacial_Dynamic.upk"],
        "boom_bewm" | "captain_flynt" | "sir_hammerlock" => &["SouthernShelf_Dynamic.upk"],
        "claptrap" => &["Glacial_Dynamic.upk", "SouthernShelf_Dynamic.upk"],
        "maya" => &["Startup.upk", "Glacial_Dynamic.upk"],
        "bad_maw" => &["Frost_Dynamic.upk", "Ice_Dynamic.upk"],
        "midge_mong" => &["Cove_Dynamic.upk", "SouthernShelf_Dynamic.upk"],
        "doc_mercy" => &["Frost_Dynamic.upk"],
        "warden" => &["DamTop_Dynamic.upk", "Dam_Dynamic.upk"],
        "wilhelm" => &["TundraTrain_Dynamic.upk"],
        "marcus" => &["Glacial_Dynamic.upk", "Sanctuary_Dynamic.upk"],
        "moxxi" | "zed" | "scooter" => &["Sanctuary_Dynamic.upk"],
        _ => &[],
    }
}

/// Returns a prioritized, deduplicated list of existing candidate `*_Dynamic.upk` / `Startup.upk`
/// files inside `cooked_dir` to search for `Prop_TitleCard_02` exports.
pub fn candidate_titlecard_packages(
    cooked_dir: &Path,
    active_map: Option<&str>,
    boss_slug: Option<&str>,
) -> Vec<PathBuf> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<PathBuf> = Vec::new();

    let push_named =
        |filename: &str, seen: &mut BTreeSet<String>, out: &mut Vec<PathBuf>| {
            if let Ok(Some(path)) = install::resolve_child(cooked_dir, filename) {
                let key = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if !key.is_empty() && seen.insert(key) {
                    out.push(path);
                }
            }
        };

    if let Some(map_name) = active_map
        && let Some(stem) = map_stem_for_dynamic(map_name)
    {
        push_named(&format!("{stem}_Dynamic.upk"), &mut seen, &mut out);
        push_named(&format!("{stem}_P.upk"), &mut seen, &mut out);
    }

    if let Some(slug) = boss_slug {
        for &pkg_name in preferred_dynamic_packages_for_boss(slug) {
            push_named(pkg_name, &mut seen, &mut out);
        }
    }

    if let Ok(rd) = std::fs::read_dir(cooked_dir) {
        let mut dynamic_files: Vec<(String, PathBuf)> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if lower.ends_with("_dynamic.upk") && !seen.contains(&lower) {
                dynamic_files.push((lower, path));
            }
        }
        dynamic_files.sort_by(|a, b| a.0.cmp(&b.0));
        for (lower, path) in dynamic_files {
            if seen.insert(lower) {
                out.push(path);
            }
        }
    }

    push_named("Startup.upk", &mut seen, &mut out);
    out
}

/// Array typer for `MaterialInstanceConstant` parameter arrays (`TextureParameterValues`,
/// `VectorParameterValues`, `ScalarParameterValues`).
struct TitleCardMaterialTyper;

impl ArrayTyper for TitleCardMaterialTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(ElementType::Struct("TextureParameterValue".into()))
        } else if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(ElementType::Struct("ScalarParameterValue".into()))
        } else {
            None
        }
    }
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

fn path_leaf(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn find_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|f| f.index == 0 && f.name.eq_ignore_ascii_case(name))
        .map(|f| &f.value)
}

fn parse_linear_color_rgba(val: &PropValue) -> Option<[f32; 4]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str, default: f32| match find_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() => v.clamp(0.0, 64.0),
        _ => default,
    };
    let r = match find_struct_field(fields, "R") {
        Some(PropValue::Float(v)) if v.is_finite() => v.clamp(0.0, 64.0),
        _ => return None,
    };
    let g = match find_struct_field(fields, "G") {
        Some(PropValue::Float(v)) if v.is_finite() => v.clamp(0.0, 64.0),
        _ => return None,
    };
    let b = match find_struct_field(fields, "B") {
        Some(PropValue::Float(v)) if v.is_finite() => v.clamp(0.0, 64.0),
        _ => return None,
    };
    let a = comp("A", 1.0);
    Some([r, g, b, a])
}

#[derive(Debug, Default)]
struct ParsedMic {
    scalars: BTreeMap<String, f32>,
    vectors: BTreeMap<String, [f32; 4]>,
    textures: BTreeMap<String, String>,
}

fn parse_mic_parameters(pkg: &Package, exp: i32) -> Option<ParsedMic> {
    let walked = props::read_tagged(pkg, exp, COOKED_PROPERTY_OFFSET, &TitleCardMaterialTyper).ok()?;
    let mut out = ParsedMic::default();
    for entry in &walked.entries {
        if entry.index != 0 {
            continue;
        }
        if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) = find_struct_field(fields, "ParameterValue")
                    && v.is_finite()
                {
                    out.scalars.insert(param_name.to_ascii_lowercase(), *v);
                }
            }
        } else if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(val) = find_struct_field(fields, "ParameterValue")
                    && let Some(rgba) = parse_linear_color_rgba(val)
                {
                    out.vectors.insert(param_name.to_ascii_lowercase(), rgba);
                }
            }
        } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Object(obj_ref)) =
                        find_struct_field(fields, "ParameterValue")
                    && *obj_ref != 0
                    && let Ok(tex_path) = pkg.path_of(*obj_ref)
                {
                    out.textures
                        .insert(param_name.to_ascii_lowercase(), tex_path);
                }
            }
        }
    }
    Some(out)
}

fn apply_mic_to_text_params(mic: &ParsedMic, base: TcTextOverlayParams) -> TcTextOverlayParams {
    let mut p = base;
    if let Some(&v) = mic.vectors.get("p_colora") {
        p.color_a = v;
    }
    if let Some(&v) = mic.vectors.get("p_colorb") {
        p.color_b = v;
    }
    if let Some(&v) = mic.vectors.get("p_colorc") {
        p.color_c = v;
        p.has_color_c_override = true;
    }
    if let Some(&v) = mic.vectors.get("p_patchcolor") {
        p.patch_color = v;
    }
    if let Some(&v) = mic.vectors.get("p_gradcolor") {
        p.grad_color = v;
    }
    if let Some(&s) = mic.scalars.get("p_topbottom") {
        p.top_bottom = s;
    }
    if let Some(&s) = mic.scalars.get("p_rotate") {
        p.rotate = s;
    }
    p
}

fn apply_mic_to_bg_params(mic: &ParsedMic, base: TcBackgroundParams) -> TcBackgroundParams {
    let mut p = base;
    if let Some(&v) = mic.vectors.get("p_splatcolor") {
        p.splat_color = v;
    }
    if let Some(&s) = mic.scalars.get("p_fade") {
        p.fade = s.clamp(0.0, 1.0);
    }
    p
}

fn decode_largest_texture_mip(
    pkg: &Package,
    exp: i32,
    tfc_root: &Path,
) -> Option<DecodedRgbaTexture> {
    let asset = read_texture(pkg, exp, COOKED_PROPERTY_OFFSET, &props::NoArrayTypes, tfc_root).ok()?;
    let mip = asset
        .mips
        .into_iter()
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))?;
    DecodedRgbaTexture::new(mip.width, mip.height, mip.rgba)
}

#[derive(Default)]
struct DiscoveredBossStub {
    names_exp: Option<i32>,
    bg_exp: Option<i32>,
    title_params: Option<TcTextOverlayParams>,
    flavor_params: Option<TcTextOverlayParams>,
    bg_params: Option<TcBackgroundParams>,
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let pbytes = prefix.as_bytes();
    if bytes.len() >= pbytes.len() && bytes[..pbytes.len()].eq_ignore_ascii_case(pbytes) {
        Some(&s[pbytes.len()..])
    } else {
        None
    }
}

fn discover_boss_stubs_in_package(
    pkg: &Package,
) -> (Option<i32>, Option<i32>, BTreeMap<String, DiscoveredBossStub>) {
    let mut shared_grunge_exp: Option<i32> = None;
    let mut smoke_noise_exp: Option<i32> = None;
    let mut tex_by_lower_path: BTreeMap<String, i32> = BTreeMap::new();
    let mut tex_by_lower_leaf: BTreeMap<String, i32> = BTreeMap::new();
    let mut stubs: BTreeMap<String, DiscoveredBossStub> = BTreeMap::new();

    // Pass 1: Index all `Prop_TitleCard_02` `Texture2D` exports and `Tiling_Smoke_Scroller_256_Dif`.
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(pkg, exp).as_deref() != Some("Texture2D") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        let leaf = path_leaf(&path);
        let lower_path = path.to_ascii_lowercase();
        let lower_leaf = leaf.to_ascii_lowercase();

        if !lower_path.contains("prop_titlecard_02")
            && !lower_leaf.starts_with("tex_tcnames_")
            && !lower_leaf.starts_with("tex_tcbackgrounds_")
            && lower_leaf != "tex_tcbackground"
            && lower_leaf != "tiling_smoke_scroller_256_dif"
        {
            continue;
        }

        tex_by_lower_path.insert(lower_path, exp);
        tex_by_lower_leaf.insert(lower_leaf.clone(), exp);

        if lower_leaf == "tex_tcbackground" {
            shared_grunge_exp = Some(exp);
        } else if lower_leaf == "tiling_smoke_scroller_256_dif" {
            smoke_noise_exp = Some(exp);
        } else if let Some(suffix) = strip_ascii_prefix_ignore_case(leaf, "Tex_TCNames_") {
            let slug = normalize_boss_slug(suffix);
            if !slug.is_empty() {
                stubs.entry(slug).or_default().names_exp = Some(exp);
            }
        } else if let Some(suffix) = strip_ascii_prefix_ignore_case(leaf, "Tex_TCBackgrounds_") {
            let slug = normalize_boss_slug(suffix);
            if !slug.is_empty() {
                stubs.entry(slug).or_default().bg_exp = Some(exp);
            }
        }
    }

    let lookup_tex = |tex_path: &str| -> Option<i32> {
        let lp = tex_path.to_ascii_lowercase();
        if let Some(&e) = tex_by_lower_path.get(&lp) {
            return Some(e);
        }
        let ll = path_leaf(tex_path).to_ascii_lowercase();
        tex_by_lower_leaf.get(&ll).copied()
    };

    // Pass 2: Read `Mati_TCText_*` and `Mati_TitleCard_*` `MaterialInstanceConstant` parameters.
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(pkg, exp).as_deref() != Some("MaterialInstanceConstant") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        let leaf = path_leaf(&path);
        let lower_path = path.to_ascii_lowercase();
        let lower_leaf = leaf.to_ascii_lowercase();

        if !lower_path.contains("prop_titlecard_02")
            && !lower_leaf.starts_with("mati_tctext_")
            && !lower_leaf.starts_with("mati_titlecard_")
        {
            continue;
        }

        let Some(mic) = parse_mic_parameters(pkg, exp) else {
            continue;
        };

        if let Some(suffix) = strip_ascii_prefix_ignore_case(leaf, "Mati_TCText_") {
            // Determine whether this MIC targets bottom half (`B` / `p_TopBottom >= 0.5`) or top half (`A`).
            let ends_with_b = suffix.ends_with('B') || suffix.ends_with('b');
            let ends_with_a = suffix.ends_with('A') || suffix.ends_with('a');
            let is_bottom = mic
                .scalars
                .get("p_topbottom")
                .map_or(ends_with_b, |&v| v >= 0.5);
            let stripped_suffix = if ends_with_a || ends_with_b {
                &suffix[..suffix.len().saturating_sub(1)]
            } else {
                suffix
            };

            let slug_from_tex = mic.textures.get("p_mask").and_then(|tp| {
                strip_ascii_prefix_ignore_case(path_leaf(tp), "Tex_TCNames_")
                    .map(normalize_boss_slug)
            });
            let slug = slug_from_tex
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| normalize_boss_slug(stripped_suffix));
            if slug.is_empty() {
                continue;
            }
            let stub = stubs.entry(slug).or_default();
            if let Some(tex_path) = mic.textures.get("p_mask")
                && let Some(tex_exp) = lookup_tex(tex_path)
            {
                stub.names_exp = Some(tex_exp);
            }
            if is_bottom {
                stub.flavor_params = Some(apply_mic_to_text_params(
                    &mic,
                    TcTextOverlayParams::default_flavor(),
                ));
            } else {
                stub.title_params =
                    Some(apply_mic_to_text_params(&mic, TcTextOverlayParams::default()));
            }
        } else if let Some(suffix) = strip_ascii_prefix_ignore_case(leaf, "Mati_TitleCard_") {
            let slug_from_tex = mic.textures.get("p_background").and_then(|tp| {
                strip_ascii_prefix_ignore_case(path_leaf(tp), "Tex_TCBackgrounds_")
                    .map(normalize_boss_slug)
            });
            let slug = slug_from_tex
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| normalize_boss_slug(suffix));
            if slug.is_empty() {
                continue;
            }
            let stub = stubs.entry(slug).or_default();
            if let Some(tex_path) = mic.textures.get("p_background")
                && let Some(tex_exp) = lookup_tex(tex_path)
            {
                stub.bg_exp = Some(tex_exp);
            }
            stub.bg_params = Some(apply_mic_to_bg_params(&mic, TcBackgroundParams::default()));
        }
    }

    (shared_grunge_exp, smoke_noise_exp, stubs)
}

/// Discovers and decodes all `Prop_TitleCard_02` boss title cards inside an opened `Package`.
pub fn discover_titlecards_in_package(
    pkg: &Package,
    tfc_root: &Path,
    package_label: &str,
) -> BTreeMap<String, CookedBossTitleCardAssets> {
    let (shared_grunge_exp, smoke_noise_exp, stubs) = discover_boss_stubs_in_package(pkg);
    let shared_grunge =
        shared_grunge_exp.and_then(|exp| decode_largest_texture_mip(pkg, exp, tfc_root));
    let smoke_noise =
        smoke_noise_exp.and_then(|exp| decode_largest_texture_mip(pkg, exp, tfc_root));

    let mut out = BTreeMap::new();
    for (slug, stub) in stubs {
        let Some(names_exp) = stub.names_exp else {
            continue;
        };
        let Some(names_texture) = decode_largest_texture_mip(pkg, names_exp, tfc_root) else {
            continue;
        };
        let background_texture = stub
            .bg_exp
            .and_then(|exp| decode_largest_texture_mip(pkg, exp, tfc_root));
        out.insert(
            slug.clone(),
            CookedBossTitleCardAssets {
                boss_slug: slug,
                names_texture,
                background_texture,
                shared_grunge_texture: shared_grunge.clone(),
                smoke_noise_texture: smoke_noise.clone(),
                title_params: stub.title_params.unwrap_or_default(),
                flavor_params: stub
                    .flavor_params
                    .unwrap_or_else(TcTextOverlayParams::default_flavor),
                background_params: stub.bg_params.unwrap_or_default(),
                source_package: package_label.to_string(),
            },
        );
    }
    out
}

/// Loads all cooked `Prop_TitleCard_02` boss title cards from the active map's `*_Dynamic.upk`
/// package under `root_or_cooked` (accepting either the Borderlands 2 install root or its
/// `CookedPCConsole` directory).
pub fn load_titlecards_for_map(
    root_or_cooked: &Path,
    map_name: &str,
) -> BTreeMap<String, CookedBossTitleCardAssets> {
    let Some(cooked_dir) = resolve_cooked_dir(root_or_cooked) else {
        return BTreeMap::new();
    };
    let Some(stem) = map_stem_for_dynamic(map_name) else {
        return BTreeMap::new();
    };
    let dynamic_name = format!("{stem}_Dynamic.upk");
    let Ok(Some(pkg_path)) = install::resolve_child(&cooked_dir, &dynamic_name) else {
        return BTreeMap::new();
    };
    let Ok(pkg) = Package::load(&pkg_path) else {
        return BTreeMap::new();
    };
    let label = pkg_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(dynamic_name);
    discover_titlecards_in_package(&pkg, &cooked_dir, &label)
}

/// Lazily finds and decodes the cooked `Prop_TitleCard_02` asset bundle for a single `boss_id`,
/// checking the active map's `*_Dynamic.upk` first, then preferred boss packages, then remaining
/// `*_Dynamic.upk` / `Startup.upk` packages. Only decodes `Texture2D` mips for the matched boss.
pub fn load_boss_titlecard(
    root_or_cooked: &Path,
    active_map: Option<&str>,
    boss_id: &str,
) -> Option<CookedBossTitleCardAssets> {
    let target_slug = normalize_boss_slug(boss_id);
    if target_slug.is_empty() {
        return None;
    }
    let cooked_dir = resolve_cooked_dir(root_or_cooked)?;
    let candidates = candidate_titlecard_packages(&cooked_dir, active_map, Some(&target_slug));
    for pkg_path in candidates {
        let Ok(pkg) = Package::load(&pkg_path) else {
            continue;
        };
        let (shared_grunge_exp, smoke_noise_exp, mut stubs) = discover_boss_stubs_in_package(&pkg);
        let Some(stub) = stubs.remove(&target_slug) else {
            continue;
        };
        let Some(names_exp) = stub.names_exp else {
            continue;
        };
        let Some(names_texture) = decode_largest_texture_mip(&pkg, names_exp, &cooked_dir) else {
            continue;
        };
        let background_texture = stub
            .bg_exp
            .and_then(|exp| decode_largest_texture_mip(&pkg, exp, &cooked_dir));
        let shared_grunge_texture = shared_grunge_exp
            .and_then(|exp| decode_largest_texture_mip(&pkg, exp, &cooked_dir));
        let smoke_noise_texture = smoke_noise_exp
            .and_then(|exp| decode_largest_texture_mip(&pkg, exp, &cooked_dir));
        let source_package = pkg_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Some(CookedBossTitleCardAssets {
            boss_slug: target_slug,
            names_texture,
            background_texture,
            shared_grunge_texture,
            smoke_noise_texture,
            title_params: stub.title_params.unwrap_or_default(),
            flavor_params: stub
                .flavor_params
                .unwrap_or_else(TcTextOverlayParams::default_flavor),
            background_params: stub.bg_params.unwrap_or_default(),
            source_package,
        });
    }
    None
}

// ============================================================================
// GPU Compositor (`wgpu`) for Real Cooked `Prop_TitleCard_02` Textures
// ============================================================================

const SOLID_BAR_SHADER: &str = r#"
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.position = vec4<f32>(pos, 0.0, 1.0);
    out.color = color;
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_linear_target(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}

@fragment
fn fs_srgb_target(in: VsOut) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(
        lin_to_srgb_ch(in.color.r),
        lin_to_srgb_ch(in.color.g),
        lin_to_srgb_ch(in.color.b),
    );
    return vec4<f32>(rgb, in.color.a);
}
"#;

const BACKDROP_SHADER: &str = r#"
struct BackdropUniform {
    // xy = center_px, zw = half_size_px
    rect: vec4<f32>,
    // xy = inv_viewport, z = alpha, w = has_grunge (1.0 or 0.0)
    view: vec4<f32>,
    // xyz = p_SplatColor linear, w = fade
    splat_color: vec4<f32>,
};

@group(0) @binding(0) var bg_tex: texture_2d<f32>;
@group(0) @binding(1) var grunge_tex: texture_2d<f32>;
@group(0) @binding(2) var smoke_tex: texture_2d<f32>;
@group(0) @binding(3) var tex_sampler: sampler;
@group(0) @binding(4) var smoke_sampler: sampler;
@group(0) @binding(5) var<uniform> u: BackdropUniform;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let c = corners[vid];
    let px = u.rect.x + c.x * u.rect.z;
    let py = u.rect.y + c.y * u.rect.w;
    let ndc_x = px * u.view.x * 2.0 - 1.0;
    let ndc_y = 1.0 - py * u.view.y * 2.0;

    var out: VsOut;
    out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, c.y * 0.5 + 0.5);
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}

fn eval_backdrop(uv: vec2<f32>, x_norm: f32) -> vec4<f32> {
    let bg = textureSample(bg_tex, tex_sampler, uv);
    let grunge = textureSample(grunge_tex, tex_sampler, uv);
    let noise_r = textureSample(smoke_tex, smoke_sampler, uv).r;
    let g_mask = grunge.g * u.view.w;

    // `Tex_TCBackgrounds_<Boss>` is a DXT1 slanted comic panel with black top/bottom margins:
    // apply the anti-aliased `smoothstep(0.14, 0.32, ...)` ramp in sRGB peak luma (UNVERIFIED)
    // so dark DXT1 block bleed (`0.05..0.14`) in outer triangles drops strictly to alpha 0.0.
    let strip_srgb = lin_to_srgb_ch(max(bg.r, max(bg.g, bg.b)));
    let strip_a = smoothstep(0.14, 0.32, strip_srgb);

    // Organic torn/splat right edge fading smoothly across `x_norm = 0.38..0.47` so the grunge
    // splash panel terminates cleanly to `alpha = 0.0` before center-right live 3D boss framing
    // (`x_norm ~ 0.49..0.85`; UNVERIFIED host framing).
    let grunge_edge = 1.0 - smoothstep(0.32, 0.45, x_norm - g_mask * 0.06);
    let screen_right_fade = 1.0 - smoothstep(0.38, 0.47, x_norm);
    let quad_right_fade = 1.0 - smoothstep(0.84, 0.99, uv.x);
    let right_fade = grunge_edge * screen_right_fade * quad_right_fade;
    let vert_fade = smoothstep(0.0, 0.06, uv.y) * (1.0 - smoothstep(0.94, 1.0, uv.y));
    let edge_a = strip_a * right_fade * vert_fade;

    // Un-premultiply black-keyed panel edge RGB and route exterior grunge splats purely through
    // `u.splat_color.rgb` so black margin pixels never bleed dark halos around splat borders.
    let edge_unpremul = max(mix(strip_a, 1.0, 0.25), 0.25);
    let bg_clean = min(bg.rgb / edge_unpremul, vec3<f32>(1.0));
    let splat_w = smoothstep(0.35, 0.88, g_mask) * (0.35 + 0.45 * (1.0 - strip_a * 0.5));
    let tint_mix = clamp(splat_w * 0.55 + (1.0 - strip_a), 0.0, 1.0);
    let rgb = mix(bg_clean, u.splat_color.rgb, tint_mix);

    // Exact compiled D3D9 `Master_TitleCard` dissolve equation (`RE-Shader-1`):
    // `Tiling_Smoke_Scroller_256_Dif.r` (or fallback `Tex_TCBackground.r`).
    let p_fade = u.view.z * u.splat_color.w;
    let dissolve_opacity = clamp(p_fade * 4.7 + 0.3 - noise_r, 0.0, 1.0);
    let alpha = clamp(max(edge_a * 0.92, splat_w * right_fade * vert_fade * 0.78), 0.0, 0.95)
        * dissolve_opacity;
    return vec4<f32>(rgb, alpha);
}

@fragment
fn fs_linear_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_backdrop(in.uv, in.position.x * u.view.x);
    if (c.a <= 0.002) {
        discard;
    }
    return c;
}

@fragment
fn fs_srgb_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_backdrop(in.uv, in.position.x * u.view.x);
    if (c.a <= 0.002) {
        discard;
    }
    let rgb = vec3<f32>(lin_to_srgb_ch(c.r), lin_to_srgb_ch(c.g), lin_to_srgb_ch(c.b));
    return vec4<f32>(rgb, c.a);
}
"#;

const TCTEXT_SHADER: &str = r#"
struct TextOverlayUniform {
    // xy = center_px, zw = half_size_px
    rect: vec4<f32>,
    // xy = inv_viewport, z = cos_angle, w = sin_angle
    xform: vec4<f32>,
    // x = v0, y = v1, z = alpha, w = unused
    uv_alpha: vec4<f32>,
    // Linear material parameters from `Mati_TCText_*A/B`
    color_a: vec4<f32>,
    color_b: vec4<f32>,
    color_c: vec4<f32>,
    patch_color: vec4<f32>,
};

@group(0) @binding(0) var names_tex: texture_2d<f32>;
@group(0) @binding(1) var tex_sampler: sampler;
@group(0) @binding(2) var<uniform> u: TextOverlayUniform;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let c = corners[vid];
    let lx = c.x * u.rect.z;
    let ly = c.y * u.rect.w;
    let rx = lx * u.xform.z - ly * u.xform.w;
    let ry = lx * u.xform.w + ly * u.xform.z;
    let px = u.rect.x + rx;
    let py = u.rect.y + ry;
    let ndc_x = px * u.xform.x * 2.0 - 1.0;
    let ndc_y = 1.0 - py * u.xform.y * 2.0;

    let vn = c.y * 0.5 + 0.5;
    var out: VsOut;
    out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, mix(u.uv_alpha.x, u.uv_alpha.y, vn));
    return out;
}

const DXT1_MASK_ALPHA_MIN: f32 = 0.14;
const DXT1_MASK_ALPHA_MAX: f32 = 0.32;

fn eval_tctext(uv: vec2<f32>) -> vec4<f32> {
    let m = textureSample(names_tex, tex_sampler, uv);
    // Crisp anti-aliased DXT1 silhouette ramp (UNVERIFIED host calibration; Flaw #26a):
    // suppresses DXT1 block-compression dark-grey bleed (`<= 0.14`) to 0.0 and smoothly
    // transitions edge opacity across `0.14..0.32` without 1-bit fringes or rectangular halos.
    let mask_alpha = smoothstep(DXT1_MASK_ALPHA_MIN, DXT1_MASK_ALPHA_MAX, m.b);
    let opacity = mask_alpha * u.uv_alpha.z;
    if (opacity <= 0.002) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    // Un-premultiply R/G against sampled mask coverage so DXT1 block interpolation and bilinear
    // filtering against black background texels (`B = 0`) keep clean edge RGB without dark halos.
    let inv_cov = 1.0 / clamp(m.b, DXT1_MASK_ALPHA_MIN, 1.0);
    let mr = clamp(m.r * inv_cov, 0.0, 1.0);
    let mg = clamp(m.g * inv_cov, 0.0, 1.0);
    // Compiled D3D9 `Master_TCTextOverlay` equation (`RE-Shader-1`) on un-premultiplied channels:
    let base = mix(mr * u.color_c.rgb, mix(u.color_a.rgb, u.color_b.rgb, mr), mg);
    let g2 = mg * mg;
    let g4 = g2 * g2;
    let patch_w = clamp(8.0 * g4 * g4, 0.0, 1.0);
    let emissive = min(mix(base, u.patch_color.rgb, patch_w), vec3<f32>(4.0));
    return vec4<f32>(max(emissive, vec3<f32>(0.0)), opacity);
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_linear_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_tctext(in.uv);
    if (c.a <= 0.002) {
        discard;
    }
    return c;
}

@fragment
fn fs_srgb_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_tctext(in.uv);
    if (c.a <= 0.002) {
        discard;
    }
    let rgb = vec3<f32>(lin_to_srgb_ch(c.r), lin_to_srgb_ch(c.g), lin_to_srgb_ch(c.b));
    return vec4<f32>(rgb, c.a);
}
"#;

const SOLID_VERTEX_STRIDE: u64 = 24;
const MAX_BAR_RECTS: usize = 4;
const BACKDROP_UNIFORM_BYTES: usize = 48;
const TEXT_UNIFORM_BYTES: usize = 112;

fn push_f32_le(buf: &mut Vec<u8>, v: f32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn pack_vec4_array<const N: usize>(vecs: [[f32; 4]; N]) -> Vec<u8> {
    let mut out = Vec::with_capacity(N * 16);
    for v in vecs {
        for c in v {
            push_f32_le(&mut out, c);
        }
    }
    out
}

fn upload_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    tex: &DecodedRgbaTexture,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let size = wgpu::Extent3d {
        width: tex.width,
        height: tex.height,
        depth_or_array_layers: 1,
    };
    let gpu_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &gpu_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &tex.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(tex.width * 4),
            rows_per_image: Some(tex.height),
        },
        size,
    );
    let view = gpu_tex.create_view(&wgpu::TextureViewDescriptor::default());
    (gpu_tex, view)
}

fn srgb_u8_to_linear(v: u8) -> f32 {
    let c = f64::from(v) / 255.0;
    let lin = if c <= 0.04045 {
        c / 12.92
    } else {
        pow_f64((c + 0.055) / 1.055, 2.4)
    };
    lin as f32
}

struct GpuBossTitleCard {
    _names_tex: wgpu::Texture,
    _bg_tex: Option<wgpu::Texture>,
    _grunge_tex: Option<wgpu::Texture>,
    _smoke_tex: Option<wgpu::Texture>,
    backdrop_bind_group: Option<wgpu::BindGroup>,
    title_bind_group: wgpu::BindGroup,
    flavor_bind_group: wgpu::BindGroup,
    has_grunge: bool,
    title_params: TcTextOverlayParams,
    flavor_params: TcTextOverlayParams,
    bg_params: TcBackgroundParams,
}

/// Dedicated lightweight `wgpu` compositor for real cooked `Prop_TitleCard_02` boss intro title
/// cards (letterbox bars, slanted comic grunge backdrop, and channel-decoded `Tex_TCNames_*`
/// title + flavor-text artwork).
pub struct TitleCardTextureRenderer {
    solid_pipeline: wgpu::RenderPipeline,
    backdrop_pipeline: wgpu::RenderPipeline,
    backdrop_bgl: wgpu::BindGroupLayout,
    text_pipeline: wgpu::RenderPipeline,
    text_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    smoke_sampler: wgpu::Sampler,
    bar_vertices: wgpu::Buffer,
    backdrop_uniform: wgpu::Buffer,
    title_uniform: wgpu::Buffer,
    flavor_uniform: wgpu::Buffer,
    _fallback_grunge_tex: wgpu::Texture,
    fallback_grunge_view: wgpu::TextureView,
    cooked_dir: Option<PathBuf>,
    active_map: Option<String>,
    bosses: BTreeMap<String, GpuBossTitleCard>,
    attempted_slugs: BTreeSet<String>,
}

impl TitleCardTextureRenderer {
    /// Builds the `wgpu` pipelines and uniform buffers targeting `target_format` (handles both
    /// sRGB swapchains and linear offscreen test targets).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        cooked_dir: Option<PathBuf>,
    ) -> Self {
        let fragment_entry = if target_format.is_srgb() {
            "fs_linear_target"
        } else {
            "fs_srgb_target"
        };

        let solid_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host titlecard solid bar shader"),
            source: wgpu::ShaderSource::Wgsl(SOLID_BAR_SHADER.into()),
        });
        let solid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host titlecard solid bar layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let solid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host titlecard solid bar pipeline"),
            layout: Some(&solid_layout),
            vertex: wgpu::VertexState {
                module: &solid_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: SOLID_VERTEX_STRIDE,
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
                module: &solid_shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let backdrop_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host titlecard backdrop shader"),
            source: wgpu::ShaderSource::Wgsl(BACKDROP_SHADER.into()),
        });
        let backdrop_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host titlecard backdrop bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(BACKDROP_UNIFORM_BYTES as u64),
                    },
                    count: None,
                },
            ],
        });
        let backdrop_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host titlecard backdrop layout"),
            bind_group_layouts: &[Some(&backdrop_bgl)],
            immediate_size: 0,
        });
        let backdrop_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host titlecard backdrop pipeline"),
            layout: Some(&backdrop_layout),
            vertex: wgpu::VertexState {
                module: &backdrop_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &backdrop_shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host titlecard tctext shader"),
            source: wgpu::ShaderSource::Wgsl(TCTEXT_SHADER.into()),
        });
        let text_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host titlecard tctext bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(TEXT_UNIFORM_BYTES as u64),
                    },
                    count: None,
                },
            ],
        });
        let text_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host titlecard tctext layout"),
            bind_group_layouts: &[Some(&text_bgl)],
            immediate_size: 0,
        });
        let text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host titlecard tctext pipeline"),
            layout: Some(&text_layout),
            vertex: wgpu::VertexState {
                module: &text_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &text_shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ow-host titlecard linear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let smoke_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ow-host titlecard smoke repeat sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let bar_vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host titlecard bar vertices"),
            size: (MAX_BAR_RECTS as u64) * 6 * SOLID_VERTEX_STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let backdrop_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host titlecard backdrop uniform"),
            size: BACKDROP_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let title_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host titlecard title uniform"),
            size: TEXT_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let flavor_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host titlecard flavor uniform"),
            size: TEXT_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let fallback_grunge = DecodedRgbaTexture {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        let (fallback_grunge_tex, fallback_grunge_view) = upload_rgba_texture(
            device,
            queue,
            "ow-host titlecard fallback grunge",
            &fallback_grunge,
            wgpu::TextureFormat::Rgba8Unorm,
        );

        Self {
            solid_pipeline,
            backdrop_pipeline,
            backdrop_bgl,
            text_pipeline,
            text_bgl,
            sampler,
            smoke_sampler,
            bar_vertices,
            backdrop_uniform,
            title_uniform,
            flavor_uniform,
            _fallback_grunge_tex: fallback_grunge_tex,
            fallback_grunge_view,
            cooked_dir,
            active_map: None,
            bosses: BTreeMap::new(),
            attempted_slugs: BTreeSet::new(),
        }
    }

    /// Updates the active map name hint (e.g. `"Glacial_P"`) prioritized during lazy UPK lookup.
    pub fn set_active_map(&mut self, map_name: Option<String>) {
        if self.active_map != map_name {
            self.active_map = map_name;
            self.attempted_slugs.clear();
        }
    }

    /// Uploads a decoded [`CookedBossTitleCardAssets`] bundle onto the GPU (usable for both real
    /// UPK assets and synthetic tests).
    pub fn upload_boss(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &CookedBossTitleCardAssets,
    ) {
        let slug = normalize_boss_slug(&assets.boss_slug);
        if slug.is_empty() {
            return;
        }
        // `Tex_TCNames_*` is a linear channel-packed mask texture (`B` = alpha, `G` = luminance/patch).
        let (names_tex, names_view) = upload_rgba_texture(
            device,
            queue,
            &format!("titlecard_names_{slug}"),
            &assets.names_texture,
            wgpu::TextureFormat::Rgba8Unorm,
        );

        let title_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host titlecard title bg"),
            layout: &self.text_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&names_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.title_uniform.as_entire_binding(),
                },
            ],
        });
        let flavor_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host titlecard flavor bg"),
            layout: &self.text_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&names_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.flavor_uniform.as_entire_binding(),
                },
            ],
        });

        let (bg_tex, grunge_tex, smoke_tex, backdrop_bind_group, has_grunge) =
            if let Some(ref bg) = assets.background_texture {
                // `Tex_TCBackgrounds_*` is color artwork encoded in sRGB.
                let (bt, bv) = upload_rgba_texture(
                    device,
                    queue,
                    &format!("titlecard_bg_{slug}"),
                    bg,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                );
                let (gt, gv, has_g) = if let Some(ref gr) = assets.shared_grunge_texture {
                    // `Tex_TCBackground` is linear mask data (`G` = paint splats, `R` = fallback noise).
                    let (t, v) = upload_rgba_texture(
                        device,
                        queue,
                        &format!("titlecard_grunge_{slug}"),
                        gr,
                        wgpu::TextureFormat::Rgba8Unorm,
                    );
                    (Some(t), Some(v), true)
                } else {
                    (None, None, false)
                };
                let (st, sv) = if let Some(ref sm) = assets.smoke_noise_texture {
                    // `Tiling_Smoke_Scroller_256_Dif` is linear dissolve noise (`R` channel).
                    let (t, v) = upload_rgba_texture(
                        device,
                        queue,
                        &format!("titlecard_smoke_{slug}"),
                        sm,
                        wgpu::TextureFormat::Rgba8Unorm,
                    );
                    (Some(t), Some(v))
                } else {
                    (None, None)
                };
                let grunge_ref = gv.as_ref().unwrap_or(&self.fallback_grunge_view);
                let smoke_ref = sv.as_ref().unwrap_or(grunge_ref);
                let bbg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ow-host titlecard backdrop bg"),
                    layout: &self.backdrop_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&bv),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(grunge_ref),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(smoke_ref),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.smoke_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: self.backdrop_uniform.as_entire_binding(),
                        },
                    ],
                });
                (Some(bt), gt, st, Some(bbg), has_g)
            } else {
                (None, None, None, None, false)
            };

        self.attempted_slugs.insert(slug.clone());
        self.bosses.insert(
            slug,
            GpuBossTitleCard {
                _names_tex: names_tex,
                _bg_tex: bg_tex,
                _grunge_tex: grunge_tex,
                _smoke_tex: smoke_tex,
                backdrop_bind_group,
                title_bind_group,
                flavor_bind_group,
                has_grunge,
                title_params: assets.title_params,
                flavor_params: assets.flavor_params,
                bg_params: assets.background_params,
            },
        );
    }

    /// Returns `true` if GPU title-card textures are already uploaded for `boss_id`.
    pub fn has_boss(&self, boss_id: &str) -> bool {
        let slug = normalize_boss_slug(boss_id);
        !slug.is_empty() && self.bosses.contains_key(&slug)
    }

    /// Ensures cooked `Prop_TitleCard_02` textures are loaded and uploaded for `boss_id`, lazily
    /// reading from `cooked_dir` at most once per boss slug. Returns `true` when ready to draw.
    pub fn ensure_boss_loaded(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        boss_id: &str,
    ) -> bool {
        let slug = normalize_boss_slug(boss_id);
        if slug.is_empty() {
            return false;
        }
        if self.bosses.contains_key(&slug) {
            return true;
        }
        if !self.attempted_slugs.insert(slug.clone()) {
            return false;
        }
        let Some(ref cooked_dir) = self.cooked_dir else {
            return false;
        };
        let Some(assets) = load_boss_titlecard(cooked_dir, self.active_map.as_deref(), &slug)
        else {
            return false;
        };
        self.upload_boss(device, queue, &assets);
        self.bosses.contains_key(&slug)
    }

    /// Composites the active boss's cooked `Prop_TitleCard_02` title card directly onto `target`
    /// (`LoadOp::Load`, standard alpha blending) in one render pass. Returns `true` if drawn, or
    /// `false` if no cooked asset is loaded for `card.boss_id` (caller keeps `$WillowCompact`
    /// fallback intact).
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        card: &BossIntroCardView,
    ) -> bool {
        if size.0 == 0 || size.1 == 0 {
            return false;
        }
        let slug = normalize_boss_slug(&card.boss_id);
        let Some(gpu_boss) = self.bosses.get(&slug) else {
            return false;
        };

        let choreo = compute_choreography(card.progress);
        let w = size.0 as f32;
        let h = size.1 as f32;
        let inv_w = 1.0 / w;
        let inv_h = 1.0 / h;

        let draw_backdrop =
            choreo.backdrop_alpha > 0.002 && gpu_boss.backdrop_bind_group.is_some();
        if draw_backdrop {
            let cx = (0.28 + choreo.backdrop_offset_x) * w;
            let cy = 0.62 * h;
            let hw = 0.30 * w;
            let hh = 0.25 * h;
            let safe_splat = sanitize_finite_color4(gpu_boss.bg_params.splat_color, 4.0);
            let safe_fade = if gpu_boss.bg_params.fade.is_finite() {
                gpu_boss.bg_params.fade.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let bytes = pack_vec4_array([
                [cx, cy, hw, hh],
                [
                    inv_w,
                    inv_h,
                    choreo.backdrop_alpha,
                    if gpu_boss.has_grunge { 1.0 } else { 0.0 },
                ],
                [safe_splat[0], safe_splat[1], safe_splat[2], safe_fade],
            ]);
            queue.write_buffer(&self.backdrop_uniform, 0, &bytes);
        }

        if choreo.title_visible {
            // Tightened left-column title quad (`UNVERIFIED` host framing): even at peak kinetic
            // creep (`hold_u = 1.0`), the full rotated quad terminates at `x_norm <= 0.474`
            // (`x <= 607 px` at `1280px`), staying cleanly clear of the right-half boss silhouette.
            let quad_w = 0.39 * w;
            let quad_h = (quad_w * 0.5).min(0.42 * h);
            let cx = (0.205 + choreo.title_offset_x) * w;
            let cy = 0.525 * h;
            let rad = f64::from(choreo.title_slant_deg).to_radians();
            let cos_a = cos_f64(rad) as f32;
            let sin_a = sin_f64(rad) as f32;
            let bytes = pack_vec4_array([
                [cx, cy, quad_w * 0.5, quad_h * 0.5],
                [inv_w, inv_h, cos_a, sin_a],
                [0.0, 0.5, choreo.title_alpha, 0.0],
                sanitize_finite_color4(gpu_boss.title_params.color_a, 4.0),
                sanitize_finite_color4(gpu_boss.title_params.color_b, 4.0),
                sanitize_finite_color4(gpu_boss.title_params.color_c, 4.0),
                sanitize_finite_color4(gpu_boss.title_params.patch_color, 4.0),
            ]);
            queue.write_buffer(&self.title_uniform, 0, &bytes);
        }

        if choreo.flavor_visible {
            // Tightened left-column flavor quad (`UNVERIFIED` host framing): full rotated quad
            // stays `<= 0.451` (`<= 577 px` at `1280px`) across the entire hold.
            let quad_w = 0.35 * choreo.flavor_scale * w;
            let quad_h = (quad_w * 0.5).min(0.36 * h);
            let cx = (0.235 + choreo.flavor_offset_x) * w;
            let cy = 0.705 * h;
            let rad = f64::from(choreo.flavor_slant_deg).to_radians();
            let cos_a = cos_f64(rad) as f32;
            let sin_a = sin_f64(rad) as f32;
            let bytes = pack_vec4_array([
                [cx, cy, quad_w * 0.5, quad_h * 0.5],
                [inv_w, inv_h, cos_a, sin_a],
                [0.5, 1.0, choreo.flavor_alpha, 0.0],
                sanitize_finite_color4(gpu_boss.flavor_params.color_a, 4.0),
                sanitize_finite_color4(gpu_boss.flavor_params.color_b, 4.0),
                sanitize_finite_color4(gpu_boss.flavor_params.color_c, 4.0),
                sanitize_finite_color4(gpu_boss.flavor_params.patch_color, 4.0),
            ]);
            queue.write_buffer(&self.flavor_uniform, 0, &bytes);
        }

        let bar_h_px = (choreo.bar_height_frac * h).max(0.0);
        let draw_bars = bar_h_px >= 0.5;
        let mut bar_vert_count = 0u32;
        if draw_bars {
            let bar_lin = [
                srgb_u8_to_linear(8),
                srgb_u8_to_linear(8),
                srgb_u8_to_linear(10),
                1.0,
            ];
            let safe_splat = sanitize_finite_color4(gpu_boss.bg_params.splat_color, 1.0);
            let rule_lin = [
                safe_splat[0],
                safe_splat[1],
                safe_splat[2],
                0.85 * choreo.backdrop_alpha,
            ];
            let rule_h = (h * 0.003).clamp(1.5, 3.0);
            let rects = [
                (0.0, 0.0, w, bar_h_px, bar_lin),
                (0.0, h - bar_h_px, w, h, bar_lin),
                (0.0, bar_h_px, w, bar_h_px + rule_h, rule_lin),
                (0.0, h - bar_h_px - rule_h, w, h - bar_h_px, rule_lin),
            ];
            let mut vbuf = Vec::with_capacity(MAX_BAR_RECTS * 6 * (SOLID_VERTEX_STRIDE as usize));
            for (x0, y0, x1, y1, col) in rects {
                let nx0 = x0 * inv_w * 2.0 - 1.0;
                let nx1 = x1 * inv_w * 2.0 - 1.0;
                let ny0 = 1.0 - y0 * inv_h * 2.0;
                let ny1 = 1.0 - y1 * inv_h * 2.0;
                let pts = [
                    [nx0, ny0],
                    [nx1, ny0],
                    [nx1, ny1],
                    [nx0, ny0],
                    [nx1, ny1],
                    [nx0, ny1],
                ];
                for p in pts {
                    push_f32_le(&mut vbuf, p[0]);
                    push_f32_le(&mut vbuf, p[1]);
                    push_f32_le(&mut vbuf, col[0]);
                    push_f32_le(&mut vbuf, col[1]);
                    push_f32_le(&mut vbuf, col[2]);
                    push_f32_le(&mut vbuf, col[3]);
                }
                bar_vert_count += 6;
            }
            queue.write_buffer(&self.bar_vertices, 0, &vbuf);
        }

        if !draw_backdrop && !choreo.title_visible && !choreo.flavor_visible && !draw_bars {
            return true;
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ow-host cooked boss titlecard pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });

        if draw_backdrop && let Some(ref bbg) = gpu_boss.backdrop_bind_group {
            pass.set_pipeline(&self.backdrop_pipeline);
            pass.set_bind_group(0, bbg, &[]);
            pass.draw(0..6, 0..1);
        }
        if choreo.title_visible {
            pass.set_pipeline(&self.text_pipeline);
            pass.set_bind_group(0, &gpu_boss.title_bind_group, &[]);
            pass.draw(0..6, 0..1);
        }
        if choreo.flavor_visible {
            pass.set_pipeline(&self.text_pipeline);
            pass.set_bind_group(0, &gpu_boss.flavor_bind_group, &[]);
            pass.draw(0..6, 0..1);
        }
        if draw_bars && bar_vert_count > 0 {
            pass.set_pipeline(&self.solid_pipeline);
            pass.set_vertex_buffer(0, self.bar_vertices.slice(..));
            pass.draw(0..bar_vert_count, 0..1);
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::BossIntroCardTheme;

    #[test]
    fn boss_slug_normalization_matches_cooked_asset_names() {
        assert_eq!(normalize_boss_slug("KnuckleDragger"), "knuckle_dragger");
        assert_eq!(normalize_boss_slug("Knuckledragger"), "knuckle_dragger");
        assert_eq!(normalize_boss_slug("knuckle_dragger"), "knuckle_dragger");
        assert_eq!(normalize_boss_slug("BoomBoom"), "boom_bewm");
        assert_eq!(normalize_boss_slug("boom_bewm"), "boom_bewm");
        assert_eq!(normalize_boss_slug("CaptainFlint"), "captain_flynt");
        assert_eq!(normalize_boss_slug("CaptainFlynt"), "captain_flynt");
        assert_eq!(normalize_boss_slug("Flynt"), "captain_flynt");
        assert_eq!(normalize_boss_slug("captain_flynt"), "captain_flynt");
        assert_eq!(normalize_boss_slug("SirHammerlock"), "sir_hammerlock");
        assert_eq!(normalize_boss_slug("HammerLock"), "sir_hammerlock");
        assert_eq!(normalize_boss_slug("BadMaw2"), "bad_maw");
        assert_eq!(normalize_boss_slug("SynthBossAlpha"), "synth_boss_alpha");
        assert_eq!(normalize_boss_slug("  "), "");
    }

    #[test]
    fn master_tctext_overlay_channel_decoding_handles_mask_ink_body_and_patch() {
        let params = TcTextOverlayParams {
            color_a: [1.0, 0.2, 0.0, 1.0],
            color_b: [0.0, 1.0, 0.0, 1.0],
            color_c: [0.25, 0.5, 0.75, 1.0],
            patch_color: [0.95, 0.98, 1.0, 1.0],
            ..TcTextOverlayParams::default()
        };

        // Outside artwork (`B = 0`) and DXT1 dark-grey noise (`B <= 0.14` => `<= 35`): strictly 0.
        let outside = decode_tctext_pixel([0, 0, 0], &params);
        assert_eq!(outside[3], 0.0, "zero blue channel must decode to alpha 0");
        let dxt1_noise = decode_tctext_pixel([0, 12, 35], &params);
        assert_eq!(
            dxt1_noise,
            [0.0, 0.0, 0.0, 0.0],
            "DXT1 bleed <= 0.14 must suppress to zero RGBA"
        );

        // Midpoint of smoothstep ramp (`B = 59` => `0.2314` in `0.14..0.32`): smooth mid-alpha
        // with un-premultiplied RGB color recovery (no dark halo).
        let mid_alpha = decode_tctext_pixel([0, 30, 59], &params);
        assert!(
            mid_alpha[3] > 0.45 && mid_alpha[3] < 0.60,
            "mid ramp blue channel must decode to smooth mid alpha, got {:?}",
            mid_alpha[3]
        );
        assert!(
            mid_alpha[0] > 0.45,
            "un-premultiplied mid-edge pixel must retain vibrant color_a red, got {:?}",
            mid_alpha[0]
        );

        // Upper ramp knee and above (`B = 82` => `0.3216`, `B = 128`): full opacity `1.0`.
        let upper_knee = decode_tctext_pixel([0, 128, 82], &params);
        assert!((upper_knee[3] - 1.0).abs() < 1e-5);
        let half_blue = decode_tctext_pixel([0, 128, 128], &params);
        assert!((half_blue[3] - 1.0).abs() < 1e-5);

        // Ink outline (`B = 255, G = 0, R = 0`): exact `[0, 0, 0, 1]`.
        let outline = decode_tctext_pixel([0, 0, 255], &params);
        assert!((outline[3] - 1.0).abs() < 1e-5, "full blue channel must be opaque");
        assert!(outline[0].abs() < 1e-5 && outline[1].abs() < 1e-5 && outline[2].abs() < 1e-5);

        // Secondary ink (`B = 255, G = 0, R = 255`): exact `m.r * color_c`.
        let sec_ink = decode_tctext_pixel([255, 0, 255], &params);
        assert!((sec_ink[0] - 0.25).abs() < 1e-5);
        assert!((sec_ink[1] - 0.50).abs() < 1e-5);
        assert!((sec_ink[2] - 0.75).abs() < 1e-5);

        // Painted letter body (`B = 255, G = 128, R = 0`): verify exact `8 * G^8` patch weight!
        let g = 128.0 / 255.0_f32;
        let g2 = g * g;
        let g4 = g2 * g2;
        let expected_patch_w = (8.0 * g4 * g4).clamp(0.0, 1.0);
        let body = decode_tctext_pixel([0, 128, 255], &params);
        for i in 0..3 {
            let base = g * params.color_a[i];
            let expected = base + (params.patch_color[i] - base) * expected_patch_w;
            assert!(
                (body[i] - expected).abs() < 1e-5,
                "channel {i}: got {}, expected {expected}",
                body[i]
            );
        }

        // High-G duct-tape patch (`G = 204 => 0.8 => 8 * 0.8^8 = 1.342 => patch_w = 1.0`):
        // strictly equals `p_patchColor`!
        let patch_80 = decode_tctext_pixel([0, 204, 255], &params);
        assert!((patch_80[3] - 1.0).abs() < 1e-5);
        for i in 0..3 {
            assert!((patch_80[i] - params.patch_color[i]).abs() < 1e-5);
        }

        // Secondary mask (`B = 255, G = 128, R = 255`): mixes `color_c` (at G=0) and `color_b` (at G=1).
        let secondary = decode_tctext_pixel([255, 128, 255], &params);
        for i in 0..3 {
            let base = params.color_c[i] + (params.color_b[i] - params.color_c[i]) * g;
            let expected = base + (params.patch_color[i] - base) * expected_patch_w;
            assert!((secondary[i] - expected).abs() < 1e-5);
        }

        // HDR emissive cap at `4.0` (matches compiled `min(..., vec3(4.0))`).
        let hdr_params = TcTextOverlayParams {
            color_a: [10.0, 2.0, 0.0, 1.0],
            patch_color: [0.0, 0.0, 0.0, 1.0],
            ..params
        };
        let hdr = decode_tctext_pixel([0, 128, 255], &hdr_params);
        assert!((hdr[0] - 4.0).abs() < 1e-5, "emissive must cap at 4.0, got {:?}", hdr);
    }

    #[test]
    fn master_titlecard_dissolve_equation_matches_compiled_d3d9_math() {
        // `opacity = clamp(p_fade * 4.7 + 0.3 - noise_r, 0.0, 1.0)`
        assert!((eval_titlecard_dissolve_opacity(0.0, 0.5) - 0.0).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(0.0, 0.1) - 0.2).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(0.0, 0.0) - 0.3).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(0.1, 0.5) - 0.27).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(0.2, 0.5) - 0.74).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(0.4, 1.0) - 1.0).abs() < 1e-5);
        assert!((eval_titlecard_dissolve_opacity(1.0, 1.0) - 1.0).abs() < 1e-5);
        assert_eq!(eval_titlecard_dissolve_opacity(f32::NAN, 0.5), 0.0);
        assert_eq!(eval_titlecard_dissolve_opacity(0.5, f32::INFINITY), 0.0);
    }

    #[test]
    fn backdrop_right_edge_fade_clears_center_right_boss_region() {
        // Left panel stays opaque behind title/flavor art.
        assert!((eval_backdrop_right_fade(0.28, 0.50, 0.0) - 1.0).abs() < 1e-5);
        assert!((eval_backdrop_right_fade(0.32, 0.57, 1.0) - 1.0).abs() < 1e-5);

        // Smooth taper across 0.38..0.47 with organic grunge splat modulation.
        let mid_plain = eval_backdrop_right_fade(0.41, 0.72, 0.0);
        let mid_grunge = eval_backdrop_right_fade(0.41, 0.72, 1.0);
        assert!(mid_plain > 0.0 && mid_plain < 1.0, "mid_plain={mid_plain}");
        assert!(mid_grunge > mid_plain && mid_grunge < 1.0, "mid_grunge={mid_grunge}");

        // Without grunge splats, fade already reaches 0.0 by x_norm = 0.45.
        assert_eq!(eval_backdrop_right_fade(0.45, 0.78, 0.0), 0.0);
        // With maximum grunge mask, fade is nearly gone at 0.45 and strictly 0.0 at >= 0.47.
        assert!(eval_backdrop_right_fade(0.45, 0.78, 1.0) < 0.08);
        assert_eq!(eval_backdrop_right_fade(0.47, 0.82, 1.0), 0.0);
        assert_eq!(eval_backdrop_right_fade(0.50, 0.84, 1.0), 0.0);
        assert_eq!(eval_backdrop_right_fade(0.52, 0.88, 1.0), 0.0);
        assert_eq!(eval_backdrop_right_fade(f32::NAN, 0.5, 0.5), 0.0);

        // Rotated title and flavor quads remain strictly <= x_norm = 0.475 (<= 608 px at 1280px)
        // throughout the entire hold window (including peak kinetic creep at t = 0.946).
        let (w, h) = (1280.0_f64, 720.0_f64);
        for &t in &[0.086_f32, 0.25, 0.45, 0.70, BOSS_INTRO_TEXT_OUT_START] {
            let ch = compute_choreography(t);
            let title_qw = 0.39 * w;
            let title_qh = (title_qw * 0.5).min(0.42 * h);
            let title_rad = f64::from(ch.title_slant_deg).abs().to_radians();
            let title_rx =
                (title_qw * 0.5) * cos_f64(title_rad) + (title_qh * 0.5) * sin_f64(title_rad);
            let title_right_px = (0.205 + f64::from(ch.title_offset_x)) * w + title_rx;
            assert!(
                title_right_px <= 608.0 && (title_right_px / w) <= 0.475,
                "title quad right edge at t={t} must stay <= 608 px (x_norm <= 0.475), got {title_right_px} ({})",
                title_right_px / w
            );

            if ch.flavor_visible {
                let flavor_qw = 0.35 * f64::from(ch.flavor_scale) * w;
                let flavor_qh = (flavor_qw * 0.5).min(0.36 * h);
                let flavor_rad = f64::from(ch.flavor_slant_deg).abs().to_radians();
                let flavor_rx = (flavor_qw * 0.5) * cos_f64(flavor_rad)
                    + (flavor_qh * 0.5) * sin_f64(flavor_rad);
                let flavor_right_px = (0.235 + f64::from(ch.flavor_offset_x)) * w + flavor_rx;
                assert!(
                    flavor_right_px <= 608.0 && (flavor_right_px / w) <= 0.475,
                    "flavor quad right edge at t={t} must stay <= 608 px (x_norm <= 0.475), got {flavor_right_px} ({})",
                    flavor_right_px / w
                );
            }
        }
    }

    #[test]
    fn interpdata_1_choreography_matches_phase_visibility_windows() {
        // t = 0.0: everything hidden.
        let c0 = compute_choreography(0.0);
        assert!(!c0.title_visible);
        assert!(!c0.flavor_visible);
        assert_eq!(c0.bar_height_frac, 0.0);

        // t = 0.25 (~1.16 s, matching loop5_06_kd_card before 1.40 s flavor punch-in):
        // backdrop, bars, and title are visible; flavor text is still hidden!
        let c25 = compute_choreography(0.25);
        assert!(c25.title_visible, "title must be visible at t=0.25");
        assert!(!c25.flavor_visible, "flavor must stay hidden before t=0.301");
        assert!(c25.backdrop_alpha > 0.95);
        assert!((c25.bar_height_frac - BOSS_BAR_FRACTION).abs() < 1e-4);
        assert!((c25.title_slant_deg - TITLE_SLANT_DEG).abs() < 1e-4);

        // t = 0.40 (~1.86 s): both title AND flavor art are visible with slow kinetic creep.
        let c40 = compute_choreography(0.40);
        assert!(c40.title_visible, "title must remain visible at t=0.40");
        assert!(c40.flavor_visible, "flavor must be visible at t=0.40");
        assert!(c40.title_offset_x > c25.title_offset_x, "title should creep rightward during hold");
        assert!((c40.flavor_slant_deg - FLAVOR_SLANT_DEG).abs() < 1e-4);

        // t = 0.98: synchronized snap-out fades bars/backdrop/title/flavor smoothly toward 0.
        let c98 = compute_choreography(0.98);
        assert!(c98.backdrop_alpha < c40.backdrop_alpha);
        assert!(c98.title_alpha < c40.title_alpha);
        assert!(c98.flavor_alpha < c40.flavor_alpha);

        // t = 1.0: fully exited.
        let c100 = compute_choreography(1.0);
        assert!(!c100.title_visible);
        assert!(!c100.flavor_visible);
    }

    #[test]
    fn wgpu_shader_compilation_and_render_smoke_on_synthetic_rgba_textures() {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        );
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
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

        // Build synthetic 64x64 names texture (top half + bottom half populated with G & B channels)
        // and synthetic 64x32 backdrop + grunge textures (AGENTS.md rule 9: synthetic only).
        let mut names_rgba = vec![0u8; 64 * 64 * 4];
        for y in 8..24 {
            for x in 8..56 {
                let i = (y * 64 + x) * 4;
                names_rgba[i..i + 4].copy_from_slice(&[0, 160, 255, 255]);
            }
        }
        for y in 40..56 {
            for x in 10..54 {
                let i = (y * 64 + x) * 4;
                names_rgba[i..i + 4].copy_from_slice(&[0, 140, 255, 255]);
            }
        }
        let mut bg_rgba = vec![0u8; 64 * 32 * 4];
        for y in 4..28 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                bg_rgba[i..i + 4].copy_from_slice(&[140, 180, 210, 255]);
            }
        }
        let mut grunge_rgba = vec![0u8; 64 * 32 * 4];
        for y in 0..32 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                grunge_rgba[i..i + 4].copy_from_slice(&[128, 180, 128, 255]);
            }
        }

        let mut smoke_rgba = vec![0u8; 32 * 32 * 4];
        for y in 0..32 {
            for x in 0..32 {
                let i = (y * 32 + x) * 4;
                let r = (((x + y) * 4) & 0xFF) as u8;
                smoke_rgba[i..i + 4].copy_from_slice(&[r, r, r, 255]);
            }
        }

        let synthetic = CookedBossTitleCardAssets {
            boss_slug: "synth_boss".to_string(),
            names_texture: DecodedRgbaTexture::new(64, 64, names_rgba).unwrap(),
            background_texture: Some(DecodedRgbaTexture::new(64, 32, bg_rgba).unwrap()),
            shared_grunge_texture: Some(DecodedRgbaTexture::new(64, 32, grunge_rgba).unwrap()),
            smoke_noise_texture: Some(DecodedRgbaTexture::new(32, 32, smoke_rgba).unwrap()),
            title_params: TcTextOverlayParams {
                color_a: [1.0, 0.25, 0.05, 1.0],
                ..TcTextOverlayParams::default()
            },
            flavor_params: TcTextOverlayParams {
                color_a: [0.3, 0.6, 1.8, 1.0],
                ..TcTextOverlayParams::default_flavor()
            },
            background_params: TcBackgroundParams::default(),
            source_package: "Synth_Dynamic.upk".to_string(),
        };

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut renderer = TitleCardTextureRenderer::new(&device, &queue, format, None);
        renderer.upload_boss(&device, &queue, &synthetic);
        assert!(renderer.has_boss("synth_boss"));
        assert!(!renderer.has_boss("unknown_boss"));

        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("titlecard smoke target"),
            size: wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let card = BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BOSS".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.45,
            freeze_alpha: 1.0,
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("titlecard smoke encoder"),
        });
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.2,
                            g: 0.4,
                            b: 0.6,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        assert!(renderer.encode(&queue, &mut encoder, &target_view, (256, 144), &card));

        // Read back the rendered pixels to prove top letterbox is matte black, left side received
        // warm titlecard pixels, and far-right center stayed unobstructed background blue!
        let bytes_per_row = 256 * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("titlecard smoke readback"),
            size: u64::from(bytes_per_row * 144),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(144),
                },
            },
            wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().unwrap().unwrap();
        let pixels = slice.get_mapped_range().unwrap().to_vec();
        readback.unmap();

        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 256 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };

        // Top letterbox bar (`y = 4`) is matte black.
        let top_bar = px(128, 4);
        assert!(
            top_bar[0] <= 12 && top_bar[1] <= 12 && top_bar[2] <= 14,
            "top letterbox bar should be matte black, got {:?}",
            top_bar
        );
        // Right-center live-3D boss region (`x = 121` => `x_norm = 0.475`, inside backdrop quad
        // span `<= 0.58`, `x = 136` => `x_norm = 0.531`, and `x = 220` => `x_norm = 0.859`) must
        // stay 100% unobstructed background!
        let clear_ref = px(240, 90);
        let boss_left_edge = px(121, 90);
        assert_eq!(
            boss_left_edge, clear_ref,
            "backdrop grunge fade must terminate cleanly for x_norm >= 0.47 (got {:?}, ref {:?})",
            boss_left_edge, clear_ref
        );
        let boss_mid_left = px(136, 90);
        assert_eq!(
            boss_mid_left, clear_ref,
            "backdrop grunge fade must remain zero at x_norm = 0.531 (got {:?}, ref {:?})",
            boss_mid_left, clear_ref
        );
        let right_clear = px(220, 72);
        assert!(
            u16::from(right_clear[2]) > u16::from(right_clear[0]) + 40,
            "center-right viewport must remain unobstructed for live 3D boss, got {:?}",
            right_clear
        );
        // Left titlecard region (`x = 30..110, y = 55..115`) must have warm orange title pixels.
        let mut warm_title_pixels = 0usize;
        for y in 55..115 {
            for x in 30..110 {
                let p = px(x, y);
                if p[0] > 180 && u16::from(p[0]) > u16::from(p[2]) + 80 {
                    warm_title_pixels += 1;
                }
            }
        }
        assert!(
            warm_title_pixels > 50,
            "expected warm orange decoded title pixels on left card region, got {warm_title_pixels}"
        );
    }

    #[test]
    fn dxt1_mask_smoothstep_suppresses_noise_transitions_smoothly_and_saturates() {
        // Dark DXT1 compression noise (`<= 0.14`) and non-finite inputs must suppress to strictly 0.
        for &noise in &[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -0.5,
            0.0,
            0.05,
            0.10,
            0.139,
            0.14,
        ] {
            assert_eq!(
                eval_dxt1_mask_alpha(noise),
                0.0,
                "noise mask {:?} must suppress to alpha 0.0",
                noise
            );
            assert_eq!(
                eval_dxt1_mask_alpha_u8(noise),
                0,
                "noise mask {:?} must quantize to alpha 0",
                noise
            );
        }

        // Exact midpoint of `[0.14, 0.32]` (`0.23`) maps to smooth mid-alpha `0.5` (`128`).
        let mid = eval_dxt1_mask_alpha(0.23);
        assert!(
            (mid - 0.5).abs() < 1e-5,
            "midpoint 0.23 must evaluate to 0.5, got {:?}",
            mid
        );
        assert_eq!(eval_dxt1_mask_alpha_u8(0.23), 128);

        // Smooth monotonic anti-aliased transition across `(0.14, 0.32)` with cubic Hermite symmetry.
        let samples = [0.15_f32, 0.18, 0.21, 0.23, 0.25, 0.28, 0.31];
        let mut prev = 0.0_f32;
        for &s in &samples {
            let a = eval_dxt1_mask_alpha(s);
            assert!(
                a > prev && a < 1.0,
                "ramp must rise smoothly at {:?}: got {:?} after {:?}",
                s,
                a,
                prev
            );
            prev = a;
        }
        let sym = eval_dxt1_mask_alpha(0.18) + eval_dxt1_mask_alpha(0.28);
        assert!(
            (sym - 1.0).abs() < 1e-5,
            "smoothstep ramp must be symmetric around 0.23, got sum {:?}",
            sym
        );

        // Upper edge (`>= 0.32`) reaches full opacity (`1.0` / `255`).
        for &opaque in &[0.32_f32, 0.35, 0.5, 0.85, 1.0, 1.5] {
            assert!(
                (eval_dxt1_mask_alpha(opaque) - 1.0).abs() < 1e-5,
                "opaque mask {:?} must saturate to 1.0",
                opaque
            );
            assert_eq!(eval_dxt1_mask_alpha_u8(opaque), 255);
        }
    }

    #[test]
    fn dxt1_unpremultiply_and_cutout_bake_remove_dark_edge_halos() {
        // Dark DXT1 grey bleed (`<= 0.14` => `<= 35/255`) gets suppressed to zero RGBA.
        assert_eq!(eval_backdrop_strip_alpha([30, 32, 35]), 0.0);
        assert_eq!(unpremultiply_dxt1_edge_rgb([30, 32, 35], 35.0 / 255.0), [0, 0, 0]);
        assert_eq!(unpremultiply_dxt1_edge_rgb([255, 255, 255], f32::NAN), [0, 0, 0]);

        // Mid-edge pixel of a bright orange (`[255, 128, 0]`) blended 23% against black (`[59, 29, 0]`):
        // alpha is smooth mid (~0.51) and RGB un-premultiplies back to vibrant orange without halo.
        let edge_alpha = eval_backdrop_strip_alpha([59, 29, 0]);
        assert!(
            edge_alpha > 0.45 && edge_alpha < 0.60,
            "expected smooth mid strip alpha, got {:?}",
            edge_alpha
        );
        let clean_rgb = unpremultiply_dxt1_edge_rgb([59, 29, 0], 59.0 / 255.0);
        assert_eq!(clean_rgb[0], 255);
        assert!(clean_rgb[1] >= 120 && clean_rgb[1] <= 130, "got {:?}", clean_rgb);
        assert_eq!(clean_rgb[2], 0);

        // Full synthetic 3x1 texture baked with luma cutout and blue-mask cutout.
        let luma_tex = DecodedRgbaTexture::new(
            3,
            1,
            vec![
                28, 30, 34, 255, // DXT1 background noise (<= 0.14) -> alpha 0, RGB 0
                59, 29, 0, 255, // Anti-aliased orange edge (0.231) -> mid alpha, clean orange
                180, 90, 40, 255, // Solid interior (>= 0.32) -> alpha 255
            ],
        )
        .unwrap();
        let baked_luma = luma_tex.bake_dxt1_luma_cutout();
        assert_eq!(&baked_luma.rgba[0..4], &[0, 0, 0, 0]);
        assert!(baked_luma.rgba[7] > 110 && baked_luma.rgba[7] < 155);
        assert_eq!(baked_luma.rgba[4], 255);
        assert_eq!(baked_luma.rgba[11], 255);

        let mask_tex = DecodedRgbaTexture::new(
            3,
            1,
            vec![
                0, 12, 35, 255, // DXT1 noise B=35 (0.137 <= 0.14) -> alpha 0
                0, 59, 59, 255, // Bright patch edge blended 23% with black -> mid alpha, clean G=255
                0, 128, 255, 255, // Opaque body -> alpha 255, RGB unchanged
            ],
        )
        .unwrap();
        let baked_mask = mask_tex.bake_dxt1_blue_mask_alpha();
        assert_eq!(&baked_mask.rgba[0..4], &[0, 0, 0, 0]);
        assert!(baked_mask.rgba[7] > 110 && baked_mask.rgba[7] < 155);
        assert_eq!(baked_mask.rgba[5], 255);
        assert_eq!(&baked_mask.rgba[8..12], &[0, 128, 255, 255]);

        // `decode_tctext_pixel` preserves crisp black ink edges while un-premultiplying bright patch edges.
        let params = TcTextOverlayParams {
            color_a: [1.0, 0.25, 0.0, 1.0],
            patch_color: [0.98, 0.99, 1.0, 1.0],
            ..TcTextOverlayParams::default()
        };
        let ink_edge = decode_tctext_pixel([0, 0, 59], &params);
        assert!(ink_edge[3] > 0.45 && ink_edge[3] < 0.60);
        assert!(ink_edge[0].abs() < 1e-5 && ink_edge[1].abs() < 1e-5 && ink_edge[2].abs() < 1e-5);

        let patch_edge = decode_tctext_pixel([0, 59, 59], &params);
        assert!(patch_edge[3] > 0.45 && patch_edge[3] < 0.60);
        for i in 0..3 {
            assert!(
                (patch_edge[i] - params.patch_color[i]).abs() < 1e-4,
                "un-premultiplied patch edge ch {i}: got {:?}, expected {:?}",
                patch_edge[i],
                params.patch_color[i]
            );
        }
    }

    #[test]
    fn wgpu_dxt1_noise_background_produces_zero_dark_halo_on_bright_target() {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        );
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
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

        // Fill `names_texture` entirely with DXT1 dark-grey background bleed (`B = 34` => 0.133 <= 0.14)
        // except a tiny bright core patch in the center, and fill `bg_rgba` with DXT1 dark-grey noise
        // (`[30, 32, 34]`, <= 0.14) with zero grunge so neither shader may darken bright snow behind it.
        let mut names_rgba = vec![0u8; 64 * 64 * 4];
        for px in names_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 10, 34, 255]);
        }
        for y in 12..20 {
            for x in 20..44 {
                let i = (y * 64 + x) * 4;
                names_rgba[i..i + 4].copy_from_slice(&[0, 220, 255, 255]);
            }
        }
        let mut bg_rgba = vec![0u8; 64 * 32 * 4];
        for px in bg_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[30, 32, 34, 255]);
        }

        let synthetic = CookedBossTitleCardAssets {
            boss_slug: "synth_dxt1_halo".to_string(),
            names_texture: DecodedRgbaTexture::new(64, 64, names_rgba).unwrap(),
            background_texture: Some(DecodedRgbaTexture::new(64, 32, bg_rgba).unwrap()),
            shared_grunge_texture: None,
            smoke_noise_texture: None,
            title_params: TcTextOverlayParams {
                color_a: [1.0, 0.35, 0.05, 1.0],
                ..TcTextOverlayParams::default()
            },
            flavor_params: TcTextOverlayParams::default_flavor(),
            background_params: TcBackgroundParams::default(),
            source_package: "Synth_Halo.upk".to_string(),
        };

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut renderer = TitleCardTextureRenderer::new(&device, &queue, format, None);
        renderer.upload_boss(&device, &queue, &synthetic);

        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("titlecard dxt1 halo target"),
            size: wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let card = BossIntroCardView {
            boss_id: "synth_dxt1_halo".to_string(),
            title: "SYNTH HALO".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.45,
            freeze_alpha: 1.0,
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("titlecard dxt1 halo encoder"),
        });
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear bright snow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.85,
                            g: 0.90,
                            b: 0.95,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        assert!(renderer.encode(&queue, &mut encoder, &target_view, (256, 144), &card));

        let bytes_per_row = 256 * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("titlecard dxt1 halo readback"),
            size: u64::from(bytes_per_row * 144),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(144),
                },
            },
            wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().unwrap().unwrap();
        let pixels = slice.get_mapped_range().unwrap().to_vec();
        readback.unmap();

        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 256 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };

        // Reference bright snow pixel outside both title and backdrop quads.
        let snow_ref = px(230, 72);
        // Flavor quad region (`y = 100`, `x = 55`) only carries DXT1 noise (`B = 34 <= 0.14`) and
        // dark-grey backdrop noise (`[30, 32, 34] <= 0.14`): must match bright snow identically!
        let flavor_noise_px = px(55, 100);
        assert_eq!(
            flavor_noise_px, snow_ref,
            "DXT1 noise <= 0.14 must not darken bright snow background (got {:?}, snow {:?})",
            flavor_noise_px, snow_ref
        );
        // Outer corner of title quad (`x = 20, y = 62`) also has only DXT1 noise: zero dark halo!
        let title_margin_px = px(20, 62);
        assert_eq!(
            title_margin_px, snow_ref,
            "DXT1 title margin bleed <= 0.14 must remain transparent (got {:?}, snow {:?})",
            title_margin_px, snow_ref
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (Glacial_Dynamic.upk + Textures.tfc)"]
    fn local_install_loads_glacial_knuckle_dragger_titlecard_textures() {
        let default_root = PathBuf::from(
            std::env::var("BL2_INSTALL_ROOT").unwrap_or_else(|_| {
                r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2".to_string()
            }),
        );
        let assets = load_boss_titlecard(&default_root, Some("Glacial_P"), "knuckle_dragger")
            .expect("Glacial_Dynamic.upk must provide Prop_TitleCard_02 assets for knuckle_dragger");

        assert_eq!(assets.boss_slug, "knuckle_dragger");
        assert_eq!(
            (assets.names_texture.width, assets.names_texture.height),
            (1024, 1024),
            "Tex_TCNames_Knuckledragger must decode at 1024x1024"
        );
        let bg = assets
            .background_texture
            .as_ref()
            .expect("Tex_TCBackgrounds_KnuckleDragger must decode");
        assert_eq!((bg.width, bg.height), (1024, 512));
        let grunge = assets
            .shared_grunge_texture
            .as_ref()
            .expect("Tex_TCBackground must decode");
        assert_eq!((grunge.width, grunge.height), (1024, 512));

        let top_alpha_px =
            assets
                .names_texture
                .count_decoded_alpha_pixels(0, 512, &assets.title_params, 0.1);
        let bottom_alpha_px =
            assets
                .names_texture
                .count_decoded_alpha_pixels(512, 1024, &assets.flavor_params, 0.1);
        println!(
            "Loaded {} from {}: names={}x{} (top_alpha_px={}, bottom_alpha_px={}), bg={}x{}, grunge={}x{}, title_color_a={:?}, flavor_color_a={:?}, splat_color={:?}",
            assets.boss_slug,
            assets.source_package,
            assets.names_texture.width,
            assets.names_texture.height,
            top_alpha_px,
            bottom_alpha_px,
            bg.width,
            bg.height,
            grunge.width,
            grunge.height,
            assets.title_params.color_a,
            assets.flavor_params.color_a,
            assets.background_params.splat_color,
        );
        assert!(
            top_alpha_px > 50_000,
            "top half (title art) must have non-zero decoded alpha pixels, got {top_alpha_px}"
        );
        assert!(
            bottom_alpha_px > 50_000,
            "bottom half (official flavor art) must have non-zero decoded alpha pixels, got {bottom_alpha_px}"
        );
        assert!(
            top_alpha_px < 400_000 && bottom_alpha_px < 400_000,
            "background outside lettering must remain transparent (no opaque black box!)"
        );
    }

    #[test]
    fn normalize_boss_slug_handles_hammerlock_typo_and_ch2_bosses() {
        assert_eq!(normalize_boss_slug("Hammerlockr"), "sir_hammerlock");
        assert_eq!(normalize_boss_slug("SirHammerlock"), "sir_hammerlock");
        assert_eq!(normalize_boss_slug("BoomBoom"), "boom_bewm");
        assert_eq!(normalize_boss_slug("Flynt"), "captain_flynt");
        assert_eq!(normalize_boss_slug("CaptainFlint"), "captain_flynt");
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (SouthernShelf_Dynamic.upk + Textures.tfc)"]
    fn local_install_loads_southern_shelf_titlecard_textures() {
        let default_root = PathBuf::from(
            std::env::var("BL2_INSTALL_ROOT").unwrap_or_else(|_| {
                r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2".to_string()
            }),
        );
        let cards = load_titlecards_for_map(&default_root, "SouthernShelf_P");
        assert!(
            cards.len() >= 3,
            "SouthernShelf_Dynamic.upk must decode at least 3 titlecards, got {}",
            cards.len()
        );

        for slug in ["boom_bewm", "captain_flynt", "sir_hammerlock"] {
            let assets = cards
                .get(slug)
                .unwrap_or_else(|| panic!("SouthernShelf_Dynamic.upk missing titlecard for {slug}"));
            assert_eq!(assets.boss_slug, slug);
            assert_eq!(
                (assets.names_texture.width, assets.names_texture.height),
                (1024, 1024),
                "{slug} names_texture must decode at 1024x1024"
            );
            let bg = assets
                .background_texture
                .as_ref()
                .unwrap_or_else(|| panic!("{slug} background_texture must decode"));
            assert_eq!(
                (bg.width, bg.height),
                (1024, 512),
                "{slug} background_texture must decode at 1024x512"
            );
            let grunge = assets
                .shared_grunge_texture
                .as_ref()
                .expect("Tex_TCBackground must decode");
            assert_eq!((grunge.width, grunge.height), (1024, 512));

            let top_alpha_px = assets.names_texture.count_decoded_alpha_pixels(
                0,
                512,
                &assets.title_params,
                0.1,
            );
            let bottom_alpha_px = assets.names_texture.count_decoded_alpha_pixels(
                512,
                1024,
                &assets.flavor_params,
                0.1,
            );
            println!(
                "Loaded {} from {}: names={}x{} (top_alpha_px={}, bottom_alpha_px={}), bg={}x{}, grunge={}x{}, title_color_a={:?}, flavor_color_a={:?}, flavor_top_bottom={}, splat_color={:?}",
                assets.boss_slug,
                assets.source_package,
                assets.names_texture.width,
                assets.names_texture.height,
                top_alpha_px,
                bottom_alpha_px,
                bg.width,
                bg.height,
                grunge.width,
                grunge.height,
                assets.title_params.color_a,
                assets.flavor_params.color_a,
                assets.flavor_params.top_bottom,
                assets.background_params.splat_color,
            );
            assert!(
                top_alpha_px > 10_000,
                "{slug} top half (title art) must have non-zero decoded alpha pixels, got {top_alpha_px}"
            );
            assert!(
                bottom_alpha_px > 10_000,
                "{slug} bottom half (flavor art) must have non-zero decoded alpha pixels, got {bottom_alpha_px}"
            );
            assert!(
                top_alpha_px < 450_000 && bottom_alpha_px < 450_000,
                "{slug} background outside lettering must remain transparent"
            );
        }

        // Verify `Mati_TCText_HammerlockrB` flavor params loaded onto `sir_hammerlock`.
        let hl = &cards["sir_hammerlock"];
        assert!(
            hl.flavor_params.top_bottom >= 0.5,
            "Mati_TCText_HammerlockrB must select bottom half (top_bottom >= 0.5), got {}",
            hl.flavor_params.top_bottom
        );
        assert_ne!(
            hl.flavor_params,
            TcTextOverlayParams::default_flavor(),
            "Mati_TCText_HammerlockrB MIC parameters must override default flavor params"
        );
    }
}
