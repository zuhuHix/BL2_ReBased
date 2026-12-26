//! Owner: lane W8-1 (originally L7-1 / VP3-BL2-NORMAL-INK). Exact Borderlands 2 screen-space
//! one-sided relative-depth comic ink outline pass (`WillowOutline` /
//! `EdgeDetectionPostProcessEffect_0` / `FEdgeDetectionPostProcessBlendPixelShader`) and reusable
//! WGSL helpers shared by [`crate::postprocess::PostProcessPass`] (HDR resolve), standalone
//! [`InkPass`], and pre-fog multiplicative [`PreFogInkPass`].
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-10-bl2-normal-depth-ink-and-viewmodel-specular.md`.
//!
//! **Verification status (AGENTS.md rule 7):**
//! - **VERIFIED (cooked `Startup.upk` `EdgeDetectionPostProcessEffect_0` + `ORACLE-LIVE-3`):**
//!   depth-only 8-tap Sobel coefficients (`HFilterDiagCoeff = 5.0`, `HFilterAxisCoeff = 2.0`,
//!   `VFilterDiagCoeff = 1.2`, `VFilterAxisCoeff = 1.2`), `TexelOffset = 2.0` at `1080p`,
//!   `SobelPower = 1.0`, `NearDist = 0.0`, `FarDist = 65000.0`, world smoothstep ramp
//!   `smoothstep(0.10, 1.00, g)`, pure jet-black `factor = 1.0 - edge` reaching `0.0` (`#000000`)
//!   with `factor <= 244/255` alpha cutoff, and two-sided foreground viewmodel `clamp(g, 0.0, 1.0)`.
//! - **UNVERIFIED (host-only approximations):** proportional `<1080p` tap stride scaling
//!   (`clamp(round(2.0 * W / 1920.0), 1, 16)` so `720p -> 1`, `1080p -> 2`, `1440p -> 3`,
//!   `4K -> 4`; unverified vs live BL2 720p `TexelOffset`), integrated-GPU 4-tap cardinal cross
//!   profile (`fast_ink_4tap`), optional grazing-convexity anti-blob gate (`normal_weight > 0.0`),
//!   height-aware classic slab + exponential `HeightFog` ink dissolve, optional `--live-tune`
//!   overrides, and live A/B visual parity in `ow-host`.
//!
//! # Method (8-tap / iGPU 4-tap one-sided direct reverse-Z relative-depth Sobel)
//! 1. **Sky bypass.** Pixels on the reverse-Z infinite sky (`d_c <= 1e-6`) or below the sky cutoff
//!    `d_c <= near / 65000.0` (`z_c >= 65000.0 uu`) return `0.0` with zero outline halos on sky.
//! 2. **Resolution-scaled `±2` texel neighborhood.** Tap stride is
//!    `stride_x = round(2.0 * max(W / 1920.0, 1.0))`, `stride_y = round(2.0 * max(H / 1080.0, 1.0))`
//!    (`±2` texels at `<= 1080p`, scaling proportionally at 4K). Discrete GPUs sample all 8 neighbors;
//!    integrated GPUs (`fast_ink_4tap`) sample the 4 cardinal cross neighbors.
//! 3. **Zero-division flat reject + direct reverse-Z ratio.** When every neighbor is closer or
//!    within `0.7%` depth of center (`d_min >= d_c * 0.993`), the gradient is bounded below the
//!    `0.10` smoothstep floor (`12.53 * (1/0.993 - 1) = 0.0883 < 0.10`) and exits with zero
//!    divisions. Otherwise each farther neighbor uses the algebraically equivalent direct reverse-Z
//!    ratio `rel_i = max(d_c / max(d_i, d_sky) - 1.0, 0.0)` (`d_sky = near / 65536.0`).
//! 4. **Anisotropic Sobel + exact smoothstep.** Horizontal gradient `gx` uses `HFilterAxisCoeff = 2.0`,
//!    `HFilterDiagCoeff = 5.0` (4-tap axis sum `12.0`); vertical gradient `gy` uses
//!    `VFilterAxisCoeff = 1.2`, `VFilterDiagCoeff = 1.2` (4-tap axis sum `3.6`);
//!    `g = sqrt(gx * gx + gy * gy)` and `edge = smoothstep(0.10, 1.00, g)`.
//! 5. **Pure jet-black multiplicative darkening.** `factor = clamp(1.0 - edge, 0.0, 1.0)` reaches
//!    exact `0.0` (`#000000`) on crisp silhouettes; pixels with `factor > 244.0 / 255.0` remain
//!    untouched.

use ow_core::num::{exp_f64, pow_f32, sqrt_f64, tan_f64};

use crate::camera::{FOV_DEG, NEAR};
use crate::frame::Mat4;

/// Bytes of the standalone GPU `InkParams` uniform buffer (8 scalars = 32 bytes, 16-byte aligned).
pub const INK_PARAMS_BYTES: u64 = 32;
/// Default overall comic ink outline strength applied over world geometry (`UNVERIFIED` live calibration).
pub const DEFAULT_WORLD_INK_STRENGTH: f32 = 1.0;
/// Retained for uniform/API backwards compatibility with callers of [`InkParams`] (`UNVERIFIED`).
pub const DEFAULT_NORMAL_INK_WEIGHT: f32 = 1.0;
/// Retained for uniform/API backwards compatibility with callers of [`InkParams`] (`UNVERIFIED`).
pub const DEFAULT_DETAIL_INK_WEIGHT: f32 = 0.24;
/// Legacy linear RGB charcoal constant retained for public API compatibility (`UNVERIFIED`).
pub const INK_CHARCOAL_RGB: [f32; 3] = [0.025, 0.025, 0.032];
/// BL2 `EdgeDetectionPostProcessEffect_0` neighbor tap stride in texels at `1080p` (`TexelOffset = 2`;
/// confirmed cooked `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_TEXEL_OFFSET: i32 = 2;
/// Minimum proportional neighbor tap stride in texels (`1` at `< 1080p`, e.g. `1280x720 -> 1`;
/// **UNVERIFIED** vs live BL2 720p `TexelOffset`).
pub const WILLOW_INK_MIN_TEXEL_OFFSET: i32 = 1;
/// Maximum proportional neighbor tap stride in texels (`16` upper safety clamp; **UNVERIFIED**).
pub const WILLOW_INK_MAX_TEXEL_OFFSET: i32 = 16;
/// Reference width (`1920`) for proportional `TexelOffset` scaling (`2.0 * (W / 1920.0)`).
pub const WILLOW_INK_REF_WIDTH: f32 = 1920.0;
/// Reference height (`1080`) for proportional `TexelOffset` scaling (`2.0 * (H / 1080.0)`).
pub const WILLOW_INK_REF_HEIGHT: f32 = 1080.0;
/// Horizontal Sobel axis tap weight (`HFilterAxisCoeff = 2.0`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_H_AXIS_COEFF: f32 = 2.0;
/// Horizontal Sobel diagonal tap weight (`HFilterDiagCoeff = 5.0`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_H_DIAG_COEFF: f32 = 5.0;
/// Vertical Sobel axis tap weight (`VFilterAxisCoeff = 1.2`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_V_AXIS_COEFF: f32 = 1.2;
/// Vertical Sobel diagonal tap weight (`VFilterDiagCoeff = 1.2`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_V_DIAG_COEFF: f32 = 1.2;
/// Cooked `EdgeDetectionPostProcessEffect_0.SobelPower` (`1.0`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_SOBEL_POWER: f32 = 1.0;
/// Cooked `EdgeDetectionPostProcessEffect_0.NearDist` (`0.0`; confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_NEAR_DIST_UU: f32 = 0.0;
/// World DPG `FEdgeDetectionPostProcessBlendPixelShader` smoothstep lower bound (`0.10`).
pub const WILLOW_INK_SMOOTHSTEP_LO: f32 = 0.10;
/// World DPG `FEdgeDetectionPostProcessBlendPixelShader` smoothstep upper bound (`1.00`).
pub const WILLOW_INK_SMOOTHSTEP_HI: f32 = 1.00;
/// Fast 4-tap iGPU cardinal horizontal Sobel weight (`2 * HFilterDiag + HFilterAxis = 12.0`;
/// **UNVERIFIED** host performance profile).
pub const WILLOW_INK_4TAP_H_COEFF: f32 = 12.0;
/// Fast 4-tap iGPU cardinal vertical Sobel weight (`2 * VFilterDiag + VFilterAxis = 3.6`;
/// **UNVERIFIED** host performance profile).
pub const WILLOW_INK_4TAP_V_COEFF: f32 = 3.6;
/// Reverse-Z flat-surface zero-division fast-reject ratio: when `d_min >= d_c * 0.993`, the
/// maximum possible gradient `12.53 * (1 / 0.993 - 1) = 0.0883 < 0.10` guarantees `edge == 0.0`
/// (**UNVERIFIED** host performance optimization).
pub const WILLOW_INK_FLAT_REJECT_RATIO: f32 = 0.993;
/// Linear depth ceiling (uu) at or above which ink is suppressed as sky (`FarDist = 65000.0`;
/// confirmed `Startup.upk` + `ORACLE-LIVE-3`).
pub const WILLOW_INK_SKY_DEPTH_UU: f32 = 65_000.0;
/// Distance (uu) where smooth atmospheric far-horizon ink dissolve begins so close foreground
/// objects — Claptrap, shovel, nearby corpses, Maya's hands, weapons, rocks, and architectural
/// seams (`<= 850 uu`) — keep 100% crisp BL2 comic ink (**UNVERIFIED** live visual calibration).
pub const WILLOW_INK_DIST_FADE_START_UU: f32 = 850.0;
/// Distance (uu) where smooth atmospheric far-horizon ink dissolve reaches `0.0` so midground
/// snow horizon creases, distant ice cliffs, and fogged train wreckage ribs dissolve seamlessly
/// into pale arctic horizon fog (**UNVERIFIED** live visual calibration).
pub const WILLOW_INK_DIST_FADE_END_UU: f32 = 3_200.0;
/// Extra sky-edge atmospheric fade weight applied past [`WILLOW_INK_DIST_FADE_START_UU`] when a
/// silhouette borders sky (`d_i <= d_sky_cutoff`), dissolving distant fogged train ribs and
/// mountain crests gently into horizon fog without affecting `<= 850 uu` silhouettes
/// (**UNVERIFIED** host shader calibration).
pub const WILLOW_INK_SKY_EDGE_FADE_WEIGHT: f32 = 0.88;
/// Lower bound of the reverse-Z opposing-pair convexity gate (`2 * d_c - d_a - d_b` over local
/// depth step): flat grazing snow-cliff planes (`0.0`) and shallow midground snow horizon slopes
/// stay cleanly suppressed without thick smudgy black blobs (**UNVERIFIED** host calibration).
pub const WILLOW_INK_GRAZING_CURV_LO: f32 = 0.28;
/// Upper bound of the reverse-Z opposing-pair convexity gate: true silhouettes, 90-degree
/// architectural corners, and sharp rock crests reach `0.90..=1.0`, preserving crisp 1-2 px
/// uniform comic ink strokes (**UNVERIFIED** host calibration).
pub const WILLOW_INK_GRAZING_CURV_HI: f32 = 0.58;
/// Bytes of the [`InkPass`] GPU uniform buffer (32-byte [`InkParams`] + 16-byte live-tune row).
pub const INK_PASS_PARAMS_BYTES: u64 = 48;
/// Default distance (uu) where primary volumetric/height fog starts attenuating world ink
/// outlines when callers supply `fog_start <= 0.0` (**UNVERIFIED** live calibration).
pub const WILLOW_INK_FOG_START_UU: f32 = 550.0;
/// Foreground protection floor (uu) for dual-fog ink attenuation so `< 500 uu` silhouettes stay
/// 100% crisp even when a height-fog layer starts at `0.0` (**UNVERIFIED** live calibration).
pub const WILLOW_INK_FOG_FOREGROUND_PROTECT_UU: f32 = 500.0;
/// Optical-depth scale multiplier for dual-fog transmittance ink dissolve (**UNVERIFIED** live).
pub const WILLOW_INK_FOG_OPTICAL_SCALE: f32 = 0.95;
/// Power curve exponent applied to atmospheric fog transmittance when dissolving distant world
/// ink outlines (**UNVERIFIED** live calibration).
pub const WILLOW_INK_FOG_POWER_EXPONENT: f32 = 2.2;
/// Maximum linear view distance (uu) evaluated by dual-fog ink attenuation (`< WILLOW_INK_SKY_DEPTH_UU`;
/// **UNVERIFIED** live calibration).
pub const WILLOW_INK_FOG_MAX_DEPTH_UU: f32 = 64_000.0;
/// Minimum multiplicative darkening factor applied at full ink alpha (`0.0` = exact `#000000`
/// pure jet black matching `FEdgeDetectionPostProcessBlendPixelShader` `factor = 1.0 - edge`).
pub const WILLOW_INK_MIN_FACTOR: f32 = 0.0;
/// Ink alpha gain inside [`apply_bl2_ink`] / [`apply_willow_ink_rgb`] (`1.0` = exact
/// `factor = 1.0 - edge`).
pub const WILLOW_INK_ALPHA_SCALE: f32 = 1.0;
/// Maximum multiplicative factor (`factor <= 244 / 255`) that applies ink darkening; pixels above
/// this threshold remain untouched (confirmed `FEdgeDetectionPostProcessBlendPixelShader`).
pub const WILLOW_INK_DARKEN_CUTOFF: f32 = 244.0 / 255.0;
/// Default first-person viewmodel reverse-Z near plane (uu) for `FForegroundEdgeDetection`
/// (`crate::anim::arms::ARMS_NEAR = 1.0`; **UNVERIFIED** live calibration).
pub const WILLOW_FOREGROUND_INK_NEAR_UU: f32 = 1.0;

/// Reusable WGSL comic ink helper functions shared verbatim between standalone ink passes and
/// [`crate::postprocess::PostProcessPass`]'s unified HDR resolve shader.
///
/// Expects `scene_depth: texture_depth_2d` in the enclosing WGSL module (no `scene_color` reads are
/// needed by the 8-tap relative-depth edge detector).
///
/// **Status: UNVERIFIED** live visual calibration.
pub const BL2_INK_HELPERS_WGSL: &str = r#"
fn ink_clamp_coord(c: vec2<i32>, max_c: vec2<i32>) -> vec2<i32> {
    return clamp(c, vec2<i32>(0, 0), max_c);
}

// Proportional resolution-scaled tap stride (`UNVERIFIED` vs live BL2 720p `TexelOffset`):
// `clamp(i32(round(2.0 * (width / 1920.0))), 1, 16)` so `720p -> 1`, `1080p -> 2`, `1440p -> 3`,
// `4K -> 4` (prevents 1.5x over-thick double-stroked outlines at `1280x720`).
fn ink_tap_stride(width: f32, height: f32) -> vec2<i32> {
    let sx = clamp(i32(round(2.0 * (width / 1920.0))), 1, 16);
    let sy = clamp(i32(round(2.0 * (height / 1080.0))), 1, 16);
    return vec2<i32>(sx, sy);
}

fn ink_load_depth(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, ink_clamp_coord(c, max_c), 0);
}

// Converts reverse-Z infinite-far depth (`d = near / z`, `0.0` at sky) into linear view depth in uu,
// clamping sky and beyond-horizon samples to `65536.0` (above the `65000.0` sky suppression ceiling).
fn ink_linear_depth(d: f32, near_plane: f32) -> f32 {
    if (!(d > 1e-6)) {
        return 65536.0;
    }
    return min(near_plane / d, 65536.0);
}

// Direct reverse-Z one-sided relative depth ratio without per-neighbor `near_plane / d_i` divisions:
// `max(z_i, z_c) / z_c - 1.0 == max(d_c / max(d_i, d_sky) - 1.0, 0.0)` (closer/equal neighbors
// `d_i >= d_c` return `0.0` immediately with zero divisions; UNVERIFIED live).
fn ink_rel_depth_one_sided(d_c: f32, d_i: f32, d_sky: f32) -> f32 {
    if (d_i >= d_c) {
        return 0.0;
    }
    let d_eff = select(d_sky, max(d_i, d_sky), d_i > 1e-6);
    return max(d_c / d_eff - 1.0, 0.0);
}

// Direct reverse-Z two-sided relative depth ratio without per-neighbor `near_plane / d_i` divisions:
// `z_i / z_c - 1.0 == d_c / max(d_i, d_sky) - 1.0` (UNVERIFIED live).
fn ink_rel_depth_two_sided(d_c: f32, d_i: f32, d_sky: f32) -> f32 {
    let d_eff = select(d_sky, max(d_i, d_sky), d_i > 1e-6);
    return d_c / d_eff - 1.0;
}

// Reverse-Z opposing-pair non-planarity / convexity ratio `(2*d_c - d_a - d_b) / step_far`:
// Reverse-Z depth (`near / z`) is strictly affine across any flat 3D plane at any grazing angle,
// so flat grazing snow cliffs evaluate to `0.0` (suppressing thick smudgy black blobs) while true
// silhouettes, sharp rock crests, and 90-degree architectural corners evaluate to `~1.0`
// (`UNVERIFIED` host shader calibration).
fn ink_pair_convexity(d_c: f32, d_a: f32, d_b: f32, d_sky: f32) -> f32 {
    let da = select(d_sky, max(d_a, d_sky), d_a > 1e-6);
    let db = select(d_sky, max(d_b, d_sky), d_b > 1e-6);
    let step_far = max(max(d_c - da, d_c - db), 0.0);
    if (step_far <= 1e-7) {
        return 0.0;
    }
    let lap = max(2.0 * d_c - da - db, 0.0);
    return clamp(lap / step_far, 0.0, 1.0);
}

// Smooth grazing-angle anti-blob gate controlled by `normal_threshold_scale` (`1.0` = default
// `0.28..0.58` convexity band, `0.0` = bypass grazing suppression; `UNVERIFIED` host calibration).
fn ink_grazing_gate(curv: f32, normal_threshold_scale: f32) -> f32 {
    if (normal_threshold_scale <= 1e-4) {
        return 1.0;
    }
    let lo = clamp(0.28 * normal_threshold_scale, 0.0, 0.88);
    let hi = clamp(lo + 0.30, lo + 0.04, 1.0);
    return smoothstep(lo, hi, curv);
}

// Parameterized smooth atmospheric far-horizon ink dissolve in direct reverse-Z depth space:
// - Close foreground (`z <= fade_start_uu`, default `850 uu`): exact `1.0` with zero divisions.
// - Midground ridges & distant sky-bordering structures (`fade_start_uu..fade_end_uu`, default
//   `850..3200 uu`): smooth C1 polynomial dissolve to `0.0` (zero `pow(0, y)` hazard) with strong
//   `0.88` sky-edge softening when `borders_sky` is true so distant fogged ribs dissolve cleanly
//   into arctic horizon fog (UNVERIFIED live visual calibration).
fn ink_far_distance_atten_range(
    d_c: f32,
    near_plane: f32,
    fade_start_uu: f32,
    fade_end_uu: f32,
    borders_sky: bool,
) -> f32 {
    if (!(d_c > 1e-6) || !(near_plane > 1e-4)) {
        return 0.0;
    }
    if (fade_end_uu <= 0.0 || fade_start_uu >= 65000.0) {
        return 1.0;
    }
    let start_uu = max(fade_start_uu, 1.0);
    let end_uu = max(fade_end_uu, start_uu + 1.0);
    let d_fade_start = near_plane / start_uu;
    if (d_c >= d_fade_start) {
        return 1.0;
    }
    let d_fade_end = near_plane / end_uu;
    if (d_c <= d_fade_end) {
        return 0.0;
    }
    let z_c = near_plane / d_c;
    let t = clamp((z_c - start_uu) / (end_uu - start_uu), 0.0, 1.0);
    let u = clamp(1.0 - t, 0.0, 1.0);
    let s = u * u * (3.0 - 2.0 * u);
    let base = s * u;
    if (borders_sky) {
        let sky_mul = 1.0 - 0.88 * t;
        return clamp(base * sky_mul, 0.0, 1.0);
    }
    return base;
}

// Smooth atmospheric far-horizon ink dissolve at default `850..3200 uu` range (UNVERIFIED live).
fn ink_far_distance_atten(d_c: f32, near_plane: f32) -> f32 {
    return ink_far_distance_atten_range(d_c, near_plane, 850.0, 3200.0, false);
}

// Reusable dual-fog atmospheric transmittance ink dissolve for reverse-Z depth `d_c`:
// preserves `< 500 uu` foreground silhouettes at `1.0`, dissolves distant outlines smoothly toward
// `0.0` proportional to combined primary + secondary Beer-Lambert transmittance, and strictly
// guards `pow()` against zero bases (UNVERIFIED live calibration).
fn ink_dual_fog_transmittance_atten(
    d_c: f32,
    near_plane: f32,
    fog_density: f32,
    fog_start: f32,
    fog_max_opacity: f32,
    sec_density: f32,
    sec_start: f32,
    sec_max_opacity: f32,
) -> f32 {
    if (!(d_c > 1e-6) || !(near_plane > 1e-4)) {
        return 0.0;
    }
    let f1_d = max(fog_density, 0.0);
    let f1_max = clamp(fog_max_opacity, 0.0, 1.0);
    let f2_d = max(sec_density, 0.0);
    let f2_max = clamp(sec_max_opacity, 0.0, 1.0);
    if ((f1_d <= 1e-6 || f1_max <= 1e-6) && (f2_d <= 1e-6 || f2_max <= 1e-6)) {
        return 1.0;
    }
    let z_ink = min(near_plane / d_c, 64000.0);
    var fog_t1 = 0.0;
    if (f1_d > 1e-6 && f1_max > 1e-6) {
        let f1_start = select(max(fog_start, 500.0), 550.0, fog_start <= 0.0);
        let tau_1 = min(f1_d * max(z_ink - f1_start, 0.0) * 0.95, 20.0);
        fog_t1 = min(1.0 - exp(-tau_1), f1_max);
    }
    var fog_t2 = 0.0;
    if (f2_d > 1e-6 && f2_max > 1e-6) {
        let f2_start = max(sec_start, 500.0);
        let tau_2 = min(f2_d * max(z_ink - f2_start, 0.0) * 0.95, 20.0);
        fog_t2 = min(1.0 - exp(-tau_2), f2_max);
    }
    let transmittance = clamp((1.0 - fog_t1) * (1.0 - fog_t2), 0.0, 1.0);
    return select(
        pow(max(transmittance, 1e-6), 2.2),
        0.0,
        transmittance <= 1e-4,
    );
}

// Height-aware ray fog density factor in `[0.0, 1.0]` for classic slab (`height_falloff == 0.0`)
// + exponential `HeightFog` (`height_falloff > 0.0`) with ceiling `fog_height_uu` (`H_max`).
// Pass `height_falloff < 0.0` to bypass height modulation and fall back to uniform distance fog
// (`UNVERIFIED` host-side integration).
fn ink_height_fog_ray_factor(
    camera_z_uu: f32,
    pixel_z_uu: f32,
    fog_height_uu: f32,
    height_falloff: f32,
) -> f32 {
    if (!(height_falloff >= 0.0)
        || !(height_falloff <= 1e30)
        || !(camera_z_uu <= 1e30 && camera_z_uu >= -1e30)
        || !(pixel_z_uu <= 1e30 && pixel_z_uu >= -1e30)
        || !(fog_height_uu <= 1e30 && fog_height_uu >= -1e30)) {
        return 1.0;
    }
    let z_lo = min(camera_z_uu, pixel_z_uu);
    let z_hi = max(camera_z_uu, pixel_z_uu);
    let dz = z_hi - z_lo;
    if (height_falloff <= 1e-6) {
        if (z_hi <= fog_height_uu) {
            return 1.0;
        }
        if (z_lo >= fog_height_uu) {
            return 0.0;
        }
        return clamp((fog_height_uu - z_lo) / max(dz, 1e-4), 0.0, 1.0);
    }
    let k = min(height_falloff, 10.0);
    if (dz <= 1e-3) {
        let h = 0.5 * (z_lo + z_hi);
        if (h <= fog_height_uu) {
            return 1.0;
        }
        return exp(-min(k * (h - fog_height_uu), 20.0));
    }
    let len_below = clamp(fog_height_uu - z_lo, 0.0, dz);
    let a = max(z_lo - fog_height_uu, 0.0);
    let b = max(z_hi - fog_height_uu, 0.0);
    var above_frac = 0.0;
    if (b > a) {
        let k_span = k * (b - a);
        if (k_span < 1e-4) {
            let mid_h = 0.5 * (a + b);
            above_frac = exp(-min(k * mid_h, 20.0)) * ((b - a) / dz);
        } else {
            let ea = exp(-min(k * a, 20.0));
            let eb = exp(-min(k * b, 20.0));
            above_frac = (ea - eb) / max(k * dz, 1e-6);
        }
    }
    return clamp(len_below / dz + above_frac, 0.0, 1.0);
}

// Height-aware classic slab + exponential `HeightFog` transmittance dissolve for world cel ink:
// high cliff tops above valley fog (`SouthernShelf_P`/`Ice_P`) retain crisp ink while dense near
// valley blizzard silhouettes attenuate smoothly. Passing `height_falloff < 0.0` falls back
// identically to `ink_dual_fog_transmittance_atten` (`UNVERIFIED` host-side integration).
fn ink_height_aware_fog_atten(
    d_c: f32,
    near_plane: f32,
    fog_density: f32,
    fog_start: f32,
    fog_max_opacity: f32,
    sec_density: f32,
    sec_start: f32,
    sec_max_opacity: f32,
    camera_z_uu: f32,
    pixel_z_uu: f32,
    fog_height_uu: f32,
    height_falloff: f32,
) -> f32 {
    if (!(d_c > 1e-6) || !(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let f1_d = max(fog_density, 0.0);
    let f1_max = clamp(fog_max_opacity, 0.0, 1.0);
    let f2_d = max(sec_density, 0.0);
    let f2_max = clamp(sec_max_opacity, 0.0, 1.0);
    if ((f1_d <= 1e-6 || f1_max <= 1e-6) && (f2_d <= 1e-6 || f2_max <= 1e-6)) {
        return 1.0;
    }
    let h_factor = ink_height_fog_ray_factor(camera_z_uu, pixel_z_uu, fog_height_uu, height_falloff);
    if (h_factor <= 1e-6) {
        return 1.0;
    }
    let z_ink = min(near_plane / d_c, 64000.0);
    var fog_t1 = 0.0;
    if (f1_d > 1e-6 && f1_max > 1e-6) {
        let f1_start = select(max(fog_start, 500.0), 550.0, fog_start <= 0.0);
        let tau_1 = min(f1_d * max(z_ink - f1_start, 0.0) * 0.95 * h_factor, 20.0);
        fog_t1 = min(1.0 - exp(-tau_1), f1_max);
    }
    var fog_t2 = 0.0;
    if (f2_d > 1e-6 && f2_max > 1e-6) {
        let f2_start = max(sec_start, 500.0);
        let tau_2 = min(f2_d * max(z_ink - f2_start, 0.0) * 0.95 * h_factor, 20.0);
        fog_t2 = min(1.0 - exp(-tau_2), f2_max);
    }
    let transmittance = clamp((1.0 - fog_t1) * (1.0 - fog_t2), 0.0, 1.0);
    return select(
        pow(max(transmittance, 1e-6), 2.2),
        0.0,
        transmittance <= 1e-4,
    );
}

// Integrated-GPU fast 4-tap cardinal cross Sobel one-sided reverse-Z comic ink at resolution-scaled
// `±stride` (`±2` texels at `<= 1080p`): cuts depth texture bandwidth by 50% (4 loads vs 8) while
// preserving exact horizontal (`12.0`) and vertical (`3.6`) axis-aligned silhouette response and
// exact world `smoothstep(0.10, 1.00, g)` without invented grazing or distance-fade gates
// (UNVERIFIED host performance profile).
fn compute_bl2_ink_alpha_4tap(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
) -> f32 {
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }

    // 4 cardinal neighbors at resolution-scaled TexelOffset (`2.0 * max(W/1920, 1.0)`).
    let s = ink_tap_stride(f32(max_c.x + 1), f32(max_c.y + 1));
    let d_t = ink_load_depth(c + vec2<i32>( 0, -s.y), max_c);
    let d_l = ink_load_depth(c + vec2<i32>(-s.x,  0), max_c);
    let d_r = ink_load_depth(c + vec2<i32>( s.x,  0), max_c);
    let d_b = ink_load_depth(c + vec2<i32>( 0,  s.y), max_c);

    // Zero-division flat/closer fast reject: `g <= 12.53 * (1/0.993 - 1) = 0.0883 < 0.10`.
    let d_min = min(min(d_t, d_b), min(d_l, d_r));
    if (d_min > 1e-6 && d_min >= d_c * 0.993) {
        return 0.0;
    }

    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    let rel_t = ink_rel_depth_one_sided(d_c, d_t, d_sky);
    let rel_l = ink_rel_depth_one_sided(d_c, d_l, d_sky);
    let rel_r = ink_rel_depth_one_sided(d_c, d_r, d_sky);
    let rel_b = ink_rel_depth_one_sided(d_c, d_b, d_sky);

    let gx = 12.0 * (rel_r - rel_l);
    let gy = 3.6 * (rel_b - rel_t);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10, 1.00, g);
    return clamp(edge * strength, 0.0, 1.0);
}

// Exact BL2 FEdgeDetectionPostProcessBlendPixelShader (`EdgeDetectionPostProcessEffect_0`,
// `Startup.upk` + `ORACLE-LIVE-3`): 8-tap one-sided relative-depth 3x3 Sobel at proportional
// resolution-scaled `TexelOffset` (`HFilterAxisCoeff = 2.0`, `HFilterDiagCoeff = 5.0`,
// `VFilterAxisCoeff = 1.2`, `VFilterDiagCoeff = 1.2`, `SobelPower = 1.0`, `FarDist = 65000.0`),
// world `smoothstep(0.10, 1.00, g)`, with zero invented grazing or distance-fade gates so
// existing callers with `DEFAULT_NORMAL_INK_WEIGHT = 1.0` stay bit-identical.
// For opt-in reverse-Z grazing-convexity anti-blob gating (`UNVERIFIED`), call
// `compute_bl2_ink_alpha_grazing` or `compute_bl2_ink_alpha_tuned`.
fn compute_bl2_ink_alpha(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
) -> f32 {
    let _unused = inv_fx + inv_fy + normal_weight + detail_weight;
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }

    // 8 neighbors at proportional resolution-scaled TexelOffset (`720p -> 1`, `1080p -> 2`, `4K -> 4`).
    let s = ink_tap_stride(max(width, f32(max_c.x + 1)), max(height, f32(max_c.y + 1)));
    let d_tl = ink_load_depth(c + vec2<i32>(-s.x, -s.y), max_c);
    let d_t  = ink_load_depth(c + vec2<i32>(   0, -s.y), max_c);
    let d_tr = ink_load_depth(c + vec2<i32>( s.x, -s.y), max_c);
    let d_l  = ink_load_depth(c + vec2<i32>(-s.x,    0), max_c);
    let d_r  = ink_load_depth(c + vec2<i32>( s.x,    0), max_c);
    let d_bl = ink_load_depth(c + vec2<i32>(-s.x,  s.y), max_c);
    let d_b  = ink_load_depth(c + vec2<i32>(   0,  s.y), max_c);
    let d_br = ink_load_depth(c + vec2<i32>( s.x,  s.y), max_c);

    // Zero-division flat/closer fast reject: `g <= 12.53 * (1/0.993 - 1) = 0.0883 < 0.10`.
    let d_min = min(
        min(min(d_tl, d_t), min(d_tr, d_l)),
        min(min(d_r, d_bl), min(d_b, d_br)),
    );
    if (d_min > 1e-6 && d_min >= d_c * 0.993) {
        return 0.0;
    }

    // One-sided direct reverse-Z depth ratio: closer neighbors clamp to 0 so ink only strokes foreground sides.
    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    let rel_tl = ink_rel_depth_one_sided(d_c, d_tl, d_sky);
    let rel_t  = ink_rel_depth_one_sided(d_c, d_t,  d_sky);
    let rel_tr = ink_rel_depth_one_sided(d_c, d_tr, d_sky);
    let rel_l  = ink_rel_depth_one_sided(d_c, d_l,  d_sky);
    let rel_r  = ink_rel_depth_one_sided(d_c, d_r,  d_sky);
    let rel_bl = ink_rel_depth_one_sided(d_c, d_bl, d_sky);
    let rel_b  = ink_rel_depth_one_sided(d_c, d_b,  d_sky);
    let rel_br = ink_rel_depth_one_sided(d_c, d_br, d_sky);

    // Anisotropic 3x3 Sobel: horizontal (axis 2.0, diag 5.0), vertical (axis 1.2, diag 1.2).
    let gx = (5.0 * rel_tr + 2.0 * rel_r + 5.0 * rel_br)
           - (5.0 * rel_tl + 2.0 * rel_l + 5.0 * rel_bl);
    let gy = (1.2 * rel_bl + 1.2 * rel_b + 1.2 * rel_br)
           - (1.2 * rel_tl + 1.2 * rel_t + 1.2 * rel_tr);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10, 1.00, g);
    return clamp(edge * strength, 0.0, 1.0);
}

// Exact BL2 multiplicative comic ink (`factor = 1.0 - edge` reaching exact `0.0` pure jet black
// `#000000`, with BL2's `factor <= 244.0 / 255.0` alpha-test cutoff and `0.0 * Inf -> NaN` guard).
fn apply_bl2_ink(rgb: vec3<f32>, ink_alpha: f32) -> vec3<f32> {
    let factor = clamp(1.0 - ink_alpha, 0.0, 1.0);
    if (factor > (244.0 / 255.0)) {
        return rgb;
    }
    if (factor <= 1e-6) {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    return rgb * factor;
}

// Exact BL2 `EdgeDetectionPostProcessEffect_0` multiplicative linear-HDR factor in `[0.0, 1.0]`:
// returns `1.0` for sky or when `factor > 244.0 / 255.0`, and reaches exact `0.0` (`#000000` pure
// jet black) on crisp world silhouettes. Shared by pre-fog `EdgeApply` (before `HeightFog`) and
// standalone ink passes.
fn compute_bl2_ink_factor_exact(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
) -> f32 {
    let edge = compute_bl2_ink_alpha(
        c,
        max_c,
        d_c,
        f32(max_c.x + 1),
        f32(max_c.y + 1),
        near_plane,
        strength,
        1.0,
        1.0,
        0.0,
        0.0,
    );
    let factor = clamp(1.0 - edge, 0.0, 1.0);
    if (factor > (244.0 / 255.0)) {
        return 1.0;
    }
    return factor;
}

// Pre-fog linear-HDR multiplicative WillowOutline application (`SceneColor.rgb *= factor`),
// designed to run BEFORE `HeightFog` so foreground rock/snow edges hit `#000000` while distant
// inked surfaces dissolve naturally into exact fog inscattering.
fn apply_bl2_ink_pre_fog_hdr(
    scene_hdr: vec3<f32>,
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
) -> vec3<f32> {
    return scene_hdr * compute_bl2_ink_factor_exact(c, max_c, d_c, near_plane, strength);
}

// Live-tune parameterized 4-tap cardinal cross Sobel comic ink (`InkLiveOverrides`).
// Default overrides (`depth_threshold_scale = 1.0`, `normal_threshold_scale = 0.0`,
// `far_fade_start_uu = 0.0`, `far_fade_end_uu = 0.0`) match exact `smoothstep(0.10, 1.00, g)`
// with zero grazing or distance-fade gates (UNVERIFIED host performance/live-tune path).
fn compute_bl2_ink_alpha_4tap_tuned(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
    depth_threshold_scale: f32,
    normal_threshold_scale: f32,
    far_fade_start_uu: f32,
    far_fade_end_uu: f32,
) -> f32 {
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }
    let has_far_fade = far_fade_end_uu > 0.0 && far_fade_start_uu < 65000.0;
    if (has_far_fade && ink_far_distance_atten_range(d_c, near_plane, far_fade_start_uu, far_fade_end_uu, false) <= 1e-4) {
        return 0.0;
    }

    let s = ink_tap_stride(f32(max_c.x + 1), f32(max_c.y + 1));
    let d_t = ink_load_depth(c + vec2<i32>( 0, -s.y), max_c);
    let d_l = ink_load_depth(c + vec2<i32>(-s.x,  0), max_c);
    let d_r = ink_load_depth(c + vec2<i32>( s.x,  0), max_c);
    let d_b = ink_load_depth(c + vec2<i32>( 0,  s.y), max_c);

    let d_scale = clamp(depth_threshold_scale, 0.1, 4.0);
    let flat_ratio = clamp(1.0 - 0.007 * min(d_scale, 1.0), 0.993, 0.9995);
    let d_min = min(min(d_t, d_b), min(d_l, d_r));
    if (d_min > 1e-6 && d_min >= d_c * flat_ratio) {
        return 0.0;
    }

    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    var grazing_gate = 1.0;
    if (normal_threshold_scale > 1e-4) {
        let curv = max(
            ink_pair_convexity(d_c, d_l, d_r, d_sky),
            ink_pair_convexity(d_c, d_t, d_b, d_sky),
        );
        grazing_gate = ink_grazing_gate(curv, normal_threshold_scale);
        if (grazing_gate <= 1e-4) {
            return 0.0;
        }
    }
    var dist_atten = 1.0;
    if (has_far_fade) {
        let borders_sky = d_min <= d_sky_cutoff;
        dist_atten = ink_far_distance_atten_range(
            d_c,
            near_plane,
            far_fade_start_uu,
            far_fade_end_uu,
            borders_sky,
        );
        if (dist_atten <= 1e-4) {
            return 0.0;
        }
    }

    let rel_t = ink_rel_depth_one_sided(d_c, d_t, d_sky);
    let rel_l = ink_rel_depth_one_sided(d_c, d_l, d_sky);
    let rel_r = ink_rel_depth_one_sided(d_c, d_r, d_sky);
    let rel_b = ink_rel_depth_one_sided(d_c, d_b, d_sky);

    let gx = 12.0 * (rel_r - rel_l);
    let gy = 3.6 * (rel_b - rel_t);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10 * d_scale, 1.00 * d_scale, g) * grazing_gate;
    return clamp(edge * dist_atten * strength, 0.0, 1.0);
}

// Fast 4-tap cardinal cross Sobel comic ink with optional grazing-convexity anti-blob gate
// (`normal_weight > 0.0` suppresses shallow snow-slope blobs while keeping 90-degree corners crisp;
// `normal_weight == 0.0` matches `compute_bl2_ink_alpha_4tap` bit-identically; `UNVERIFIED`).
fn compute_bl2_ink_alpha_4tap_grazing(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
    normal_weight: f32,
) -> f32 {
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }

    let s = ink_tap_stride(f32(max_c.x + 1), f32(max_c.y + 1));
    let d_t = ink_load_depth(c + vec2<i32>( 0, -s.y), max_c);
    let d_l = ink_load_depth(c + vec2<i32>(-s.x,  0), max_c);
    let d_r = ink_load_depth(c + vec2<i32>( s.x,  0), max_c);
    let d_b = ink_load_depth(c + vec2<i32>( 0,  s.y), max_c);

    let d_min = min(min(d_t, d_b), min(d_l, d_r));
    if (d_min > 1e-6 && d_min >= d_c * 0.993) {
        return 0.0;
    }

    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    var grazing_gate = 1.0;
    if (normal_weight > 1e-4) {
        let curv = max(
            ink_pair_convexity(d_c, d_l, d_r, d_sky),
            ink_pair_convexity(d_c, d_t, d_b, d_sky),
        );
        grazing_gate = ink_grazing_gate(curv, normal_weight);
        if (grazing_gate <= 1e-4) {
            return 0.0;
        }
    }

    let rel_t = ink_rel_depth_one_sided(d_c, d_t, d_sky);
    let rel_l = ink_rel_depth_one_sided(d_c, d_l, d_sky);
    let rel_r = ink_rel_depth_one_sided(d_c, d_r, d_sky);
    let rel_b = ink_rel_depth_one_sided(d_c, d_b, d_sky);

    let gx = 12.0 * (rel_r - rel_l);
    let gy = 3.6 * (rel_b - rel_t);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10, 1.00, g);
    let gated_edge = select(edge, edge * grazing_gate, normal_weight > 1e-4);
    return clamp(gated_edge * strength, 0.0, 1.0);
}

// Opt-in 8-tap one-sided relative-depth 3x3 Sobel comic ink with reverse-Z grazing-convexity
// anti-blob gate (`normal_weight > 0.0` suppresses shallow snow-slope blobs while preserving
// crisp 90-degree corners; `normal_weight == 0.0` matches `compute_bl2_ink_alpha` bit-identically;
// `UNVERIFIED` host calibration).
fn compute_bl2_ink_alpha_grazing(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    strength: f32,
    normal_weight: f32,
) -> f32 {
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }

    let s = ink_tap_stride(max(width, f32(max_c.x + 1)), max(height, f32(max_c.y + 1)));
    let d_tl = ink_load_depth(c + vec2<i32>(-s.x, -s.y), max_c);
    let d_t  = ink_load_depth(c + vec2<i32>(   0, -s.y), max_c);
    let d_tr = ink_load_depth(c + vec2<i32>( s.x, -s.y), max_c);
    let d_l  = ink_load_depth(c + vec2<i32>(-s.x,    0), max_c);
    let d_r  = ink_load_depth(c + vec2<i32>( s.x,    0), max_c);
    let d_bl = ink_load_depth(c + vec2<i32>(-s.x,  s.y), max_c);
    let d_b  = ink_load_depth(c + vec2<i32>(   0,  s.y), max_c);
    let d_br = ink_load_depth(c + vec2<i32>( s.x,  s.y), max_c);

    let d_min = min(
        min(min(d_tl, d_t), min(d_tr, d_l)),
        min(min(d_r, d_bl), min(d_b, d_br)),
    );
    if (d_min > 1e-6 && d_min >= d_c * 0.993) {
        return 0.0;
    }

    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    var grazing_gate = 1.0;
    if (normal_weight > 1e-4) {
        let curv_hv = max(
            ink_pair_convexity(d_c, d_l, d_r, d_sky),
            ink_pair_convexity(d_c, d_t, d_b, d_sky),
        );
        let curv_diag = max(
            ink_pair_convexity(d_c, d_tl, d_br, d_sky),
            ink_pair_convexity(d_c, d_tr, d_bl, d_sky),
        );
        grazing_gate = ink_grazing_gate(max(curv_hv, curv_diag), normal_weight);
        if (grazing_gate <= 1e-4) {
            return 0.0;
        }
    }

    let rel_tl = ink_rel_depth_one_sided(d_c, d_tl, d_sky);
    let rel_t  = ink_rel_depth_one_sided(d_c, d_t,  d_sky);
    let rel_tr = ink_rel_depth_one_sided(d_c, d_tr, d_sky);
    let rel_l  = ink_rel_depth_one_sided(d_c, d_l,  d_sky);
    let rel_r  = ink_rel_depth_one_sided(d_c, d_r,  d_sky);
    let rel_bl = ink_rel_depth_one_sided(d_c, d_bl, d_sky);
    let rel_b  = ink_rel_depth_one_sided(d_c, d_b,  d_sky);
    let rel_br = ink_rel_depth_one_sided(d_c, d_br, d_sky);

    let gx = (5.0 * rel_tr + 2.0 * rel_r + 5.0 * rel_br)
           - (5.0 * rel_tl + 2.0 * rel_l + 5.0 * rel_bl);
    let gy = (1.2 * rel_bl + 1.2 * rel_b + 1.2 * rel_br)
           - (1.2 * rel_tl + 1.2 * rel_t + 1.2 * rel_tr);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10, 1.00, g);
    let gated_edge = select(edge, edge * grazing_gate, normal_weight > 1e-4);
    return clamp(gated_edge * strength, 0.0, 1.0);
}

// Live-tune parameterized 8-tap one-sided relative-depth 3x3 Sobel comic ink (`InkLiveOverrides`).
// Default overrides (`depth_threshold_scale = 1.0`, `normal_threshold_scale = 0.0`,
// `far_fade_start_uu = 0.0`, `far_fade_end_uu = 0.0`) match exact BL2 `WillowOutline`
// (`smoothstep(0.10, 1.00, g)`, zero grazing gate, zero invented distance fade).
fn compute_bl2_ink_alpha_tuned(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    near_plane: f32,
    strength: f32,
    depth_threshold_scale: f32,
    normal_threshold_scale: f32,
    far_fade_start_uu: f32,
    far_fade_end_uu: f32,
) -> f32 {
    if (!(near_plane > 1e-4) || near_plane >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || d_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }
    let has_far_fade = far_fade_end_uu > 0.0 && far_fade_start_uu < 65000.0;
    if (has_far_fade && ink_far_distance_atten_range(d_c, near_plane, far_fade_start_uu, far_fade_end_uu, false) <= 1e-4) {
        return 0.0;
    }

    let s = ink_tap_stride(f32(max_c.x + 1), f32(max_c.y + 1));
    let d_tl = ink_load_depth(c + vec2<i32>(-s.x, -s.y), max_c);
    let d_t  = ink_load_depth(c + vec2<i32>(   0, -s.y), max_c);
    let d_tr = ink_load_depth(c + vec2<i32>( s.x, -s.y), max_c);
    let d_l  = ink_load_depth(c + vec2<i32>(-s.x,    0), max_c);
    let d_r  = ink_load_depth(c + vec2<i32>( s.x,    0), max_c);
    let d_bl = ink_load_depth(c + vec2<i32>(-s.x,  s.y), max_c);
    let d_b  = ink_load_depth(c + vec2<i32>(   0,  s.y), max_c);
    let d_br = ink_load_depth(c + vec2<i32>( s.x,  s.y), max_c);

    let d_scale = clamp(depth_threshold_scale, 0.1, 4.0);
    let flat_ratio = clamp(1.0 - 0.007 * min(d_scale, 1.0), 0.993, 0.9995);
    let d_min = min(
        min(min(d_tl, d_t), min(d_tr, d_l)),
        min(min(d_r, d_bl), min(d_b, d_br)),
    );
    if (d_min > 1e-6 && d_min >= d_c * flat_ratio) {
        return 0.0;
    }

    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);
    var grazing_gate = 1.0;
    if (normal_threshold_scale > 1e-4) {
        let curv_hv = max(
            ink_pair_convexity(d_c, d_l, d_r, d_sky),
            ink_pair_convexity(d_c, d_t, d_b, d_sky),
        );
        let curv_diag = max(
            ink_pair_convexity(d_c, d_tl, d_br, d_sky),
            ink_pair_convexity(d_c, d_tr, d_bl, d_sky),
        );
        grazing_gate = ink_grazing_gate(max(curv_hv, curv_diag), normal_threshold_scale);
        if (grazing_gate <= 1e-4) {
            return 0.0;
        }
    }
    var dist_atten = 1.0;
    if (has_far_fade) {
        let borders_sky = d_min <= d_sky_cutoff;
        dist_atten = ink_far_distance_atten_range(
            d_c,
            near_plane,
            far_fade_start_uu,
            far_fade_end_uu,
            borders_sky,
        );
        if (dist_atten <= 1e-4) {
            return 0.0;
        }
    }

    let rel_tl = ink_rel_depth_one_sided(d_c, d_tl, d_sky);
    let rel_t  = ink_rel_depth_one_sided(d_c, d_t,  d_sky);
    let rel_tr = ink_rel_depth_one_sided(d_c, d_tr, d_sky);
    let rel_l  = ink_rel_depth_one_sided(d_c, d_l,  d_sky);
    let rel_r  = ink_rel_depth_one_sided(d_c, d_r,  d_sky);
    let rel_bl = ink_rel_depth_one_sided(d_c, d_bl, d_sky);
    let rel_b  = ink_rel_depth_one_sided(d_c, d_b,  d_sky);
    let rel_br = ink_rel_depth_one_sided(d_c, d_br, d_sky);

    let gx = (5.0 * rel_tr + 2.0 * rel_r + 5.0 * rel_br)
           - (5.0 * rel_tl + 2.0 * rel_l + 5.0 * rel_bl);
    let gy = (1.2 * rel_bl + 1.2 * rel_b + 1.2 * rel_br)
           - (1.2 * rel_tl + 1.2 * rel_t + 1.2 * rel_tr);
    let g = sqrt(gx * gx + gy * gy);
    let edge = smoothstep(0.10 * d_scale, 1.00 * d_scale, g) * grazing_gate;
    return clamp(edge * dist_atten * strength, 0.0, 1.0);
}
"#;

/// Reusable WGSL helper for BL2's `FForegroundEdgeDetectionPostProcessBlendPixelShader` (8-tap
/// **two-sided** relative-depth 3x3 Sobel at `±2` texels on `vm_depth_tex`, linear
/// `edge = clamp(sqrt(gx^2 + gy^2), 0, 1)`, darkened via [`apply_bl2_ink`] when
/// `1 - edge <= 244 / 255`).
///
/// Expects [`BL2_INK_HELPERS_WGSL`] and `vm_depth_tex: texture_depth_2d` in the enclosing WGSL
/// module. Background neighbors (`d_vm <= 1e-6`) map to `65536.0` uu so outer silhouettes of Maya's
/// hands and held weapon receive crisp `Y = 0` Willow ink while world depth never bleeds across
/// foreground geometry.
///
/// **Status: UNVERIFIED** live visual calibration.
pub const BL2_FOREGROUND_INK_HELPERS_WGSL: &str = r#"
fn vm_ink_load_depth(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(vm_depth_tex, ink_clamp_coord(c, max_c), 0);
}

// BL2 FForegroundEdgeDetectionPostProcessBlendPixelShader: 8-tap two-sided relative-depth 3x3 Sobel
// at ±2 texels on the foreground viewmodel depth buffer (`HFilterAxis = 2.0`, `HFilterDiag = 5.0`,
// `VFilterAxis = 1.2`, `VFilterDiag = 1.2`, linear `edge = clamp(sqrt(gx^2 + gy^2), 0, 1)`) using
// direct reverse-Z depth ratios (`d_vm_c / max(d_i, d_sky) - 1.0`; UNVERIFIED live).
fn compute_bl2_foreground_ink_alpha(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_vm_c: f32,
    vm_near: f32,
    strength: f32,
) -> f32 {
    if (!(vm_near > 1e-4) || vm_near >= 65000.0) {
        return 0.0;
    }
    let d_sky_cutoff = vm_near * (1.0 / 65000.0);
    if (!(d_vm_c > 1e-6) || d_vm_c <= d_sky_cutoff || strength <= 1e-4) {
        return 0.0;
    }

    // 8 neighbors at resolution-scaled TexelOffset (`±2` at `<= 1080p`, scaled above 1080p).
    // Background (`d_vm <= 1e-6`) maps to `d_sky = vm_near / 65536.0` (`65536.0` uu), creating a
    // crisp silhouette edge along the outer contour.
    let s = ink_tap_stride(f32(max_c.x + 1), f32(max_c.y + 1));
    let d_tl = vm_ink_load_depth(c + vec2<i32>(-s.x, -s.y), max_c);
    let d_t  = vm_ink_load_depth(c + vec2<i32>(   0, -s.y), max_c);
    let d_tr = vm_ink_load_depth(c + vec2<i32>( s.x, -s.y), max_c);
    let d_l  = vm_ink_load_depth(c + vec2<i32>(-s.x,    0), max_c);
    let d_r  = vm_ink_load_depth(c + vec2<i32>( s.x,    0), max_c);
    let d_bl = vm_ink_load_depth(c + vec2<i32>(-s.x,  s.y), max_c);
    let d_b  = vm_ink_load_depth(c + vec2<i32>(   0,  s.y), max_c);
    let d_br = vm_ink_load_depth(c + vec2<i32>( s.x,  s.y), max_c);

    // Zero-division flat-interior fast reject (well below 244/255 alpha cutoff even at max strength 2.0).
    let d_min = min(
        min(min(d_tl, d_t), min(d_tr, d_l)),
        min(min(d_r, d_bl), min(d_b, d_br)),
    );
    let d_max = max(
        max(max(d_tl, d_t), max(d_tr, d_l)),
        max(max(d_r, d_bl), max(d_b, d_br)),
    );
    if (d_min > 1e-6 && d_min >= d_vm_c * 0.9995 && d_max <= d_vm_c * 1.0005) {
        return 0.0;
    }

    // Two-sided direct reverse-Z depth ratio (`rel_i = d_vm_c / d_eff_i - 1.0 == z_i / z_c - 1.0`):
    // outlines both outer contours and interior hand/weapon depth overlaps cleanly on the foreground viewmodel.
    let d_sky = max(vm_near * (1.0 / 65536.0), 1e-10);
    let rel_tl = ink_rel_depth_two_sided(d_vm_c, d_tl, d_sky);
    let rel_t  = ink_rel_depth_two_sided(d_vm_c, d_t,  d_sky);
    let rel_tr = ink_rel_depth_two_sided(d_vm_c, d_tr, d_sky);
    let rel_l  = ink_rel_depth_two_sided(d_vm_c, d_l,  d_sky);
    let rel_r  = ink_rel_depth_two_sided(d_vm_c, d_r,  d_sky);
    let rel_bl = ink_rel_depth_two_sided(d_vm_c, d_bl, d_sky);
    let rel_b  = ink_rel_depth_two_sided(d_vm_c, d_b,  d_sky);
    let rel_br = ink_rel_depth_two_sided(d_vm_c, d_br, d_sky);

    let gx = (5.0 * rel_tr + 2.0 * rel_r + 5.0 * rel_br)
           - (5.0 * rel_tl + 2.0 * rel_l + 5.0 * rel_bl);
    let gy = (1.2 * rel_bl + 1.2 * rel_b + 1.2 * rel_br)
           - (1.2 * rel_tl + 1.2 * rel_t + 1.2 * rel_tr);
    let edge = clamp(sqrt(gx * gx + gy * gy), 0.0, 1.0);
    return clamp(edge * strength, 0.0, 1.0);
}
"#;

/// Real-time `--live-tune` overrides for Borderlands 2 screen-space comic ink outlines
/// (**UNVERIFIED** host live calibration). Any `None` field falls back to the active [`InkParams`]
/// / [`crate::postprocess::PostProcessConfig`] defaults; setting [`InkLiveOverrides::default()`]
/// cleanly reverts to baseline behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InkLiveOverrides {
    /// Override overall world & foreground ink strength in `0.0..=2.0`.
    pub ink_strength: Option<f32>,
    /// Multiplier applied to the relative-depth Sobel smoothstep thresholds in `0.1..=4.0`
    /// (`1.0` = default, `< 1.0` = denser / more sensitive lines, `> 1.0` = sparser / crisper).
    pub depth_threshold_scale: Option<f32>,
    /// Multiplier applied to the grazing-angle planar convexity anti-blob gate in `0.0..=3.0`
    /// (`1.0` = default snow-cliff anti-blobbing, `0.0` = disable grazing suppression, `> 1.0` =
    /// stricter silhouette-only creases).
    pub normal_threshold_scale: Option<f32>,
    /// Override distance (uu) where atmospheric far-horizon ink dissolve begins (`1.0..=64000.0`).
    pub far_fade_start_uu: Option<f32>,
    /// Override distance (uu) where atmospheric far-horizon ink dissolve reaches `0.0`
    /// (clamped strictly above `far_fade_start_uu`, up to `65000.0`).
    pub far_fade_end_uu: Option<f32>,
}

impl InkLiveOverrides {
    /// Returns `true` when all override fields are `None` (no live overrides active).
    pub const fn is_empty(&self) -> bool {
        self.ink_strength.is_none()
            && self.depth_threshold_scale.is_none()
            && self.normal_threshold_scale.is_none()
            && self.far_fade_start_uu.is_none()
            && self.far_fade_end_uu.is_none()
    }

    /// Returns a copy with every present field clamped to safe finite GPU bounds (dropping
    /// non-finite values to `None`).
    pub fn sanitized(self) -> Self {
        let finite_clamp = |opt: Option<f32>, lo: f32, hi: f32| {
            opt.and_then(|v| v.is_finite().then(|| v.clamp(lo, hi)))
        };
        Self {
            ink_strength: finite_clamp(self.ink_strength, 0.0, 2.0),
            depth_threshold_scale: finite_clamp(self.depth_threshold_scale, 0.1, 4.0),
            normal_threshold_scale: finite_clamp(self.normal_threshold_scale, 0.0, 3.0),
            far_fade_start_uu: finite_clamp(self.far_fade_start_uu, 1.0, 64_000.0),
            far_fade_end_uu: finite_clamp(self.far_fade_end_uu, 2.0, WILLOW_INK_SKY_DEPTH_UU),
        }
    }

    /// Resolved Sobel depth-threshold scale (`1.0` when unset).
    pub fn resolved_depth_threshold_scale(&self) -> f32 {
        self.sanitized().depth_threshold_scale.unwrap_or(1.0)
    }

    /// Resolved grazing-angle normal/convexity threshold scale (`0.0` when unset so exact BL2
    /// `WillowOutline` runs with no grazing-convexity gate unless explicitly enabled via `--live-tune`).
    pub fn resolved_normal_threshold_scale(&self) -> f32 {
        self.sanitized().normal_threshold_scale.unwrap_or(0.0)
    }

    /// Resolved `(far_fade_start_uu, far_fade_end_uu)` for `--live-tune` distance fade.
    /// Returns `(0.0, 0.0)` (disabled) when both overrides are unset so exact BL2 `WillowOutline`
    /// runs with no invented `850..3200 uu` distance fade; when either bound is explicitly set,
    /// guarantees `end > start`.
    pub fn resolved_far_fade_range(&self) -> (f32, f32) {
        let s = self.sanitized();
        if s.far_fade_start_uu.is_none() && s.far_fade_end_uu.is_none() {
            return (0.0, 0.0);
        }
        let start = s.far_fade_start_uu.unwrap_or(WILLOW_INK_DIST_FADE_START_UU);
        let raw_end = s.far_fade_end_uu.unwrap_or(WILLOW_INK_DIST_FADE_END_UU);
        let end = raw_end.max(start + 1.0).min(WILLOW_INK_SKY_DEPTH_UU);
        (start.min(end - 1.0).max(1.0), end)
    }

    /// Applies any present [`Self::ink_strength`] override onto `params` and sanitizes.
    pub fn apply_to_ink_params(&self, mut params: InkParams) -> InkParams {
        if let Some(strength) = self.sanitized().ink_strength {
            params.strength = strength;
        }
        params.sanitized()
    }
}

/// CPU mirror of WGSL `ink_tap_stride`: returns the proportional resolution-scaled neighbor tap
/// stride `(stride_x, stride_y)` (`clamp(round(2.0 * (W / 1920.0)), 1, 16)` and
/// `clamp(round(2.0 * (H / 1080.0)), 1, 16)` so `720p -> (1, 1)`, `1080p -> (2, 2)`,
/// `1440p -> (3, 3)`, `4K -> (4, 4)`; **UNVERIFIED** vs live BL2 720p `TexelOffset`).
pub fn willow_ink_tap_stride(width: u32, height: u32) -> (i32, i32) {
    let sx = (2.0 * (f64::from(width) / f64::from(WILLOW_INK_REF_WIDTH)))
        .round_ties_even()
        .clamp(
            f64::from(WILLOW_INK_MIN_TEXEL_OFFSET),
            f64::from(WILLOW_INK_MAX_TEXEL_OFFSET),
        ) as i32;
    let sy = (2.0 * (f64::from(height) / f64::from(WILLOW_INK_REF_HEIGHT)))
        .round_ties_even()
        .clamp(
            f64::from(WILLOW_INK_MIN_TEXEL_OFFSET),
            f64::from(WILLOW_INK_MAX_TEXEL_OFFSET),
        ) as i32;
    (sx, sy)
}

/// CPU mirror of WGSL `ink_pair_convexity`: returns `0.0` on any flat affine grazing plane in
/// reverse-Z and `1.0` on true silhouettes and 90-degree corners (**UNVERIFIED** host calibration).
pub fn eval_willow_ink_pair_convexity(d_c: f32, d_a: f32, d_b: f32, near_plane: f32) -> f32 {
    if !d_c.is_finite()
        || !(d_c > 1e-6)
        || !near_plane.is_finite()
        || !(near_plane > 1e-4)
        || near_plane >= WILLOW_INK_SKY_DEPTH_UU
    {
        return 0.0;
    }
    let d_sky = (near_plane * (1.0 / 65_536.0)).max(1e-10);
    let da = if d_a.is_finite() && d_a > 1e-6 {
        d_a.max(d_sky)
    } else {
        d_sky
    };
    let db = if d_b.is_finite() && d_b > 1e-6 {
        d_b.max(d_sky)
    } else {
        d_sky
    };
    let dc = f64::from(d_c);
    let da_f = f64::from(da);
    let db_f = f64::from(db);
    let step_far = (dc - da_f).max(dc - db_f).max(0.0);
    if step_far <= 1e-7 {
        return 0.0;
    }
    let lap = (2.0 * dc - da_f - db_f).max(0.0);
    let out = (lap / step_far).clamp(0.0, 1.0) as f32;
    if out.is_finite() { out } else { 0.0 }
}

/// CPU mirror of WGSL `ink_grazing_gate`: smoothstep anti-blob gate controlled by
/// `normal_threshold_scale` (**UNVERIFIED** host calibration).
pub fn eval_willow_ink_grazing_gate(curv: f32, normal_threshold_scale: f32) -> f32 {
    if !normal_threshold_scale.is_finite() || normal_threshold_scale <= 1e-4 {
        return 1.0;
    }
    if !curv.is_finite() {
        return 0.0;
    }
    let lo = (WILLOW_INK_GRAZING_CURV_LO * normal_threshold_scale).clamp(0.0, 0.88);
    let hi = (lo + (WILLOW_INK_GRAZING_CURV_HI - WILLOW_INK_GRAZING_CURV_LO))
        .clamp(lo + 0.04, 1.0);
    let t = ((curv - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// CPU mirror of WGSL `ink_far_distance_atten_range`: returns exact `1.0` for close/midground
/// distances (`<= fade_start_uu`), dissolves smoothly to `0.0` at `fade_end_uu`, and applies extra
/// sky-edge atmospheric softening when `borders_sky` is true (**UNVERIFIED** live calibration).
pub fn eval_willow_ink_distance_atten_range(
    z_uu: f32,
    fade_start_uu: f32,
    fade_end_uu: f32,
    borders_sky: bool,
) -> f32 {
    if !z_uu.is_finite() || z_uu <= 0.0 {
        return 0.0;
    }
    if (fade_end_uu.is_finite() && fade_end_uu <= 0.0)
        || (fade_start_uu.is_finite() && fade_start_uu >= WILLOW_INK_SKY_DEPTH_UU)
    {
        return 1.0;
    }
    let start_uu = if fade_start_uu.is_finite() {
        fade_start_uu.max(1.0)
    } else {
        WILLOW_INK_DIST_FADE_START_UU
    };
    let end_uu = if fade_end_uu.is_finite() {
        fade_end_uu.max(start_uu + 1.0)
    } else {
        WILLOW_INK_DIST_FADE_END_UU.max(start_uu + 1.0)
    };
    if z_uu >= end_uu {
        return 0.0;
    }
    if z_uu <= start_uu {
        return 1.0;
    }
    let t = ((z_uu - start_uu) / (end_uu - start_uu)).clamp(0.0, 1.0);
    let u = (1.0 - t).clamp(0.0, 1.0);
    let s = u * u * (3.0 - 2.0 * u);
    let base = (s * u).clamp(0.0, 1.0);
    if borders_sky {
        (base * (1.0 - WILLOW_INK_SKY_EDGE_FADE_WEIGHT * t)).clamp(0.0, 1.0)
    } else {
        base
    }
}

/// CPU mirror of WGSL `ink_far_distance_atten`: returns exact `1.0` for close foreground
/// distances (`<= WILLOW_INK_DIST_FADE_START_UU = 850 uu`), dissolves smoothly to `0.0` across
/// `850..3200 uu` so midground snow ridges, fogged train ribs, and distant ice cliffs dissolve
/// seamlessly into pale arctic horizon fog, and returns `0.0` for sky or non-finite distances
/// (**UNVERIFIED** live visual calibration).
pub fn eval_willow_ink_distance_atten(z_uu: f32) -> f32 {
    eval_willow_ink_distance_atten_range(
        z_uu,
        WILLOW_INK_DIST_FADE_START_UU,
        WILLOW_INK_DIST_FADE_END_UU,
        false,
    )
}

/// Default near fade start distance (uu) for [`InkDistanceProfile`] (`850.0 uu` — preserves
/// crisp `1.0` comic outlines on close foreground actors, weapons, and props; **UNVERIFIED** host
/// blend curve).
pub const DEFAULT_INK_NEAR_FADE_START_UU: f32 = WILLOW_INK_DIST_FADE_START_UU;

/// Default far fade end distance (uu) for [`InkDistanceProfile`] (`3200.0 uu` — tapers midground
/// snow horizon ridges, fogged wreckage ribs, and distant peaks cleanly to
/// [`DEFAULT_INK_FAR_FLOOR`]; **UNVERIFIED** host blend curve).
pub const DEFAULT_INK_FAR_FADE_END_UU: f32 = WILLOW_INK_DIST_FADE_END_UU;

/// Default far-distance comic ink attenuation floor for [`InkDistanceProfile`] (`0.0` — keeps
/// distant snowy ridges and Sanctuary skyline free of dark outline clutter; **UNVERIFIED** host
/// blend curve).
pub const DEFAULT_INK_FAR_FLOOR: f32 = 0.0;

/// Distance-attenuated comic ink weight profile preserving `1.0` crisp outlines up to
/// [`Self::near_fade_start_uu`] and smoothly tapering via a C1 Hermite curve to [`Self::far_floor`]
/// past [`Self::far_fade_end_uu`] so distant snowy peaks and Sanctuary skyline stay clean.
///
/// Strictly additive host helper leaving the cooked BL2 8-tap Sobel kernel and `#1393` outputs
/// 100% untouched. **Status: UNVERIFIED** host blend curve (AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkDistanceProfile {
    /// Linear view distance (uu) up to which comic ink weight stays at exact `1.0`
    /// (clamped to `0.0..=(WILLOW_INK_SKY_DEPTH_UU - 1.0)`).
    pub near_fade_start_uu: f32,
    /// Linear view distance (uu) at and beyond which comic ink weight settles at [`Self::far_floor`]
    /// (strictly greater than `near_fade_start_uu`, up to [`WILLOW_INK_SKY_DEPTH_UU`]).
    pub far_fade_end_uu: f32,
    /// Minimum ink weight in `[0.0, 1.0]` retained past [`Self::far_fade_end_uu`].
    pub far_floor: f32,
}

impl Default for InkDistanceProfile {
    fn default() -> Self {
        Self {
            near_fade_start_uu: DEFAULT_INK_NEAR_FADE_START_UU,
            far_fade_end_uu: DEFAULT_INK_FAR_FADE_END_UU,
            far_floor: DEFAULT_INK_FAR_FLOOR,
        }
    }
}

impl InkDistanceProfile {
    /// Constructs a new [`InkDistanceProfile`] with explicit fade distances and far floor
    /// (**UNVERIFIED** host blend curve).
    pub const fn new(near_fade_start_uu: f32, far_fade_end_uu: f32, far_floor: f32) -> Self {
        Self {
            near_fade_start_uu,
            far_fade_end_uu,
            far_floor,
        }
    }

    /// Returns a finite, ordered copy guaranteeing `0.0 <= near_fade_start_uu < far_fade_end_uu <= 65000.0`
    /// and `0.0 <= far_floor <= 1.0` even if constructed with `NaN`, `Inf`, negative, or inverted bounds.
    pub fn sanitized(self) -> Self {
        let max_near = WILLOW_INK_SKY_DEPTH_UU - 1.0;
        let near = if self.near_fade_start_uu.is_finite() {
            self.near_fade_start_uu.clamp(0.0, max_near)
        } else {
            DEFAULT_INK_NEAR_FADE_START_UU
        };
        let min_far = (near + 1.0).min(WILLOW_INK_SKY_DEPTH_UU);
        let far = if self.far_fade_end_uu.is_finite() {
            self.far_fade_end_uu.clamp(min_far, WILLOW_INK_SKY_DEPTH_UU)
        } else {
            DEFAULT_INK_FAR_FADE_END_UU.clamp(min_far, WILLOW_INK_SKY_DEPTH_UU)
        };
        let floor = if self.far_floor.is_finite() {
            self.far_floor.clamp(0.0, 1.0)
        } else {
            DEFAULT_INK_FAR_FLOOR
        };
        Self {
            near_fade_start_uu: near,
            far_fade_end_uu: far,
            far_floor: floor,
        }
    }

    /// Evaluates the smooth C1 distance-attenuated comic ink weight in `[far_floor, 1.0]` at
    /// linear view distance `distance_uu` (**UNVERIFIED** host blend curve):
    /// - `distance_uu <= near_fade_start_uu`: returns exact `1.0`.
    /// - `near_fade_start_uu < distance_uu < far_fade_end_uu`: monotonically non-increasing
    ///   Hermite smoothstep falloff from `1.0` to `far_floor`.
    /// - `distance_uu >= far_fade_end_uu`, `+Inf`, or `NaN`: returns `far_floor` (never `NaN`).
    pub fn evaluate_ink_distance_weight(&self, distance_uu: f32) -> f32 {
        let p = self.sanitized();
        if distance_uu.is_nan() || distance_uu == f32::INFINITY {
            return p.far_floor;
        }
        if distance_uu == f32::NEG_INFINITY || distance_uu <= p.near_fade_start_uu {
            return 1.0;
        }
        if distance_uu >= p.far_fade_end_uu {
            return p.far_floor;
        }
        let span = (p.far_fade_end_uu - p.near_fade_start_uu).max(1.0);
        let t = ((distance_uu - p.near_fade_start_uu) / span).clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        let weight = 1.0 + (p.far_floor - 1.0) * s;
        weight.clamp(p.far_floor, 1.0)
    }

    /// Applies [`Self::evaluate_ink_distance_weight`] to a Sobel comic ink `edge` alpha in `[0.0, 1.0]`
    /// without altering the underlying Sobel gradient (`0.0` on non-finite `edge`; **UNVERIFIED**).
    pub fn attenuate_edge(&self, edge: f32, distance_uu: f32) -> f32 {
        if !edge.is_finite() {
            return 0.0;
        }
        (edge.clamp(0.0, 1.0) * self.evaluate_ink_distance_weight(distance_uu)).clamp(0.0, 1.0)
    }
}

/// Evaluates the default [`InkDistanceProfile`] comic ink attenuation weight at linear view
/// distance `distance_uu` (`1.0` up to `850 uu`, smooth C1 taper to `0.0` past `3200 uu`;
/// **UNVERIFIED** host blend curve).
pub fn evaluate_ink_distance_weight(distance_uu: f32) -> f32 {
    InkDistanceProfile::default().evaluate_ink_distance_weight(distance_uu)
}

/// CPU mirror of WGSL `ink_dual_fog_transmittance_atten`: combines primary and optional secondary
/// Beer-Lambert atmospheric fog transmittance past `fog_start` (with `< 500 uu` foreground
/// protection) and dissolves distant silhouettes smoothly toward `0.0` with no dark outline floor
/// (**UNVERIFIED** live calibration).
#[allow(clippy::too_many_arguments)]
pub fn eval_willow_ink_fog_attenuation(
    z_uu: f32,
    fog_density: f32,
    fog_start_uu: f32,
    fog_max_opacity: f32,
    secondary_density: f32,
    secondary_start_uu: f32,
    secondary_max_opacity: f32,
) -> f32 {
    if !z_uu.is_finite() || z_uu <= 0.0 {
        return 0.0;
    }
    let f1_d = if fog_density.is_finite() && fog_density > 0.0 {
        fog_density
    } else {
        0.0
    };
    let f1_max = if fog_max_opacity.is_finite() {
        fog_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let f2_d = if secondary_density.is_finite() && secondary_density > 0.0 {
        secondary_density
    } else {
        0.0
    };
    let f2_max = if secondary_max_opacity.is_finite() {
        secondary_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if (f1_d <= 1e-6 || f1_max <= 1e-6) && (f2_d <= 1e-6 || f2_max <= 1e-6) {
        return 1.0;
    }
    let z = z_uu.min(WILLOW_INK_FOG_MAX_DEPTH_UU);
    let fog_t1 = if f1_d > 1e-6 && f1_max > 1e-6 {
        let f1_start = if fog_start_uu.is_finite() && fog_start_uu > 0.0 {
            fog_start_uu.max(WILLOW_INK_FOG_FOREGROUND_PROTECT_UU)
        } else {
            WILLOW_INK_FOG_START_UU
        };
        let tau_1 = (f64::from(f1_d)
            * f64::from((z - f1_start).max(0.0))
            * f64::from(WILLOW_INK_FOG_OPTICAL_SCALE))
        .min(20.0);
        ((1.0 - exp_f64(-tau_1)) as f32).min(f1_max)
    } else {
        0.0
    };
    let fog_t2 = if f2_d > 1e-6 && f2_max > 1e-6 {
        let f2_start = if secondary_start_uu.is_finite() && secondary_start_uu > 0.0 {
            secondary_start_uu.max(WILLOW_INK_FOG_FOREGROUND_PROTECT_UU)
        } else {
            WILLOW_INK_FOG_FOREGROUND_PROTECT_UU
        };
        let tau_2 = (f64::from(f2_d)
            * f64::from((z - f2_start).max(0.0))
            * f64::from(WILLOW_INK_FOG_OPTICAL_SCALE))
        .min(20.0);
        ((1.0 - exp_f64(-tau_2)) as f32).min(f2_max)
    } else {
        0.0
    };
    let transmittance = ((1.0 - fog_t1) * (1.0 - fog_t2)).clamp(0.0, 1.0);
    if transmittance <= 1e-4 {
        0.0
    } else {
        pow_f32(transmittance.max(1e-6), WILLOW_INK_FOG_POWER_EXPONENT).clamp(0.0, 1.0)
    }
}

/// Optional world-space height-fog parameters for [`eval_willow_ink_height_fog_attenuation`]
/// (classic slab ceiling `fog_height_uu` = `H_max` + optional exponential `height_falloff`;
/// **UNVERIFIED** host-side integration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeightFogInkParams {
    /// Camera world Z elevation (uu).
    pub camera_z_uu: f32,
    /// Shaded surface world Z elevation (uu).
    pub pixel_z_uu: f32,
    /// Height-fog reference ceiling `H_max` (uu).
    pub fog_height_uu: f32,
    /// Exponential height falloff rate `k >= 0.0` (1/uu; `0.0` = classic flat slab below `H_max`).
    pub height_falloff: f32,
}

/// CPU mirror of WGSL `ink_height_fog_ray_factor`: computes the height-aware ray fog density
/// factor in `[0.0, 1.0]` for classic slab (`height_falloff == 0.0`) + exponential `HeightFog`
/// (`height_falloff > 0.0`) relative to ceiling `fog_height_uu` (`H_max`). Non-finite inputs or
/// `height_falloff < 0.0` fall back safely to `1.0` (**UNVERIFIED** host-side integration).
pub fn eval_willow_ink_height_fog_ray_factor(
    camera_z_uu: f32,
    pixel_z_uu: f32,
    fog_height_uu: f32,
    height_falloff: f32,
) -> f32 {
    if !camera_z_uu.is_finite()
        || !pixel_z_uu.is_finite()
        || !fog_height_uu.is_finite()
        || !height_falloff.is_finite()
        || height_falloff < 0.0
    {
        return 1.0;
    }
    let z_lo = f64::from(camera_z_uu.min(pixel_z_uu));
    let z_hi = f64::from(camera_z_uu.max(pixel_z_uu));
    let h_max = f64::from(fog_height_uu);
    let dz = z_hi - z_lo;
    if height_falloff <= 1e-6 {
        if z_hi <= h_max {
            return 1.0;
        }
        if z_lo >= h_max {
            return 0.0;
        }
        return ((h_max - z_lo) / dz.max(1e-4)).clamp(0.0, 1.0) as f32;
    }
    let k = f64::from(height_falloff).min(10.0);
    if dz <= 1e-3 {
        let h = 0.5 * (z_lo + z_hi);
        if h <= h_max {
            return 1.0;
        }
        return exp_f64(-(k * (h - h_max)).min(20.0)).clamp(0.0, 1.0) as f32;
    }
    let len_below = (h_max - z_lo).clamp(0.0, dz);
    let a = (z_lo - h_max).max(0.0);
    let b = (z_hi - h_max).max(0.0);
    let above_frac = if b > a {
        let k_span = k * (b - a);
        if k_span < 1e-4 {
            let mid_h = 0.5 * (a + b);
            exp_f64(-(k * mid_h).min(20.0)) * ((b - a) / dz)
        } else {
            let ea = exp_f64(-(k * a).min(20.0));
            let eb = exp_f64(-(k * b).min(20.0));
            (ea - eb) / (k * dz).max(1e-6)
        }
    } else {
        0.0
    };
    let out = (len_below / dz + above_frac).clamp(0.0, 1.0) as f32;
    if out.is_finite() { out } else { 1.0 }
}

/// CPU mirror of WGSL `ink_height_aware_fog_atten`: integrates classic slab ceiling `H_max` and
/// exponential `HeightFalloff` when `height_fog` is `Some(_)`, while falling back identically to
/// [`eval_willow_ink_fog_attenuation`] when `height_fog` is `None` so high cliff tops above valley
/// fog (`SouthernShelf_P`/`Ice_P`) retain crisp cel ink while dense valley blizzard silhouettes
/// dissolve smoothly (**UNVERIFIED** host-side integration).
#[allow(clippy::too_many_arguments)]
pub fn eval_willow_ink_height_fog_attenuation(
    z_uu: f32,
    fog_density: f32,
    fog_start_uu: f32,
    fog_max_opacity: f32,
    secondary_density: f32,
    secondary_start_uu: f32,
    secondary_max_opacity: f32,
    height_fog: Option<HeightFogInkParams>,
) -> f32 {
    let Some(hf) = height_fog else {
        return eval_willow_ink_fog_attenuation(
            z_uu,
            fog_density,
            fog_start_uu,
            fog_max_opacity,
            secondary_density,
            secondary_start_uu,
            secondary_max_opacity,
        );
    };
    if !z_uu.is_finite() || z_uu <= 0.0 {
        return 0.0;
    }
    let f1_d = if fog_density.is_finite() && fog_density > 0.0 {
        fog_density
    } else {
        0.0
    };
    let f1_max = if fog_max_opacity.is_finite() {
        fog_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let f2_d = if secondary_density.is_finite() && secondary_density > 0.0 {
        secondary_density
    } else {
        0.0
    };
    let f2_max = if secondary_max_opacity.is_finite() {
        secondary_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if (f1_d <= 1e-6 || f1_max <= 1e-6) && (f2_d <= 1e-6 || f2_max <= 1e-6) {
        return 1.0;
    }
    let h_factor = f64::from(eval_willow_ink_height_fog_ray_factor(
        hf.camera_z_uu,
        hf.pixel_z_uu,
        hf.fog_height_uu,
        hf.height_falloff,
    ));
    if h_factor <= 1e-6 {
        return 1.0;
    }
    let z = z_uu.min(WILLOW_INK_FOG_MAX_DEPTH_UU);
    let fog_t1 = if f1_d > 1e-6 && f1_max > 1e-6 {
        let f1_start = if fog_start_uu.is_finite() && fog_start_uu > 0.0 {
            fog_start_uu.max(WILLOW_INK_FOG_FOREGROUND_PROTECT_UU)
        } else {
            WILLOW_INK_FOG_START_UU
        };
        let tau_1 = (f64::from(f1_d)
            * f64::from((z - f1_start).max(0.0))
            * f64::from(WILLOW_INK_FOG_OPTICAL_SCALE)
            * h_factor)
            .min(20.0);
        ((1.0 - exp_f64(-tau_1)) as f32).min(f1_max)
    } else {
        0.0
    };
    let fog_t2 = if f2_d > 1e-6 && f2_max > 1e-6 {
        let f2_start = if secondary_start_uu.is_finite() && secondary_start_uu > 0.0 {
            secondary_start_uu.max(WILLOW_INK_FOG_FOREGROUND_PROTECT_UU)
        } else {
            WILLOW_INK_FOG_FOREGROUND_PROTECT_UU
        };
        let tau_2 = (f64::from(f2_d)
            * f64::from((z - f2_start).max(0.0))
            * f64::from(WILLOW_INK_FOG_OPTICAL_SCALE)
            * h_factor)
            .min(20.0);
        ((1.0 - exp_f64(-tau_2)) as f32).min(f2_max)
    } else {
        0.0
    };
    let transmittance = ((1.0 - fog_t1) * (1.0 - fog_t2)).clamp(0.0, 1.0);
    if transmittance <= 1e-4 {
        0.0
    } else {
        pow_f32(transmittance.max(1e-6), WILLOW_INK_FOG_POWER_EXPONENT).clamp(0.0, 1.0)
    }
}

/// CPU mirror of WGSL `ink_rel_depth_one_sided`: computes the one-sided relative depth ratio
/// directly from reverse-Z depths `d_c` and `d_i` (`d_c / max(d_i, d_sky) - 1.0`, clamped to `>= 0`)
/// without dividing `near_plane / d_i` (**UNVERIFIED**).
pub fn eval_willow_ink_rel_depth_reverse_z(d_c: f32, d_i: f32, near_plane: f32) -> f32 {
    if !d_c.is_finite()
        || !(d_c > 1e-6)
        || !near_plane.is_finite()
        || !(near_plane > 1e-4)
        || near_plane >= WILLOW_INK_SKY_DEPTH_UU
    {
        return 0.0;
    }
    if d_i.is_finite() && d_i >= d_c {
        return 0.0;
    }
    let d_sky = (near_plane * (1.0 / 65_536.0)).max(1e-10);
    let d_eff = if d_i.is_finite() && d_i > 1e-6 {
        d_i.max(d_sky)
    } else {
        d_sky
    };
    let ratio = d_c / d_eff - 1.0;
    if !ratio.is_finite() {
        return 1.0e6;
    }
    ratio.max(0.0)
}

/// CPU mirror of [`compute_bl2_ink_alpha_tuned`] evaluated directly in reverse-Z depth space
/// (`d_neighbors_3x3` order: `[tl, t, tr, l, r, bl, b, br]`).
/// With default [`InkLiveOverrides::default()`], executes exact BL2 `WillowOutline`
/// (`smoothstep(0.10, 1.00, g)`, no grazing gate, no invented distance fade).
pub fn eval_willow_ink_edge_reverse_z_tuned(
    d_c: f32,
    d_neighbors_3x3: [f32; 8],
    near_plane: f32,
    strength: f32,
    overrides: InkLiveOverrides,
) -> f32 {
    let eff_strength = overrides.sanitized().ink_strength.unwrap_or(strength);
    if !d_c.is_finite()
        || !near_plane.is_finite()
        || !(near_plane > 1e-4)
        || near_plane >= WILLOW_INK_SKY_DEPTH_UU
        || !eff_strength.is_finite()
        || eff_strength <= 1e-4
    {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / WILLOW_INK_SKY_DEPTH_UU);
    if !(d_c > 1e-6) || d_c <= d_sky_cutoff {
        return 0.0;
    }
    let (fade_start, fade_end) = overrides.resolved_far_fade_range();
    let has_far_fade = fade_end > 0.0 && fade_start < WILLOW_INK_SKY_DEPTH_UU;
    if has_far_fade
        && eval_willow_ink_distance_atten_range(near_plane / d_c, fade_start, fade_end, false)
            <= 1e-4
    {
        return 0.0;
    }
    let d_scale = overrides.resolved_depth_threshold_scale();
    let flat_ratio = (1.0 - 0.007 * d_scale.min(1.0)).clamp(WILLOW_INK_FLAT_REJECT_RATIO, 0.9995);
    let all_finite = d_neighbors_3x3.iter().all(|d| d.is_finite());
    let d_min = if all_finite {
        d_neighbors_3x3.iter().copied().fold(f32::INFINITY, f32::min)
    } else {
        0.0
    };
    if all_finite && d_min > 1e-6 && d_min >= d_c * flat_ratio {
        return 0.0;
    }
    let normal_scale = overrides.resolved_normal_threshold_scale();
    let grazing_gate = if normal_scale > 1e-4 {
        let curv_hv =
            eval_willow_ink_pair_convexity(d_c, d_neighbors_3x3[3], d_neighbors_3x3[4], near_plane)
                .max(eval_willow_ink_pair_convexity(
                    d_c,
                    d_neighbors_3x3[1],
                    d_neighbors_3x3[6],
                    near_plane,
                ));
        let curv_diag =
            eval_willow_ink_pair_convexity(d_c, d_neighbors_3x3[0], d_neighbors_3x3[7], near_plane)
                .max(eval_willow_ink_pair_convexity(
                    d_c,
                    d_neighbors_3x3[2],
                    d_neighbors_3x3[5],
                    near_plane,
                ));
        let g = eval_willow_ink_grazing_gate(curv_hv.max(curv_diag), normal_scale);
        if g <= 1e-4 {
            return 0.0;
        }
        g
    } else {
        1.0
    };
    let dist_atten = if has_far_fade {
        let borders_sky = d_min <= d_sky_cutoff;
        let a = eval_willow_ink_distance_atten_range(
            near_plane / d_c,
            fade_start,
            fade_end,
            borders_sky,
        );
        if a <= 1e-4 {
            return 0.0;
        }
        a
    } else {
        1.0
    };
    let [r_tl, r_t, r_tr, r_l, r_r, r_bl, r_b, r_br] = [
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[0], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[1], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[2], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[3], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[4], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[5], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[6], near_plane)),
        f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_neighbors_3x3[7], near_plane)),
    ];
    let h_axis = f64::from(WILLOW_INK_H_AXIS_COEFF);
    let h_diag = f64::from(WILLOW_INK_H_DIAG_COEFF);
    let v_axis = f64::from(WILLOW_INK_V_AXIS_COEFF);
    let v_diag = f64::from(WILLOW_INK_V_DIAG_COEFF);
    let gx = (h_diag * r_tr + h_axis * r_r + h_diag * r_br)
        - (h_diag * r_tl + h_axis * r_l + h_diag * r_bl);
    let gy = (v_diag * r_bl + v_axis * r_b + v_diag * r_br)
        - (v_diag * r_tl + v_axis * r_t + v_diag * r_tr);
    let g = sqrt_f64(gx * gx + gy * gy) as f32;
    if !g.is_finite() {
        return 0.0;
    }
    let lo = WILLOW_INK_SMOOTHSTEP_LO * d_scale;
    let hi = WILLOW_INK_SMOOTHSTEP_HI * d_scale;
    let u = ((g - lo) / (hi - lo)).clamp(0.0, 1.0);
    let edge = u * u * (3.0 - 2.0 * u) * grazing_gate;
    (edge * dist_atten * eff_strength).clamp(0.0, 1.0)
}

/// CPU mirror of [`compute_bl2_ink_alpha`] evaluated directly in reverse-Z depth space
/// (`d_neighbors_3x3` order: `[tl, t, tr, l, r, bl, b, br]`, `normal_weight = 0.0`).
pub fn eval_willow_ink_edge_reverse_z(
    d_c: f32,
    d_neighbors_3x3: [f32; 8],
    near_plane: f32,
    strength: f32,
) -> f32 {
    eval_willow_ink_edge_reverse_z_tuned(
        d_c,
        d_neighbors_3x3,
        near_plane,
        strength,
        InkLiveOverrides::default(),
    )
}

/// CPU mirror of [`compute_bl2_ink_alpha`] with explicit `normal_weight` grazing-convexity gate:
/// when `normal_weight <= 1e-4` (or non-finite), returns the bit-identical depth-only result of
/// [`eval_willow_ink_edge_reverse_z`]; when `normal_weight > 1e-4`, suppresses flat grazing snow
/// slopes while preserving crisp 90-degree corners (**UNVERIFIED** host calibration).
pub fn eval_willow_ink_edge_reverse_z_with_normal_weight(
    d_c: f32,
    d_neighbors_3x3: [f32; 8],
    near_plane: f32,
    strength: f32,
    normal_weight: f32,
) -> f32 {
    if !normal_weight.is_finite() || normal_weight <= 1e-4 {
        return eval_willow_ink_edge_reverse_z(d_c, d_neighbors_3x3, near_plane, strength);
    }
    eval_willow_ink_edge_reverse_z_tuned(
        d_c,
        d_neighbors_3x3,
        near_plane,
        strength,
        InkLiveOverrides {
            normal_threshold_scale: Some(normal_weight),
            ..Default::default()
        },
    )
}

/// CPU mirror of [`compute_bl2_ink_alpha_4tap`] evaluated directly in reverse-Z depth space
/// (`d_cardinal` order: `[t, l, r, b]`; **UNVERIFIED** host performance profile).
pub fn eval_willow_ink_edge_reverse_z_4tap(
    d_c: f32,
    d_cardinal: [f32; 4],
    near_plane: f32,
    strength: f32,
) -> f32 {
    if !d_c.is_finite()
        || !near_plane.is_finite()
        || !(near_plane > 1e-4)
        || near_plane >= WILLOW_INK_SKY_DEPTH_UU
        || !strength.is_finite()
        || strength <= 1e-4
    {
        return 0.0;
    }
    let d_sky_cutoff = near_plane * (1.0 / WILLOW_INK_SKY_DEPTH_UU);
    if !(d_c > 1e-6) || d_c <= d_sky_cutoff {
        return 0.0;
    }
    let all_finite = d_cardinal.iter().all(|d| d.is_finite());
    let d_min = if all_finite {
        d_cardinal.iter().copied().fold(f32::INFINITY, f32::min)
    } else {
        0.0
    };
    if all_finite && d_min > 1e-6 && d_min >= d_c * WILLOW_INK_FLAT_REJECT_RATIO {
        return 0.0;
    }
    let r_t = f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_cardinal[0], near_plane));
    let r_l = f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_cardinal[1], near_plane));
    let r_r = f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_cardinal[2], near_plane));
    let r_b = f64::from(eval_willow_ink_rel_depth_reverse_z(d_c, d_cardinal[3], near_plane));
    let gx = f64::from(WILLOW_INK_4TAP_H_COEFF) * (r_r - r_l);
    let gy = f64::from(WILLOW_INK_4TAP_V_COEFF) * (r_b - r_t);
    let g = sqrt_f64(gx * gx + gy * gy) as f32;
    if !g.is_finite() {
        return 0.0;
    }
    let u = ((g - WILLOW_INK_SMOOTHSTEP_LO) / (WILLOW_INK_SMOOTHSTEP_HI - WILLOW_INK_SMOOTHSTEP_LO))
        .clamp(0.0, 1.0);
    let edge = u * u * (3.0 - 2.0 * u);
    (edge * strength).clamp(0.0, 1.0)
}

/// CPU mirror of [`compute_bl2_ink_alpha_4tap_grazing`] evaluated directly in reverse-Z depth
/// space (`d_cardinal` order: `[t, l, r, b]`): when `normal_weight <= 1e-4` (or non-finite),
/// returns the bit-identical result of [`eval_willow_ink_edge_reverse_z_4tap`]; when
/// `normal_weight > 1e-4`, applies the cardinal grazing-convexity anti-blob gate (**UNVERIFIED**).
pub fn eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(
    d_c: f32,
    d_cardinal: [f32; 4],
    near_plane: f32,
    strength: f32,
    normal_weight: f32,
) -> f32 {
    if !normal_weight.is_finite() || normal_weight <= 1e-4 {
        return eval_willow_ink_edge_reverse_z_4tap(d_c, d_cardinal, near_plane, strength);
    }
    let base = eval_willow_ink_edge_reverse_z_4tap(d_c, d_cardinal, near_plane, 1.0);
    if base <= 0.0 || !strength.is_finite() || strength <= 1e-4 {
        return 0.0;
    }
    let curv = eval_willow_ink_pair_convexity(d_c, d_cardinal[1], d_cardinal[2], near_plane)
        .max(eval_willow_ink_pair_convexity(d_c, d_cardinal[0], d_cardinal[3], near_plane));
    let gate = eval_willow_ink_grazing_gate(curv, normal_weight);
    if gate <= 1e-4 {
        return 0.0;
    }
    (base * gate * strength).clamp(0.0, 1.0)
}

/// CPU mirror of BL2's 8-tap one-sided relative-depth 3x3 Sobel (`compute_bl2_ink_alpha`) for
/// deterministic unit testing (`z_neighbors_3x3` order: `[tl, t, tr, l, r, bl, b, br]`; **UNVERIFIED**).
pub fn eval_willow_ink_edge(z_c: f32, z_neighbors_3x3: [f32; 8], strength: f32) -> f32 {
    eval_willow_ink_edge_tuned(z_c, z_neighbors_3x3, strength, InkLiveOverrides::default())
}

/// CPU mirror of [`compute_bl2_ink_alpha_tuned`] in linear view-depth space (`z_neighbors_3x3`
/// order: `[tl, t, tr, l, r, bl, b, br]`; **UNVERIFIED**).
pub fn eval_willow_ink_edge_tuned(
    z_c: f32,
    z_neighbors_3x3: [f32; 8],
    strength: f32,
    overrides: InkLiveOverrides,
) -> f32 {
    let eff_strength = overrides.sanitized().ink_strength.unwrap_or(strength);
    if !z_c.is_finite()
        || z_c <= 0.0
        || z_c >= WILLOW_INK_SKY_DEPTH_UU
        || !eff_strength.is_finite()
        || eff_strength <= 1e-4
    {
        return 0.0;
    }
    let near = NEAR;
    let to_d = |zi: f32| -> f32 {
        if zi.is_finite() && zi > 0.0 && zi < WILLOW_INK_SKY_DEPTH_UU {
            near / zi
        } else {
            0.0
        }
    };
    let d_c = near / z_c;
    let dn = z_neighbors_3x3.map(to_d);
    eval_willow_ink_edge_reverse_z_tuned(d_c, dn, near, eff_strength, overrides)
}

/// CPU mirror of BL2's `FForegroundEdgeDetectionPostProcessBlendPixelShader` two-sided 8-tap
/// relative-depth 3x3 Sobel (`compute_bl2_foreground_ink_alpha`) for deterministic unit testing
/// (`z_neighbors_3x3` order: `[tl, t, tr, l, r, bl, b, br]`; values `<= 0` or non-finite represent
/// background pixels outside the viewmodel and map to `65536.0` uu; **UNVERIFIED**).
pub fn eval_willow_foreground_ink_edge(z_c: f32, z_neighbors_3x3: [f32; 8], strength: f32) -> f32 {
    if !z_c.is_finite()
        || z_c <= 0.0
        || z_c >= WILLOW_INK_SKY_DEPTH_UU
        || !strength.is_finite()
        || strength <= 1e-4
    {
        return 0.0;
    }
    let inv_zc = 1.0 / f64::from(z_c.max(1e-4));
    let rel = |zi: f32| -> f64 {
        let z = if zi.is_finite() && zi > 0.0 {
            zi.min(65_536.0)
        } else {
            65_536.0
        };
        f64::from(z) * inv_zc - 1.0
    };
    let [r_tl, r_t, r_tr, r_l, r_r, r_bl, r_b, r_br] = [
        rel(z_neighbors_3x3[0]),
        rel(z_neighbors_3x3[1]),
        rel(z_neighbors_3x3[2]),
        rel(z_neighbors_3x3[3]),
        rel(z_neighbors_3x3[4]),
        rel(z_neighbors_3x3[5]),
        rel(z_neighbors_3x3[6]),
        rel(z_neighbors_3x3[7]),
    ];
    let h_axis = f64::from(WILLOW_INK_H_AXIS_COEFF);
    let h_diag = f64::from(WILLOW_INK_H_DIAG_COEFF);
    let v_axis = f64::from(WILLOW_INK_V_AXIS_COEFF);
    let v_diag = f64::from(WILLOW_INK_V_DIAG_COEFF);
    let gx = (h_diag * r_tr + h_axis * r_r + h_diag * r_br)
        - (h_diag * r_tl + h_axis * r_l + h_diag * r_bl);
    let gy = (v_diag * r_bl + v_axis * r_b + v_diag * r_br)
        - (v_diag * r_tl + v_axis * r_t + v_diag * r_tr);
    let edge = (sqrt_f64(gx * gx + gy * gy) as f32).clamp(0.0, 1.0);
    (edge * strength).clamp(0.0, 1.0)
}

/// CPU mirror of [`apply_bl2_ink`]: exact BL2 multiplicative darkening `factor = clamp(1.0 - edge, 0.0, 1.0)`
/// reaching exact `0.0` (`#000000` pure jet black) on crisp silhouettes while leaving pixels with
/// `factor > 244.0 / 255.0` untouched.
pub fn apply_willow_ink_rgb(rgb: [f32; 3], edge: f32) -> [f32; 3] {
    let factor = if edge.is_finite() {
        (1.0 - edge.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let clean = [
        if rgb[0].is_finite() { rgb[0] } else { 0.0 },
        if rgb[1].is_finite() { rgb[1] } else { 0.0 },
        if rgb[2].is_finite() { rgb[2] } else { 0.0 },
    ];
    if factor > WILLOW_INK_DARKEN_CUTOFF {
        return clean;
    }
    if factor <= 1e-6 {
        return [0.0, 0.0, 0.0];
    }
    [clean[0] * factor, clean[1] * factor, clean[2] * factor]
}

/// CPU mirror of [`compute_bl2_ink_factor_exact`]: exact BL2 `EdgeDetectionPostProcessEffect_0`
/// multiplicative linear-HDR ink factor in `[0.0, 1.0]` (`1.0` when sky or `factor > 244/255`,
/// reaching exact `0.0` on crisp world silhouettes).
pub fn eval_willow_ink_factor_exact(z_c: f32, z_neighbors_3x3: [f32; 8], strength: f32) -> f32 {
    let edge = eval_willow_ink_edge(z_c, z_neighbors_3x3, strength);
    let factor = (1.0 - edge.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if factor > WILLOW_INK_DARKEN_CUTOFF {
        1.0
    } else {
        factor
    }
}

/// CPU mirror of [`apply_bl2_ink_pre_fog_hdr`]: multiplicatively darkens unfogged linear-HDR
/// `hdr_rgb` by [`eval_willow_ink_factor_exact`] prior to `HeightFog`.
pub fn apply_willow_ink_pre_fog_hdr_rgb(
    hdr_rgb: [f32; 3],
    z_c: f32,
    z_neighbors_3x3: [f32; 8],
    strength: f32,
) -> [f32; 3] {
    let factor = eval_willow_ink_factor_exact(z_c, z_neighbors_3x3, strength);
    let clean = [
        if hdr_rgb[0].is_finite() { hdr_rgb[0].max(0.0) } else { 0.0 },
        if hdr_rgb[1].is_finite() { hdr_rgb[1].max(0.0) } else { 0.0 },
        if hdr_rgb[2].is_finite() { hdr_rgb[2].max(0.0) } else { 0.0 },
    ];
    if factor <= 1e-6 {
        return [0.0, 0.0, 0.0];
    }
    [clean[0] * factor, clean[1] * factor, clean[2] * factor]
}

const STANDALONE_BINDINGS_WGSL: &str = r#"
struct InkParams {
    width: u32,
    height: u32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var<uniform> ink: InkParams;

@vertex
fn vs_ink(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
"#;

const STANDALONE_ENTRY_WGSL: &str = r#"
@fragment
fn fs_ink(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let max_c = vec2<i32>(max(i32(ink.width) - 1, 0), max(i32(ink.height) - 1, 0));
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let center = textureLoad(scene_color, c, 0);
    let d_c = ink_load_depth(c, max_c);
    let ink_alpha = compute_bl2_ink_alpha(
        c,
        max_c,
        d_c,
        f32(ink.width),
        f32(ink.height),
        ink.near_plane,
        ink.strength,
        ink.inv_fx,
        ink.inv_fy,
        ink.normal_weight,
        ink.detail_weight,
    );
    return vec4<f32>(apply_bl2_ink(center.rgb, ink_alpha), center.a);
}
"#;

/// Composes the complete standalone WGSL shader module for [`create_ink_pipeline`] from [`BL2_INK_HELPERS_WGSL`].
pub fn bl2_ink_standalone_wgsl() -> String {
    format!("{STANDALONE_BINDINGS_WGSL}\n{BL2_INK_HELPERS_WGSL}\n{STANDALONE_ENTRY_WGSL}")
}

/// Uniform parameters for the screen-space Borderlands 2 normal + depth comic ink pass (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkParams {
    pub width: u32,
    pub height: u32,
    pub near_plane: f32,
    pub strength: f32,
    /// Horizontal half-extent at unit view depth (`1 / P[0][0] = aspect * tan(vfov / 2)`).
    pub inv_fx: f32,
    /// Vertical half-extent at unit view depth (`1 / P[1][1] = tan(vfov / 2)`).
    pub inv_fy: f32,
    /// Weight multiplier for reconstructed view-space normal crease edges.
    pub normal_weight: f32,
    /// Weight multiplier for close-range perceptual luminance Sobel detail edges.
    pub detail_weight: f32,
}

impl InkParams {
    /// Builds [`InkParams`] using [`FOV_DEG`] and `width / height` aspect when no camera `view_proj` is supplied.
    pub fn with_default_fov(width: u32, height: u32, near_plane: f32, strength: f32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let aspect = f64::from(w) / f64::from(h);
        let inv_fy = tan_f64(f64::from(FOV_DEG) * (std::f64::consts::PI / 360.0));
        let inv_fx = inv_fy * aspect;
        Self {
            width: w,
            height: h,
            near_plane,
            strength,
            inv_fx: inv_fx as f32,
            inv_fy: inv_fy as f32,
            normal_weight: DEFAULT_NORMAL_INK_WEIGHT,
            detail_weight: DEFAULT_DETAIL_INK_WEIGHT,
        }
        .sanitized()
    }

    /// Builds [`InkParams`] by recovering exact projection half-extents `(inv_fx, inv_fy)` and infinite reverse-Z
    /// near plane directly from `view_proj` (`P * V`), falling back to `fallback_near` and [`FOV_DEG`] when
    /// `view_proj` is degenerate or uses a finite far plane.
    pub fn from_view_proj(
        width: u32,
        height: u32,
        view_proj: &Mat4,
        fallback_near: f32,
        strength: f32,
    ) -> Self {
        let fallback = Self::with_default_fov(width, height, fallback_near, strength);
        let row_len = |r: usize| -> f64 {
            let x = f64::from(view_proj.cols[0][r]);
            let y = f64::from(view_proj.cols[1][r]);
            let z = f64::from(view_proj.cols[2][r]);
            sqrt_f64(x * x + y * y + z * z)
        };
        let fx = row_len(0);
        let fy = row_len(1);
        let (inv_fx, inv_fy) = if fx.is_finite() && fx > 1e-5 && fy.is_finite() && fy > 1e-5 {
            ((1.0 / fx) as f32, (1.0 / fy) as f32)
        } else {
            (fallback.inv_fx, fallback.inv_fy)
        };

        // For `perspective_reverse_z_infinite`, row 2 of `P * V` is `[0, 0, 0, near]`.
        let row2_len = row_len(2);
        let vp_near = view_proj.cols[3][2];
        let near_plane = if row2_len.is_finite()
            && row2_len <= 1e-5
            && vp_near.is_finite()
            && vp_near > 1e-4
        {
            vp_near
        } else {
            fallback_near
        };

        Self {
            width: fallback.width,
            height: fallback.height,
            near_plane,
            strength,
            inv_fx,
            inv_fy,
            normal_weight: DEFAULT_NORMAL_INK_WEIGHT,
            detail_weight: DEFAULT_DETAIL_INK_WEIGHT,
        }
        .sanitized()
    }

    /// Overrides the reconstructed normal-crease ink weight.
    pub fn with_normal_weight(mut self, normal_weight: f32) -> Self {
        self.normal_weight = normal_weight;
        self.sanitized()
    }

    /// Overrides the close-range perceptual luminance Sobel detail weight.
    pub fn with_detail_weight(mut self, detail_weight: f32) -> Self {
        self.detail_weight = detail_weight;
        self.sanitized()
    }

    /// Returns a copy with all fields clamped to safe, finite GPU uniform bounds.
    pub fn sanitized(self) -> Self {
        let width = self.width.max(1);
        let height = self.height.max(1);
        let aspect = (f64::from(width) / f64::from(height)) as f32;
        let near_plane = if self.near_plane.is_finite() && self.near_plane > 1e-4 {
            self.near_plane.min(10_000.0)
        } else {
            NEAR
        };
        let strength = if self.strength.is_finite() {
            self.strength.clamp(0.0, 2.0)
        } else {
            DEFAULT_WORLD_INK_STRENGTH
        };
        let inv_fy = if self.inv_fy.is_finite() && self.inv_fy > 1e-4 {
            self.inv_fy.clamp(0.05, 16.0)
        } else {
            0.700_207_5
        };
        let inv_fx = if self.inv_fx.is_finite() && self.inv_fx > 1e-4 {
            self.inv_fx.clamp(0.05, 32.0)
        } else {
            (inv_fy * aspect).clamp(0.05, 32.0)
        };
        let normal_weight = if self.normal_weight.is_finite() {
            self.normal_weight.clamp(0.0, 2.0)
        } else {
            DEFAULT_NORMAL_INK_WEIGHT
        };
        let detail_weight = if self.detail_weight.is_finite() {
            self.detail_weight.clamp(0.0, 2.0)
        } else {
            DEFAULT_DETAIL_INK_WEIGHT
        };
        Self {
            width,
            height,
            near_plane,
            strength,
            inv_fx,
            inv_fy,
            normal_weight,
            detail_weight,
        }
    }

    /// Packs [`InkParams`] into its 32-byte standalone WGSL uniform layout (`INK_PARAMS_BYTES`).
    pub fn to_bytes(self) -> [u8; INK_PARAMS_BYTES as usize] {
        let s = self.sanitized();
        let mut out = [0u8; INK_PARAMS_BYTES as usize];
        out[0..4].copy_from_slice(&s.width.to_le_bytes());
        out[4..8].copy_from_slice(&s.height.to_le_bytes());
        out[8..12].copy_from_slice(&s.near_plane.to_le_bytes());
        out[12..16].copy_from_slice(&s.strength.to_le_bytes());
        out[16..20].copy_from_slice(&s.inv_fx.to_le_bytes());
        out[20..24].copy_from_slice(&s.inv_fy.to_le_bytes());
        out[24..28].copy_from_slice(&s.normal_weight.to_le_bytes());
        out[28..32].copy_from_slice(&s.detail_weight.to_le_bytes());
        out
    }
}

/// Creates the bind group layout for the standalone ink pass (`scene_color`, `scene_depth`, `InkParams` uniform).
pub fn ink_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("comic ink"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// Creates the fullscreen render pipeline for [`bl2_ink_standalone_wgsl`] targeting `format`.
pub fn create_ink_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let wgsl = bl2_ink_standalone_wgsl();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("comic ink shader"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("comic ink"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("comic ink"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_ink"),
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
            module: &shader,
            entry_point: Some("fs_ink"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Composes the complete standalone WGSL shader module for [`InkPass`] with live-tune uniform support.
fn bl2_ink_pass_wgsl() -> String {
    const PASS_BINDINGS_WGSL: &str = r#"
struct InkPassParams {
    width: u32,
    height: u32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
    // x = depth_threshold_scale, y = normal_threshold_scale, z = far_fade_start_uu, w = far_fade_end_uu
    live_tune: vec4<f32>,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var<uniform> ink: InkPassParams;

@vertex
fn vs_ink(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
"#;
    const PASS_ENTRY_WGSL: &str = r#"
@fragment
fn fs_ink(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let max_c = vec2<i32>(max(i32(ink.width) - 1, 0), max(i32(ink.height) - 1, 0));
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let center = textureLoad(scene_color, c, 0);
    let d_c = ink_load_depth(c, max_c);
    let ink_alpha = compute_bl2_ink_alpha_tuned(
        c,
        max_c,
        d_c,
        ink.near_plane,
        ink.strength,
        ink.live_tune.x,
        ink.live_tune.y,
        ink.live_tune.z,
        ink.live_tune.w,
    );
    return vec4<f32>(apply_bl2_ink(center.rgb, ink_alpha), center.a);
}
"#;
    format!("{PASS_BINDINGS_WGSL}\n{BL2_INK_HELPERS_WGSL}\n{PASS_ENTRY_WGSL}")
}

/// Standalone screen-space comic ink render pass wired to [`InkLiveOverrides`] so `--live-tune`
/// can dial ink strength, depth/normal thresholds, and far-horizon fade live at 60 FPS
/// (**UNVERIFIED** host calibration).
pub struct InkPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    params_buf: wgpu::Buffer,
    live_overrides: InkLiveOverrides,
}

impl InkPass {
    /// Creates a standalone [`InkPass`] targeting `format` with neutral [`InkLiveOverrides`].
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = ink_bind_group_layout(device);
        let wgsl = bl2_ink_pass_wgsl();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("comic ink pass shader"),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("comic ink pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("comic ink pass"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_ink"),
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
                module: &shader,
                entry_point: Some("fs_ink"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("comic ink pass params"),
            size: INK_PASS_PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            params_buf,
            live_overrides: InkLiveOverrides::default(),
        }
    }

    /// Updates the live-tune ink overrides applied on subsequent [`Self::encode`] calls.
    pub fn set_live_overrides(&mut self, overrides: InkLiveOverrides) {
        self.live_overrides = overrides.sanitized();
    }

    /// Returns the currently active live-tune ink overrides.
    pub fn live_overrides(&self) -> InkLiveOverrides {
        self.live_overrides
    }

    /// Clears all live-tune ink overrides back to baseline defaults.
    pub fn clear_live_overrides(&mut self) {
        self.live_overrides = InkLiveOverrides::default();
    }

    /// Packs the 48-byte GPU uniform payload combining `params` with active [`InkLiveOverrides`].
    pub fn pack_uniform_bytes(&self, params: InkParams) -> [u8; INK_PASS_PARAMS_BYTES as usize] {
        let effective = self.live_overrides.apply_to_ink_params(params);
        let depth_scale = self.live_overrides.resolved_depth_threshold_scale();
        let normal_scale = self.live_overrides.resolved_normal_threshold_scale();
        let (fade_start, fade_end) = self.live_overrides.resolved_far_fade_range();
        let mut out = [0u8; INK_PASS_PARAMS_BYTES as usize];
        out[0..32].copy_from_slice(&effective.to_bytes());
        out[32..36].copy_from_slice(&depth_scale.to_le_bytes());
        out[36..40].copy_from_slice(&normal_scale.to_le_bytes());
        out[40..44].copy_from_slice(&fade_start.to_le_bytes());
        out[44..48].copy_from_slice(&fade_end.to_le_bytes());
        out
    }

    /// Encodes the standalone comic ink pass into `target` using the active [`InkLiveOverrides`].
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_color: &wgpu::TextureView,
        scene_depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
        params: InkParams,
    ) {
        let bytes = self.pack_uniform_bytes(params);
        queue.write_buffer(&self.params_buf, 0, &bytes);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("comic ink pass group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(scene_color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(scene_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params_buf.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("comic ink pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Returns the underlying bind group layout.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Returns the underlying render pipeline.
    pub fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
}

/// Composes the depth-only in-place multiplicative linear-HDR `EdgeApply` WGSL shader for
/// [`PreFogInkPass`] / [`create_pre_fog_ink_pipeline`]: reads ONLY `scene_depth` and outputs
/// `vec4(factor, factor, factor, 1.0)` (with `factor = 1.0` when `factor > 244/255`) so hardware
/// multiplicative blending (`Dst.rgb = Src.rgb * Dst.rgb`, `Dst.a = Dst.a`) darkens unfogged
/// linear-HDR `SceneColor` in-place BEFORE `HeightFog` without an intermediate colour copy.
pub fn bl2_ink_pre_fog_hdr_wgsl() -> String {
    const PRE_FOG_BINDINGS_WGSL: &str = r#"
struct InkPassParams {
    width: u32,
    height: u32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
    // x = depth_threshold_scale, y = normal_threshold_scale, z = far_fade_start_uu, w = far_fade_end_uu
    live_tune: vec4<f32>,
};

@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> ink: InkPassParams;

@vertex
fn vs_ink_pre_fog(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
"#;
    const PRE_FOG_ENTRY_WGSL: &str = r#"
@fragment
fn fs_ink_pre_fog(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let max_c = vec2<i32>(max(i32(ink.width) - 1, 0), max(i32(ink.height) - 1, 0));
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let d_c = ink_load_depth(c, max_c);
    let edge = compute_bl2_ink_alpha_tuned(
        c,
        max_c,
        d_c,
        ink.near_plane,
        ink.strength,
        ink.live_tune.x,
        ink.live_tune.y,
        ink.live_tune.z,
        ink.live_tune.w,
    );
    let factor = clamp(1.0 - edge, 0.0, 1.0);
    if (factor > (244.0 / 255.0)) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }
    return vec4<f32>(factor, factor, factor, 1.0);
}
"#;
    format!("{PRE_FOG_BINDINGS_WGSL}\n{BL2_INK_HELPERS_WGSL}\n{PRE_FOG_ENTRY_WGSL}")
}

/// Creates the bind group layout for [`PreFogInkPass`] (`scene_depth`, `InkPassParams` uniform).
pub fn pre_fog_ink_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("comic ink pre-fog hdr"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// Creates the in-place multiplicative linear-HDR `EdgeApply` render pipeline targeting `format`
/// (typically `Rgba16Float` `SCENE_HDR_FORMAT`), matching BL2's exact `BO_Add / BF_Zero / BF_SourceColor`
/// colour blend and `BO_Add / BF_Zero / BF_One` alpha preservation.
pub fn create_pre_fog_ink_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let wgsl = bl2_ink_pre_fog_hdr_wgsl();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("comic ink pre-fog hdr shader"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("comic ink pre-fog hdr"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("comic ink pre-fog hdr"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_ink_pre_fog"),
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
            module: &shader,
            entry_point: Some("fs_ink_pre_fog"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::Src,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Depth-only in-place multiplicative linear-HDR `EdgeApply` pass designed to run BEFORE
/// `HeightFog` in `render.rs` (paired with [`crate::postprocess::PostProcessPass::set_ink_applied_pre_fog`]
/// `(true)` to prevent double-ink in `postprocess.rs`).
pub struct PreFogInkPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    params_buf: wgpu::Buffer,
    live_overrides: InkLiveOverrides,
}

impl PreFogInkPass {
    /// Creates an in-place multiplicative pre-fog `EdgeApply` pass targeting `hdr_format`.
    pub fn new(device: &wgpu::Device, hdr_format: wgpu::TextureFormat) -> Self {
        let layout = pre_fog_ink_bind_group_layout(device);
        let pipeline = create_pre_fog_ink_pipeline(device, &layout, hdr_format);
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("comic ink pre-fog hdr params"),
            size: INK_PASS_PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            params_buf,
            live_overrides: InkLiveOverrides::default(),
        }
    }

    /// Updates optional `--live-tune` ink overrides applied on subsequent encodes.
    pub fn set_live_overrides(&mut self, overrides: InkLiveOverrides) {
        self.live_overrides = overrides.sanitized();
    }

    /// Returns currently active live-tune ink overrides.
    pub fn live_overrides(&self) -> InkLiveOverrides {
        self.live_overrides
    }

    /// Clears all live-tune ink overrides back to exact BL2 `WillowOutline` defaults.
    pub fn clear_live_overrides(&mut self) {
        self.live_overrides = InkLiveOverrides::default();
    }

    /// Packs the 48-byte GPU uniform payload combining `params` with active [`InkLiveOverrides`].
    pub fn pack_uniform_bytes(&self, params: InkParams) -> [u8; INK_PASS_PARAMS_BYTES as usize] {
        let effective = self.live_overrides.apply_to_ink_params(params);
        let depth_scale = self.live_overrides.resolved_depth_threshold_scale();
        let normal_scale = self.live_overrides.resolved_normal_threshold_scale();
        let (fade_start, fade_end) = self.live_overrides.resolved_far_fade_range();
        let mut out = [0u8; INK_PASS_PARAMS_BYTES as usize];
        out[0..32].copy_from_slice(&effective.to_bytes());
        out[32..36].copy_from_slice(&depth_scale.to_le_bytes());
        out[36..40].copy_from_slice(&normal_scale.to_le_bytes());
        out[40..44].copy_from_slice(&fade_start.to_le_bytes());
        out[44..48].copy_from_slice(&fade_end.to_le_bytes());
        out
    }

    /// Encodes the in-place multiplicative pre-fog HDR `EdgeApply` pass directly onto
    /// `scene_color_target` (`LoadOp::Load`, `Dst.rgb *= factor`, `Dst.a` preserved).
    pub fn encode_in_place(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_depth: &wgpu::TextureView,
        scene_color_target: &wgpu::TextureView,
        params: InkParams,
    ) {
        let bytes = self.pack_uniform_bytes(params);
        queue.write_buffer(&self.params_buf, 0, &bytes);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("comic ink pre-fog hdr group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(scene_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.params_buf.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("comic ink pre-fog hdr"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: scene_color_target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Returns the underlying bind group layout.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Returns the underlying render pipeline.
    pub fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{perspective_reverse_z, perspective_reverse_z_infinite, view_matrix};
    use ow_core::units::Rotator;

    #[test]
    fn ink_params_recovers_exact_projection_extents_and_near_across_fovs() {
        for (fov_deg, w, h, near) in [
            (70.0f32, 1280u32, 720u32, 10.0f32),
            (58.7155, 1920, 1080, 10.0),
            (90.0, 800, 600, 2.5),
        ] {
            let aspect = w as f32 / h as f32;
            let proj = perspective_reverse_z_infinite(fov_deg, aspect, near).unwrap();
            let view = view_matrix([120.0, -340.0, 88.0], Rotator::new(2048, 12345, 0)).unwrap();
            let vp = proj.mul(&view);
            let params = InkParams::from_view_proj(w, h, &vp, 10.0, DEFAULT_WORLD_INK_STRENGTH);
            let expected_inv_fy = tan_f64(f64::from(fov_deg) * (std::f64::consts::PI / 360.0)) as f32;
            let expected_inv_fx = expected_inv_fy * aspect;
            assert_eq!(params.width, w);
            assert_eq!(params.height, h);
            assert!((params.near_plane - near).abs() < 1e-4, "near: {} vs {}", params.near_plane, near);
            assert!((params.inv_fx - expected_inv_fx).abs() < 1e-4, "inv_fx: {} vs {}", params.inv_fx, expected_inv_fx);
            assert!((params.inv_fy - expected_inv_fy).abs() < 1e-4, "inv_fy: {} vs {}", params.inv_fy, expected_inv_fy);
            assert_eq!(params.normal_weight, DEFAULT_NORMAL_INK_WEIGHT);
            assert_eq!(params.detail_weight, DEFAULT_DETAIL_INK_WEIGHT);
        }
    }

    #[test]
    fn ink_params_falls_back_cleanly_on_finite_or_degenerate_matrices() {
        // Finite reverse-Z has non-zero row2.xyz, so near_plane falls back cleanly to fallback_near.
        let finite_proj = perspective_reverse_z(70.0, 16.0 / 9.0, 12.0, 5000.0).unwrap();
        let view = view_matrix([0.0; 3], Rotator::default()).unwrap();
        let vp = finite_proj.mul(&view);
        let p = InkParams::from_view_proj(1280, 720, &vp, 12.0, 0.85);
        assert!((p.near_plane - 12.0).abs() < 1e-5);
        assert!((p.strength - 0.85).abs() < 1e-5);

        // Degenerate / NaN matrix + bad inputs sanitize to finite, non-zero values.
        let mut nan_vp = Mat4::IDENTITY;
        nan_vp.cols[0][0] = f32::NAN;
        let bad = InkParams::from_view_proj(0, 0, &nan_vp, -5.0, f32::NAN)
            .with_normal_weight(f32::INFINITY)
            .with_detail_weight(-2.0);
        assert_eq!(bad.width, 1);
        assert_eq!(bad.height, 1);
        assert_eq!(bad.near_plane, NEAR);
        assert_eq!(bad.strength, DEFAULT_WORLD_INK_STRENGTH);
        assert_eq!(bad.normal_weight, DEFAULT_NORMAL_INK_WEIGHT);
        assert_eq!(bad.detail_weight, 0.0);
        assert!(bad.inv_fx.is_finite() && bad.inv_fx > 0.0);
        assert!(bad.inv_fy.is_finite() && bad.inv_fy > 0.0);
    }

    #[test]
    fn ink_params_packs_exact_32_byte_little_endian_uniform_layout() {
        let p = InkParams {
            width: 1280,
            height: 720,
            near_plane: 10.0,
            strength: 0.9,
            inv_fx: 1.25,
            inv_fy: 0.70,
            normal_weight: 1.1,
            detail_weight: 0.35,
        };
        let bytes = p.to_bytes();
        assert_eq!(bytes.len(), INK_PARAMS_BYTES as usize);
        let u = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let f = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        assert_eq!(u(0), 1280);
        assert_eq!(u(4), 720);
        assert!((f(8) - 10.0).abs() < 1e-6);
        assert!((f(12) - 0.9).abs() < 1e-6);
        assert!((f(16) - 1.25).abs() < 1e-6);
        assert!((f(20) - 0.70).abs() < 1e-6);
        assert!((f(24) - 1.1).abs() < 1e-6);
        assert!((f(28) - 0.35).abs() < 1e-6);
    }

    #[test]
    fn bl2_ink_wgsl_uses_exact_8_tap_willow_relative_depth_sobel_and_sky_bypass() {
        let standalone = bl2_ink_standalone_wgsl();
        assert!(standalone.contains("fn vs_ink"));
        assert!(standalone.contains("fn fs_ink"));
        assert!(standalone.contains("fn ink_linear_depth"));
        assert!(standalone.contains("fn ink_rel_depth_one_sided"));
        assert!(standalone.contains("fn compute_bl2_ink_alpha_4tap"));
        assert!(standalone.contains("fn compute_bl2_ink_alpha"));
        assert!(standalone.contains("fn compute_bl2_ink_factor_exact"));
        assert!(standalone.contains("fn apply_bl2_ink_pre_fog_hdr"));
        assert!(standalone.contains("fn apply_bl2_ink"));
        assert!(standalone.contains("fn ink_tap_stride"));
        assert!(standalone.contains("near_plane * (1.0 / 65000.0)"));
        assert!(standalone.contains("d_c <= d_sky_cutoff"));
        assert!(standalone.contains("244.0 / 255.0"));
        assert!(standalone.contains("smoothstep(0.10, 1.00, g)"));
        assert!(standalone.contains("clamp(1.0 - ink_alpha, 0.0, 1.0)"));

        let start = BL2_INK_HELPERS_WGSL
            .find("fn compute_bl2_ink_alpha(")
            .expect("compute_bl2_ink_alpha exists");
        let end = BL2_INK_HELPERS_WGSL
            .find("fn apply_bl2_ink(")
            .expect("apply_bl2_ink exists");
        let body = &BL2_INK_HELPERS_WGSL[start..end];

        // Exactly 8 neighbor depth loads at resolution-scaled stride, zero scene_color loads, zero per-neighbor `near / d_i`.
        let depth_load_sites = body.matches("ink_load_depth(").count();
        assert_eq!(
            depth_load_sites, 8,
            "Willow relative-depth Sobel must use exactly 8 neighbor depth loads, found {depth_load_sites}"
        );
        assert!(!body.contains("ink_linear_depth("), "8-tap Sobel must not divide near_plane / d_i");
        assert!(body.contains("ink_rel_depth_one_sided("));
        assert!(body.contains("ink_tap_stride("));
        assert!(!body.contains("scene_color"));
        assert!(!body.contains("ink_reconstruct_normal"));
        assert!(body.contains("vec2<i32>(-s.x, -s.y)"));
        assert!(body.contains("vec2<i32>( s.x,  s.y)"));
        assert!(body.contains("5.0 * rel_tr + 2.0 * rel_r + 5.0 * rel_br"));
        assert!(body.contains("1.2 * rel_bl + 1.2 * rel_b + 1.2 * rel_br"));

        // Integrated GPU fast 4-tap cardinal cross mode: exactly 4 depth loads, zero `near / d_i`.
        let fast_start = BL2_INK_HELPERS_WGSL
            .find("fn compute_bl2_ink_alpha_4tap(")
            .expect("compute_bl2_ink_alpha_4tap exists");
        let fast_body = &BL2_INK_HELPERS_WGSL[fast_start..start];
        let fast_loads = fast_body.matches("ink_load_depth(").count();
        assert_eq!(
            fast_loads, 4,
            "iGPU 4-tap cardinal cross Sobel must use exactly 4 neighbor depth loads, found {fast_loads}"
        );
        assert!(!fast_body.contains("ink_linear_depth("), "4-tap Sobel must not divide near_plane / d_i");
        assert!(fast_body.contains("ink_rel_depth_one_sided("));
        assert!(fast_body.contains("12.0 * (rel_r - rel_l)"));
        assert!(fast_body.contains("3.6 * (rel_b - rel_t)"));
    }

    #[test]
    fn willow_ink_cpu_mirror_outlines_foreground_corners_with_zero_floor_banding_or_sky_halo() {
        // 1. Sky pixels (z >= 65000) produce exact 0 edge even next to close foreground geometry.
        assert_eq!(eval_willow_ink_edge(65_000.0, [200.0; 8], 1.0), 0.0);
        assert_eq!(eval_willow_ink_edge(65_536.0, [100.0; 8], 1.0), 0.0);

        // 2. Silhouette: foreground (z=300) next to background (z=600) draws full ink ONLY on foreground.
        let fg = eval_willow_ink_edge(300.0, [300.0, 300.0, 600.0, 300.0, 600.0, 300.0, 300.0, 600.0], 1.0);
        let bg = eval_willow_ink_edge(600.0, [300.0, 600.0, 600.0, 300.0, 600.0, 300.0, 600.0, 600.0], 1.0);
        assert_eq!(fg, 1.0, "foreground silhouette edge must saturate to 1.0");
        assert_eq!(bg, 0.0, "background side of silhouette must receive zero halo");
        let fg_rgb = apply_willow_ink_rgb([0.8, 0.7, 0.6], fg);
        assert_eq!(
            fg_rgb,
            [0.0, 0.0, 0.0],
            "full exact BL2 WillowOutline stroke must reach exact #000000 pure jet black: {fg_rgb:?}"
        );
        assert_eq!(apply_willow_ink_rgb([0.8, 0.7, 0.6], bg), [0.8, 0.7, 0.6]);

        // 3. Steep 90-deg receding architectural corner (front wall z=200 meeting receding side wall at ±2 px):
        //    horizontal HFilterDiagCoeff=5.0 + HFilterAxisCoeff=2.0 produces crisp dark ink.
        let corner_edge = eval_willow_ink_edge(
            200.0,
            [200.0, 200.0, 212.0, 200.0, 212.0, 200.0, 200.0, 212.0],
            1.0,
        );
        assert!(corner_edge > 0.70, "90-deg corner must produce strong ink edge, got {corner_edge}");
        let corner_rgb = apply_willow_ink_rgb([0.8, 0.8, 0.8], corner_edge);
        assert!(corner_rgb[0] < 0.25, "90-deg corner must darken multiplicatively: {corner_rgb:?}");

        // 3b. Subtle depth noise below smoothstep lower bound 0.10 (g ~ 0.075 < 0.10) stays un-inked,
        //     while rock creases at g ~ 0.195 (> 0.10) now ink cleanly under BL2's smoothstep(0.10, 1.00, g).
        let micro_noise = eval_willow_ink_edge(
            400.0,
            [400.0, 400.0, 402.5, 400.0, 402.5, 400.0, 400.0, 402.5],
            1.0,
        );
        assert_eq!(
            micro_noise, 0.0,
            "sub-threshold depth noise (< 0.10) must stay un-inked, got {micro_noise}"
        );
        let rock_crease = eval_willow_ink_edge(
            400.0,
            [400.0, 400.0, 406.5, 400.0, 406.5, 400.0, 400.0, 406.5],
            1.0,
        );
        assert!(
            rock_crease > 0.0 && rock_crease < 0.15,
            "subtle rock crease (g ~ 0.195) must ramp gently inside smoothstep(0.10, 1.00): {rock_crease}"
        );

        // 4. Flat sloped floor (eye height 70 uu, horizontal look, 1280x720, vfov=70 deg):
        //    every row below horizon stays above 244/255 cutoff -> zero floor banding!
        let inv_fy = tan_f64(70.0 * (std::f64::consts::PI / 360.0));
        let floor_z = |y: i32| -> f32 {
            let ndc_y = 1.0 - (f64::from(y) + 0.5) / 720.0 * 2.0;
            let ray_y = ndc_y * inv_fy;
            if ray_y >= -1e-4 { 65_536.0 } else { (-70.0 / ray_y) as f32 }
        };
        let floor_color = [0.65, 0.72, 0.80];
        for y in (396..710).step_by(8) {
            let zc = floor_z(y);
            let zt = floor_z(y - WILLOW_INK_TEXEL_OFFSET);
            let zb = floor_z(y + WILLOW_INK_TEXEL_OFFSET);
            let e = eval_willow_ink_edge(zc, [zt, zt, zt, zc, zc, zb, zb, zb], 1.0);
            let out = apply_willow_ink_rgb(floor_color, e);
            assert_eq!(
                out, floor_color,
                "flat floor row y={y} (z={zc}) must stay untouched (zero floor banding), edge={e}"
            );
        }
    }

    #[test]
    fn willow_ink_gpu_outlines_90deg_corner_with_zero_floor_banding_and_zero_sky_halos() {
        use crate::executor::block_on;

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
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Synthetic 160x120 scene rendered into Rgba16Float + Depth32Float:
        //   - Top sky band (y < 24): reverse-Z depth = 0.0 (sky), bright sky blue
        //   - Middle wall band (24 <= y < 68):
        //       x < 80: front wall at z = 200 uu
        //       x >= 80: steep 85-deg receding 90-deg corner side wall (z increases rapidly right of x=80)
        //       x >= 120: deeper background wall at z = 600 uu (silhouette discontinuity at x=120)
        //   - Bottom sloped floor band (y >= 76): smooth perspective flat floor (eye h = 70 uu)
        const SCENE_WGSL: &str = r#"
@vertex
fn vs_scene(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn fs_scene(@builtin(position) pos: vec4<f32>) -> FsOut {
    let x = pos.x;
    let y = pos.y;
    let near_p = 10.0;
    var out: FsOut;
    if (y < 24.0) {
        out.color = vec4<f32>(0.50, 0.70, 0.90, 1.0);
        out.depth = 0.0; // sky
        return out;
    }
    if (y < 68.0) {
        out.color = vec4<f32>(0.75, 0.75, 0.75, 1.0);
        if (x < 80.0) {
            out.depth = near_p / 200.0;
        } else if (x < 120.0) {
            // Steep receding wall forming a 90-deg architectural corner along x = 80.
            let z = 200.0 + (x - 80.0) * 10.0;
            out.depth = near_p / z;
        } else {
            out.depth = near_p / 900.0;
        }
        return out;
    }
    // Flat horizontal floor viewed from eye height 70 uu at 720p vertical resolution (`fov = 70 deg`).
    out.color = vec4<f32>(0.65, 0.70, 0.78, 1.0);
    let y_720 = 400.0 + (y - 68.0);
    let dy = max((y_720 - 360.0) / 360.0, 0.08);
    let z_floor = 70.0 / (dy * 0.7002);
    out.depth = near_p / z_floor;
    return out;
}
"#;
        let (w, h) = (160u32, 120u32);
        let scene_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("willow ink test scene"),
            source: wgpu::ShaderSource::Wgsl(SCENE_WGSL.into()),
        });
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("willow ink test scene layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let scene_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("willow ink test scene pipeline"),
            layout: Some(&scene_layout),
            vertex: wgpu::VertexState {
                module: &scene_mod,
                entry_point: Some("vs_scene"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &scene_mod,
                entry_point: Some("fs_scene"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("willow ink scene color"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("willow ink scene depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("willow ink out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let ink_layout = ink_bind_group_layout(&device);
        let ink_pipeline = create_ink_pipeline(&device, &ink_layout, wgpu::TextureFormat::Rgba8Unorm);
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("willow ink params"),
            size: INK_PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params = InkParams::with_default_fov(w, h, 10.0, DEFAULT_WORLD_INK_STRENGTH);
        queue.write_buffer(&params_buf, 0, &params.to_bytes());

        let color_view = color_tex.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());
        let ink_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("willow ink group"),
            layout: &ink_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params_buf.as_entire_binding(),
                },
            ],
        });

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("willow ink readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("willow ink gpu test"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("render test scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&scene_pipeline);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("apply willow ink"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            rp.set_pipeline(&ink_pipeline);
            rp.set_bind_group(0, &ink_group, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px = |x: u32, y: u32| -> [u8; 4] {
            let off = (y * padded + x * 4) as usize;
            [data[off], data[off + 1], data[off + 2], data[off + 3]]
        };

        // 1. Zero sky halos: sky pixels right above the wall top edge (y=22,23) match raw sky [128, 179, 230].
        for y in [10u32, 22, 23] {
            let s = px(40, y);
            assert!(
                s[0].abs_diff(128) <= 2 && s[1].abs_diff(179) <= 2 && s[2].abs_diff(230) <= 2,
                "sky row y={y} must have zero ink halo, got {s:?}"
            );
        }
        // Foreground wall top edge right below sky (y=24) IS outlined cleanly!
        let wall_sky_edge = px(40, 24);
        let wall_interior = px(40, 44);
        assert!(
            wall_interior[0] >= 188,
            "flat wall interior must stay bright un-inked (~191), got {wall_interior:?}"
        );
        assert_eq!(
            wall_sky_edge[0], 0,
            "foreground wall edge bordering sky must hit exact #000000 pure jet black, got {wall_sky_edge:?}"
        );

        // 2. Clean 90-degree corner outlining at x=79 (just left of the x=80 corner where z_r jumps).
        //    Wave 38 proportional `<1080p` tap stride uses `s = (1, 1)` on this `160x120` target
        //    (previously floored at `2`), so `x=79` samples `x=80.5` (`z=205`, `rel=0.025`,
        //    `gx=0.30`, `edge=0.125`, darkening `191 -> 167`).
        let corner_px = px(79, 44);
        assert!(
            corner_px[0] + 15 < wall_interior[0],
            "90-deg corner pixel (x=79) must be clearly outlined vs flat wall: corner={corner_px:?}, wall={wall_interior:?}"
        );

        // 3. One-sided silhouette at x=120 (z=600 foreground vs z=900 background):
        //    foreground side (x=119) is inked to pure jet black, background side (x=121) has ZERO halo!
        let sil_fg = px(119, 44);
        let sil_bg = px(121, 44);
        assert_eq!(
            sil_fg[0], 0,
            "foreground silhouette side must hit exact #000000 pure jet black: {sil_fg:?}"
        );
        assert!(
            sil_bg[0].abs_diff(wall_interior[0]) <= 2,
            "background silhouette side must have zero halo: bg={sil_bg:?}, interior={wall_interior:?}"
        );

        // 4. Zero floor banding: sloped floor rows (y=82..116) match raw floor [166, 179, 199] everywhere!
        for y in (82u32..116).step_by(4) {
            let fl = px(80, y);
            assert!(
                fl[0].abs_diff(166) <= 2 && fl[1].abs_diff(179) <= 2 && fl[2].abs_diff(199) <= 2,
                "sloped floor row y={y} must have zero ink banding, got {fl:?}"
            );
        }

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn standalone_ink_pipeline_compiles_with_zero_wgpu_validation_errors() {
        use crate::executor::block_on;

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
        })
        .expect("GPU or software adapter available");
        let (device, _queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("device created");
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let layout = ink_bind_group_layout(&device);
        let _pipeline = create_ink_pipeline(&device, &layout, wgpu::TextureFormat::Rgba8UnormSrgb);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn foreground_ink_two_sided_sobel_outlines_outer_contour_and_internal_parts() {
        // WGSL helper contains exact two-sided direct reverse-Z depth ratio and linear edge clamp.
        let fg_start = BL2_FOREGROUND_INK_HELPERS_WGSL
            .find("fn compute_bl2_foreground_ink_alpha(")
            .expect("compute_bl2_foreground_ink_alpha exists");
        let fg_body = &BL2_FOREGROUND_INK_HELPERS_WGSL[fg_start..];
        assert_eq!(fg_body.matches("vm_ink_load_depth(").count(), 8);
        assert!(fg_body.contains("ink_rel_depth_two_sided(d_vm_c, d_tl, d_sky)"));
        assert!(!fg_body.contains("ink_linear_depth("));
        assert!(fg_body.contains("clamp(sqrt(gx * gx + gy * gy), 0.0, 1.0)"));

        // 1. Background / non-viewmodel pixel (z <= 0 or >= 65000) returns exact 0.0.
        assert_eq!(eval_willow_foreground_ink_edge(0.0, [20.0; 8], 1.0), 0.0);
        assert_eq!(eval_willow_foreground_ink_edge(65_000.0, [20.0; 8], 1.0), 0.0);

        // 2. Flat interior of Maya's hand/pistol (constant depth z = 25 uu) stays 0.0 (zero ink).
        assert_eq!(eval_willow_foreground_ink_edge(25.0, [25.0; 8], 1.0), 0.0);

        // 3. Outer contour of Maya's fingers/pistol (z = 25 uu) bordering background (0.0 -> 65536 uu)
        //    saturates to 1.0 -> soft tinted charcoal Willow silhouette ink (no #000000 crush)!
        let outer = eval_willow_foreground_ink_edge(
            25.0,
            [25.0, 25.0, 0.0, 25.0, 0.0, 25.0, 25.0, 0.0],
            1.0,
        );
        assert_eq!(outer, 1.0, "viewmodel outer contour must saturate to 1.0");
        let outer_rgb = apply_willow_ink_rgb([0.75, 0.65, 0.55], outer);
        let full_factor = 1.0 + (WILLOW_INK_MIN_FACTOR - 1.0) * WILLOW_INK_ALPHA_SCALE;
        assert!(
            (outer_rgb[0] - 0.75 * full_factor).abs() < 1e-5
                && (outer_rgb[1] - 0.65 * full_factor).abs() < 1e-5
                && (outer_rgb[2] - 0.55 * full_factor).abs() < 1e-5,
            "viewmodel outer contour must apply charcoal floor factor {full_factor}: {outer_rgb:?}"
        );

        // 4. Two-sided internal depth step: unlike world one-sided ink, a farther pistol surface
        //    (z = 30 uu) bordering a closer thumb/finger (z = 22 uu) STILL produces crisp ink!
        let world_bg_side =
            eval_willow_ink_edge(30.0, [22.0, 30.0, 30.0, 22.0, 30.0, 22.0, 30.0, 30.0], 1.0);
        let fg_two_sided = eval_willow_foreground_ink_edge(
            30.0,
            [22.0, 30.0, 30.0, 22.0, 30.0, 22.0, 30.0, 30.0],
            1.0,
        );
        assert_eq!(world_bg_side, 0.0, "world one-sided ink ignores closer neighbors");
        assert!(
            fg_two_sided > 0.9,
            "foreground two-sided Sobel must outline internal closer-finger overlap, got {fg_two_sided}"
        );
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn foreground_ink_wgsl_gpu_outlines_viewmodel_silhouette_and_internal_step() {
        use crate::executor::block_on;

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
        })
        .expect("GPU or software adapter available");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("device created");
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Compose a minimal GPU shader exercising BL2_INK_HELPERS_WGSL + BL2_FOREGROUND_INK_HELPERS_WGSL
        // directly over a synthetic viewmodel depth buffer:
        //   - Background: d_vm = 0.0 (x < 32 || x >= 96 || y < 20 || y >= 60)
        //   - Left viewmodel slab (32 <= x < 64): z = 20 uu (`d = 1.0 / 20.0`)
        //   - Right viewmodel slab (64 <= x < 96): z = 30 uu (`d = 1.0 / 30.0`)
        let (w, h) = (128u32, 80u32);
        const SEED_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct Out { @location(0) col: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    var out: Out;
    out.col = vec4<f32>(0.75, 0.72, 0.68, 1.0);
    if (pos.x >= 32.0 && pos.x < 96.0 && pos.y >= 20.0 && pos.y < 60.0) {
        out.depth = select(1.0 / 30.0, 1.0 / 20.0, pos.x < 64.0);
    } else {
        out.depth = 0.0;
    }
    return out;
}
"#;
        let eval_wgsl = format!(
            r#"
@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var vm_depth_tex: texture_depth_2d;
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {{
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}}
{BL2_INK_HELPERS_WGSL}
{BL2_FOREGROUND_INK_HELPERS_WGSL}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{
    let max_c = vec2<i32>({w} - 1, {h} - 1);
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let _world = ink_load_depth(c, max_c);
    let d_vm = vm_ink_load_depth(c, max_c);
    let edge = compute_bl2_foreground_ink_alpha(c, max_c, d_vm, 1.0, 1.0);
    let rgb = apply_bl2_ink(vec3<f32>(0.80, 0.80, 0.80), edge);
    return vec4<f32>(rgb, 1.0);
}}
"#
        );

        let seed_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fg ink seed"),
            source: wgpu::ShaderSource::Wgsl(SEED_WGSL.into()),
        });
        let eval_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fg ink eval"),
            source: wgpu::ShaderSource::Wgsl(eval_wgsl.into()),
        });
        let seed_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fg ink seed pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("fg ink seed layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &seed_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &seed_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fg ink bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let eval_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fg ink eval pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("fg ink eval layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &eval_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &eval_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let dummy_col = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fg ink dummy col"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let vm_depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fg ink vm depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fg ink out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dummy_view = dummy_col.create_view(&Default::default());
        let vm_view = vm_depth.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fg ink bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&vm_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&vm_view),
                },
            ],
        });

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fg ink readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed vm depth"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dummy_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &vm_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&seed_pipe);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("eval fg ink"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            rp.set_pipeline(&eval_pipe);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px = |x: u32, y: u32| -> u8 { data[(y * padded + x * 4) as usize] };

        // Flat interior of viewmodel slab stays un-inked (~204).
        assert!(px(48, 40) >= 200, "flat VM interior must stay bright, got {}", px(48, 40));
        // Outer contour of viewmodel (x=32, x=95) gets tinted charcoal Willow ink (~50, never #000000)!
        assert!((40..=62).contains(&px(32, 40)), "left outer VM silhouette must be charcoal ink, got {}", px(32, 40));
        assert!((40..=62).contains(&px(95, 40)), "right outer VM silhouette must be charcoal ink, got {}", px(95, 40));
        // Background just outside VM (x=30) has zero foreground ink.
        assert!(px(30, 40) >= 200, "background outside VM must stay un-inked, got {}", px(30, 40));
        // Two-sided internal depth step at x=64 outlines BOTH x=63 (closer) and x=65 (farther)!
        assert!((40..=68).contains(&px(63, 40)), "closer side of internal VM step must be charcoal-inked, got {}", px(63, 40));
        assert!((40..=68).contains(&px(65, 40)), "farther side of internal VM step must be charcoal-inked (two-sided), got {}", px(65, 40));

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn reverse_z_direct_depth_ratio_matches_near_over_d_within_1e_5() {
        // 1. Pairwise reverse-Z ratio `d_c / max(d_i, d_sky) - 1.0` matches `max(z_i, z_c) / z_c - 1.0`
        //    within < 1e-5 across near planes, foreground/mid/far ranges, closer neighbors, and sky.
        let linear_from_d = |d: f32, near: f32| -> f32 {
            if !(d > 1e-6) {
                65_536.0
            } else {
                (near / d).min(65_536.0)
            }
        };
        for near in [1.0f32, 2.5, 10.0, 12.0] {
            let depths_z = [
                15.0f32, 40.0, 120.0, 200.0, 212.0, 350.0, 600.0, 1_200.0, 2_500.0, 8_000.0,
                32_000.0, 60_000.0, 65_536.0, 90_000.0,
            ];
            for &zc in &depths_z {
                if zc >= WILLOW_INK_SKY_DEPTH_UU {
                    continue;
                }
                let dc = near / zc;
                let zc_ref = linear_from_d(dc, near);
                // Test finite neighbors + sky (d_i = 0.0).
                for &zi_opt in &[
                    Some(15.0f32),
                    Some(zc * 0.5),
                    Some(zc),
                    Some(zc * 1.01),
                    Some(zc * 1.06),
                    Some(zc * 1.25),
                    Some(zc * 2.0),
                    Some(65_536.0),
                    Some(90_000.0),
                    None,
                ] {
                    let di = zi_opt.map_or(0.0, |z| near / z);
                    let zi_ref = linear_from_d(di, near);
                    let expected = (zi_ref.max(zc_ref) / zc_ref - 1.0).max(0.0);
                    let actual = eval_willow_ink_rel_depth_reverse_z(dc, di, near);
                    let tol = 1e-5_f32.max(expected * 1e-5);
                    assert!(
                        (actual - expected).abs() < tol,
                        "near={near} zc={zc} zi={zi_opt:?}: direct={actual} vs ref={expected} (diff={})",
                        (actual - expected).abs()
                    );
                }
            }
        }

        // 2. Full 8-tap Sobel evaluated directly in reverse-Z matches linear `eval_willow_ink_edge`
        //    within < 1e-5 across silhouettes, 90-deg corners, micro-creases, sky, and sloped floors.
        let near = 10.0f32;
        let to_d = |z: f32| -> f32 { if z >= 65_536.0 { 0.0 } else { near / z } };
        let cases: &[(f32, [f32; 8], f32)] = &[
            (65_000.0, [200.0; 8], 1.0),
            (300.0, [300.0, 300.0, 600.0, 300.0, 600.0, 300.0, 300.0, 600.0], 1.0),
            (600.0, [300.0, 600.0, 600.0, 300.0, 600.0, 300.0, 600.0, 600.0], 1.0),
            (200.0, [200.0, 200.0, 212.0, 200.0, 212.0, 200.0, 200.0, 212.0], 1.0),
            (200.0, [200.0, 200.0, 208.0, 200.0, 208.0, 200.0, 200.0, 208.0], 0.85),
            (400.0, [400.0, 400.0, 406.5, 400.0, 406.5, 400.0, 400.0, 406.5], 1.0),
            (500.0, [500.0, 500.0, 65_536.0, 500.0, 65_536.0, 500.0, 500.0, 65_536.0], 1.0),
            (1_200.0, [1_180.0, 1_190.0, 1_310.0, 1_195.0, 1_325.0, 1_210.0, 1_260.0, 1_380.0], 1.0),
        ];
        for &(zc, zn, strength) in cases {
            let ref_edge = eval_willow_ink_edge(zc, zn, strength);
            let dn = zn.map(to_d);
            let revz_edge = eval_willow_ink_edge_reverse_z(to_d(zc), dn, near, strength);
            assert!(
                (revz_edge - ref_edge).abs() < 1e-5,
                "8-tap reverse-Z edge mismatch at zc={zc}: revz={revz_edge} vs ref={ref_edge}"
            );
        }
    }

    #[test]
    fn fast_4tap_cardinal_ink_matches_8tap_on_axis_edges_and_floors_with_zero_sky_halos() {
        let near = 10.0f32;
        let to_d = |z: f32| -> f32 { if z >= 65_536.0 { 0.0 } else { near / z } };

        // 1. Sky bypass: exact 0.0 even adjacent to close foreground geometry.
        assert_eq!(
            eval_willow_ink_edge_reverse_z_4tap(0.0, [to_d(200.0); 4], near, 1.0),
            0.0
        );
        assert_eq!(
            eval_willow_ink_edge_reverse_z_4tap(to_d(65_000.0), [to_d(200.0); 4], near, 1.0),
            0.0
        );

        // 2. Axis-aligned vertical silhouette & 90-deg corner match 8-tap identically (< 1e-5).
        let vert_8 = eval_willow_ink_edge(200.0, [200.0, 200.0, 212.0, 200.0, 212.0, 200.0, 200.0, 212.0], 1.0);
        let vert_4 = eval_willow_ink_edge_reverse_z_4tap(
            to_d(200.0),
            [to_d(200.0), to_d(200.0), to_d(212.0), to_d(200.0)],
            near,
            1.0,
        );
        assert!(
            (vert_4 - vert_8).abs() < 1e-5 && vert_4 > 0.45,
            "4-tap vertical corner must match 8-tap identically: 4tap={vert_4}, 8tap={vert_8}"
        );

        // 3. Background side of silhouette stays strictly 0.0 (zero halo).
        let bg_4 = eval_willow_ink_edge_reverse_z_4tap(
            to_d(600.0),
            [to_d(600.0), to_d(300.0), to_d(600.0), to_d(600.0)],
            near,
            1.0,
        );
        assert_eq!(bg_4, 0.0);

        // 4. Horizontal wall-sky edge matches 8-tap identically (saturates to 1.0).
        let horiz_4 = eval_willow_ink_edge_reverse_z_4tap(
            to_d(200.0),
            [0.0, to_d(200.0), to_d(200.0), to_d(200.0)],
            near,
            1.0,
        );
        assert_eq!(horiz_4, 1.0);

        // 5. Diagonal silhouette (top + right are background) produces crisp full outline.
        let diag_4 = eval_willow_ink_edge_reverse_z_4tap(
            to_d(300.0),
            [to_d(600.0), to_d(300.0), to_d(600.0), to_d(300.0)],
            near,
            1.0,
        );
        assert_eq!(diag_4, 1.0);

        // 6. Flat sloped floor (eye h = 70 uu, 720p, vfov = 70 deg): zero floor banding everywhere!
        let inv_fy = tan_f64(70.0 * (std::f64::consts::PI / 360.0));
        let floor_z = |y: i32| -> f32 {
            let ndc_y = 1.0 - (f64::from(y) + 0.5) / 720.0 * 2.0;
            let ray_y = ndc_y * inv_fy;
            if ray_y >= -1e-4 { 65_536.0 } else { (-70.0 / ray_y) as f32 }
        };
        let floor_color = [0.65, 0.72, 0.80];
        for y in (396..710).step_by(8) {
            let zc = floor_z(y);
            let zt = floor_z(y - WILLOW_INK_TEXEL_OFFSET);
            let zb = floor_z(y + WILLOW_INK_TEXEL_OFFSET);
            let e4 = eval_willow_ink_edge_reverse_z_4tap(
                to_d(zc),
                [to_d(zt), to_d(zc), to_d(zc), to_d(zb)],
                near,
                1.0,
            );
            assert_eq!(
                apply_willow_ink_rgb(floor_color, e4),
                floor_color,
                "4-tap fast ink must keep flat sloped floor row y={y} untouched, edge={e4}"
            );
        }
    }

    #[test]
    fn fast_4tap_ink_wgsl_compiles_and_renders_crisp_silhouettes_without_floor_banding() {
        use crate::executor::block_on;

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
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (128u32, 96u32);
        const SEED_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct Out { @location(0) col: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    var out: Out;
    out.col = vec4<f32>(0.75, 0.75, 0.75, 1.0);
    if (pos.y < 20.0) {
        out.depth = 0.0; // sky
    } else if (pos.x < 64.0) {
        out.depth = 10.0 / 200.0; // foreground wall
    } else {
        out.depth = 10.0 / 900.0; // background wall
    }
    return out;
}
"#;
        let eval_4tap_wgsl = format!(
            r#"
@group(0) @binding(0) var scene_depth: texture_depth_2d;
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {{
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}}
{BL2_INK_HELPERS_WGSL}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{
    let max_c = vec2<i32>({w} - 1, {h} - 1);
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let d_c = ink_load_depth(c, max_c);
    let alpha = compute_bl2_ink_alpha_4tap(c, max_c, d_c, 10.0, 1.0);
    return vec4<f32>(apply_bl2_ink(vec3<f32>(0.80, 0.80, 0.80), alpha), 1.0);
}}
"#
        );

        let seed_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("4tap ink seed"),
            source: wgpu::ShaderSource::Wgsl(SEED_WGSL.into()),
        });
        let eval_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("4tap ink eval"),
            source: wgpu::ShaderSource::Wgsl(eval_4tap_wgsl.into()),
        });
        let seed_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("4tap ink seed pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("4tap ink seed layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &seed_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &seed_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("4tap ink bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let eval_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("4tap ink eval pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("4tap ink eval layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &eval_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &eval_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let dummy_col = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("4tap dummy col"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("4tap depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("4tap out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dummy_view = dummy_col.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("4tap bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth_view),
            }],
        });

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("4tap readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed 4tap depth"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dummy_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&seed_pipe);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("eval 4tap ink"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            rp.set_pipeline(&eval_pipe);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px = |x: u32, y: u32| -> u8 { data[(y * padded + x * 4) as usize] };

        // Sky (y=19) stays bright un-inked; foreground wall top edge (y=20) & vertical silhouette (x=63)
        // hit exact #000000 pure jet black; background side (x=65) & flat wall interior (x=30, y=50) stay bright!
        assert!(px(30, 19) >= 200, "sky pixel must have zero halo, got {}", px(30, 19));
        assert_eq!(px(30, 20), 0, "wall-sky edge must hit pure jet black, got {}", px(30, 20));
        assert_eq!(px(63, 50), 0, "foreground silhouette must hit pure jet black, got {}", px(63, 50));
        assert!(px(65, 50) >= 200, "background side must have zero halo, got {}", px(65, 50));
        assert!(px(30, 50) >= 200, "flat interior must stay un-inked, got {}", px(30, 50));

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w6_8_distant_cliff_and_iceberg_ink_dissolves_into_horizon_fog_with_guarded_wgsl_pow() {
        // 1. Every WGSL pow() across BL2_INK_HELPERS_WGSL & BL2_FOREGROUND_INK_HELPERS_WGSL guards
        //    its base with max(..., 1e-6) — zero pow(0.0, y) hazards.
        for (name, src) in [
            ("BL2_INK_HELPERS_WGSL", BL2_INK_HELPERS_WGSL),
            ("BL2_FOREGROUND_INK_HELPERS_WGSL", BL2_FOREGROUND_INK_HELPERS_WGSL),
        ] {
            let code_only: String = src
                .lines()
                .map(|line| line.split("//").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            for (idx, chunk) in code_only.split("pow(").skip(1).enumerate() {
                assert!(
                    chunk.starts_with("max(") && chunk.contains("1e-6"),
                    "{name} pow() #{idx} must guard base with max(..., 1e-6): {chunk:?}"
                );
            }
        }
        assert!(BL2_INK_HELPERS_WGSL.contains("fn ink_far_distance_atten("));
        assert!(BL2_INK_HELPERS_WGSL.contains("fn ink_dual_fog_transmittance_atten("));

        // 2. Smooth atmospheric far-distance dissolve: close foreground <= 850 uu stay 1.0,
        //    midground ridges soften monotonically across 850..3200 uu, and distant horizon cliffs
        //    >= 3200 uu dissolve cleanly to 0.0.
        assert_eq!(eval_willow_ink_distance_atten(200.0), 1.0);
        assert_eq!(eval_willow_ink_distance_atten(800.0), 1.0);
        assert_eq!(eval_willow_ink_distance_atten(850.0), 1.0);
        let d_1400 = eval_willow_ink_distance_atten(1_400.0);
        let d_2000 = eval_willow_ink_distance_atten(2_000.0);
        let d_2900 = eval_willow_ink_distance_atten(2_900.0);
        assert!(
            d_1400 < 0.80 && d_1400 > d_2000 && d_2000 > d_2900 && d_2900 < 0.08,
            "monotonic atmospheric dissolve failed: 1400={d_1400:?} 2000={d_2000:?} 2900={d_2900:?}"
        );
        assert_eq!(eval_willow_ink_distance_atten(3_200.0), 0.0);
        assert_eq!(eval_willow_ink_distance_atten(8_000.0), 0.0);
        assert_eq!(eval_willow_ink_distance_atten(20_000.0), 0.0);
        assert_eq!(eval_willow_ink_distance_atten(f32::NAN), 0.0);

        // 3. Direct reverse-Z 8-tap & 4-tap mirrors agree with linear eval_willow_ink_edge across
        //    foreground, mid-distant iceberg, and far cliff silhouettes against sky.
        let near = 10.0f32;
        for zc in [300.0f32, 1_800.0, 4_500.0, 6_500.0, 9_500.0, 15_000.0] {
            let lin = eval_willow_ink_edge(zc, [zc, zc, 65_536.0, zc, 65_536.0, zc, zc, 65_536.0], 1.0);
            let dc = near / zc;
            let rev8 = eval_willow_ink_edge_reverse_z(dc, [dc, dc, 0.0, dc, 0.0, dc, dc, 0.0], near, 1.0);
            let rev4 = eval_willow_ink_edge_reverse_z_4tap(dc, [dc, dc, 0.0, dc], near, 1.0);
            assert!(
                (rev8 - lin).abs() < 1e-4 && (rev4 - lin).abs() < 1e-4,
                "z={zc:?}: lin={lin:?} rev8={rev8:?} rev4={rev4:?}"
            );
        }

        // 4. Dual-fog transmittance attenuation preserves < 500 uu foreground at 1.0 and dissolves
        //    fogged distant silhouettes cleanly to 0.0 without a pitch-black floor.
        assert_eq!(
            eval_willow_ink_fog_attenuation(300.0, 0.0003, 0.0, 0.9, 0.0004, 0.0, 0.85),
            1.0
        );
        let mid_fog = eval_willow_ink_fog_attenuation(2_000.0, 0.0003, 550.0, 0.9, 0.0004, 500.0, 0.85);
        let far_fog = eval_willow_ink_fog_attenuation(8_000.0, 0.0003, 550.0, 0.9, 0.0004, 500.0, 0.85);
        assert!(mid_fog < 0.20 && far_fog < 0.01, "mid_fog={mid_fog:?} far_fog={far_fog:?}");
        assert_eq!(eval_willow_ink_fog_attenuation(f32::NAN, 0.001, 0.0, 1.0, 0.0, 0.0, 0.0), 0.0);

        // 5. Headless GPU pixel readback verifying foreground rock (z=300) & close ridge (z=800)
        //    keep crisp jet-black ink, midground ridge (z=1900) softens cleanly, distant horizon
        //    cliff (z=4200) dissolves completely, and ink_dual_fog_transmittance_atten compiles & runs cleanly.
        use crate::executor::block_on;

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
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (128u32, 128u32);
        const BANDS_SEED_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct Out { @location(0) col: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    var out: Out;
    out.col = vec4<f32>(0.78, 0.84, 0.92, 1.0);
    // 4 horizontal silhouette bands (left half = cliff/iceberg, right half = sky d=0):
    //   y < 32:   far horizon cliff (z = 4200 uu)
    //   32..64:   midground ridge (z = 1900 uu)
    //   64..96:   close foreground ridge (z = 800 uu)
    //   y >= 96:  foreground rock (z = 300 uu)
    var z = 300.0;
    if (pos.y < 32.0) {
        z = 4200.0;
    } else if (pos.y < 64.0) {
        z = 1900.0;
    } else if (pos.y < 96.0) {
        z = 800.0;
    }
    out.depth = select(0.0, 10.0 / z, pos.x < 64.0);
    return out;
}
"#;
        let eval_fog_ink_wgsl = format!(
            r#"
@group(0) @binding(0) var scene_depth: texture_depth_2d;
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {{
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}}
{BL2_INK_HELPERS_WGSL}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{
    let max_c = vec2<i32>({w} - 1, {h} - 1);
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let d_c = ink_load_depth(c, max_c);
    let base_alpha = compute_bl2_ink_alpha(c, max_c, d_c, f32({w}), f32({h}), 10.0, 1.0, 1.0, 1.0, 1.0, 0.24)
        * ink_far_distance_atten(d_c, 10.0);
    let fog_atten = ink_dual_fog_transmittance_atten(d_c, 10.0, 0.000015, 1000.0, 0.85, 0.0, 0.0, 0.0);
    let rgb = apply_bl2_ink(vec3<f32>(0.80, 0.84, 0.90), base_alpha * fog_atten);
    return vec4<f32>(rgb, 1.0);
}}
"#
        );

        let seed_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w6-8 ink fog seed"),
            source: wgpu::ShaderSource::Wgsl(BANDS_SEED_WGSL.into()),
        });
        let eval_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w6-8 ink fog eval"),
            source: wgpu::ShaderSource::Wgsl(eval_fog_ink_wgsl.into()),
        });
        let seed_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w6-8 ink seed pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w6-8 ink seed layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &seed_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &seed_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w6-8 ink fog bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let eval_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w6-8 ink fog pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w6-8 ink fog layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &eval_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &eval_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let dummy_col = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6-8 ink dummy"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6-8 ink depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6-8 ink out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dummy_view = dummy_col.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w6-8 ink bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth_view),
            }],
        });

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w6-8 ink readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6-8 seed depth"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dummy_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&seed_pipe);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6-8 eval fog ink"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            rp.set_pipeline(&eval_pipe);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px_r = |x: u32, y: u32| -> u8 { data[(y * padded + x * 4) as usize] };

        let fg_edge = px_r(63, 112);   // z = 300 uu foreground rock
        let mid_edge = px_r(63, 80);   // z = 800 uu close foreground ridge
        let berg_edge = px_r(63, 48);  // z = 1900 uu midground snow ridge
        let cliff_edge = px_r(63, 16); // z = 4200 uu far horizon cliff
        let interior = px_r(30, 112);  // un-inked bright interior (~204)

        assert!(interior >= 200, "interior must stay un-inked (~204), got {interior:?}");
        assert_eq!(fg_edge, 0, "foreground rock must hit exact #000000 pure jet black: {fg_edge:?}");
        assert!(mid_edge < 140, "close ridge (z=800 <= 850) must keep crisp comic ink under fog: {mid_edge:?}");
        assert!(
            berg_edge > fg_edge + 60 && berg_edge <= interior,
            "midground snow ridge (z=1900) must soften cleanly into atmospheric haze: berg={berg_edge:?} fg={fg_edge:?} int={interior:?}"
        );
        assert!(
            cliff_edge >= interior.saturating_sub(2),
            "far horizon cliff (z=4200 >= 3200) must dissolve completely into horizon fog: cliff={cliff_edge:?} int={interior:?}"
        );

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w7_2_grazing_snow_cliff_suppresses_blobs_while_keeping_crisp_silhouette_and_far_sky_dissolve() {
        // 1. CPU mirror: flat grazing snow-cliff reverse-Z plane (`d(x) = d0 - slope * x`) produces
        //    exact 0.0 convexity and 0.0 ink across the entire slope, while its silhouette against sky
        //    produces full 1.0 crisp ink!
        let near = 10.0f32;
        let d_cliff = |x: i32| -> f32 {
            // Perspective-exact affine reverse-Z plane receding steeply from z=300 uu toward z=1100 uu.
            let d0 = near / 300.0;
            let slope = 0.000_45;
            (d0 - (x as f32) * slope).max(near / 2000.0)
        };
        let d_mid = d_cliff(20);
        let d_l = d_cliff(18);
        let d_r = d_cliff(22);
        assert!(
            eval_willow_ink_pair_convexity(d_mid, d_l, d_r, near) <= 1e-4,
            "flat affine grazing snow cliff must have ~0 convexity"
        );
        // Default exact BL2 WillowOutline has NO grazing convexity gate, while explicit
        // `--live-tune` `normal_threshold_scale: Some(1.0)` suppresses grazing blobs to 0.0!
        let exact_default_grazing = eval_willow_ink_edge_reverse_z(
            d_mid,
            [d_l, d_mid, d_r, d_l, d_r, d_l, d_mid, d_r],
            near,
            1.0,
        );
        assert!(
            exact_default_grazing > 0.10,
            "exact BL2 default path (no grazing gate) preserves grazing gradient, got {exact_default_grazing}"
        );
        let grazing_suppressed = eval_willow_ink_edge_reverse_z_tuned(
            d_mid,
            [d_l, d_mid, d_r, d_l, d_r, d_l, d_mid, d_r],
            near,
            1.0,
            InkLiveOverrides {
                normal_threshold_scale: Some(1.0),
                ..Default::default()
            },
        );
        assert_eq!(
            grazing_suppressed, 0.0,
            "live-tune normal_threshold_scale=1.0 must suppress grazing cliff interior to 0.0, got {grazing_suppressed}"
        );

        // True silhouette at the right edge of the same grazing cliff (sky d=0 to the right) stays 1.0!
        let cliff_silhouette = eval_willow_ink_edge_reverse_z(
            d_mid,
            [d_l, d_mid, 0.0, d_l, 0.0, d_l, d_mid, 0.0],
            near,
            1.0,
        );
        assert_eq!(
            cliff_silhouette, 1.0,
            "grazing snow cliff outer silhouette must keep crisp 1.0 ink"
        );

        // 2. Far sky-edge dissolve: > 2000 uu sky-bordering silhouettes soften strictly faster than
        //    interior depth seams, while <= 2000 uu stays 1.0.
        assert_eq!(eval_willow_ink_distance_atten_range(1_999.0, 2_000.0, 8_000.0, true), 1.0);
        let interior_4500 = eval_willow_ink_distance_atten_range(4_500.0, 2_000.0, 8_000.0, false);
        let sky_4500 = eval_willow_ink_distance_atten_range(4_500.0, 2_000.0, 8_000.0, true);
        assert!(
            sky_4500 < interior_4500 * 0.80 && sky_4500 > 0.0,
            "distant sky-edge must soften faster than interior seam: sky={sky_4500} int={interior_4500}"
        );
        assert_eq!(eval_willow_ink_distance_atten_range(8_000.0, 2_000.0, 8_000.0, true), 0.0);

        // 3. InkLiveOverrides sanitization & deterministic CPU mirror control.
        let dirty = InkLiveOverrides {
            ink_strength: Some(5.0),
            depth_threshold_scale: Some(f32::NAN),
            normal_threshold_scale: Some(-1.0),
            far_fade_start_uu: Some(1_000.0),
            far_fade_end_uu: Some(500.0), // inverted: resolved_far_fade_range enforces end > start
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.ink_strength, Some(2.0));
        assert_eq!(clean.depth_threshold_scale, None);
        assert_eq!(clean.normal_threshold_scale, Some(0.0));
        let (fs, fe) = clean.resolved_far_fade_range();
        assert!(fe > fs, "resolved far fade end must exceed start: ({fs}, {fe})");

        // Disabling grazing suppression via normal_threshold_scale=0.0 reveals grazing gradient on demand.
        let unguarded = eval_willow_ink_edge_reverse_z_tuned(
            d_mid,
            [d_l, d_mid, d_r, d_l, d_r, d_l, d_mid, d_r],
            near,
            1.0,
            InkLiveOverrides {
                normal_threshold_scale: Some(0.0),
                ..Default::default()
            },
        );
        assert!(
            unguarded > 0.10,
            "normal_threshold_scale=0.0 override must bypass grazing suppression, got {unguarded}"
        );

        // 4. Headless GPU readback through InkPass:
        //    - Bottom band (y >= 64): steep grazing snow cliff (x in [16..80]) bordering sky (x >= 80)
        //    - Middle band (32 <= y < 64): close/midground pillar (z = 1200 uu) bordering sky (x >= 80)
        //    - Top band (y < 32): distant fogged train rib (z = 6000 uu) bordering sky (x >= 80)
        use crate::executor::block_on;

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
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (128u32, 96u32);
        const CLIFF_SEED_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct Out { @location(0) col: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    var out: Out;
    out.col = vec4<f32>(0.82, 0.85, 0.90, 1.0);
    if (pos.x >= 80.0) {
        out.depth = 0.0; // sky
        return out;
    }
    if (pos.y < 32.0) {
        // Distant sky-bordering train rib at z = 6000 uu.
        out.depth = 10.0 / 6000.0;
    } else if (pos.y < 64.0) {
        // Close/midground architectural pillar at z = 1200 uu.
        out.depth = 10.0 / 1200.0;
    } else {
        // Steep affine reverse-Z grazing snow cliff receding from z=260 uu (x=0) to z=1100 uu (x=80).
        let t = clamp(pos.x / 80.0, 0.0, 1.0);
        out.depth = mix(10.0 / 260.0, 10.0 / 1100.0, t);
    }
    return out;
}
"#;
        let seed_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w7-2 cliff seed"),
            source: wgpu::ShaderSource::Wgsl(CLIFF_SEED_WGSL.into()),
        });
        let seed_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w7-2 cliff seed pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w7-2 cliff seed layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &seed_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &seed_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w7-2 ink color"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w7-2 ink depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w7-2 ink out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());

        let mut ink_pass = InkPass::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let base_params = InkParams::with_default_fov(w, h, 10.0, DEFAULT_WORLD_INK_STRENGTH);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let read_ink = |pass: &InkPass| -> Vec<u8> {
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("w7-2 ink readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("w7-2 seed cliff"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&seed_pipe);
                rp.draw(0..3, 0..1);
            }
            pass.encode(&device, &queue, &mut enc, &color_view, &depth_view, &out_view, base_params);
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &out_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            queue.submit([enc.finish()]);
            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let data = slice.get_mapped_range().unwrap();
            let mut out = vec![0u8; (w * h * 4) as usize];
            for y in 0..h as usize {
                let s_off = y * padded as usize;
                let d_off = y * (w as usize) * 4;
                out[d_off..d_off + (w as usize) * 4]
                    .copy_from_slice(&data[s_off..s_off + (w as usize) * 4]);
            }
            drop(data);
            readback.unmap();
            out
        };
        let px_r = |buf: &[u8], x: u32, y: u32| -> u8 { buf[((y * w + x) * 4) as usize] };

        let baseline = read_ink(&ink_pass);
        let snow_uninked = px_r(&baseline, 20, 48);
        assert!(snow_uninked >= 205, "un-inked snow must stay ~209, got {snow_uninked}");

        // Exact BL2 default baseline: crisp silhouettes hit exact #000000 pure jet black at all
        // depths < 65000 uu (no invented distance fade or grazing gate)!
        let cliff_edge = px_r(&baseline, 79, 80);
        assert_eq!(
            cliff_edge, 0,
            "exact BL2 grazing snow cliff silhouette must hit pure jet black, got {cliff_edge}"
        );
        let mid_edge = px_r(&baseline, 79, 48);
        assert_eq!(
            mid_edge, 0,
            "exact BL2 midground 1200 uu pillar silhouette must hit pure jet black, got {mid_edge}"
        );
        let far_edge_exact = px_r(&baseline, 79, 16);
        assert_eq!(
            far_edge_exact, 0,
            "exact BL2 6000 uu silhouette stays pure jet black prior to HeightFog, got {far_edge_exact}"
        );

        // Live override: enabling grazing gate (`normal_threshold_scale = 1.0`) + far fade
        // (`2000..8000 uu`) suppresses grazing cliff interior and softens far sky-edge rib!
        ink_pass.set_live_overrides(InkLiveOverrides {
            normal_threshold_scale: Some(1.0),
            far_fade_start_uu: Some(2_000.0),
            far_fade_end_uu: Some(8_000.0),
            ..Default::default()
        });
        let tuned_grazing = read_ink(&ink_pass);
        for x in [40u32, 55, 68, 74] {
            let v = px_r(&tuned_grazing, x, 80);
            assert!(
                v.abs_diff(snow_uninked) <= 2,
                "live-tune grazing gate must suppress interior x={x}, got {v} vs {snow_uninked}"
            );
        }
        assert_eq!(
            px_r(&tuned_grazing, 79, 80),
            0,
            "silhouette must stay pure jet black even with grazing gate active"
        );
        let far_sky_edge = px_r(&tuned_grazing, 79, 16);
        assert!(
            far_sky_edge > 120,
            "live-tune 2000..8000 far fade must soften 6000 uu sky-edge rib: far={far_sky_edge}"
        );

        // Live override: ink_strength = 0.0 removes silhouette ink cleanly.
        ink_pass.set_live_overrides(InkLiveOverrides {
            ink_strength: Some(0.0),
            ..Default::default()
        });
        let no_ink = read_ink(&ink_pass);
        assert!(
            px_r(&no_ink, 79, 48).abs_diff(snow_uninked) <= 2,
            "ink_strength=0.0 override must remove silhouette ink"
        );

        // Live override: tightening far_fade_start/end dissolves the 1200 uu pillar completely!
        ink_pass.set_live_overrides(InkLiveOverrides {
            far_fade_start_uu: Some(400.0),
            far_fade_end_uu: Some(1_000.0),
            ..Default::default()
        });
        let tight_fade = read_ink(&ink_pass);
        assert!(
            px_r(&tight_fade, 79, 48).abs_diff(snow_uninked) <= 2,
            "far_fade 400..1000 override must dissolve 1200 uu pillar silhouette"
        );

        // Clearing overrides reverts GPU output bit-for-bit identical to exact BL2 baseline!
        ink_pass.clear_live_overrides();
        assert_eq!(ink_pass.live_overrides(), InkLiveOverrides::default());
        let reverted = read_ink(&ink_pass);
        assert_eq!(
            reverted, baseline,
            "clearing InkLiveOverrides must revert GPU output bit-for-bit to baseline"
        );

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w8_1_exact_willow_outline_jet_black_smoothstep_alpha_cutoff_and_pre_fog_hdr() {
        // 1. Exact cooked/live-confirmed EdgeDetectionPostProcessEffect_0 constants.
        assert_eq!(WILLOW_INK_H_DIAG_COEFF, 5.0);
        assert_eq!(WILLOW_INK_H_AXIS_COEFF, 2.0);
        assert_eq!(WILLOW_INK_V_DIAG_COEFF, 1.2);
        assert_eq!(WILLOW_INK_V_AXIS_COEFF, 1.2);
        assert_eq!(WILLOW_INK_TEXEL_OFFSET, 2);
        assert_eq!(WILLOW_INK_SOBEL_POWER, 1.0);
        assert_eq!(WILLOW_INK_NEAR_DIST_UU, 0.0);
        assert_eq!(WILLOW_INK_SKY_DEPTH_UU, 65_000.0);
        assert_eq!(WILLOW_INK_SMOOTHSTEP_LO, 0.10);
        assert_eq!(WILLOW_INK_SMOOTHSTEP_HI, 1.00);
        assert_eq!(WILLOW_INK_MIN_FACTOR, 0.0);
        assert_eq!(WILLOW_INK_ALPHA_SCALE, 1.0);

        // 2. Proportional resolution-scaled tap stride (Wave 38, UNVERIFIED vs live BL2 720p):
        //    `720p -> (1, 1)` avoids 1.5x over-thick outlines relative to screen width, while
        //    `1080p -> (2, 2)`, `1440p -> (3, 3)`, `4K -> (4, 4)`.
        assert_eq!(willow_ink_tap_stride(1280, 720), (1, 1));
        assert_eq!(willow_ink_tap_stride(1920, 1080), (2, 2));
        assert_eq!(willow_ink_tap_stride(2560, 1440), (3, 3));
        assert_eq!(willow_ink_tap_stride(3840, 2160), (4, 4));

        // 3. Exact smoothstep(0.10, 1.00, g) on a single right-column depth step (H sum = 12.0):
        //    g = 12.0 * rel -> rel = g / 12.0.
        let edge_at_g = |g: f32| -> f32 {
            let zc = 400.0f32;
            let zr = zc * (1.0 + g / 12.0);
            eval_willow_ink_edge(zc, [zc, zc, zr, zc, zr, zc, zc, zr], 1.0)
        };
        assert_eq!(edge_at_g(0.08), 0.0, "below 0.10 must be 0.0");
        assert_eq!(edge_at_g(0.10), 0.0, "at 0.10 must be 0.0");
        assert!(
            (edge_at_g(0.55) - 0.50).abs() < 1e-4,
            "midpoint g=0.55 of smoothstep(0.10, 1.00) must be 0.50, got {}",
            edge_at_g(0.55)
        );
        assert_eq!(edge_at_g(1.00), 1.0, "at 1.00 must saturate to 1.0");

        // 4. Exact factor = 1.0 - edge reaching 0.0 (#000000 pure jet black) and 244/255 alpha cutoff.
        let bright_snow = [0.92, 0.95, 1.00];
        assert_eq!(apply_willow_ink_rgb(bright_snow, 1.0), [0.0, 0.0, 0.0]);
        let below_cutoff_edge = 10.0 / 255.0; // factor = 245/255 > 244/255 -> untouched!
        assert_eq!(apply_willow_ink_rgb(bright_snow, below_cutoff_edge), bright_snow);
        let at_cutoff_edge = 11.0 / 255.0; // factor = 244/255 <= 244/255 -> darkens!
        let at_cutoff_rgb = apply_willow_ink_rgb(bright_snow, at_cutoff_edge);
        assert!(
            (at_cutoff_rgb[0] - bright_snow[0] * (244.0 / 255.0)).abs() < 1e-5,
            "factor == 244/255 must apply multiplicative darkening: {at_cutoff_rgb:?}"
        );

        // 5. Pre-fog linear-HDR helper reaches exact [0, 0, 0] on crisp silhouette and leaves flat untouched.
        let hdr_snow = [2.4, 2.6, 3.0];
        let inked_hdr = apply_willow_ink_pre_fog_hdr_rgb(
            hdr_snow,
            300.0,
            [300.0, 300.0, 65_536.0, 300.0, 65_536.0, 300.0, 300.0, 65_536.0],
            1.0,
        );
        assert_eq!(inked_hdr, [0.0, 0.0, 0.0]);
        let flat_hdr = apply_willow_ink_pre_fog_hdr_rgb(hdr_snow, 300.0, [300.0; 8], 1.0);
        assert_eq!(flat_hdr, hdr_snow);

        // 6. Headless GPU verification of PreFogInkPass in-place multiplicative blend onto Rgba16Float.
        use crate::executor::block_on;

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
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (64u32, 32u32);
        const SEED_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct Out { @location(0) col: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    var out: Out;
    out.col = vec4<f32>(0.80, 0.85, 0.90, 0.50);
    out.depth = select(0.0, 10.0 / 300.0, pos.x < 32.0);
    return out;
}
"#;
        let seed_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w8-1 pre-fog seed"),
            source: wgpu::ShaderSource::Wgsl(SEED_WGSL.into()),
        });
        let seed_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w8-1 pre-fog seed pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w8-1 pre-fog seed layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &seed_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &seed_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w8-1 pre-fog color"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w8-1 pre-fog depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());

        let pre_fog_pass = PreFogInkPass::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let params = InkParams::with_default_fov(w, h, 10.0, 1.0);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w8-1 pre-fog readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w8-1 seed"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&seed_pipe);
            rp.draw(0..3, 0..1);
        }
        pre_fog_pass.encode_in_place(&device, &queue, &mut enc, &depth_view, &color_view, params);
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px = |x: u32, y: u32| -> [u8; 4] {
            let off = (y * padded + x * 4) as usize;
            [data[off], data[off + 1], data[off + 2], data[off + 3]]
        };

        // Silhouette at x=31 hits exact [0, 0, 0] while preserving alpha (~128)!
        let edge_px = px(31, 16);
        let interior_px = px(12, 16);
        let sky_px = px(48, 16);
        assert_eq!([edge_px[0], edge_px[1], edge_px[2]], [0, 0, 0], "pre-fog EdgeApply must hit pure jet black: {edge_px:?}");
        assert!(edge_px[3].abs_diff(128) <= 2, "pre-fog EdgeApply must preserve SceneColor.a: {edge_px:?}");
        assert!(interior_px[0].abs_diff(204) <= 2, "interior must stay untouched: {interior_px:?}");
        assert!(sky_px[0].abs_diff(204) <= 2, "sky must stay untouched: {sky_px:?}");

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}
