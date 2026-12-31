//! Owner: lane W8-1 (originally L7-1 / VP1). Exact Borderlands 2 `UberPostProcess` pipeline on an
//! `Rgba16Float` HDR render target:
//! 1. `TBloomGather` (`saturate((peak - threshold) * 0.5)`) + separable Gaussian blur + `1.0` net
//!    gain `exp2(-3 * luma) * Bloom_ScreenBlendThreshold` luminance-attenuated composite.
//! 2. Pre-tonemap linear-HDR `Vignette_Gray` quadratic darkening (`VignetteColor = (1.39559,
//!    0.56675, 0.23907)`, `VignetteBrightness = 0.3`, mirrored `256x128` `Vignette_Gray` texture
//!    with analytic fallback matching all 4 measured quadrant corners).
//! 3. Dynamic `Tonemapper_Customizable` (`S = TonemapperScale`, `R = TonemapperRange = 14.0`,
//!    `T = TonemapperToeFactor = 0.0`, `A = 0.22 / S`, `B = 1 + A / R`, `Z = sqrt(B * A / S) - A`,
//!    `pow(max(c * S, 1e-6), 1/2.2)` toe + rational shoulder).
//! 4. Exact `FLUTBlender` gamma-space grading (`clamp(c0 - Shadows, 0, 1) / max(HighLights, 1e-4)`,
//!    unclamped into `pow(max(c1, 1e-6), MidTones)`, Rec.601 `Desaturation`, and `Colorize`,
//!    applied after optional `256x16` `ColorGrading_LookupTable`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-08-hdr-bloom-tonemap-grading-and-ssao.md`.
//!
//! **Verification status (AGENTS.md rule 7):**
//! - **VERIFIED (cooked `Startup.upk` `UberPostProcessEffect_0` + `ORACLE-LIVE-3`):**
//!   `TonemapperScale = 1.1` default (`1.0` Glacial/Shelf, `1.5` Sanctuary), `TonemapperRange = 14.0`,
//!   `TonemapperToeFactor = 0.0`, `VignetteColor = (1.39559, 0.56675, 0.23907)`,
//!   `VignetteBrightness = 0.3`, `Vignette_Gray` `256x128` mirrored `PF_G8`, `TBloomGather` `0.5`
//!   ramp slope, `exp2(-3 * luma) * Bloom_ScreenBlendThreshold` composite, and `FLUTBlender`
//!   `clamp(c0 - Shadows, 0, 1) / HighLights` -> `pow(..., MidTones)` -> `Desaturation` -> `Colorize`.
//! - **UNVERIFIED (host-only approximations):** half-res reverse-Z SSAO, single-level 7-tap bloom
//!   blur, analytic `Vignette_Gray` fallback when cooked texture is not uploaded, Inventory ECHO
//!   backdrop, FFYL/New-U tunnel effects, optional `--live-tune` contrast/saturation overrides,
//!   and live A/B visual parity in `ow-host`.

use std::path::Path;
use std::sync::OnceLock;

use ow_assets::texture::TextureAsset;
use ow_core::num::{exp_f64, pow_f32, sqrt_f64};

use crate::frame::Mat4;
pub use crate::ink::{DEFAULT_WORLD_INK_STRENGTH, InkLiveOverrides};
use crate::ink::{BL2_FOREGROUND_INK_HELPERS_WGSL, BL2_INK_HELPERS_WGSL, InkParams};
use crate::lighting::{LightShaftSettings, PostProcessSettings};
use crate::render::{CLEAR, DEPTH_FORMAT, capture_order};

/// Offscreen HDR scene colour target format (`Rgba16Float`): preserves linear radiance > 1.0 for
/// sunlit highlights, neon emissives, and additive VFX without 8-bit SDR clipping.
pub const SCENE_HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Expected dimensions of a UE3 unwrapped 16x16x16 colour-grading lookup table (`ColorGrading_LookupTable`).
pub const LUT_WIDTH: u32 = 256;
pub const LUT_HEIGHT: u32 = 16;

/// Default reverse-Z SSAO strength in `[0.0, 1.0]` (**UNVERIFIED** host approximation of BL2
/// `Startup.upk` `AmbientOcclusionEffect_0` `AO_High` / `OcclusionRadius = 40` / `OcclusionBias = 0.2`,
/// grounding rock crevices and snow/structure contacts without double-crushing `<= 0.005` linear
/// recessed interiors).
pub const DEFAULT_SSAO_STRENGTH: f32 = 0.42;

/// Default base pre-tonemap HDR exposure multiplier for world geometry (`1.0` — exact BL2
/// `SceneExposure = 1.0`, with dynamic `Scene_TonemapperScale` evaluated inside
/// `Tonemapper_Customizable` rather than pre-multiplied before bloom/vignette).
pub const DEFAULT_HDR_EXPOSURE_GAIN: f32 = 1.0;

/// Default pre-tonemap base exposure multiplier for sky pixels (`1.0` — exact BL2 linear HDR
/// feeding `Tonemapper_Customizable` without invented sky exposure scaling).
pub const DEFAULT_SKY_EXPOSURE_GAIN: f32 = 1.0;

/// Optional `--live-tune` filmic contrast S-curve strength (applied ONLY when explicitly
/// overridden via `PostProcessLiveOverrides.contrast`; default exact BL2 path uses `0.0` = off;
/// **UNVERIFIED** host live-tune tool).
pub const FILMIC_CONTRAST_STRENGTH: f32 = 0.68;

/// Neutral pivot of the optional `--live-tune` filmic contrast S-curve (**UNVERIFIED**).
pub const FILMIC_CONTRAST_PIVOT: f32 = 0.54;

/// Red-channel split of the optional `--live-tune` filmic contrast S-curve (**UNVERIFIED**).
pub const FILMIC_WARM_COOL_SPLIT: f32 = 0.08;

/// Quarter-resolution separable Gaussian blur step multiplier for emissive bloom halos
/// (**UNVERIFIED** host approximation).
pub const BLOOM_BLUR_STEP_SCALE: f32 = 1.35;

/// Eighth-resolution second bloom octave separable Gaussian blur step multiplier for wide BL2
/// `DOF_BlurBloomKernelSize = 200` soft glacial sky/fire/muzzle halos (**UNVERIFIED** host
/// approximation).
pub const BLOOM_WIDE_BLUR_STEP_SCALE: f32 = 1.65;

/// Default relative blend weight for the `1/8`-resolution wide bloom octave before
/// energy-conserving normalization (`wide = w / (1 + w)`, `quarter = 1 / (1 + w)`; **UNVERIFIED**
/// host approximation, recalibrated from `0.45` to `0.35` in Wave 39 to curb wide sky veiling
/// glare into dark snow shadows while preserving emitter halos).
pub const DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT: f32 = 0.35;

/// Lower linear-HDR peak cutoff below which faint distant `1/8`-resolution wide-octave veiling
/// glare tails fade cleanly to `0.0` so bright skies do not lift dark shadow troughs
/// (**UNVERIFIED** host calibration).
pub const WIDE_BLOOM_VEIL_FLOOR_LOW: f32 = 0.005;

/// Upper linear-HDR peak cutoff at which `1/8`-resolution wide-octave bloom reaches full
/// energy-conserving blend weight (`1.0`), preserving bright emitter halos and uniform snow
/// energy conservation (**UNVERIFIED** host calibration).
pub const WIDE_BLOOM_VEIL_FLOOR_HIGH: f32 = 0.050;

/// Maximum finite clamp for the `1/8`-resolution wide bloom octave blend weight (**UNVERIFIED**
/// safety clamp).
pub const MAX_BLOOM_WIDE_OCTAVE_WEIGHT: f32 = 2.0;

/// Computes safe `((quarter_w, quarter_h), (eighth_w, eighth_h))` dual-octave bloom mip
/// dimensions for any `(scene_width, scene_height)` — including `0`, tiny (`< 8`), and odd
/// viewports — guaranteeing every mip dimension is `>= 1` with zero divide-by-zero or panic.
pub fn bloom_mip_sizes(scene_width: u32, scene_height: u32) -> ((u32, u32), (u32, u32)) {
    let qw = (scene_width / 4).max(1);
    let qh = (scene_height / 4).max(1);
    let ew = (qw / 2).max(1);
    let eh = (qh / 2).max(1);
    ((qw, qh), (ew, eh))
}

/// Computes energy-conserving `(quarter_weight, wide_weight)` dual-octave bloom blend weights for
/// a raw `wide_bloom_weight` (**UNVERIFIED** host approximation):
/// - When `wide_bloom_weight <= 0.0` (or non-finite): returns `(1.0, 0.0)` (bit-identical `1/4`-only).
/// - Otherwise `w = wide_bloom_weight.clamp(0.0, MAX_BLOOM_WIDE_OCTAVE_WEIGHT)`:
///   `wide = w / (1.0 + w)`, `quarter = 1.0 - wide`, guaranteeing `quarter + wide == 1.0` so
///   uniform bright snow highlights never blow out while localized emitters gain wide soft halos.
pub fn dual_octave_bloom_weights(wide_bloom_weight: f32) -> (f32, f32) {
    if !wide_bloom_weight.is_finite() || wide_bloom_weight <= 0.0 {
        return (1.0, 0.0);
    }
    let w = wide_bloom_weight.clamp(0.0, MAX_BLOOM_WIDE_OCTAVE_WEIGHT);
    let wide = w / (1.0 + w);
    (1.0 - wide, wide)
}

/// Evaluates the smooth veiling-glare floor factor in `[0.0, 1.0]` applied to the `1/8`-resolution
/// wide bloom octave in WGSL `fs_bloom_upsample_add` (**UNVERIFIED** host calibration):
/// - Peak linear radiance `<= WIDE_BLOOM_VEIL_FLOOR_LOW` (`0.005`) or non-finite -> `0.0` (eliminates
///   distant bright-sky veiling glare bleeding across dark shadow floors).
/// - Peak linear radiance `>= WIDE_BLOOM_VEIL_FLOOR_HIGH` (`0.050`) -> `1.0` (preserves full
///   energy-conserving dual-octave wide halos on emitters and sunlit snow).
pub fn eval_wide_bloom_veiling_factor(wide_rgb: [f32; 3]) -> f32 {
    let mut peak = 0.0f32;
    for ch in wide_rgb {
        if ch.is_finite() && ch > peak {
            peak = ch;
        }
    }
    smoothstep_f32(WIDE_BLOOM_VEIL_FLOOR_LOW, WIDE_BLOOM_VEIL_FLOOR_HIGH, peak)
}

/// Evaluates the exact BL2 net bloom composite scale (`Bloom_Scale^2 * BLOOM_COMPOSITE_SCALE_GAIN`,
/// clamped to `0.0..=MAX_EFFECTIVE_BLOOM_SCALE`): in BL2, `TBloomGather` scales gathered bright
/// radiance by `Bloom_Scale` (`* 0.0625`) and `FUberPostProcessBlend` scales `Bloom_Tint` by
/// `Bloom_Scale` a second time (`* 4.0`), yielding net quadratic `Bloom_Scale^2` gain
/// (`0.5 -> 0.25`, `0.35 -> 0.1225`, `1.0 -> 1.0`). Non-finite or negative inputs return `0.0`.
pub fn eval_bl2_bloom_composite_scale(bloom_scale: f32) -> f32 {
    if !bloom_scale.is_finite() || bloom_scale <= 0.0 {
        return 0.0;
    }
    let s = bloom_scale.clamp(0.0, 4.0);
    (s * s * BLOOM_COMPOSITE_SCALE_GAIN).clamp(0.0, MAX_EFFECTIVE_BLOOM_SCALE)
}

/// Computes the `1/8`-resolution wide Gaussian bloom blur step multiplier from cooked UE3
/// `DOF_BlurBloomKernelSize` / `DOF_BlurKernelSize` (**UNVERIFIED** host approximation:
/// returns [`BLOOM_WIDE_BLUR_STEP_SCALE`] (`1.65`) at default `<= 16.0` and scales smoothly up to
/// `2.15` at BL2's cooked `200.0`, clamped finite to `1.0..=2.5`).
pub fn bloom_wide_step_scale_for_kernel(dof_blur_kernel_size: f32) -> f32 {
    if !dof_blur_kernel_size.is_finite() {
        return BLOOM_WIDE_BLUR_STEP_SCALE;
    }
    let k = dof_blur_kernel_size.clamp(0.0, 512.0);
    if k <= 16.0 {
        return BLOOM_WIDE_BLUR_STEP_SCALE;
    }
    let t = ((k - 16.0) / (200.0 - 16.0)).clamp(0.0, 1.5);
    (BLOOM_WIDE_BLUR_STEP_SCALE + 0.50 * t).clamp(1.0, 2.5)
}

/// Upper linear HDR radiance clamp for the quarter-res bright-extract pass (**UNVERIFIED**).
pub const BLOOM_GATHER_MAX_BRIGHT: f32 = 12.0;

/// BL2 `UberPostProcessEffect_0` default `TonemapperRange` (`14.0`; confirmed cooked `Startup.upk`).
pub const BL2_TONEMAPPER_RANGE: f32 = 14.0;

/// BL2 `UberPostProcessEffect_0` default `TonemapperScale` (`1.1`; confirmed cooked `Startup.upk`).
pub const BL2_TONEMAPPER_DEFAULT_SCALE: f32 = 1.1;

/// BL2 `UberPostProcessEffect_0` default `TonemapperToeFactor` (`0.0`; confirmed cooked `Startup.upk`).
pub const BL2_TONEMAPPER_TOE_FACTOR: f32 = 0.0;

/// Default `Bloom_ScreenBlendThreshold` multiplier for `exp2(-3.0 * luma)` bloom attenuation
/// (`10.0`, matching live `ORACLE-LIVE-3` `Glacial_P` / `Sanctuary_P` recorded in
/// `docs/verification/RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1; overridden per cooked volume).
pub const BL2_BLOOM_SCREEN_BLEND_THRESHOLD: f32 = 10.0;

/// Strict positive floor for clamped `Bloom_ScreenBlendThreshold` uniforms (`> 0.0`; **UNVERIFIED**).
pub const MIN_BLOOM_SCREEN_BLEND_THRESHOLD: f32 = 0.05;

/// Maximum linear depth (uu) evaluated by World Depth-of-Field (`1_000_000 uu` so distant maps
/// like `SouthernShelf_Light` `DOF_FocusDistance = 100_000` resolve cleanly; **UNVERIFIED**).
pub const WORLD_DOF_MAX_DEPTH_UU: f32 = 1_000_000.0;

/// Minimum far-field CoC transition span in UE3 uu (**UNVERIFIED** host-fitted DOF CoC curve).
const WORLD_DOF_MIN_FAR_SPAN_UU: f32 = 500.0;

/// Far-field CoC transition span ratio relative to `DOF_FocusDistance` (**UNVERIFIED** host-fitted
/// DOF CoC curve).
const WORLD_DOF_FAR_SPAN_RATIO: f32 = 0.5;

/// BL2 `UberPostProcessEffect_0.VignetteColor` (`Startup.upk`: warm amber-orange top tint).
pub const BL2_VIGNETTE_COLOR: [f32; 3] = [1.39559, 0.56675, 0.23907];

/// BL2 `UberPostProcessEffect_0.VignetteBrightness` (`Startup.upk`: `0.3`).
pub const BL2_VIGNETTE_BRIGHTNESS: f32 = 0.3;

/// Expected dimensions of `Common_Textures.Gray.Vignette_Gray` (`256x128` mirrored `PF_G8`).
pub const VIGNETTE_WIDTH: u32 = 256;
pub const VIGNETTE_HEIGHT: u32 = 128;

/// Reference splice point `Z = sqrt(B * A / S) - A` for `Startup.upk` defaults (`S = 1.1`, `R = 14.0`).
pub const TONEMAP_SPLICE_Z: f32 = 0.229_436_35;
/// Reference shoulder constant `A = 0.22 / S` for `Startup.upk` defaults (`S = 1.1`).
pub const TONEMAP_SHOULDER_A: f32 = 0.200_000_0;
/// Reference shoulder scale `B = 1 + A / R` for `Startup.upk` defaults (`S = 1.1`, `R = 14.0`).
pub const TONEMAP_SHOULDER_B: f32 = 1.014_285_7;

/// Maximum effective bloom composite scale (**UNVERIFIED** safety clamp against blown-out bloom).
pub const MAX_EFFECTIVE_BLOOM_SCALE: f32 = 2.0;

/// Net composite bloom scale multiplier applied to UE3 `Bloom_Scale` in HDR resolve (`1.0` exact
/// BL2 net composite gain, replacing the old invented `0.72` attenuation).
pub const BLOOM_COMPOSITE_SCALE_GAIN: f32 = 1.0;

/// Minimum effective bloom luminance threshold (`0.1`, allowing cooked `Glacial_Light` `0.85`
/// through unclipped).
pub const MIN_EFFECTIVE_BLOOM_THRESHOLD: f32 = 0.1;

/// Distance (uu) beyond which primary volumetric/height fog begins softly attenuating world comic
/// ink outlines (**UNVERIFIED** live calibration).
pub const FOG_INK_START_UU: f32 = 550.0;
/// Foreground protection floor (uu) for secondary fog and far-distance dissolve so foreground
/// silhouettes (`< 500 uu`) stay 100% razor-crisp even when a cooked height-fog layer starts at
/// `StartDistance = 0.0` (e.g. `Glacial_P.HeightFog_0`; **UNVERIFIED** live calibration).
pub const FOG_INK_FOREGROUND_PROTECT_UU: f32 = 500.0;
/// Physical optical-depth multiplier (`<= 1.0`) for world fog-ink softening (**UNVERIFIED** live
/// calibration; raised from `0.65` to `0.95` so distant fogged outlines dissolve in physical
/// lockstep with scene fog while `< 500 uu` foreground silhouettes stay 100% crisp).
pub const FOG_INK_OPTICAL_SCALE: f32 = 0.95;
/// Power curve exponent applied to `(1.0 - combined_fog_t)` when attenuating world comic ink into
/// combined primary + secondary + horizon fog (**UNVERIFIED** live calibration).
pub const FOG_INK_POWER_EXPONENT: f32 = 2.2;
/// Maximum linear depth (uu) evaluated by world fog-ink attenuation (`< WILLOW_INK_SKY_DEPTH_UU`;
/// **UNVERIFIED** live calibration).
pub const FOG_INK_MAX_DEPTH_UU: f32 = 64_000.0;
/// Distance (uu) where the smooth mid-far horizon fog-ink dissolve begins (`1.0` inside;
/// **UNVERIFIED** live calibration).
pub const FOG_INK_HORIZON_START_UU: f32 = 1_200.0;
/// Distance (uu) where the smooth mid-far horizon fog-ink dissolve reaches full dissolve so
/// distant fogged glacier ridges, masts, wreckage ribs, and ice peaks dissolve cleanly into horizon
/// haze without dark outlines (**UNVERIFIED** live calibration).
pub const FOG_INK_HORIZON_END_UU: f32 = 4_200.0;
/// Legacy atmospheric floor constant retained for API compatibility (`0.04` falls below BL2's
/// `244/255` alpha-test cutoff in `apply_bl2_ink`; **UNVERIFIED** live calibration).
pub const FOG_INK_ATMOSPHERIC_FLOOR: f32 = 0.04;
/// Minimum primary fog density (`1/uu`) where the default `1200..4200 uu` horizon dissolve begins
/// ramping in when no explicit `set_fog_ink_far_dissolve` range is configured (`Sanctuary_P`
/// `~4e-6` stays strictly `0.0`; **UNVERIFIED** live calibration).
const FOG_INK_IMPLICIT_HORIZON_MIN_DENSITY: f32 = 3.0e-5;
/// Primary fog density (`1/uu`) where the default `1200..4200 uu` horizon dissolve reaches weight
/// `1.0` (`Glacial_P` `>= 1.8e-4` hits full weight; **UNVERIFIED** live calibration).
const FOG_INK_IMPLICIT_HORIZON_FULL_DENSITY: f32 = 1.0e-4;

/// Offscreen half-resolution reverse-Z SSAO target format (`Rg16Float`): stores `.r = ao in [0, 1]`
/// and `.g = linear view-space depth in uu` (`0.0` sentinel for sky) so the resolve pass executes a
/// fast 2x2 depth-aware bilateral upsample without bleeding across depth discontinuities.
pub const SSAO_TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// Minimum supported internal 3D render scale (`0.5x`; **UNVERIFIED** host performance profile).
pub const MIN_RENDER_SCALE: f32 = 0.5;
/// Maximum supported internal 3D render scale (`1.0x` native; **UNVERIFIED** host performance profile).
pub const MAX_RENDER_SCALE: f32 = 1.0;
/// Default internal 3D render scale (`1.0x` native; **UNVERIFIED** host performance profile).
pub const DEFAULT_RENDER_SCALE: f32 = 1.0;
/// Integrated/software/virtual GPU internal 3D render scale (`0.75x`, e.g. `960x540` for `1280x720`,
/// bilinearly upscaled to native target before HUD compositing; **UNVERIFIED** host performance profile).
pub const INTEGRATED_GPU_RENDER_SCALE: f32 = 0.75;

/// Parses and clamps an `OW_RENDER_SCALE` override string into [`MIN_RENDER_SCALE`]..=[`MAX_RENDER_SCALE`].
fn parse_render_scale(raw: &str) -> Option<f32> {
    let v: f32 = raw.trim().parse().ok()?;
    if v.is_finite() {
        Some(v.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE))
    } else {
        None
    }
}

/// Returns the cached `OW_RENDER_SCALE` environment override (parsed once via [`OnceLock`], clamped
/// to `0.5..=1.0`), or `None` when unset or invalid (**UNVERIFIED** host performance override).
pub fn env_render_scale_override() -> Option<f32> {
    static OVERRIDE: OnceLock<Option<f32>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        let raw = std::env::var("OW_RENDER_SCALE").ok()?;
        parse_render_scale(&raw)
    })
}

/// Computes the internal 3D offscreen target dimensions `(scene_w, scene_h)` for a native
/// `(target_w, target_h)` surface at `render_scale` (clamped to `0.5..=1.0`; each dimension is
/// `>= 1` and `<= target.max(1)`).
pub fn scaled_size(target_w: u32, target_h: u32, render_scale: f32) -> (u32, u32) {
    let tw = target_w.max(1);
    let th = target_h.max(1);
    let scale = if render_scale.is_finite() {
        render_scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE)
    } else {
        DEFAULT_RENDER_SCALE
    };
    if scale >= MAX_RENDER_SCALE - 1e-4 {
        return (tw, th);
    }
    let sw = ((f64::from(tw) * f64::from(scale)).round() as u32).clamp(1, tw);
    let sh = ((f64::from(th) * f64::from(scale)).round() as u32).clamp(1, th);
    (sw, sh)
}

/// Bytes of `BloomParams` uniform (`2 x vec4<f32>`).
const BLOOM_PARAMS_BYTES: u64 = 32;

/// Bytes of `SsaoParams` uniform (`2 x vec4<f32>`).
const SSAO_PARAMS_BYTES: u64 = 32;

/// Bytes of `ResolveParams` uniform (`22 x vec4<f32>` = 352 bytes: 8 HDR/grade/ink rows + 2
/// inventory backdrop rows + 4 FFYL/bleed-out/New-U tunnel/ReRez rows + 2 dual-fog ink & fast
/// 4-tap iGPU ink rows + 2 live-tune contrast/saturation/ink rows + 2 exact BL2 dynamic
/// `Tonemapper_Customizable` & `Vignette_Gray` rows + 2 world depth-of-field rows).
const RESOLVE_PARAMS_BYTES: u64 = 352;

/// Bytes of `LightShaftParams` uniform (`3 x vec4<f32>` = 48 bytes), bound in a dedicated slot
/// (`@group(0) @binding(10)`) so `ResolveParams` stays strictly `352` bytes.
const LIGHT_SHAFT_PARAMS_BYTES: u64 = 48;

/// Number of radial screen-space crepuscular occlusion march taps per pixel (**UNVERIFIED**
/// host-fitted radial kernel; matches WGSL 10-tap golden-ratio jittered march).
pub const LIGHT_SHAFT_NUM_TAPS: u32 = 10;

/// Per-tap exponential radial decay along the march toward the projected sun UV (**UNVERIFIED**
/// host-fitted crepuscular ray falloff).
pub const LIGHT_SHAFT_DEFAULT_DECAY: f32 = 0.92;

/// Linear-HDR additive crepuscular scatter gain multiplied by cooked `BloomScale` (**UNVERIFIED**
/// host-fitted gain calibrated so `BloomScale = 1.0..1.2` produces warm god rays without clipping).
pub const LIGHT_SHAFT_INTENSITY_GAIN: f32 = 0.42;

/// Maximum radial march span fraction along `(sun_uv - uv)` at `RadialBlurPercent = 100`
/// (**UNVERIFIED** host-fitted march length).
pub const LIGHT_SHAFT_MAX_MARCH_SPAN: f32 = 0.90;

/// Exponential radial falloff rate around the projected sun UV (**UNVERIFIED** host-fitted).
pub const LIGHT_SHAFT_RADIAL_FALLOFF: f32 = 2.1;

/// Occlusion-mask darkening weight multiplied by cooked `OcclusionMaskDarkness`
/// (**UNVERIFIED** host-fitted factor calibrated against `ORACLE-LIVE-3` `SouthernShelf_P` `ref_04`
/// `OcclusionMaskDarkness = 1.0` cliff occlusion delta).
pub const LIGHT_SHAFT_OCCLUSION_DARKEN_WEIGHT: f32 = 0.55;

/// Default post-tonemap world brightness gain while the Inventory / Compare overlay is open (`UNVERIFIED`;
/// calibrated darker to match live BL2 `06..10_real_status_*.png` moody ECHO contrast).
pub const DEFAULT_INVENTORY_WORLD_GAIN: f32 = 0.40;
/// Default post-tonemap world desaturation while the Inventory / Compare overlay is open (`UNVERIFIED`).
pub const DEFAULT_INVENTORY_DESATURATION: f32 = 0.30;
/// Default soft radial vignette darkness while the Inventory / Compare overlay is open (`UNVERIFIED`;
/// deepened to match live BL2 `06..10_real_status_*.png` radial background shadowing).
pub const DEFAULT_INVENTORY_VIGNETTE: f32 = 0.54;
/// Default quarter-res world DOF blur strength while the Inventory / Compare overlay is open (`UNVERIFIED`;
/// lowered from `1.0` heavy smear to subtle `0.18` soft focus matching live BL2 `06..10_real_status_*.png`
/// where background room architecture remains legible behind the ECHO hologram).
pub const DEFAULT_INVENTORY_BLUR: f32 = 0.18;
/// Default post-tonemap world brightness gain in BL2 Inspect mode (`UNVERIFIED`).
pub const DEFAULT_INSPECT_WORLD_GAIN: f32 = 0.28;
/// Default post-tonemap world desaturation in BL2 Inspect mode (`UNVERIFIED`).
pub const DEFAULT_INSPECT_DESATURATION: f32 = 0.55;
/// Default deep dark radial vignette strength in BL2 Inspect mode (`UNVERIFIED`).
pub const DEFAULT_INSPECT_VIGNETTE: f32 = 0.78;
/// Default quarter-res world DOF blur strength in BL2 Inspect mode (`UNVERIFIED`).
pub const DEFAULT_INSPECT_BLUR: f32 = 0.65;
/// Quarter-res Gaussian step multiplier for inventory world DOF blur (~1.6x wider kernel than bloom; `UNVERIFIED`).
const DOF_BLUR_STEP_SCALE: f32 = 1.6;

/// Multi-pass bloom shader: Pass 1 extracts bright HDR radiance above the soft-knee threshold while
/// box-downsampling to quarter resolution; Passes 2 & 3 run separable 9-tap Gaussian blur (5 bilinear taps).
const BLOOM_SHADER: &str = r#"
struct BloomParams {
    // xy = 1.0 / source_size, z = threshold, w = soft_knee
    texel_thresh: vec4<f32>,
    // xy = blur step direction in UV space, z = pre_exposure_gain, w = max_bright_clamp
    dir_exp_clamp: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> params: BloomParams;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    // Clip Y=-1 maps to bottom (v=1), Y=+1 maps to top (v=0).
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn sanitize_hdr(c: vec3<f32>) -> vec3<f32> {
    let zero = vec3<f32>(0.0, 0.0, 0.0);
    let clamped = min(max(c, zero), vec3<f32>(params.dir_exp_clamp.w));
    return select(zero, clamped, clamped == clamped);
}

// Exact BL2 TBloomGather 2.0-wide linear threshold ramp: `saturate((peak - threshold) * 0.5)`.
fn bloom_gather_tap(rgb: vec3<f32>, threshold: f32) -> vec3<f32> {
    let s = sanitize_hdr(rgb) * params.dir_exp_clamp.z;
    let peak = max(s.r, max(s.g, s.b));
    let w = clamp((peak - threshold) * 0.5, 0.0, 1.0);
    return s * w;
}

// Pass 1: 4-tap bilinear box downsample from full-res HDR to quarter-res + BL2 linear-ramp bright extract (UNVERIFIED).
@fragment
fn fs_bright_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let d = params.texel_thresh.xy;
    let thresh = params.texel_thresh.z;
    let s0 = bloom_gather_tap(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x, -d.y), 0.0).rgb, thresh);
    let s1 = bloom_gather_tap(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x, -d.y), 0.0).rgb, thresh);
    let s2 = bloom_gather_tap(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x,  d.y), 0.0).rgb, thresh);
    let s3 = bloom_gather_tap(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x,  d.y), 0.0).rgb, thresh);
    let bright = (s0 + s1 + s2 + s3) * 0.25;
    return vec4<f32>(min(bright, vec3<f32>(params.dir_exp_clamp.w)), 1.0);
}

// DOF Pass 1: 4-tap bilinear box downsample from full-res HDR to quarter-res with zero bright-pass threshold (UNVERIFIED).
@fragment
fn fs_copy_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let d = params.texel_thresh.xy;
    let s0 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x, -d.y), 0.0).rgb;
    let s1 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x, -d.y), 0.0).rgb;
    let s2 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x,  d.y), 0.0).rgb;
    let s3 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x,  d.y), 0.0).rgb;
    let avg = (sanitize_hdr(s0) + sanitize_hdr(s1) + sanitize_hdr(s2) + sanitize_hdr(s3)) * 0.25;
    return vec4<f32>(avg, 1.0);
}

// Passes 2 & 3: Wide separable 13-tap-equivalent Gaussian blur using 7 hardware-bilinear taps
// for smooth emissive bloom halos and soft quarter-res DOF (UNVERIFIED).
@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let step_uv = params.dir_exp_clamp.xy;
    let o1 = step_uv * 1.4117647059;
    let o2 = step_uv * 3.2941176471;
    let o3 = step_uv * 5.1764705882;
    var sum = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0).rgb * 0.1964825502;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + o1, 0.0).rgb * 0.2969069647;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - o1, 0.0).rgb * 0.2969069647;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + o2, 0.0).rgb * 0.0944703978;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - o2, 0.0).rgb * 0.0944703978;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + o3, 0.0).rgb * 0.0103813624;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - o3, 0.0).rgb * 0.0103813624;
    return vec4<f32>(max(sum, vec3<f32>(0.0)), 1.0);
}

// Pass 7 (dual-octave wide bloom): bilinearly upsample the 1/8-res wide bloom octave and apply
// energy-conserving weighting (`eff_alpha = (w / (1.0 + w)) * veil_keep`) for
// `One + (1 - src.a) * dst` blend onto the 1/4-res bloom target, suppressing faint distant
// sky/snow veiling-glare tails (`<= 0.005` linear) into dark shadows while keeping total
// weight == 1.0 on uniform snow highlights and full wide halos around emitters (UNVERIFIED host
// approximation).
@fragment
fn fs_bloom_upsample_add(in: VsOut) -> @location(0) vec4<f32> {
    let wide = sanitize_hdr(textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0).rgb);
    let weight = clamp(params.dir_exp_clamp.z, 0.0, 2.0);
    let mix_alpha = weight / (1.0 + weight);
    let wide_peak = max(wide.r, max(wide.g, wide.b));
    let veil_keep = smoothstep(0.005, 0.050, wide_peak);
    let eff_alpha = mix_alpha * veil_keep;
    return vec4<f32>(min(wide * eff_alpha, vec3<f32>(params.dir_exp_clamp.w)), eff_alpha);
}
"#;

/// Half-resolution reverse-Z symmetric paired SSAO pass (`fs_ssao_half`): executes the 8-tap
/// depth concavity kernel at 1/4 pixel count (`(w/2).max(1) x (h/2).max(1)`) and outputs
/// `vec4(ao, linear_z, 0, 1)` to [`SSAO_TARGET_FORMAT`] for depth-aware bilateral upsampling in
/// `fs_resolve` (**UNVERIFIED** host visual approximation).
const SSAO_SHADER: &str = r#"
struct SsaoParams {
    // x = full_width, y = full_height, z = near_plane, w = ssao_strength
    full_size_near_strength: vec4<f32>,
    // x = half_width, y = half_height, z = unused, w = unused
    half_size_unused: vec4<f32>,
};

@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> ssao: SsaoParams;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_ssao(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn load_full_depth(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, clamp(c, vec2<i32>(0, 0), max_c), 0);
}

// Fast 8-tap symmetric paired reverse-Z SSAO evaluated at half resolution (UNVERIFIED).
// Reverse-Z depth (near / z) is strictly affine across flat 3D planes, so paired opposite taps
// cancel identically on sloped floors/walls while grounding concave crevices under buildings,
// curbs, crates, and doorways with smooth distance fade and sky-pixel bypass.
@fragment
fn fs_ssao_half(in: VsOut) -> @location(0) vec4<f32> {
    let full_w = max(ssao.full_size_near_strength.x, 1.0);
    let full_h = max(ssao.full_size_near_strength.y, 1.0);
    let max_c = vec2<i32>(max(i32(full_w) - 1, 0), max(i32(full_h) - 1, 0));
    let c = clamp(vec2<i32>(floor(in.uv * vec2<f32>(full_w, full_h))), vec2<i32>(0, 0), max_c);
    let d_c = load_full_depth(c, max_c);
    if (!(d_c > 1e-6)) {
        // Sky sentinel: ao = 1.0, linear_z = 0.0 (rejected by bilateral upsample for world pixels).
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }

    let near_p = ssao.full_size_near_strength.z;
    let z_c = min(near_p / d_c, 12000.0);
    let ao_strength = ssao.full_size_near_strength.w;
    let dist_fade = 1.0 - smoothstep(2200.0, 4400.0, z_c);
    if (!(ao_strength > 1e-4) || dist_fade <= 1e-3) {
        return vec4<f32>(1.0, z_c, 0.0, 1.0);
    }

    let scale_y = max(full_h, 64.0) / 720.0;
    let radius_px = clamp((4200.0 * scale_y) / max(z_c, 60.0), 3.5, 26.0);
    let range_uu = clamp(z_c * 0.32, 56.0, 240.0);
    let bias_uu = max(2.5, z_c * 0.008);

    // Deterministic per-pixel rotation (interleaved gradient noise) to eliminate radial banding.
    let angle = fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715)))) * 6.2831853;
    let ca = cos(angle);
    let sa = sin(angle);

    // 4 opposing direction pairs (8 total taps) at staggered golden radii in full-res depth space.
    var occ_sum = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let fi = f32(i);
        let theta = fi * 0.78539816 + 0.19634954;
        let base_dir = vec2<f32>(cos(theta), sin(theta));
        let rot_dir = vec2<f32>(
            base_dir.x * ca - base_dir.y * sa,
            base_dir.x * sa + base_dir.y * ca,
        );
        let r = radius_px * (0.42 + 0.19 * fi);
        let off = vec2<i32>(round(rot_dir * r));
        if (off.x == 0 && off.y == 0) {
            continue;
        }
        let d_pos = load_full_depth(c + off, max_c);
        let d_neg = load_full_depth(c - off, max_c);
        if (!(d_pos > 1e-6) || !(d_neg > 1e-6)) {
            continue;
        }
        let z_pos = min(near_p / d_pos, 12000.0);
        let z_neg = min(near_p / d_neg, 12000.0);
        let dz_pos = z_c - z_pos;
        let dz_neg = z_c - z_neg;
        // Reject silhouette foreground occluders much closer than `range_uu` to prevent dark halos.
        let w_pos = 1.0 - smoothstep(range_uu * 0.55, range_uu, abs(dz_pos));
        let w_neg = 1.0 - smoothstep(range_uu * 0.55, range_uu, abs(dz_neg));
        let w_pair = min(w_pos, w_neg);
        if (w_pair <= 1e-3) {
            continue;
        }
        // Symmetric concavity in reverse-Z: strictly 0 on any flat plane at any grazing angle,
        // positive in concave crevices where surrounding geometry sits closer than the plane.
        let excess_d = 0.5 * (d_pos + d_neg) - d_c;
        if (excess_d > 0.0) {
            let z_avg = near_p / (d_c + excess_d);
            let dz_concavity = z_c - z_avg;
            let tap_occ = smoothstep(bias_uu, bias_uu + range_uu * 0.38, dz_concavity) * w_pair;
            occ_sum = occ_sum + tap_occ;
        }
    }
    let avg_occ = occ_sum * 0.25;
    let darkening = clamp(avg_occ * ao_strength * dist_fade, 0.0, 0.38);
    return vec4<f32>(1.0 - darkening, z_c, 0.0, 1.0);
}
"#;

/// Final fullscreen HDR resolve shader prefix (uniforms, bindings, shadow-preserving ACES filmic
/// tone map, 256x16 LUT & procedural BL2 grading, and 2x2 depth-aware bilateral SSAO upsample);
/// composed with [`crate::ink::BL2_INK_HELPERS_WGSL`] and [`RESOLVE_SHADER_ENTRY`] so the unified
/// resolve pass shares the exact BL2 2nd-order normal+depth comic ink algorithm from `crate::ink`.
const RESOLVE_SHADER_PREFIX: &str = r#"
struct ResolveParams {
    // x = width, y = height, z = near_plane, w = ink_strength
    size_near_ink: vec4<f32>,
    // x = hdr_enabled (0 or 1), y = use_lut (0 or 1), z = ssao_strength, w = bloom_scale_eff
    flags: vec4<f32>,
    // xyz = bloom_tint, w = hdr_exposure_gain
    bloom_tint_exp: vec4<f32>,
    // x = tonemapper_scale, y = desaturation, z = sky_exposure_gain, w = ink_fog_density (0 disables)
    grade_params: vec4<f32>,
    // xyz = Scene_Shadows, w = Scene_Colorize.r (clamped 0.5..1.5, identity 1.0)
    shadows: vec4<f32>,
    // xyz = Scene_MidTones, w = Scene_Colorize.g (clamped 0.5..1.5, identity 1.0)
    mid_tones: vec4<f32>,
    // xyz = Scene_HighLights, w = Scene_Colorize.b (clamped 0.5..1.5, identity 1.0)
    high_lights: vec4<f32>,
    // x = inv_fx, y = inv_fy, z = normal_weight, w = detail_weight (from crate::ink::InkParams)
    ink_proj_weights: vec4<f32>,
    // x = backdrop_enabled (0/1), y = glass_alpha (0..1), z = inspect_mode (0/1), w = glass_opacity (0..1.5)
    backdrop_flags: vec4<f32>,
    // x = world_gain, y = desaturation, z = vignette_strength, w = blur_strength
    backdrop_grade: vec4<f32>,
    // x = world_gain, y = desaturation, z = tunnel_vignette, w = blur_strength (UNVERIFIED)
    down_grade: vec4<f32>,
    // xyz = edge_tint_rgb, w = edge_tint_strength (UNVERIFIED)
    down_edge: vec4<f32>,
    // xyz = flash_rgb, w = flash_alpha (UNVERIFIED)
    down_flash: vec4<f32>,
    // x = new_u_tunnel_alpha (0..1), y = new_u_tunnel_time (sec), z = rerez_flash_alpha (0..1),
    // w = vignette_enabled (1.0 = run BL2 pre-tonemap Vignette_Gray, 0.0 = off)
    down_tunnel: vec4<f32>,
    // x = secondary_fog_ink_density (1/uu), y = secondary_fog_ink_start (uu),
    // z = secondary_fog_ink_max_opacity (0..1), w = fast_ink_4tap (0 = 8-tap dGPU, 1 = 4-tap iGPU) (UNVERIFIED)
    fog_ink_secondary: vec4<f32>,
    // x = linear_fog_ink_start (uu), y = linear_fog_ink_end (uu, > x enables),
    // z = linear_fog_ink_weight (0..1), w = ink_applied_pre_fog (1.0 = skip world ink in resolve)
    fog_ink_dissolve: vec4<f32>,
    // x = contrast_scale (default 0.0 = off), y = saturation_scale (default 1.0 = identity),
    // z = tonemapper_toe_factor T (default 0.0), w = bloom_screen_blend_threshold (default 10.0)
    live_grade: vec4<f32>,
    // x = ink_depth_threshold_scale (default 1.0), y = ink_normal_threshold_scale (default 0.0 = off),
    // z = ink_far_fade_start_uu (default 0.0 = off), w = ink_far_fade_end_uu (default 0.0 = off)
    live_ink: vec4<f32>,
    // x = A (0.22 / S), y = B (1.0 + A / R), z = Z (sqrt(B * A / S) - A), w = S (TonemapperScale)
    tonemap_abz_s: vec4<f32>,
    // xyz = VignetteColor (1.39559, 0.56675, 0.23907), w = VignetteBrightness (0.3)
    vignette_params: vec4<f32>,
    // x = world_dof_enabled (0/1), y = dof_focus_distance_uu, z = dof_focus_inner_radius_uu,
    // w = dof_falloff_exponent (UNVERIFIED host-fitted CoC curve)
    world_dof_params_0: vec4<f32>,
    // x = dof_max_far_blur_amount (0..1), y = dof_max_near_blur_amount (0..1),
    // z = dof_blur_kernel_size, w = far_transition_span_uu (UNVERIFIED host-fitted CoC curve)
    world_dof_params_1: vec4<f32>,
};

struct LightShaftParams {
    // xy = projected screen-space sun UV, z = view_dot_sun (0..1), w = enabled (0 or 1)
    sun_uv_dot_enabled: vec4<f32>,
    // xyz = linear BloomTint RGB, w = BloomScale
    tint_bloom_scale: vec4<f32>,
    // x = OcclusionDepthRange (uu), y = RadialBlurPercent / 100 (0..1),
    // z = OcclusionMaskDarkness (0..1), w = per-tap decay (UNVERIFIED host-fitted)
    depth_blur_dark_decay: vec4<f32>,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var lut_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var<uniform> pp: ResolveParams;
@group(0) @binding(6) var ssao_tex: texture_2d<f32>;
@group(0) @binding(7) var dof_tex: texture_2d<f32>;
@group(0) @binding(8) var vm_depth_tex: texture_depth_2d;
@group(0) @binding(9) var vignette_tex: texture_2d<f32>;
@group(0) @binding(10) var<uniform> light_shafts: LightShaftParams;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_resolve(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn clamp_coord(c: vec2<i32>, max_c: vec2<i32>) -> vec2<i32> {
    return clamp(c, vec2<i32>(0, 0), max_c);
}

fn load_depth(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, clamp_coord(c, max_c), 0);
}

// Exact BL2 `UberPostProcessEffect_0` pre-tonemap linear-HDR `Vignette_Gray` quadratic darkening
// (runs AFTER Bloom and BEFORE `Tonemapper_Customizable`, confirmed cooked `Startup.upk`):
//   vig_uv    = TA_Mirror(uv * 2.0) == 1.0 - abs(uv * 2.0 - 1.0)
//   tint_grad = lerp(hdr * VignetteColor, hdr, uv.y)
//   darkened  = hdr * tint_grad
//   mask      = saturate(Vignette_Gray(vig_uv).r + VignetteBrightness)
//   hdr_out   = lerp(darkened, hdr, mask)
fn apply_bl2_hdr_vignette(hdr: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let clamped_uv = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let vig_uv = vec2<f32>(1.0) - abs(clamped_uv * 2.0 - vec2<f32>(1.0));
    let vig_tex = textureSampleLevel(vignette_tex, linear_sampler, vig_uv, 0.0).r;
    let vig_color = max(pp.vignette_params.rgb, vec3<f32>(0.0));
    let vig_brightness = clamp(pp.vignette_params.w, 0.0, 1.0);
    let safe_hdr = clamp(max(hdr, vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(64.0));
    let tint_grad = mix(safe_hdr * vig_color, safe_hdr, clamped_uv.y);
    let darkened = safe_hdr * tint_grad;
    let mask = clamp(vig_tex + vig_brightness, 0.0, 1.0);
    return max(mix(darkened, safe_hdr, mask), vec3<f32>(0.0));
}

// Exact BL2 `Tonemapper_Customizable` (`FUberPostProcessBlendPixelShader0200`) with dynamic
// `S = max(TonemapperScale, 1e-4)` (`1.1` Startup.upk, `1.0` Glacial/Shelf, `1.5` Sanctuary),
// `R = TonemapperRange` (`14.0`), `T = TonemapperToeFactor` (`0.0`), CPU-computed
// `A = 0.22 / S`, `B = 1.0 + A / R`, `Z = sqrt(B * A / S) - A`:
//   shoulder  = (c / abs(c + A)) * B
//   toe       = pow(max(c * S, 1e-6), 1.0 / 2.2)
//   piecewise = lerp(toe, shoulder, saturate((c - Z) * 10000.0))
//   c_tm      = saturate(lerp(piecewise, shoulder, T))
// Outputs gamma-encoded [0, 1] directly into 3D LUT / FLUTBlender.
fn tonemap_customizable(hdr: vec3<f32>) -> vec3<f32> {
    let c = max(hdr, vec3<f32>(0.0));
    let a = max(pp.tonemap_abz_s.x, 1e-6);
    let b = pp.tonemap_abz_s.y;
    let z = pp.tonemap_abz_s.z;
    let s = max(pp.tonemap_abz_s.w, 1e-4);
    let toe_factor = clamp(pp.live_grade.z, 0.0, 1.0);
    let shoulder = (c / max(abs(c + vec3<f32>(a)), vec3<f32>(1e-6))) * b;
    let toe = select(
        pow(max(c * s, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.2)),
        vec3<f32>(0.0),
        c <= vec3<f32>(0.0),
    );
    let blend_t = clamp((c - vec3<f32>(z)) * 10000.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let piecewise = mix(toe, shoulder, blend_t);
    return clamp(mix(piecewise, shoulder, toe_factor), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb_approx(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow(max(v, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.2)), vec3<f32>(0.0), v <= vec3<f32>(0.0));
}

fn srgb_to_linear_approx(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow(max(v, vec3<f32>(1e-6)), vec3<f32>(2.2)), vec3<f32>(0.0), v <= vec3<f32>(0.0));
}

// Exact IEC 61966-2-1 sRGB <-> linear transfer functions used when outputting to an sRGB swapchain
// (`Rgba8UnormSrgb` / `Bgra8UnormSrgb`) so hardware encoding reproduces gamma-space `C_4` verbatim
// with zero double-gamma and zero dark-shadow crush.
fn srgb_to_linear_exact(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = v / 12.92;
    let hi = pow(max((v + vec3<f32>(0.055)) / 1.055, vec3<f32>(1e-6)), vec3<f32>(2.4));
    return select(hi, lo, v <= vec3<f32>(0.04045));
}

fn linear_to_srgb_exact(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = v * 12.92;
    let hi = 1.055 * pow(max(v, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return clamp(select(hi, lo, v <= vec3<f32>(0.0031308)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Samples a UE3 256x16 unwrapped 16x16x16 3D colour-grading LUT directly in gamma [0, 1] space
// with trilinear interpolation (exact `floor(g.b * 14.9999)` slice clamp matching BL2).
fn sample_lut_256x16_gamma(gamma_rgb: vec3<f32>) -> vec3<f32> {
    let g = clamp(gamma_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let slice0 = floor(g.b * 14.9999);
    let slice1 = min(slice0 + 1.0, 15.0);
    let frac_b = g.b * 15.0 - slice0;
    let u_local = (0.5 + g.r * 15.0) / 256.0;
    let v = (0.5 + g.g * 15.0) / 16.0;
    let c0 = textureSampleLevel(lut_tex, linear_sampler, vec2<f32>(slice0 / 16.0 + u_local, v), 0.0).rgb;
    let c1 = textureSampleLevel(lut_tex, linear_sampler, vec2<f32>(slice1 / 16.0 + u_local, v), 0.0).rgb;
    return clamp(mix(c0, c1, frac_b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Exact BL2 `FLUTBlender` post-tonemap gamma-space grading (ALWAYS applied, even after an authored
// 256x16 LUT sample):
//   1. Shadows & Highlights: C_1 = clamp(C_0 - Scene_Shadows, 0.0, 1.0) / max(Scene_HighLights, 1e-4)
//      (UE3 saturates `C_0 - Scene_Shadows` to `[0.0, 1.0]` BEFORE dividing by `Scene_HighLights`
//      so negative `Scene_Shadows` cannot overshoot highlights, while leaving `C_1` unclamped into pow)
//   2. MidTones power: C_2 = pow(max(C_1, 1e-6), Scene_MidTones) (with 0 -> 0)
//   3. Rec.601 Desaturation: C_3 = mix(C_2, vec3(dot(C_2, vec3(0.3, 0.59, 0.11))), Scene_Desaturation)
//   4. Colorize: C_4 = clamp(C_3 * Scene_Colorize, 0.0, 1.0)
fn apply_flut_blender_grade(c0: vec3<f32>) -> vec3<f32> {
    let shadows = pp.shadows.rgb;
    let highlights = max(pp.high_lights.rgb, vec3<f32>(1e-4));
    let c1 = clamp(c0 - shadows, vec3<f32>(0.0), vec3<f32>(1.0)) / highlights;

    let mid = clamp(pp.mid_tones.rgb, vec3<f32>(0.25), vec3<f32>(4.0));
    let c2 = select(pow(max(c1, vec3<f32>(1e-6)), mid), vec3<f32>(0.0), c1 <= vec3<f32>(0.0));

    let desat = clamp(pp.grade_params.y, 0.0, 1.0);
    let luma = dot(c2, vec3<f32>(0.3, 0.59, 0.11));
    let c3 = mix(c2, vec3<f32>(luma), desat);

    let colorize = clamp(
        vec3<f32>(pp.shadows.w, pp.mid_tones.w, pp.high_lights.w),
        vec3<f32>(0.5),
        vec3<f32>(1.5),
    );
    return clamp(c3 * colorize, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Optional `--live-tune` contrast & saturation post-grade helper (`pp.live_grade.x` defaults to
// `0.0` and `pp.live_grade.y` defaults to `1.0` so the exact BL2 path is a bit-for-bit identity;
// active ONLY when explicitly overridden via `PostProcessLiveOverrides`; UNVERIFIED).
const FILMIC_CONTRAST_STRENGTH: f32 = 0.68;
const FILMIC_CONTRAST_PIVOT: f32 = 0.54;
const FILMIC_WARM_COOL_SPLIT: f32 = 0.08;

fn apply_filmic_contrast_s_curve(c: vec3<f32>) -> vec3<f32> {
    var out = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let contrast_scale = clamp(pp.live_grade.x, 0.0, 2.0);
    if (contrast_scale > 1e-4) {
        let base_s = FILMIC_CONTRAST_STRENGTH * contrast_scale;
        let split_s = vec3<f32>(
            min(base_s * (1.0 + FILMIC_WARM_COOL_SPLIT), 1.68),
            min(base_s, 1.56),
            min(base_s, 1.56),
        );
        let delta = out * (vec3<f32>(1.0) - out) * (out - vec3<f32>(FILMIC_CONTRAST_PIVOT));
        out = clamp(out + delta * split_s, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let sat = clamp(pp.live_grade.y, 0.0, 2.5);
    if (abs(sat - 1.0) > 1e-4) {
        let luma = dot(out, vec3<f32>(0.3, 0.59, 0.11));
        out = clamp(mix(vec3<f32>(luma), out, sat), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return out;
}

// Always-on gameplay Vignette_Gray corner falloff (mirroring WillowScenePostProcess.UberPostProcessEffect_0
// VignetteBrightness = 0.3: outer radial + top-corner darkening keeping center r <= 0.35 strictly 1.0
// while calibrating extreme corners ~5-6% darker than Loop 9 toward Real02/Real05 TL/TC ~ 0.86-0.90;
// gated OFF when menu_backdrop or FFYL/down overrides are active; UNVERIFIED).
fn eval_gameplay_vignette(uv: vec2<f32>) -> f32 {
    let d = (uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(2.0, 2.0);
    let r2 = dot(d, d);
    let radial = smoothstep(0.30, 2.0, r2);
    let top_weight = clamp(1.0 - uv.y * 1.4, 0.0, 1.0);
    let top_corner = top_weight * smoothstep(0.15, 1.0, d.x * d.x);
    let vig_dark = clamp(radial * 0.23 + top_corner * 0.14, 0.0, 0.42);
    return 1.0 - vig_dark;
}

// Depth-aware 2x2 bilateral upsample of the half-resolution SSAO target (UNVERIFIED).
// Rejects sky texels (z <= 1e-3) and weights each of the 4 half-res neighbors by spatial bilinear
// proximity and linear-depth similarity so SSAO stays crisp inside crevices without silhouette bleeding.
fn sample_ssao_bilateral(uv: vec2<f32>, z_c: f32) -> f32 {
    let dim = vec2<i32>(textureDimensions(ssao_tex));
    let max_h = max(dim - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let h_coord = uv * vec2<f32>(dim) - vec2<f32>(0.5);
    let h0 = vec2<i32>(floor(h_coord));
    let f = clamp(h_coord - vec2<f32>(h0), vec2<f32>(0.0), vec2<f32>(1.0));

    let c00 = clamp(h0, vec2<i32>(0, 0), max_h);
    let c10 = clamp(h0 + vec2<i32>(1, 0), vec2<i32>(0, 0), max_h);
    let c01 = clamp(h0 + vec2<i32>(0, 1), vec2<i32>(0, 0), max_h);
    let c11 = clamp(h0 + vec2<i32>(1, 1), vec2<i32>(0, 0), max_h);

    let s00 = textureLoad(ssao_tex, c00, 0).rg;
    let s10 = textureLoad(ssao_tex, c10, 0).rg;
    let s01 = textureLoad(ssao_tex, c01, 0).rg;
    let s11 = textureLoad(ssao_tex, c11, 0).rg;

    let inv_z_tol = 1.0 / max(z_c * 0.05, 8.0);
    let d00 = abs(z_c - s00.y) * inv_z_tol;
    let d10 = abs(z_c - s10.y) * inv_z_tol;
    let d01 = abs(z_c - s01.y) * inv_z_tol;
    let d11 = abs(z_c - s11.y) * inv_z_tol;

    let w00 = select(0.0, (1.0 - f.x) * (1.0 - f.y) / (1.0 + d00 * d00), s00.y > 1e-3);
    let w10 = select(0.0, f.x * (1.0 - f.y) / (1.0 + d10 * d10), s10.y > 1e-3);
    let w01 = select(0.0, (1.0 - f.x) * f.y / (1.0 + d01 * d01), s01.y > 1e-3);
    let w11 = select(0.0, f.x * f.y / (1.0 + d11 * d11), s11.y > 1e-3);

    let w_sum = w00 + w10 + w01 + w11;
    if (w_sum <= 1e-5) {
        return 1.0;
    }
    return clamp((s00.x * w00 + s10.x * w10 + s01.x * w01 + s11.x * w11) / w_sum, 0.0, 1.0);
}

// Evaluates a 1D cubic Bezier curve at parameter t in [0, 1].
fn cubic_bezier_eval(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    return u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
}

// First derivative of a 1D cubic Bezier curve with respect to t.
fn cubic_bezier_deriv(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    return 3.0 * u * u * (p1 - p0) + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (p3 - p2);
}

// Inverts a monotone 1D cubic Bezier on [p0, p3] using 3 Newton-Raphson iterations (<0.01 px error).
fn cubic_bezier_solve_t(p0: f32, p1: f32, p2: f32, p3: f32, goal: f32) -> f32 {
    var t = clamp((goal - p0) / (p3 - p0), 0.0, 1.0);
    for (var i = 0; i < 3; i = i + 1) {
        let err = cubic_bezier_eval(p0, p1, p2, p3, t) - goal;
        let d = cubic_bezier_deriv(p0, p1, p2, p3, t);
        if (abs(d) > 1e-4) {
            t = clamp(t - err / d, 0.0, 1.0);
        }
    }
    return t;
}

// Post-tonemap Inventory / Compare / Inspect world dim, desaturation, radial vignette, and curved
// translucent cyan ECHO glass sheet ported from tools/hud_overlay/glass_sheet.js (UNVERIFIED).
// Only invoked when pp.backdrop_flags.x > 0.5 (zero cost when inventory is closed).
fn apply_inventory_backdrop(linear_rgb: vec3<f32>, uv: vec2<f32>, frag_xy: vec2<f32>) -> vec3<f32> {
    var srgb = linear_to_srgb_approx(linear_rgb);

    // 1. Mild world desaturation + post-tonemap dimming so ECHO UI and 3rd-person Maya pop cleanly.
    let desat = clamp(pp.backdrop_grade.y, 0.0, 1.0);
    if (desat > 1e-4) {
        let luma = dot(srgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        srgb = mix(srgb, vec3<f32>(luma), desat);
    }
    let gain = clamp(pp.backdrop_grade.x, 0.0, 1.0);
    srgb = srgb * gain;

    // 2. Soft radial vignette (deeper studio dark backdrop in Inspect mode).
    let vig = clamp(pp.backdrop_grade.z, 0.0, 1.0);
    let inspect = pp.backdrop_flags.z > 0.5;
    let dv = (uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.15, 1.0);
    let r2 = dot(dv, dv);
    if (inspect) {
        let vig_mul = 1.0 - vig * smoothstep(0.05, 0.54, r2);
        srgb = srgb * vig_mul;
        // Subtle cool-slate center studio lift so dark gunmetal reads cleanly in Inspect mode
        // (scaled smoothly with vignette so open/close transitions ramp without pop).
        let lift_ramp = clamp(vig / 0.78, 0.0, 1.0);
        let center_lift = (1.0 - smoothstep(0.0, 0.42, r2)) * 0.045 * lift_ramp;
        srgb = srgb + vec3<f32>(0.70, 0.85, 1.0) * center_lift;
    } else if (vig > 1e-4) {
        let vig_mul = 1.0 - vig * smoothstep(0.12, 0.65, r2);
        srgb = srgb * vig_mul;
    }

    // 3. Curved translucent cyan ECHO glass sheet (Inventory / Compare only; suppressed in Inspect).
    // backdrop_flags.y carries continuous glass_alpha in [0, 1] for smooth open/close transition
    // ramping without binary pop; backdrop_flags.w carries full glass_opacity in [0, 1.5].
    let glass_alpha = clamp(pp.backdrop_flags.y, 0.0, 1.0);
    let glass_op = select(0.0, max(glass_alpha, clamp(pp.backdrop_flags.w, 0.0, 1.5)), glass_alpha > 1e-4);
    if (!inspect && glass_op > 1e-4) {
        // Authentic Borderlands 2 concave cylindrical ECHO holographic visor (`06_real_status_missions.png`..
        // `10_real_status_badass_rank.png`; UNVERIFIED host approximation):
        // Viewed from inside a curved projector cylinder, the top and bottom borders pinch INWARD at
        // screen center and flare OUTWARD toward all 4 viewport corners, with glowing cyan projector
        // wings, delicate floating bokeh light dots, and soft horizontal edge dissolution (zero hard
        // vertical rectangle bars).
        let px = uv.x * 1280.0;
        let py = uv.y * 720.0;

        // Concave top projector arc: (-12, 16) -> (340, 114), (940, 114) -> (1292, 16)
        let t_top = cubic_bezier_solve_t(-12.0, 340.0, 940.0, 1292.0, px);
        let y_top = cubic_bezier_eval(16.0, 114.0, 114.0, 16.0, t_top);
        let dx_top = cubic_bezier_deriv(-12.0, 340.0, 940.0, 1292.0, t_top);
        let dy_top = cubic_bezier_deriv(16.0, 114.0, 114.0, 16.0, t_top);
        let slope_top = dy_top / max(abs(dx_top), 1e-4);
        let dist_top = abs(py - y_top) / sqrt(1.0 + slope_top * slope_top);

        // Concave bottom projector arc: (-12, 706) -> (340, 610), (940, 610) -> (1292, 706)
        let t_bot = cubic_bezier_solve_t(-12.0, 340.0, 940.0, 1292.0, px);
        let y_bot = cubic_bezier_eval(706.0, 610.0, 610.0, 706.0, t_bot);
        let dx_bot = cubic_bezier_deriv(-12.0, 340.0, 940.0, 1292.0, t_bot);
        let dy_bot = cubic_bezier_deriv(706.0, 610.0, 610.0, 706.0, t_bot);
        let slope_bot = dy_bot / max(abs(dx_bot), 1e-4);
        let dist_bot = abs(py - y_bot) / sqrt(1.0 + slope_bot * slope_bot);

        // Soft horizontal edge fade (dissolves cleanly into the dark world at extreme left/right).
        let side_fade = smoothstep(0.0, 0.045, uv.x) * (1.0 - smoothstep(0.955, 1.0, uv.x));
        let inside = smoothstep(-1.0, 1.0, py - y_top)
            * smoothstep(-1.0, 1.0, y_bot - py)
            * side_fade;
        let d_bezel = min(dist_top, dist_bot);

        // Flared side-wing holographic light cone (brighter cyan bloom in the curved outer wings,
        // subtly quieter in the center so panels remain razor-sharp).
        let wing = pow(max(clamp(abs(uv.x - 0.5) * 2.0, 0.0, 1.0), 1e-6), 1.35);
        let edge_sheen = exp(-d_bezel * 0.028) * 0.14;
        let body_a = clamp((0.08 + 0.14 * wing + edge_sheen) * inside * glass_op, 0.0, 0.42);
        srgb = mix(srgb, vec3<f32>(32.0 / 255.0, 148.0 / 255.0, 212.0 / 255.0), body_a);

        // Crisp fine 3 px horizontal ECHO hologram scanlines inside the concave projector cone.
        if (inside > 1e-3) {
            let y_px = floor(frag_xy.y);
            let scan_row = y_px - 3.0 * floor(y_px / 3.0);
            if (scan_row < 1.0) {
                srgb = mix(
                    srgb,
                    vec3<f32>(4.0 / 255.0, 26.0 / 255.0, 58.0 / 255.0),
                    clamp(0.08 * inside * glass_op, 0.0, 0.24),
                );
            } else if (scan_row >= 1.0 && scan_row < 2.0) {
                srgb = mix(
                    srgb,
                    vec3<f32>(118.0 / 255.0, 224.0 / 255.0, 248.0 / 255.0),
                    clamp((0.03 + 0.04 * wing) * inside * glass_op, 0.0, 0.20),
                );
            }

            // Delicate floating cyan/periwinkle holographic bokeh dots in the flared left/right wings
            // matching `06_real_status_missions.png` and `07_real_status_map.png`.
            if (wing > 0.22) {
                let dot_grid = vec2<f32>(uv.x * 18.0, uv.y * 10.0);
                let dot_id = floor(dot_grid);
                let dot_f = fract(dot_grid) - vec2<f32>(0.5, 0.5);
                let dot_rnd = tunnel_hash21(dot_id + vec2<f32>(7.3, 19.1));
                if (dot_rnd > 0.80) {
                    let jitter = vec2<f32>(
                        fract(dot_rnd * 13.7) - 0.5,
                        fract(dot_rnd * 29.3) - 0.5,
                    ) * 0.45;
                    let dd = length(dot_f - jitter);
                    let orb = exp(-dd * dd * 52.0) * smoothstep(0.22, 0.55, wing) * inside * glass_op;
                    srgb = clamp(
                        srgb + vec3<f32>(0.36, 0.78, 1.0) * (orb * 0.52),
                        vec3<f32>(0.0),
                        vec3<f32>(1.0),
                    );
                }
            }
        }

        // Glowing concave cyan top & bottom holographic projector arcs (brighter in wings, soft rim).
        let arc_glow = clamp(
            exp(-(d_bezel * d_bezel) / 55.0) * (0.28 + 0.22 * wing) * side_fade * glass_op,
            0.0,
            0.55,
        );
        srgb = clamp(
            srgb + vec3<f32>(0.24, 0.78, 0.96) * arc_glow,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        let arc_stroke = clamp(
            (1.0 - smoothstep(0.6, 2.6, d_bezel)) * (0.32 + 0.25 * wing) * side_fade * glass_op,
            0.0,
            0.60,
        );
        srgb = mix(srgb, vec3<f32>(130.0 / 255.0, 234.0 / 255.0, 250.0 / 255.0), arc_stroke);
    }

    return srgb_to_linear_approx(clamp(srgb, vec3<f32>(0.0), vec3<f32>(1.0)));
}

// Deterministic 2D hash for procedural New-U wormhole streaks and digital blocks (UNVERIFIED).
fn tunnel_hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let d = dot(q, q + vec2<f32>(45.32, 45.32));
    return fract(d * (q.x + q.y));
}

// Procedural deep royal-cobalt 3D curving New-U hyperspace data wormhole tunnel rendered during the
// holding-cell respawn phase (UNVERIFIED host visual approximation calibrated against live
// `Borderlands2.exe` captures `13_real_new_u_tunnel.png` & `13b_real_new_u_tunnel_late.png`;
// AI-assisted (Antigravity / Gemini 4 Neon)). Outputs sRGB in [0, 1].
fn render_new_u_tunnel(uv: vec2<f32>, t: f32) -> vec3<f32> {
    let aspect = pp.size_near_ink.x / max(pp.size_near_ink.y, 1.0);

    // Monotonic single-throat curved 3D vanishing axis (zero secondary pinch singularities):
    // shifts smoothly with radius so outer rings curve gracefully into one clean dark throat.
    let throat_c = vec2<f32>(0.47 + 0.04 * sin(t * 1.05), 0.51 + 0.03 * cos(t * 0.85));
    let p0 = vec2<f32>((uv.x - throat_c.x) * aspect, uv.y - throat_c.y);
    let r0 = length(p0);
    let bend_dir = vec2<f32>(sin(t * 0.95), cos(t * 0.78));
    let bend_amt = 0.095 * (1.0 - exp(-r0 * 2.2));
    let p = p0 + bend_dir * bend_amt;
    let r = length(p);
    let safe_p = select(p, vec2<f32>(1.0, 0.0), r < 1e-5);
    let base_angle = atan2(safe_p.y, safe_p.x);

    // Log-polar tunnel wall coordinates with smooth longitudinal bend & helical sweep.
    let inv_depth = 1.32 / (r + 0.052);
    let z = inv_depth - t * 6.8;
    let swirl = base_angle + 0.28 * sin(inv_depth * 0.24 - t * 0.9) + t * 0.22;
    let u_ang = fract(swirl / 6.2831853 + 0.5);

    // Deep Borderlands 2 ultramarine/cobalt palette (zero pale cyan wash or solid white center).
    let abyss_navy = vec3<f32>(0.010, 0.022, 0.190);
    let deep_cobalt = vec3<f32>(0.038, 0.105, 0.680);
    let royal_blue = vec3<f32>(0.095, 0.245, 0.960);
    let bright_azure = vec3<f32>(0.320, 0.540, 1.000);
    let crisp_white = vec3<f32>(0.920, 0.965, 1.000);

    // 1. Rich deep-cobalt curved tunnel walls with dramatic longitudinal light/shadow contrast.
    let side_lobe = 0.45 + 0.55 * pow(max(0.5 + 0.5 * cos(base_angle * 2.0 + 0.85 - t * 0.35), 1e-6), 1.6);
    let depth_shade = smoothstep(0.035, 0.42, r);
    var col = mix(
        mix(abyss_navy, deep_cobalt, 0.65),
        mix(deep_cobalt, royal_blue, side_lobe),
        depth_shade * 0.88,
    );

    // 2. Dark recessed grooves + crisp glowing fiber-optic conduit rails curving down the tube.
    let groove_wave = 0.5 + 0.5 * cos(swirl * 14.0 + sin(inv_depth * 0.35 - t * 1.4) * 0.8);
    let dark_groove = smoothstep(0.18, 0.55, groove_wave);
    col = col * (0.42 + 0.58 * dark_groove);

    let rail_wave = max(0.5 + 0.5 * cos(swirl * 9.0 - sin(inv_depth * 0.26) * 0.6), 1e-6);
    let rail_sharp = pow(max(rail_wave, 1e-6), 10.0) * smoothstep(0.04, 0.18, r);
    let rail_core = pow(max(rail_wave, 1e-6), 28.0) * smoothstep(0.06, 0.24, r);
    col = col + bright_azure * (rail_sharp * 0.62) + crisp_white * (rail_core * 0.48);

    // 3. Dense fine circuit-board / digital telemetry strips wrapping tightly around the tube walls
    //    (high angular frequency, crisp narrow dashes like `ReRez_Tech` in `13_real_new_u_tunnel.png`).
    let c1_uv = vec2<f32>(u_ang * 72.0, z * 1.85);
    let c1_id = floor(c1_uv);
    let c1_f = fract(c1_uv);
    let c1_rnd = tunnel_hash21(c1_id);
    let c1_gate = smoothstep(0.54, 0.94, c1_rnd);
    let c1_dx = (c1_f.x - 0.5) * 6.5;
    let c1_lane = exp(-(c1_dx * c1_dx));
    let c1_dash = smoothstep(0.06, 0.20, c1_f.y) * (1.0 - smoothstep(0.62, 0.92, c1_f.y));
    let circuit1 = c1_gate * c1_lane * c1_dash * smoothstep(0.04, 0.18, r);

    let c2_uv = vec2<f32>(u_ang * 144.0 + 0.27, z * 4.4 - t * 3.2);
    let c2_id = floor(c2_uv);
    let c2_f = fract(c2_uv);
    let c2_rnd = tunnel_hash21(c2_id + vec2<f32>(17.3, 9.1));
    let c2_gate = smoothstep(0.72, 0.98, c2_rnd);
    let c2_dx = (c2_f.x - 0.5) * 7.5;
    let c2_lane = exp(-(c2_dx * c2_dx));
    let c2_dash = smoothstep(0.08, 0.22, c2_f.y) * (1.0 - smoothstep(0.50, 0.84, c2_f.y));
    let circuit2 = c2_gate * c2_lane * c2_dash * smoothstep(0.05, 0.22, r);

    col = col + bright_azure * (circuit1 * 0.78) + crisp_white * (circuit2 * 1.05);

    // 4. Crisp curved structural rings inside the dark vanishing throat (visible depth, NO giant white sun).
    let throat_ring_band = smoothstep(0.02, 0.09, r) * (1.0 - smoothstep(0.14, 0.34, r));
    let ring_f = abs(fract(z * 1.15) - 0.5) * 2.0;
    let ring_line = exp(-ring_f * ring_f * 26.0) * (0.55 + 0.45 * sin(swirl * 6.0 + z));
    col = col + bright_azure * (ring_line * 0.82 * throat_ring_band);
    // Keep the very center throat dark-cobalt with a delicate glowing rim instead of a blown-out white blob.
    let throat_dark = 1.0 - 0.62 * exp(-r * r * 140.0);
    let throat_d = (r - 0.105) * 18.0;
    let throat_rim = exp(-(throat_d * throat_d)) * 0.55;
    col = col * throat_dark + mix(bright_azure, crisp_white, 0.55) * throat_rim;

    // 5. Crisp hollow-outlined rotated square hologram tiles flying past (`13_real_new_u_tunnel.png` & `13b`).
    for (var layer = 0; layer < 2; layer = layer + 1) {
        let lf = f32(layer);
        let grid_a = select(14.0, 26.0, layer == 1);
        let grid_z = select(0.95, 1.75, layer == 1);
        let spd = select(2.6, 4.4, layer == 1);
        let sq_uv = vec2<f32>(u_ang * grid_a + lf * 0.31, inv_depth * grid_z - t * spd);
        let sq_id = floor(sq_uv);
        let sq_f = fract(sq_uv) - vec2<f32>(0.5, 0.5);
        let sq_rnd = tunnel_hash21(sq_id + vec2<f32>(41.2 + lf * 23.0, 13.9));
        let sq_ang = sq_rnd * 6.2831853;
        let ca = cos(sq_ang);
        let sa = sin(sq_ang);
        let rp = vec2<f32>(sq_f.x * ca - sq_f.y * sa, sq_f.x * sa + sq_f.y * ca);
        let half_sz = mix(0.14, 0.27, fract(sq_rnd * 19.7));
        let box_d = max(abs(rp.x), abs(rp.y)) - half_sz;
        let sq_fill = (1.0 - smoothstep(-0.01, 0.015, box_d)) * step(0.87, sq_rnd);
        let box_s = box_d * 48.0;
        let sq_outline = exp(-(box_s * box_s)) * step(0.87, sq_rnd);
        let sq_vis = smoothstep(0.08, 0.40, r);
        col = mix(col, bright_azure * 0.72, clamp(sq_fill * 0.28 * sq_vis, 0.0, 0.35));
        col = col + crisp_white * (sq_outline * 0.65 * sq_vis);
    }

    // Subtle deep-cobalt vignette around outer corners to match BL2's rich ultramarine edges.
    let edge_frame = 1.0 - 0.16 * smoothstep(0.70, 1.32, r);
    return clamp(col * edge_frame, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Post-tonemap Fight-For-Your-Life (FFYL), bleed-out death-cam, Second Wind, New-U wormhole
// tunnel, and Player_ReRez holographic arrival post-process (UNVERIFIED host visual approximation;
// AI-assisted (Antigravity / Gemini 4 Neon)). Only invoked when down post-process is active (zero
// pixel cost while healthy).
fn apply_down_post_process(linear_rgb: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    // 1. Convert linear -> sRGB approx (matching apply_inventory_backdrop).
    var srgb = linear_to_srgb_approx(linear_rgb);

    // 2. Apply greyscale desaturation.
    let desat = clamp(pp.down_grade.y, 0.0, 1.0);
    if (desat > 1e-4) {
        let luma = dot(srgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        srgb = mix(srgb, vec3<f32>(luma), desat);
    }

    // 3. Apply world_gain brightness dimming.
    let gain = clamp(pp.down_grade.x, 0.0, 1.0);
    srgb = srgb * gain;

    // 4. Progressive radial tunnel-vision vignette: as tunnel_vignette increases 0 -> 1,
    // smoothly shrink the inner clear radius and darken outer edges toward pitch black
    // around the crosshair (UNVERIFIED).
    let dv = (uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.25, 1.0);
    let r2 = dot(dv, dv);
    let tunnel = clamp(pp.down_grade.z, 0.0, 1.0);
    if (tunnel > 1e-4) {
        let inner_r = mix(0.26, 0.02, tunnel);
        let outer_r = mix(0.78, 0.24, tunnel);
        let tunnel_mask = smoothstep(inner_r, outer_r, r2);
        // Scale smoothly from 0.0 as tunnel enters 0..0.25 so frame 1 of knock-down never pops.
        let dark_strength = smoothstep(0.0, 0.25, tunnel) * mix(0.35, 0.99, tunnel);
        srgb = srgb * (1.0 - dark_strength * tunnel_mask);
    }

    // 5. Outer rim tint (pulsing dark crimson during low FFYL or cyan during New-U reconstruction).
    let edge_str = clamp(pp.down_edge.w, 0.0, 1.0);
    if (edge_str > 1e-4) {
        let rim_factor = smoothstep(0.10, 0.58, r2);
        let edge_rgb = clamp(pp.down_edge.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        srgb = mix(srgb, edge_rgb, rim_factor * edge_str);
    }

    // 6. Full-screen flash / fade mix (death-cam black fade, Second Wind burst, New-U transition).
    let flash_a = clamp(pp.down_flash.w, 0.0, 1.0);
    if (flash_a > 1e-4) {
        let flash_rgb = clamp(pp.down_flash.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        srgb = mix(srgb, flash_rgb, flash_a);
    }

    // 7. Procedural cobalt-blue New-U hyperspace wormhole tunnel (replaces holding-cell scene at >= 0.99).
    let new_u_alpha = clamp(pp.down_tunnel.x, 0.0, 1.0);
    if (new_u_alpha > 1e-4) {
        let wormhole_srgb = render_new_u_tunnel(uv, pp.down_tunnel.y);
        srgb = select(mix(srgb, wormhole_srgb, new_u_alpha), wormhole_srgb, new_u_alpha >= 0.99);
    }

    // 8. Localized electric-blue Player_ReRez digistruct arrival aura & floating digital voxel
    //    squares around Maya at the Fast Travel station (leaves the surrounding rotunda crisp
    //    like `14_real_rerez_at_station.png` & `14b_real_rerez_late.png`; UNVERIFIED).
    let rerez_a = clamp(pp.down_tunnel.z, 0.0, 1.0);
    if (rerez_a > 1e-4) {
        let aspect = pp.size_near_ink.x / max(pp.size_near_ink.y, 1.0);
        // Maya materializes slightly right of the centered New-U kiosk (~0.56, 0.72).
        let aura_d = vec2<f32>((uv.x - 0.56) * aspect, (uv.y - 0.72) * 1.10);
        let aura_r2 = dot(aura_d, aura_d);
        let core_glow = exp(-aura_r2 * 16.0) * rerez_a;
        let blue_glow = vec3<f32>(0.24, 0.58, 1.0);
        srgb = clamp(srgb + blue_glow * (core_glow * 0.52), vec3<f32>(0.0), vec3<f32>(1.0));

        // Crisp floating outlined blue digistruct voxel squares clustering around Maya's feet/body.
        let vox_grid = vec2<f32>(uv.x * 54.0 * aspect, uv.y * 54.0 + pp.down_tunnel.y * 2.2);
        let vox_id = floor(vox_grid);
        let vox_f = fract(vox_grid) - vec2<f32>(0.5, 0.5);
        let vox_rnd = tunnel_hash21(vox_id + vec2<f32>(11.7, 31.3));
        let vox_box = max(abs(vox_f.x), abs(vox_f.y));
        let vox_env = exp(-aura_r2 * 11.0) * rerez_a;
        let vox_mask = step(0.84, vox_rnd) * (1.0 - smoothstep(0.14, 0.24, vox_box)) * vox_env;
        let vox_edge = step(0.84, vox_rnd)
            * smoothstep(0.10, 0.16, vox_box)
            * (1.0 - smoothstep(0.20, 0.26, vox_box))
            * vox_env;
        srgb = clamp(
            srgb + vec3<f32>(0.22, 0.58, 1.0) * (vox_mask * 0.68)
                + vec3<f32>(0.82, 0.92, 1.0) * (vox_edge * 0.85),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
    }

    // 9. Convert back sRGB -> linear approx (matching apply_inventory_backdrop).
    return srgb_to_linear_approx(clamp(srgb, vec3<f32>(0.0), vec3<f32>(1.0)));
}

// Guard HDR input against NaN and +Inf fireflies (which otherwise turn `c / (c + A)` into black
// NaN pixels on bright snow/ice/emissive highlights; bit-identical on finite non-negative RGB;
// UNVERIFIED host guard).
fn sanitize_resolve_hdr(c: vec3<f32>) -> vec3<f32> {
    let finite = (c == c);
    return select(vec3<f32>(0.0), min(max(c, vec3<f32>(0.0)), vec3<f32>(65504.0)), finite);
}

// Distance-based World Depth-of-Field far CoC blend weight in [0, 1] (UNVERIFIED host-fitted
// curve approximating UE3 `FOCUS_Distance` far blur against cooked `PostProcessVolume` parameters).
// - Strictly 0.0 when disabled, for `is_vm` foreground viewmodel pixels, for sky (`d_c <= 1e-6`),
//   and for in-focus/near pixels (`z <= focus_distance + focus_inner_radius`), keeping Maya's
//   first-person gun/hands, near silhouettes, and sky 100% sharp and artifact-free.
fn eval_world_dof_coc(d_c: f32, is_vm: bool) -> f32 {
    if (pp.world_dof_params_0.x <= 0.5
        || is_vm
        || !(d_c > 1e-6)
        || pp.world_dof_params_0.z <= 1e-3
        || pp.world_dof_params_0.w <= 1e-4)
    {
        return 0.0;
    }
    let max_far = clamp(pp.world_dof_params_1.x, 0.0, 1.0);
    if (max_far <= 1e-4) {
        return 0.0;
    }
    let z_dof = min(pp.size_near_ink.z / d_c, 1000000.0);
    let far_start = max(pp.world_dof_params_0.y, 0.0) + max(pp.world_dof_params_0.z, 0.0);
    if (z_dof <= far_start) {
        return 0.0;
    }
    let far_span = max(pp.world_dof_params_1.w, 1.0);
    let falloff_exp = clamp(pp.world_dof_params_0.w, 0.1, 16.0);
    let far_t = clamp((z_dof - far_start) / far_span, 0.0, 1.0);
    return select(
        0.0,
        clamp(pow(max(far_t, 1e-6), falloff_exp) * max_far, 0.0, 1.0),
        far_t > 0.0,
    );
}

// Single-tap reverse-Z sky/occlusion visibility for volumetric sun light shafts:
// sky pixels (`d <= 1e-6`) return 1.0; world geometry closer than `OcclusionDepthRange` occludes
// crepuscular rays cleanly with a smooth ramp across `0.75 * range .. range` (UNVERIFIED).
fn light_shaft_tap_visibility(
    sample_uv: vec2<f32>,
    scene_dim: vec2<f32>,
    max_c: vec2<i32>,
    occ_range: f32,
) -> f32 {
    let sc = clamp_coord(vec2<i32>(floor(sample_uv * scene_dim)), max_c);
    let d_s = load_depth(sc, max_c);
    if (!(d_s > 1e-6)) {
        return 1.0;
    }
    if (occ_range <= 1.0) {
        return 0.0;
    }
    let z_s = pp.size_near_ink.z / d_s;
    return smoothstep(occ_range * 0.75, occ_range, z_s);
}

// Depth-occluded radial screen-space crepuscular sun light shafts driven by cooked
// `Engine.LightShafts` / `LightShaftComponent` parameters (`OcclusionDepthRange`, `BloomScale`,
// `BloomTint`, `RadialBlurPercent`, `OcclusionMaskDarkness`) + projected sun UV & `view_dot_sun`.
// Radial sample count (10), march span (0.90), decay (0.92), radial falloff (2.1), angular ramp
// (0.55), darkening weight (0.55), and additive HDR gain (0.42) are host-fitted and UNVERIFIED
// against the running game.
fn apply_crepuscular_light_shafts(
    hdr: vec3<f32>,
    uv: vec2<f32>,
    frag_xy: vec2<f32>,
    scene_dim: vec2<f32>,
    max_c: vec2<i32>,
    ink_alpha: f32,
) -> vec3<f32> {
    let sun_uv = light_shafts.sun_uv_dot_enabled.xy;
    let view_dot = clamp(light_shafts.sun_uv_dot_enabled.z, 0.0, 1.0);
    let bloom_scale = max(light_shafts.tint_bloom_scale.w, 0.0);
    let radial_extent = clamp(light_shafts.depth_blur_dark_decay.y, 0.0, 1.0);
    if (view_dot <= 1e-4 || bloom_scale <= 1e-4 || radial_extent <= 1e-4) {
        return hdr;
    }

    let angle_fade = smoothstep(0.0, 0.55, view_dot);
    let edge_dist = max(max(-sun_uv.x, sun_uv.x - 1.0), max(-sun_uv.y, sun_uv.y - 1.0));
    let screen_fade = 1.0 - smoothstep(0.0, 0.65, edge_dist);
    let base_fade = angle_fade * screen_fade;
    if (base_fade <= 1e-4) {
        return hdr;
    }

    let aspect = scene_dim.x / max(scene_dim.y, 1.0);
    let delta_uv = sun_uv - uv;
    let radial_dist = length(vec2<f32>(delta_uv.x * aspect, delta_uv.y));
    let radial_env = exp(-radial_dist * 2.1) * (1.0 - smoothstep(0.65, 1.25, radial_dist));
    if (radial_env <= 1e-4) {
        return hdr;
    }

    let occ_range = max(light_shafts.depth_blur_dark_decay.x, 0.0);
    let occ_darkness = clamp(light_shafts.depth_blur_dark_decay.z, 0.0, 1.0);
    let decay = clamp(light_shafts.depth_blur_dark_decay.w, 0.5, 0.99);
    let march_span = radial_extent * 0.90;
    let step_uv = (delta_uv * march_span) / 10.0;
    // Deterministic golden-ratio + interleaved gradient noise jitter to eliminate radial stepping
    // bands across 10 full-resolution depth taps (UNVERIFIED).
    let ign = fract(52.9829189 * fract(dot(frag_xy, vec2<f32>(0.06711056, 0.00583715))));
    let jitter = fract(ign + 0.61803399);
    var sample_uv = uv + step_uv * jitter;
    var illum_decay = 1.0;
    var shaft_accum = 0.0;
    var weight_sum = 0.0;

    for (var i = 0; i < 10; i = i + 1) {
        if (
            sample_uv.x >= 0.0
            && sample_uv.x <= 1.0
            && sample_uv.y >= 0.0
            && sample_uv.y <= 1.0
        ) {
            let vis = light_shaft_tap_visibility(sample_uv, scene_dim, max_c, occ_range);
            shaft_accum = shaft_accum + vis * illum_decay;
        }
        weight_sum = weight_sum + illum_decay;
        illum_decay = illum_decay * decay;
        sample_uv = sample_uv + step_uv;
    }

    let avg_vis = clamp(shaft_accum / max(weight_sum, 1e-4), 0.0, 1.0);
    let center_vis = light_shaft_tap_visibility(uv, scene_dim, max_c, occ_range);
    let envelope = radial_env * base_fade;
    // Broaden occlusion-mask reach across off-axis foreground silhouettes (e.g. `SouthernShelf_P`
    // `ref_04` `OcclusionMaskDarkness = 1.0` cliff darkening) while keeping additive bloom rays
    // tightly focused around the unoccluded sky/sun disc and never washing out foreground comic
    // ink outlines (UNVERIFIED host calibration).
    let occ_env = exp(-radial_dist * 0.95) * (1.0 - smoothstep(1.05, 1.95, radial_dist)) * base_fade;
    let occ_mul = 1.0 - clamp(occ_darkness * (1.0 - avg_vis) * occ_env * 0.55, 0.0, 0.65);
    let bloom_tint = max(light_shafts.tint_bloom_scale.rgb, vec3<f32>(0.0));
    let scatter_vis = mix(avg_vis * 0.08, avg_vis, center_vis);
    let ink_protect = 1.0 - clamp(ink_alpha, 0.0, 1.0);
    let scatter = bloom_tint * (scatter_vis * envelope * bloom_scale * 0.42) * ink_protect;
    return max(hdr * occ_mul + scatter, vec3<f32>(0.0));
}
"#;

const RESOLVE_SHADER_ENTRY: &str = r#"
@fragment
fn fs_resolve(in: VsOut) -> @location(0) vec4<f32> {
    let scene_dim = vec2<f32>(max(pp.size_near_ink.x, 1.0), max(pp.size_near_ink.y, 1.0));
    let max_c = vec2<i32>(max(i32(scene_dim.x) - 1, 0), max(i32(scene_dim.y) - 1, 0));
    let c = clamp_coord(vec2<i32>(floor(in.uv * scene_dim)), max_c);
    // Bilinearly sample offscreen HDR scene colour so render_scale < 1.0 upscales cleanly to native
    // target resolution while hitting exact texel centres at render_scale == 1.0.
    let center = textureSampleLevel(scene_color, linear_sampler, in.uv, 0.0);
    let d_c = load_depth(c, max_c);
    // Sample optional foreground viewmodel depth buffer (`1x1` zero fallback when absent; reverse-Z:
    // `d_vm > 1e-6` identifies Maya's first-person arms & held weapon).
    let vm_dim = vec2<i32>(textureDimensions(vm_depth_tex));
    let vm_max_c = max(vm_dim - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let vm_c = clamp_coord(vec2<i32>(floor(in.uv * vec2<f32>(vm_dim))), vm_max_c);
    let d_vm = textureLoad(vm_depth_tex, vm_c, 0);
    let is_vm = d_vm > 1e-6;

    var rgb = sanitize_resolve_hdr(center.rgb);
    let inv_blur = select(
        0.0,
        clamp(pp.backdrop_grade.w, 0.0, 1.0),
        pp.backdrop_flags.x > 0.5 && pp.backdrop_grade.w > 1e-4,
    );
    let down_blur = select(
        0.0,
        clamp(pp.down_grade.w, 0.0, 1.0),
        pp.down_grade.w > 1e-4,
    );
    let ui_dof_blur = max(inv_blur, down_blur);
    let world_dof_blur = eval_world_dof_coc(d_c, is_vm);
    let dof_blur = max(ui_dof_blur, world_dof_blur);
    if (dof_blur > 1e-4) {
        let dof_rgb = sanitize_resolve_hdr(textureSampleLevel(dof_tex, linear_sampler, in.uv, 0.0).rgb);
        rgb = mix(rgb, dof_rgb, dof_blur);
    }
    var ink_alpha = 0.0;
    var z_world: f32 = 64000.0;
    var has_z_world = false;
    let ink_pre_fog = pp.fog_ink_dissolve.w > 0.5;
    if (is_vm) {
        // Foreground viewmodel pixel: skip world-depth Willow ink and run BL2's two-sided
        // FForegroundEdgeDetectionPostProcessBlendPixelShader on `vm_depth_tex`.
        ink_alpha = compute_bl2_foreground_ink_alpha(vm_c, vm_max_c, d_vm, 1.0, pp.size_near_ink.w);
    } else if (!ink_pre_fog) {
        if (pp.fog_ink_secondary.w > 0.5) {
            ink_alpha = compute_bl2_ink_alpha_4tap_tuned(
                c,
                max_c,
                d_c,
                pp.size_near_ink.z,
                pp.size_near_ink.w,
                pp.live_ink.x,
                pp.live_ink.y,
                pp.live_ink.z,
                pp.live_ink.w,
            );
        } else {
            ink_alpha = compute_bl2_ink_alpha_tuned(
                c,
                max_c,
                d_c,
                pp.size_near_ink.z,
                pp.size_near_ink.w,
                pp.live_ink.x,
                pp.live_ink.y,
                pp.live_ink.z,
                pp.live_ink.w,
            );
        }
        // Optional dual-fog + far-horizon comic ink dissolve (active only when ink was NOT
        // already applied pre-fog before HeightFog; gated on `ink_alpha > 1e-4`; UNVERIFIED).
        let fog_1_d = max(pp.grade_params.w, 0.0);
        let fog_2_d = max(pp.fog_ink_secondary.x, 0.0);
        let fog_2_start = max(pp.fog_ink_secondary.y, 500.0);
        let fog_2_max_op = clamp(pp.fog_ink_secondary.z, 0.0, 1.0);
        let lin_start = max(pp.fog_ink_dissolve.x, 0.0);
        let lin_end = max(pp.fog_ink_dissolve.y, 0.0);
        let lin_weight = clamp(pp.fog_ink_dissolve.z, 0.0, 1.0);
        let has_lin = lin_end > lin_start && lin_end > 1e-3 && lin_weight > 1e-4;
        let has_fog_ink = fog_1_d > 1e-6 || (fog_2_d > 1e-6 && fog_2_max_op > 1e-6) || has_lin;
        if (ink_alpha > 1e-4 && d_c > 1e-6 && has_fog_ink) {
            let z_ink = min(pp.size_near_ink.z / d_c, 64000.0);
            z_world = z_ink;
            has_z_world = true;
            var fog_t1 = 0.0;
            if (fog_1_d > 1e-6) {
                let z_fog_1 = max(z_ink - 550.0, 0.0);
                let tau_1 = min(fog_1_d * z_fog_1 * 0.95, 20.0);
                fog_t1 = 1.0 - exp(-tau_1);
            }
            var fog_t2 = 0.0;
            if (fog_2_d > 1e-6 && fog_2_max_op > 1e-6) {
                let z_fog_2 = max(z_ink - fog_2_start, 0.0);
                let tau_2 = min(fog_2_d * z_fog_2 * 0.95, 20.0);
                fog_t2 = min(1.0 - exp(-tau_2), fog_2_max_op);
            }
            var combined_fog_t = 1.0 - (1.0 - fog_t1) * (1.0 - fog_t2);
            if (has_lin) {
                let lin_t = clamp((z_ink - lin_start) / max(lin_end - lin_start, 1.0), 0.0, 1.0) * lin_weight;
                combined_fog_t = 1.0 - (1.0 - combined_fog_t) * (1.0 - lin_t);
            }
            let one_minus_fog = clamp(1.0 - combined_fog_t, 0.0, 1.0);
            let fog_ink_atten = select(
                pow(max(one_minus_fog, 1e-6), 2.2),
                0.0,
                one_minus_fog <= 1e-4,
            );
            ink_alpha = ink_alpha * fog_ink_atten;
        }
    }
    if (dof_blur > 1e-4) {
        ink_alpha = ink_alpha * (1.0 - dof_blur * 0.85);
    }

    let down_active = (1.0 - pp.down_grade.x) > 1e-4
        || pp.down_grade.y > 1e-4
        || pp.down_grade.z > 1e-4
        || pp.down_edge.w > 1e-4
        || pp.down_flash.w > 1e-4
        || pp.down_tunnel.x > 1e-4
        || pp.down_tunnel.z > 1e-4;

    if (pp.flags.x > 0.5) {
        let is_sky = !is_vm && !(d_c > 1e-6);
        var scene_hdr = max(rgb, vec3<f32>(0.0));
        if (is_vm) {
            // Foreground viewmodel skips world SSAO and world is_sky exposure cleanly.
            scene_hdr = scene_hdr * pp.bloom_tint_exp.w;
        } else if (!is_sky) {
            var ao = 1.0;
            if (pp.flags.z > 1e-4) {
                if (!has_z_world) {
                    z_world = min(pp.size_near_ink.z / d_c, 64000.0);
                }
                let z_c = min(z_world, 12000.0);
                if (z_c < 4400.0) {
                    let ao_raw = sample_ssao_bilateral(in.uv, z_c);
                    let hdr_luma = dot(scene_hdr, vec3<f32>(0.2126, 0.7152, 0.0722));
                    // Taper host SSAO smoothly to 0.0 only in pitch-dark interior recesses
                    // (`<= 0.005` linear) so outdoor shadowed rock/snow crevices (`0.015..0.070`)
                    // receive full `AO_High` contact darkening (UNVERIFIED host calibration).
                    let ao_luma_scale = smoothstep(0.005, 0.025, hdr_luma);
                    ao = 1.0 - (1.0 - ao_raw) * ao_luma_scale;
                }
            }
            scene_hdr = scene_hdr * ao * pp.bloom_tint_exp.w;
        } else {
            scene_hdr = scene_hdr * pp.grade_params.z;
        }
        // Multiplicative linear-HDR WillowOutline ink BEFORE Bloom -> Vignette -> Tonemap -> LUT
        // (skipped for world pixels when `ink_applied_pre_fog` is set; hits exact #000000 on crisp
        // edges without blooming).
        if (ink_alpha > 1e-4) {
            scene_hdr = apply_bl2_ink(scene_hdr, ink_alpha);
        }

        // Stage 1: Exact BL2 FUberPostProcessBlend luminance-attenuated bloom composite
        // (`exp2(-3 * luma) * Bloom_ScreenBlendThreshold`, net composite gain 1.0 * Bloom_Scale).
        var hdr = scene_hdr;
        if (pp.flags.w > 1e-4) {
            let scene_luma = dot(scene_hdr, vec3<f32>(0.3, 0.59, 0.11));
            let bloom_atten = clamp(exp2(-3.0 * scene_luma) * pp.live_grade.w, 0.0, 1.0);
            let bloom_rgb = sanitize_resolve_hdr(
                textureSampleLevel(bloom_tex, linear_sampler, in.uv, 0.0).rgb,
            )
                * pp.bloom_tint_exp.rgb
                * pp.flags.w
                * bloom_atten;
            hdr = scene_hdr + bloom_rgb;
        }

        // Stage 1.5: Depth-occluded radial screen-space crepuscular sun light shafts
        // (UNVERIFIED host-fitted radial kernel; exact 0.0 delta when disabled, iGPU-gated,
        // bloom_scale <= 0, or facing away from the sun).
        if (light_shafts.sun_uv_dot_enabled.w > 0.5 && light_shafts.sun_uv_dot_enabled.z > 1e-4 && !is_vm) {
            hdr = apply_crepuscular_light_shafts(
                hdr,
                in.uv,
                in.pos.xy,
                scene_dim,
                max_c,
                ink_alpha,
            );
        }

        // Stage 2: Exact BL2 pre-tonemap linear-HDR `Vignette_Gray` quadratic darkening
        // (AFTER Bloom and BEFORE Tonemapper; gated OFF during menu_backdrop or FFYL/down states).
        if (pp.down_tunnel.w > 0.5 && !down_active && !(pp.backdrop_flags.x > 0.5)) {
            hdr = apply_bl2_hdr_vignette(hdr, in.uv);
        }

        // Stage 3: Exact BL2 dynamic `Tonemapper_Customizable` -> gamma-encoded [0, 1].
        var c0 = tonemap_customizable(hdr);
        var c4: vec3<f32>;
        if (pp.flags.y > 1.5) {
            // Stage 4 (live GPU-baked `FLUTBlenderPixelShader<1>` from GlobalShaderCache):
            // the 256x16 LUT already encodes Shadows/HighLights/MidTones/Desaturation/Colorize.
            c4 = apply_filmic_contrast_s_curve(sample_lut_256x16_gamma(c0));
        } else {
            if (pp.flags.y > 0.5) {
                c0 = sample_lut_256x16_gamma(c0);
            }
            // Stage 4: Exact BL2 `FLUTBlender` grading (always applied after optional 256x16 LUT);
            // `apply_filmic_contrast_s_curve` is a bit-for-bit identity unless `--live-tune` overrides
            // contrast or saturation.
            c4 = apply_filmic_contrast_s_curve(apply_flut_blender_grade(c0));
        }

        // Convert gamma-encoded C_4 to linear ONLY for sRGB swapchains (Rgba8UnormSrgb / Bgra8UnormSrgb)
        // so display output equals C_4 directly with zero double-gamma.
        if (down_active || pp.backdrop_flags.x > 0.5) {
            rgb = srgb_to_linear_exact(c4);
            if (down_active) {
                rgb = apply_down_post_process(rgb, in.uv);
            }
            if (pp.backdrop_flags.x > 0.5) {
                rgb = apply_inventory_backdrop(rgb, in.uv, in.pos.xy);
            }
            if (!OUTPUT_IS_SRGB) {
                rgb = linear_to_srgb_exact(rgb);
            }
        } else if (OUTPUT_IS_SRGB) {
            rgb = srgb_to_linear_exact(c4);
        } else {
            rgb = c4;
        }
    } else {
        if (ink_alpha > 1e-4) {
            rgb = apply_bl2_ink(rgb, ink_alpha);
        }
        if (down_active) {
            rgb = apply_down_post_process(rgb, in.uv);
        }
        if (pp.backdrop_flags.x > 0.5) {
            rgb = apply_inventory_backdrop(rgb, in.uv, in.pos.xy);
        }
    }
    return vec4<f32>(rgb, center.a);
}
"#;

/// Composes the unified HDR resolve WGSL shader (`OUTPUT_IS_SRGB` controls whether gamma-encoded
/// `FLUTBlender` output `C_4` is converted back to linear for `Rgba8UnormSrgb` swapchains or written
/// directly for linear `Rgba8Unorm` targets with zero double-gamma).
fn resolve_shader_wgsl_for_format(output_is_srgb: bool) -> String {
    let flag = if output_is_srgb { "true" } else { "false" };
    format!(
        "const OUTPUT_IS_SRGB: bool = {flag};\n{RESOLVE_SHADER_PREFIX}\n{BL2_INK_HELPERS_WGSL}\n{BL2_FOREGROUND_INK_HELPERS_WGSL}\n{RESOLVE_SHADER_ENTRY}"
    )
}

/// Returns the WGSL source strings for all shaders owned by `postprocess.rs`
/// (`BLOOM_SHADER`, `SSAO_SHADER`, and both sRGB and linear variants of `RESOLVE_SHADER`)
/// so callers and integration tests can validate every shader module via `wgpu` / Naga.
pub fn postprocess_wgsl_sources() -> [(&'static str, String); 4] {
    [
        ("postprocess_bloom", BLOOM_SHADER.to_string()),
        ("postprocess_ssao", SSAO_SHADER.to_string()),
        ("postprocess_resolve_srgb", resolve_shader_wgsl_for_format(true)),
        ("postprocess_resolve_unorm", resolve_shader_wgsl_for_format(false)),
    ]
}

/// Composes the unified HDR resolve WGSL shader for an sRGB swapchain (`Rgba8UnormSrgb`).
#[cfg(test)]
fn resolve_shader_wgsl() -> String {
    resolve_shader_wgsl_for_format(true)
}

/// Post-tonemap world backdrop dimming, desaturation, radial vignette, and curved translucent cyan
/// ECHO glass sheet parameters for the Inventory, Compare, and Inspect screens (**UNVERIFIED** host
/// visual approximation ported from `tools/hud_overlay/glass_sheet.js` and
/// `docs/verification/INVENTORY_MOVIE_PROTOTYPE.md`).
///
/// [`Default`] is completely disabled (`enabled = false`), taking a single skipped uniform branch in
/// `fs_resolve` with zero pixel cost while the inventory is closed.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryBackdropParams {
    /// Master toggle (`false` = zero-cost passthrough while inventory is closed).
    pub enabled: bool,
    /// Composite the curved cyan ECHO glass sheet, 6 px scanlines, and glowing bezel strokes
    /// (active in Inventory / Compare; suppressed when [`Self::inspect_mode`] is `true`).
    pub glass_enabled: bool,
    /// Deep dark radial vignette studio backdrop for BL2 Inspect mode (suppresses the glass sheet).
    pub inspect_mode: bool,
    /// Post-tonemap world brightness gain in `0.0..=1.0`.
    pub world_gain: f32,
    /// Post-tonemap world desaturation amount in `0.0..=1.0`.
    pub desaturation: f32,
    /// Radial vignette darkness strength in `0.0..=1.0`.
    pub vignette_strength: f32,
    /// Curved glass sheet, scanline, and bezel glow opacity scale in `0.0..=1.5`.
    pub glass_opacity: f32,
    /// Quarter-resolution world DOF blur blend strength in `0.0..=1.0` (`0.0` skips all DOF passes).
    pub blur_strength: f32,
}

impl Default for InventoryBackdropParams {
    fn default() -> Self {
        Self::disabled()
    }
}

impl InventoryBackdropParams {
    /// Completely disabled backdrop (closed inventory; zero shader cost and zero DOF passes).
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            glass_enabled: false,
            inspect_mode: false,
            world_gain: 1.0,
            desaturation: 0.0,
            vignette_strength: 0.0,
            glass_opacity: 0.0,
            blur_strength: 0.0,
        }
    }

    /// Standard Borderlands 2 Inventory backdrop: quarter-res world DOF blur + subtle world dim +
    /// mild desaturation + soft radial vignette + curved translucent cyan ECHO glass sheet with
    /// subtle 6 px scanlines and soft holographic bezels.
    pub const fn inventory() -> Self {
        Self {
            enabled: true,
            glass_enabled: true,
            inspect_mode: false,
            world_gain: DEFAULT_INVENTORY_WORLD_GAIN,
            desaturation: DEFAULT_INVENTORY_DESATURATION,
            vignette_strength: DEFAULT_INVENTORY_VIGNETTE,
            glass_opacity: 1.0,
            blur_strength: DEFAULT_INVENTORY_BLUR,
        }
    }

    /// Side-by-side Compare mode backdrop (same curved ECHO glass sheet & DOF blur over the dimmed world).
    pub const fn compare() -> Self {
        Self::inventory()
    }

    /// BL2 Inspect mode backdrop: hides the curved glass sheet and applies a deeper dark radial
    /// vignette with medium world DOF blur so the inspected 3D weapon pops cleanly.
    pub const fn inspect() -> Self {
        Self {
            enabled: true,
            glass_enabled: false,
            inspect_mode: true,
            world_gain: DEFAULT_INSPECT_WORLD_GAIN,
            desaturation: DEFAULT_INSPECT_DESATURATION,
            vignette_strength: DEFAULT_INSPECT_VIGNETTE,
            glass_opacity: 0.0,
            blur_strength: DEFAULT_INSPECT_BLUR,
        }
    }

    /// Smoothly interpolates from [`Self::disabled`] (`t = 0.0`) to `self` (`t = 1.0`) for
    /// open/close inventory transitions with zero visual pop (`t` clamped to `0.0..=1.0`).
    ///
    /// - At `t <= 0.001` (or non-finite / disabled `self`): returns [`Self::disabled`] so closed
    ///   inventory executes zero DOF passes and skips the backdrop branch.
    /// - At `t >= 0.999`: returns `self`.
    pub fn with_transition(self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !self.enabled || t <= 0.001 {
            return Self::disabled();
        }
        if t >= 0.999 {
            return self;
        }
        let target = self.sanitized();
        Self {
            enabled: true,
            glass_enabled: target.glass_enabled,
            inspect_mode: target.inspect_mode,
            world_gain: 1.0 + (target.world_gain - 1.0) * t,
            desaturation: target.desaturation * t,
            vignette_strength: target.vignette_strength * t,
            glass_opacity: if target.glass_enabled {
                target.glass_opacity * t
            } else {
                0.0
            },
            blur_strength: target.blur_strength * t,
        }
    }

    /// Returns a clamped, finite copy safe for GPU uniform packing.
    pub fn sanitized(self) -> Self {
        let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
        if !self.enabled {
            return Self::disabled();
        }
        let glass_enabled = self.glass_enabled && !self.inspect_mode;
        let default_gain = if self.inspect_mode {
            DEFAULT_INSPECT_WORLD_GAIN
        } else {
            DEFAULT_INVENTORY_WORLD_GAIN
        };
        let default_desat = if self.inspect_mode {
            DEFAULT_INSPECT_DESATURATION
        } else {
            DEFAULT_INVENTORY_DESATURATION
        };
        let default_vig = if self.inspect_mode {
            DEFAULT_INSPECT_VIGNETTE
        } else {
            DEFAULT_INVENTORY_VIGNETTE
        };
        let default_blur = if self.inspect_mode {
            DEFAULT_INSPECT_BLUR
        } else {
            DEFAULT_INVENTORY_BLUR
        };
        Self {
            enabled: true,
            glass_enabled,
            inspect_mode: self.inspect_mode,
            world_gain: finite(self.world_gain, default_gain).clamp(0.0, 1.0),
            desaturation: finite(self.desaturation, default_desat).clamp(0.0, 1.0),
            vignette_strength: finite(self.vignette_strength, default_vig).clamp(0.0, 1.0),
            glass_opacity: if glass_enabled {
                finite(self.glass_opacity, 1.0).clamp(0.0, 1.5)
            } else {
                0.0
            },
            blur_strength: finite(self.blur_strength, default_blur).clamp(0.0, 1.0),
        }
    }
}

/// Post-tonemap Fight-For-Your-Life (FFYL), bleed-out death-cam, Second Wind, and New-U
/// reconstruction GPU post-process parameters (**UNVERIFIED** host visual approximation;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// [`Default`] is completely neutral / inactive (`world_gain = 1.0`, all strengths/alphas `0.0`),
/// taking a single skipped uniform branch in `fs_resolve` with zero pixel cost and zero DOF
/// passes while the player is healthy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DownPostProcessParams {
    /// Greyscale desaturation amount in `0.0..=1.0` (`0.0` = unchanged, `1.0` = full greyscale).
    pub desaturation: f32,
    /// Post-tonemap world brightness gain in `0.0..=1.0` (`1.0` = unchanged, `0.0` = pitch black).
    pub world_gain: f32,
    /// Progressive radial tunnel-vision vignette strength in `0.0..=1.0` (`0.0` = off, `1.0` = tight dark tunnel).
    pub tunnel_vignette: f32,
    /// Quarter-resolution world DOF blur blend strength in `0.0..=1.0` (`0.0` skips DOF passes when inventory blur is also off).
    pub blur_strength: f32,
    /// Outer-rim pulse tint colour in sRGB `0.0..=1.0` (e.g. crimson in low FFYL, cyan in New-U).
    pub edge_tint_rgb: [f32; 3],
    /// Outer-rim pulse tint strength in `0.0..=1.0`.
    pub edge_tint_strength: f32,
    /// Full-screen flash / fade overlay colour in sRGB `0.0..=1.0`.
    pub flash_rgb: [f32; 3],
    /// Full-screen flash / fade overlay alpha in `0.0..=1.0`.
    pub flash_alpha: f32,
    /// Full-screen procedural cobalt-blue New-U hyperspace wormhole tunnel alpha in `0.0..=1.0`
    /// (`0.0` outside the holding-cell tunnel; `>= 0.99` replaces the hidden holding-cell scene;
    /// **UNVERIFIED**).
    pub new_u_tunnel_alpha: f32,
    /// Monotonic time in seconds driving the New-U wormhole vortex spin, radial streaming data
    /// streaks, concentric warp rings, and floating blue digital squares (**UNVERIFIED**).
    pub new_u_tunnel_time: f32,
    /// Bright cyan holographic arrival bloom alpha in `0.0..=1.0` as Maya materializes during
    /// 3rd-person `Player_ReRez` at the Fast Travel station (**UNVERIFIED**).
    pub rerez_flash_alpha: f32,
}

impl Default for DownPostProcessParams {
    fn default() -> Self {
        Self {
            desaturation: 0.0,
            world_gain: 1.0,
            tunnel_vignette: 0.0,
            blur_strength: 0.0,
            edge_tint_rgb: [0.0, 0.0, 0.0],
            edge_tint_strength: 0.0,
            flash_rgb: [0.0, 0.0, 0.0],
            flash_alpha: 0.0,
            new_u_tunnel_alpha: 0.0,
            new_u_tunnel_time: 0.0,
            rerez_flash_alpha: 0.0,
        }
    }
}

impl DownPostProcessParams {
    /// Returns a clamped, finite copy safe for GPU uniform packing (replaces non-finite inputs
    /// with their neutral default, clamps every channel/strength to `0.0..=1.0`, and bounds
    /// `new_u_tunnel_time` to `0.0..=1_000_000.0`).
    pub fn sanitized(self) -> Self {
        let clamp01 = |v: f32, fb: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { fb };
        let tunnel_time = if self.new_u_tunnel_time.is_finite() && self.new_u_tunnel_time >= 0.0 {
            self.new_u_tunnel_time.min(1_000_000.0)
        } else {
            0.0
        };
        Self {
            desaturation: clamp01(self.desaturation, 0.0),
            world_gain: clamp01(self.world_gain, 1.0),
            tunnel_vignette: clamp01(self.tunnel_vignette, 0.0),
            blur_strength: clamp01(self.blur_strength, 0.0),
            edge_tint_rgb: [
                clamp01(self.edge_tint_rgb[0], 0.0),
                clamp01(self.edge_tint_rgb[1], 0.0),
                clamp01(self.edge_tint_rgb[2], 0.0),
            ],
            edge_tint_strength: clamp01(self.edge_tint_strength, 0.0),
            flash_rgb: [
                clamp01(self.flash_rgb[0], 0.0),
                clamp01(self.flash_rgb[1], 0.0),
                clamp01(self.flash_rgb[2], 0.0),
            ],
            flash_alpha: clamp01(self.flash_alpha, 0.0),
            new_u_tunnel_alpha: clamp01(self.new_u_tunnel_alpha, 0.0),
            new_u_tunnel_time: tunnel_time,
            rerez_flash_alpha: clamp01(self.rerez_flash_alpha, 0.0),
        }
    }

    /// Returns `true` when any down post-process effect (grading, vignette, blur, rim tint,
    /// full-screen flash, New-U wormhole tunnel, or `Player_ReRez` bloom) is active above the
    /// shader cutoff (`1e-4`).
    pub fn is_active(&self) -> bool {
        let s = self.sanitized();
        (1.0 - s.world_gain) > 1e-4
            || s.desaturation > 1e-4
            || s.tunnel_vignette > 1e-4
            || s.blur_strength > 1e-4
            || s.edge_tint_strength > 1e-4
            || s.flash_alpha > 1e-4
            || s.new_u_tunnel_alpha > 1e-4
            || s.rerez_flash_alpha > 1e-4
    }
}

/// Real-time `--live-tune` overrides for [`PostProcessPass`] (**UNVERIFIED** host live calibration).
/// Any `None` field falls back to the active [`PostProcessConfig`] / level [`PostProcessSettings`]
/// value; setting [`PostProcessLiveOverrides::default()`] cleanly restores the baseline render.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PostProcessLiveOverrides {
    /// Multiplier applied to effective HDR world, sky, and bloom exposure (`1.0` = unchanged,
    /// clamped to `0.1..=4.0`).
    pub exposure_scale: Option<f32>,
    /// Override composite bloom intensity (`0.0` disables bloom passes, clamped to `0.0..=2.0`).
    pub bloom_intensity: Option<f32>,
    /// Override bright-pass bloom luminance threshold (clamped to `0.1..=8.0`).
    pub bloom_threshold: Option<f32>,
    /// Override reverse-Z SSAO strength (`0.0..=1.0`).
    pub ssao_strength: Option<f32>,
    /// Multiplier applied to the filmic contrast S-curve strength (`1.0` = default, `0.0` = flat,
    /// clamped to `0.0..=2.0`).
    pub contrast: Option<f32>,
    /// Post-grade saturation multiplier (`1.0` = unchanged, `0.0` = greyscale, clamped to `0.0..=2.5`).
    pub saturation: Option<f32>,
    /// Optional live overrides for Borderlands 2 screen-space comic ink outlines.
    pub ink_overrides: Option<InkLiveOverrides>,
}

impl PostProcessLiveOverrides {
    /// Returns `true` when all override fields are `None` (no live overrides active).
    pub const fn is_empty(&self) -> bool {
        self.exposure_scale.is_none()
            && self.bloom_intensity.is_none()
            && self.bloom_threshold.is_none()
            && self.ssao_strength.is_none()
            && self.contrast.is_none()
            && self.saturation.is_none()
            && self.ink_overrides.is_none()
    }

    /// Returns a copy with all present values clamped to safe finite GPU bounds (dropping
    /// non-finite values to `None`).
    pub fn sanitized(self) -> Self {
        let finite_clamp = |opt: Option<f32>, lo: f32, hi: f32| {
            opt.and_then(|v| v.is_finite().then(|| v.clamp(lo, hi)))
        };
        let ink_overrides = self
            .ink_overrides
            .map(InkLiveOverrides::sanitized)
            .filter(|o| !o.is_empty());
        Self {
            exposure_scale: finite_clamp(self.exposure_scale, 0.1, 4.0),
            bloom_intensity: finite_clamp(self.bloom_intensity, 0.0, 2.0),
            bloom_threshold: finite_clamp(self.bloom_threshold, 0.1, 8.0),
            ssao_strength: finite_clamp(self.ssao_strength, 0.0, 1.0),
            contrast: finite_clamp(self.contrast, 0.0, 2.0),
            saturation: finite_clamp(self.saturation, 0.0, 2.5),
            ink_overrides,
        }
    }

    /// Resolved exposure multiplier (`1.0` when unset).
    pub fn resolved_exposure_scale(&self) -> f32 {
        self.sanitized().exposure_scale.unwrap_or(1.0)
    }

    /// Resolved filmic contrast S-curve multiplier (`0.0` when unset so the exact BL2 path applies
    /// zero invented contrast S-curve; explicit `--live-tune` overrides still apply cleanly).
    pub fn resolved_contrast(&self) -> f32 {
        self.sanitized().contrast.unwrap_or(0.0)
    }

    /// Resolved post-grade saturation multiplier (`1.0` when unset).
    pub fn resolved_saturation(&self) -> f32 {
        self.sanitized().saturation.unwrap_or(1.0)
    }
}

/// GPU uniform layout for the final HDR resolve pass (`22 x vec4<f32>` = 352 bytes), matching
/// `struct ResolveParams` in WGSL (AI-assisted (Antigravity / Gemini 4 Neon)).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolveParams {
    pub size_near_ink: [f32; 4],
    pub flags: [f32; 4],
    pub bloom_tint_exp: [f32; 4],
    pub grade_params: [f32; 4],
    pub shadows: [f32; 4],
    pub mid_tones: [f32; 4],
    pub high_lights: [f32; 4],
    pub ink_proj_weights: [f32; 4],
    pub backdrop_flags: [f32; 4],
    pub backdrop_grade: [f32; 4],
    /// `[world_gain, desaturation, tunnel_vignette, blur_strength]` (FFYL / bleed-out / New-U).
    pub down_grade: [f32; 4],
    /// `[edge_r, edge_g, edge_b, edge_strength]` (outer rim pulse tint).
    pub down_edge: [f32; 4],
    /// `[flash_r, flash_g, flash_b, flash_alpha]` (full-screen fade / flash).
    pub down_flash: [f32; 4],
    /// `[new_u_tunnel_alpha, new_u_tunnel_time, rerez_flash_alpha, vignette_enabled]`.
    pub down_tunnel: [f32; 4],
    /// `[secondary_fog_ink_density, secondary_fog_ink_start, secondary_fog_ink_max_opacity, fast_ink_4tap]`.
    pub fog_ink_secondary: [f32; 4],
    /// `[linear_fog_ink_start, linear_fog_ink_end, linear_fog_ink_weight, ink_applied_pre_fog]`.
    pub fog_ink_dissolve: [f32; 4],
    /// `[contrast_scale, saturation_scale, tonemapper_toe_factor, bloom_screen_blend_threshold]`.
    pub live_grade: [f32; 4],
    /// `[ink_depth_threshold_scale, ink_normal_threshold_scale, ink_far_fade_start_uu, ink_far_fade_end_uu]`.
    pub live_ink: [f32; 4],
    /// `[A, B, Z, S]` for exact dynamic BL2 `Tonemapper_Customizable`.
    pub tonemap_abz_s: [f32; 4],
    /// `[vignette_r, vignette_g, vignette_b, vignette_brightness]` for exact pre-tonemap `Vignette_Gray`.
    pub vignette_params: [f32; 4],
    /// `[world_dof_enabled, focus_distance_uu, focus_inner_radius_uu, falloff_exponent]`
    /// (**UNVERIFIED** host-fitted world DOF CoC parameters).
    pub world_dof_params_0: [f32; 4],
    /// `[max_far_blur_amount, max_near_blur_amount, blur_kernel_size, far_transition_span_uu]`
    /// (**UNVERIFIED** host-fitted world DOF CoC parameters).
    pub world_dof_params_1: [f32; 4],
}

/// GPU uniform layout for depth-occluded radial screen-space crepuscular sun light shafts
/// (`3 x vec4<f32>` = 48 bytes), bound at `@group(0) @binding(10)` so [`ResolveParams`] remains
/// strictly `352` bytes (**UNVERIFIED** host-fitted radial kernel).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightShaftParams {
    /// `[sun_uv_x, sun_uv_y, view_dot_sun, enabled_flag]`.
    pub sun_uv_dot_enabled: [f32; 4],
    /// `[bloom_tint_r, bloom_tint_g, bloom_tint_b, bloom_scale]`.
    pub tint_bloom_scale: [f32; 4],
    /// `[occlusion_depth_range_uu, radial_blur_extent, occlusion_mask_darkness, decay]`.
    pub depth_blur_dark_decay: [f32; 4],
}

impl Default for LightShaftParams {
    fn default() -> Self {
        Self {
            sun_uv_dot_enabled: [0.5, 0.5, 0.0, 0.0],
            tint_bloom_scale: [0.0, 0.0, 0.0, 0.0],
            depth_blur_dark_decay: [0.0, 0.0, 0.0, LIGHT_SHAFT_DEFAULT_DECAY],
        }
    }
}

impl LightShaftParams {
    /// Serializes this `#[repr(C)]` uniform block into little-endian GPU buffer bytes (`48` bytes).
    pub fn to_le_bytes(&self) -> [u8; LIGHT_SHAFT_PARAMS_BYTES as usize] {
        let rows = [
            self.sun_uv_dot_enabled,
            self.tint_bloom_scale,
            self.depth_blur_dark_decay,
        ];
        let mut out = [0u8; LIGHT_SHAFT_PARAMS_BYTES as usize];
        let mut idx = 0usize;
        for row in rows {
            for w in row {
                out[idx * 4..idx * 4 + 4].copy_from_slice(&w.to_le_bytes());
                idx += 1;
            }
        }
        out
    }
}

impl ResolveParams {
    /// Serializes this `#[repr(C)]` uniform block into little-endian GPU buffer bytes (`352` bytes).
    pub fn to_le_bytes(&self) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
        let rows = [
            self.size_near_ink,
            self.flags,
            self.bloom_tint_exp,
            self.grade_params,
            self.shadows,
            self.mid_tones,
            self.high_lights,
            self.ink_proj_weights,
            self.backdrop_flags,
            self.backdrop_grade,
            self.down_grade,
            self.down_edge,
            self.down_flash,
            self.down_tunnel,
            self.fog_ink_secondary,
            self.fog_ink_dissolve,
            self.live_grade,
            self.live_ink,
            self.tonemap_abz_s,
            self.vignette_params,
            self.world_dof_params_0,
            self.world_dof_params_1,
        ];
        let mut out = [0u8; RESOLVE_PARAMS_BYTES as usize];
        let mut idx = 0usize;
        for row in rows {
            for w in row {
                out[idx * 4..idx * 4 + 4].copy_from_slice(&w.to_le_bytes());
                idx += 1;
            }
        }
        out
    }
}

/// Runtime configuration for [`PostProcessPass`] (derived from decoded [`PostProcessSettings`] plus
/// host toggles for HDR post-processing, SSAO, comic ink outlines, optional Inventory ECHO
/// backdrop, and FFYL/bleed-out/New-U screen effects; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PostProcessConfig {
    /// Decoded level post-process settings (`WorldInfo` / unbound `PostProcessVolume`).
    pub settings: PostProcessSettings,
    /// When `false`, the resolve pass performs linear passthrough (+ optional comic ink) with bloom,
    /// SSAO, tone mapping, and colour grading bypassed.
    pub hdr_enabled: bool,
    /// Screen-space reverse-Z ambient occlusion strength (`0.0` disables SSAO).
    pub ssao_strength: f32,
    /// Master toggle for the half-resolution reverse-Z SSAO pass (`false` skips the SSAO render
    /// pass completely and forces `ssao_strength = 0.0` in resolve; **UNVERIFIED** host performance
    /// toggle).
    pub ssao_enabled: bool,
    /// Master toggle for the quarter/eighth-resolution bloom chain (`false` skips all bloom
    /// passes and forces `bloom_scale = 0.0` in resolve; toggled off by
    /// [`PostProcessPass::set_integrated_gpu_profile`] on integrated/software GPUs while keeping
    /// tonemapping, BL2 grading, and comic ink intact; **UNVERIFIED** host performance toggle).
    pub bloom_enabled: bool,
    /// Master toggle for the second `1/8`-resolution wide Gaussian bloom octave (`true` by default
    /// on desktop GPUs; gated `false` automatically in low-spec / fast-bloom / integrated GPU mode;
    /// **UNVERIFIED** host approximation).
    pub wide_bloom_enabled: bool,
    /// Additive blend weight for the `1/8`-resolution wide bloom octave (clamped finite to
    /// `0.0..=MAX_BLOOM_WIDE_OCTAVE_WEIGHT`, default `0.35`; **UNVERIFIED** host approximation).
    pub wide_bloom_weight: f32,
    /// Master toggle for distance-based World Depth-of-Field (`false` gates world DOF off cleanly
    /// on low/integrated GPU profiles while keeping Inventory/FFYL/New-U uniform blur intact;
    /// **UNVERIFIED** host performance toggle).
    pub world_dof_enabled: bool,
    /// Internal 3D offscreen render scale in `0.5..=1.0` (`1.0` = native resolution; `< 1.0`
    /// renders HDR + depth at [`scaled_size`] and bilinearly upscales during resolve while HUD/UI
    /// compositing stays at full native resolution; **UNVERIFIED** host performance toggle).
    pub render_scale: f32,
    /// Comic ink outline strength (`0.0` disables ink outlines).
    pub ink_strength: f32,
    /// Active primary volumetric/height fog density (`1/uu`) used to dissolve distant comic ink
    /// outlines smoothly into dense atmospheric fog (`0.0` disables primary fog ink fade;
    /// **UNVERIFIED**).
    pub ink_fog_density: f32,
    /// Optional secondary stacked height-fog layer density (`1/uu`, e.g. `Glacial_P`'s dense low
    /// blizzard slab; `0.0` disables secondary fog ink dissolve; **UNVERIFIED**).
    pub secondary_fog_ink_density: f32,
    /// Start distance (uu) for the optional secondary height-fog ink layer (effective floor
    /// [`FOG_INK_FOREGROUND_PROTECT_UU`] = `500 uu` so foreground silhouettes stay razor-crisp;
    /// **UNVERIFIED**).
    pub secondary_fog_ink_start: f32,
    /// Maximum Beer-Lambert opacity cap (`0.0..=1.0`) for the optional secondary fog ink layer
    /// (defaults to `1.0` when [`Self::secondary_fog_ink_density`] is set directly; **UNVERIFIED**).
    pub secondary_fog_ink_max_opacity: f32,
    /// Optional far-distance linear horizon ink dissolve start distance (uu; active when
    /// `linear_fog_ink_end > linear_fog_ink_start`; **UNVERIFIED**).
    pub linear_fog_ink_start: f32,
    /// Optional far-distance linear horizon ink dissolve end distance (uu; `0.0` disables explicit
    /// far dissolve, keeping `Sanctuary_P` crisp while allowing `SouthernShelf_P` distant ridges
    /// to dissolve even when exponential fog density is `0.0`; **UNVERIFIED**).
    pub linear_fog_ink_end: f32,
    /// Fast 4-tap cardinal cross Sobel mode for integrated GPUs (`true` halves depth texture reads
    /// from 8 to 4 while `false` uses the full 8-tap 3x3 Sobel; toggled automatically by
    /// [`PostProcessPass::set_integrated_gpu_profile`]; **UNVERIFIED** host performance toggle).
    pub fast_ink_4tap: bool,
    /// Pre-tonemap HDR exposure gain for world geometry (`1.0` exact BL2 default).
    pub hdr_exposure_gain: f32,
    /// Pre-tonemap HDR exposure gain for sky pixels (`1.0` exact BL2 default).
    pub sky_exposure_gain: f32,
    /// Active `Bloom_ScreenBlendThreshold` multiplier for `exp2(-3 * luma)` bloom attenuation
    /// (default `10.0`, matching live `ORACLE-LIVE-3` recorded in
    /// `docs/verification/RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1).
    pub bloom_screen_blend_threshold: f32,
    /// `TonemapperRange` (`R`, default `14.0`, confirmed cooked `Startup.upk`).
    pub tonemapper_range: f32,
    /// `TonemapperToeFactor` (`T` in `[0.0, 1.0]`, default `0.0`, confirmed cooked `Startup.upk`).
    pub tonemapper_toe_factor: f32,
    /// Enables exact BL2 pre-tonemap linear-HDR `Vignette_Gray` darkening (default `true`,
    /// confirmed cooked `Startup.upk` `UberPostProcessEffect_0.VignetteEnabled`).
    pub vignette_enabled: bool,
    /// `UberPostProcessEffect_0.VignetteColor` (`[1.39559, 0.56675, 0.23907]` in `Startup.upk`).
    pub vignette_color: [f32; 3],
    /// `UberPostProcessEffect_0.VignetteBrightness` (`0.3` in `Startup.upk`).
    pub vignette_brightness: f32,
    /// When `true`, world comic ink (`EdgeApply`) has already been applied pre-fog in linear HDR
    /// (before `HeightFog` in `render.rs`), so `fs_resolve` skips world ink to prevent double-ink
    /// while still outlining the foreground viewmodel (`is_vm`).
    pub ink_applied_pre_fog: bool,
    /// Optional Inventory / Compare / Inspect world dim, vignette, and curved ECHO glass sheet.
    pub inventory_backdrop: InventoryBackdropParams,
    /// Optional FFYL / bleed-out / Second Wind / New-U screen post-process parameters.
    pub down_post_process: DownPostProcessParams,
    /// Decoded volumetric sun light-shaft parameters (`Engine.LightShafts` /
    /// `Engine.LightShaftComponent`; default `enabled = false` -> exact 0.0 delta).
    pub light_shafts: LightShaftSettings,
    /// Master performance-profile toggle for screen-space volumetric sun light shafts (`false` on
    /// integrated/software GPU profile for exact 0.0 delta & zero cost; **UNVERIFIED**).
    pub light_shafts_enabled: bool,
    /// Explicit screen-space sun UV `[0, 1]` used when [`Self::light_shaft_sun_direction`] is `None`.
    pub light_shaft_sun_uv: [f32; 2],
    /// Explicit `dot(camera_forward, dir_toward_sun)` in `[0, 1]` used when
    /// [`Self::light_shaft_sun_direction`] is `None` (`<= 0.0` produces exact 0.0 delta).
    pub light_shaft_view_dot_sun: f32,
    /// Optional world-space unit vector pointing toward the sun / light-shaft source. When `Some`,
    /// `PostProcessPass` projects it through each frame's `view_proj` matrix to obtain `sun_uv`
    /// and `view_dot_sun` automatically.
    pub light_shaft_sun_direction: Option<[f32; 3]>,
}

impl Default for PostProcessConfig {
    fn default() -> Self {
        Self {
            settings: PostProcessSettings::default(),
            hdr_enabled: false,
            ssao_strength: DEFAULT_SSAO_STRENGTH,
            ssao_enabled: true,
            bloom_enabled: true,
            wide_bloom_enabled: true,
            wide_bloom_weight: DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT,
            world_dof_enabled: true,
            render_scale: DEFAULT_RENDER_SCALE,
            ink_strength: DEFAULT_WORLD_INK_STRENGTH,
            ink_fog_density: 0.0,
            secondary_fog_ink_density: 0.0,
            secondary_fog_ink_start: 0.0,
            secondary_fog_ink_max_opacity: 1.0,
            linear_fog_ink_start: 0.0,
            linear_fog_ink_end: 0.0,
            fast_ink_4tap: false,
            hdr_exposure_gain: DEFAULT_HDR_EXPOSURE_GAIN,
            sky_exposure_gain: DEFAULT_SKY_EXPOSURE_GAIN,
            bloom_screen_blend_threshold: BL2_BLOOM_SCREEN_BLEND_THRESHOLD,
            tonemapper_range: BL2_TONEMAPPER_RANGE,
            tonemapper_toe_factor: BL2_TONEMAPPER_TOE_FACTOR,
            vignette_enabled: true,
            vignette_color: BL2_VIGNETTE_COLOR,
            vignette_brightness: BL2_VIGNETTE_BRIGHTNESS,
            ink_applied_pre_fog: false,
            inventory_backdrop: InventoryBackdropParams::disabled(),
            down_post_process: DownPostProcessParams::default(),
            light_shafts: LightShaftSettings::default(),
            light_shafts_enabled: true,
            light_shaft_sun_uv: [0.5, 0.5],
            light_shaft_view_dot_sun: 0.0,
            light_shaft_sun_direction: None,
        }
    }
}

impl PostProcessConfig {
    /// Full HDR post-process configuration built from decoded `settings` (enabled for live world views).
    pub fn hdr(settings: PostProcessSettings) -> Self {
        let non_finite_tm = !settings.tonemapper_scale.is_finite();
        let mut sanitized = settings.sanitized();
        if non_finite_tm {
            sanitized.tonemapper_scale = 0.0;
        }
        let bloom_screen_blend_threshold = sanitized
            .bloom_screen_blend_threshold
            .clamp(MIN_BLOOM_SCREEN_BLEND_THRESHOLD, 64.0);
        Self {
            settings: sanitized,
            hdr_enabled: true,
            bloom_screen_blend_threshold,
            ..Default::default()
        }
    }

    /// Returns `true` when distance-based World Depth-of-Field should execute this frame (requires
    /// HDR enabled, perf-profile `world_dof_enabled`, `settings.enable_dof`,
    /// `settings.dof_max_far_blur_amount > 1e-4`, `settings.dof_focus_inner_radius > 1e-3`, and
    /// `settings.dof_falloff_exponent > 1e-4`; matches BL2 `FDOFAndBloomBlendPixelShader` and live
    /// `ORACLE-LIVE-3` `ref_01..04` where `DOF_FocusInnerRadius = 0` keeps distant cliffs sharp).
    pub fn effective_world_dof_active(&self) -> bool {
        if !self.hdr_enabled || !self.world_dof_enabled {
            return false;
        }
        let s = self.settings.sanitized();
        s.enable_dof
            && s.dof_max_far_blur_amount > 1e-4
            && s.dof_focus_inner_radius > 1e-3
            && s.dof_falloff_exponent > 1e-4
    }

    /// Returns `true` when volumetric sun light shafts are enabled by both HDR/perf profile and
    /// decoded [`LightShaftSettings`] (facing check `view_dot_sun > 0` is evaluated per frame in
    /// [`pack_light_shaft_params`]).
    pub fn effective_light_shafts_enabled(&self) -> bool {
        self.hdr_enabled && self.light_shafts_enabled && self.light_shafts.is_active()
    }

    /// Effective clamped bloom scale (`0.0` when HDR or bloom is disabled).
    pub fn effective_bloom_scale(&self) -> f32 {
        if !self.hdr_enabled || !self.bloom_enabled || !self.settings.enable_bloom {
            return 0.0;
        }
        let s = self.settings.sanitized();
        (s.bloom_scale * BLOOM_COMPOSITE_SCALE_GAIN).clamp(0.0, MAX_EFFECTIVE_BLOOM_SCALE)
    }

    /// Effective clamped HDR resolve bloom composite scale (`Bloom_Scale^2 * 1.0` matching BL2's
    /// `TBloomGather` × `FUberPostProcessBlend` quadratic `Bloom_Scale` gain, capped at
    /// [`MAX_EFFECTIVE_BLOOM_SCALE`]).
    pub fn effective_bloom_composite_scale(&self) -> f32 {
        if !self.hdr_enabled || !self.bloom_enabled || !self.settings.enable_bloom {
            return 0.0;
        }
        let s = self.settings.sanitized();
        eval_bl2_bloom_composite_scale(s.bloom_scale)
    }

    /// Effective clamped bright-pass threshold (`0.1..=8.0`).
    pub fn effective_bloom_threshold(&self) -> f32 {
        let s = self.settings.sanitized();
        s.bloom_threshold.clamp(MIN_EFFECTIVE_BLOOM_THRESHOLD, 8.0)
    }

    /// Effective clamped `1/8`-resolution wide bloom octave blend weight (`0.0` when wide bloom
    /// is disabled, otherwise clamped finite to `0.0..=MAX_BLOOM_WIDE_OCTAVE_WEIGHT`; **UNVERIFIED**).
    pub fn effective_wide_bloom_weight(&self) -> f32 {
        if !self.wide_bloom_enabled {
            return 0.0;
        }
        if self.wide_bloom_weight.is_finite() {
            self.wide_bloom_weight
                .clamp(0.0, MAX_BLOOM_WIDE_OCTAVE_WEIGHT)
        } else {
            DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT
        }
    }

    /// Effective clamped `Bloom_ScreenBlendThreshold` multiplier (wired from active blended
    /// [`PostProcessSettings::bloom_screen_blend_threshold`] or explicit config override; strictly
    /// finite `> 0.0`, clamped to `0.05..=64.0`, default `10.0`).
    pub fn effective_bloom_screen_blend_threshold(&self) -> f32 {
        let settings_val = self.settings.sanitized().bloom_screen_blend_threshold;
        let chosen = if (settings_val - BL2_BLOOM_SCREEN_BLEND_THRESHOLD).abs() > 1e-4 {
            settings_val
        } else if self.bloom_screen_blend_threshold.is_finite() {
            self.bloom_screen_blend_threshold
        } else {
            BL2_BLOOM_SCREEN_BLEND_THRESHOLD
        };
        chosen.clamp(MIN_BLOOM_SCREEN_BLEND_THRESHOLD, 64.0)
    }

    /// Effective dynamic `S = max(tonemapper_scale, 1e-4)` fed directly into exact BL2
    /// `Tonemapper_Customizable` (falls back to cooked `Startup.upk` `UberPostProcessEffect_0`
    /// `TonemapperScale = 1.1` whenever `settings.tonemapper_scale` is unset `<= 0.0` or
    /// non-finite, while preserving explicit overrides such as `1.0` or `1.5`).
    pub fn effective_tonemapper_scale(&self) -> f32 {
        let raw = self.settings.tonemapper_scale;
        if raw.is_finite() && raw > 1e-4 {
            raw.clamp(1e-4, 4.0)
        } else {
            BL2_TONEMAPPER_DEFAULT_SCALE
        }
    }

    /// Effective `R = TonemapperRange` (default `14.0`).
    pub fn effective_tonemapper_range(&self) -> f32 {
        if self.tonemapper_range.is_finite() && self.tonemapper_range > 1e-4 {
            self.tonemapper_range.clamp(0.5, 100.0)
        } else {
            BL2_TONEMAPPER_RANGE
        }
    }

    /// Effective `T = TonemapperToeFactor` in `[0.0, 1.0]` (default `0.0`).
    pub fn effective_tonemapper_toe_factor(&self) -> f32 {
        if self.tonemapper_toe_factor.is_finite() {
            self.tonemapper_toe_factor.clamp(0.0, 1.0)
        } else {
            BL2_TONEMAPPER_TOE_FACTOR
        }
    }

    /// Effective pre-tonemap world HDR exposure gain (`1.0` default; dynamic `Scene_TonemapperScale`
    /// is evaluated inside `Tonemapper_Customizable` rather than pre-multiplied before bloom/vignette).
    pub fn effective_hdr_exposure(&self) -> f32 {
        if self.hdr_exposure_gain.is_finite() {
            self.hdr_exposure_gain.clamp(0.2, 4.0)
        } else {
            DEFAULT_HDR_EXPOSURE_GAIN
        }
    }

    /// Effective pre-threshold bloom gather exposure gain (`1.0` exact BL2 `SceneExposure` default).
    pub fn effective_bloom_exposure(&self) -> f32 {
        self.effective_hdr_exposure()
    }

    /// Effective pre-tonemap sky HDR exposure gain (`1.0` exact BL2 linear HDR default).
    pub fn effective_sky_exposure(&self) -> f32 {
        if self.sky_exposure_gain.is_finite() {
            self.sky_exposure_gain.clamp(0.2, 4.0)
        } else {
            DEFAULT_SKY_EXPOSURE_GAIN
        }
    }

    /// Linear scene radiance `L` at which exact `Tonemapper_Customizable` reaches `1.0`
    /// (`effective_tonemapper_range() / effective_hdr_exposure()`; equals `14.0` at default exposure `1.0`).
    pub fn tonemapper_clip_radiance(&self) -> f32 {
        self.effective_tonemapper_range() / self.effective_hdr_exposure().max(1e-4)
    }
}

/// Default framerate-independent exponential crossfade time constant (seconds) used by
/// [`PostProcessVolumeBlender`] when walking between outdoor Pandora snow/sunlight and indoor
/// `PostProcessVolume` interiors (e.g. Claptrap's Shack, Liar's Berg, Moxxi's; **UNVERIFIED** host
/// blend curve).
pub const DEFAULT_PP_VOLUME_BLEND_DURATION_SECS: f32 = 0.35;

/// Maximum finite crossfade time constant (seconds) accepted by [`PostProcessVolumeBlender`]
/// (**UNVERIFIED** safety clamp).
pub const MAX_PP_VOLUME_BLEND_DURATION_SECS: f32 = 60.0;

/// Target `PostProcessVolume` parameter bundle crossfaded by [`PostProcessVolumeBlender`] across
/// outdoor/indoor transitions (`Scene_HighLights`, `Scene_MidTones`, `Scene_Shadows`, `Bloom_Scale`,
/// `DOF_FocusDistance`, `Vignette_Intensity`, and `LutWeight`).
///
/// Strictly additive CPU-side blend state with zero WGSL uniform struct changes (`ResolveParams`
/// stays 352 bytes and `#1408` dual-octave bloom defaults stay bit-identical).
/// **Status: UNVERIFIED** host blend curve (AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostProcessVolumeTarget {
    /// UE3 `Scene_HighLights` linear gain (clamped `0.1..=4.0`, default `[1.0, 1.0, 1.0]`).
    pub scene_highlights: [f32; 3],
    /// UE3 `Scene_MidTones` gamma curve (clamped `0.25..=4.0`, default `[1.0, 1.0, 1.0]`).
    pub scene_midtones: [f32; 3],
    /// UE3 `Scene_Shadows` lift offset (clamped `-1.0..=1.0`, default `[0.0, 0.0, 0.0]`).
    pub scene_shadows: [f32; 3],
    /// UE3 `Bloom_Scale` intensity (clamped `0.0..=4.0`, default `1.0`).
    pub bloom_scale: f32,
    /// UE3 `DOF_FocusDistance` in uu (clamped `0.0..=WORLD_DOF_MAX_DEPTH_UU`, default `0.0`).
    pub dof_focus_distance: f32,
    /// Vignette intensity weight in `0.0..=1.0` (`1.0` = full cooked `Vignette_Gray` darkening at
    /// `BL2_VIGNETTE_BRIGHTNESS = 0.3`, `0.0` = no darkening; **UNVERIFIED** host blend parameter).
    pub vignette_intensity: f32,
    /// Active colour-grading LUT weight in `0.0..=1.0` (`0.0` = bypass/identity, `1.0` = full LUT;
    /// **UNVERIFIED** host blend parameter).
    pub lut_weight: f32,
}

impl Default for PostProcessVolumeTarget {
    fn default() -> Self {
        Self {
            scene_highlights: [1.0, 1.0, 1.0],
            scene_midtones: [1.0, 1.0, 1.0],
            scene_shadows: [0.0, 0.0, 0.0],
            bloom_scale: 1.0,
            dof_focus_distance: 0.0,
            vignette_intensity: 1.0,
            lut_weight: 1.0,
        }
    }
}

impl PostProcessVolumeTarget {
    /// Extracts a sanitized [`PostProcessVolumeTarget`] from cooked [`PostProcessSettings`] with
    /// explicit `vignette_intensity` and `lut_weight` overrides (**UNVERIFIED** host blend helper).
    pub fn from_settings(
        settings: &PostProcessSettings,
        vignette_intensity: f32,
        lut_weight: f32,
    ) -> Self {
        let s = settings.sanitized();
        Self {
            scene_highlights: s.high_lights,
            scene_midtones: s.mid_tones,
            scene_shadows: s.shadows,
            bloom_scale: s.bloom_scale,
            dof_focus_distance: s.dof_focus_distance,
            vignette_intensity,
            lut_weight,
        }
        .sanitized()
    }

    /// Extracts a sanitized [`PostProcessVolumeTarget`] from cooked [`PostProcessSettings`] using
    /// default vignette intensity (`1.0`) and LUT weight (`1.0` when `color_grading_lut` is set,
    /// `0.0` otherwise; **UNVERIFIED** host blend helper).
    pub fn from_post_process_settings(settings: &PostProcessSettings) -> Self {
        let lut_w = if settings.color_grading_lut.is_some() {
            1.0
        } else {
            0.0
        };
        Self::from_settings(settings, 1.0, lut_w)
    }

    /// Returns a finite, safely clamped copy suitable for crossfading and GPU uniform upload.
    pub fn sanitized(self) -> Self {
        let clean = |v: f32, lo: f32, hi: f32, fallback: f32| -> f32 {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        let clean3 = |rgb: [f32; 3], lo: f32, hi: f32, fallback: [f32; 3]| -> [f32; 3] {
            [
                clean(rgb[0], lo, hi, fallback[0]),
                clean(rgb[1], lo, hi, fallback[1]),
                clean(rgb[2], lo, hi, fallback[2]),
            ]
        };
        Self {
            scene_highlights: clean3(self.scene_highlights, 0.1, 4.0, [1.0, 1.0, 1.0]),
            scene_midtones: clean3(self.scene_midtones, 0.25, 4.0, [1.0, 1.0, 1.0]),
            scene_shadows: clean3(self.scene_shadows, -1.0, 1.0, [0.0, 0.0, 0.0]),
            bloom_scale: clean(self.bloom_scale, 0.0, 4.0, 1.0),
            dof_focus_distance: clean(self.dof_focus_distance, 0.0, WORLD_DOF_MAX_DEPTH_UU, 0.0),
            vignette_intensity: clean(self.vignette_intensity, 0.0, 1.0, 1.0),
            lut_weight: clean(self.lut_weight, 0.0, 1.0, 1.0),
        }
    }

    /// Linearly interpolates every blended field between sanitized `a` and `b` at `alpha` in `[0, 1]`
    /// (computed in `f64` for framerate-independent stability; non-finite `alpha` falls back to `0.0`).
    pub fn lerp(a: Self, b: Self, alpha: f32) -> Self {
        let a = a.sanitized();
        let b = b.sanitized();
        let t = if alpha.is_finite() {
            f64::from(alpha.clamp(0.0, 1.0))
        } else {
            0.0
        };
        if t <= 0.0 {
            return a;
        }
        if t >= 1.0 {
            return b;
        }
        let mix = |x: f32, y: f32| -> f32 { (f64::from(x) + (f64::from(y) - f64::from(x)) * t) as f32 };
        let mix3 = |x: [f32; 3], y: [f32; 3]| -> [f32; 3] {
            [mix(x[0], y[0]), mix(x[1], y[1]), mix(x[2], y[2])]
        };
        Self {
            scene_highlights: mix3(a.scene_highlights, b.scene_highlights),
            scene_midtones: mix3(a.scene_midtones, b.scene_midtones),
            scene_shadows: mix3(a.scene_shadows, b.scene_shadows),
            bloom_scale: mix(a.bloom_scale, b.bloom_scale),
            dof_focus_distance: mix(a.dof_focus_distance, b.dof_focus_distance),
            vignette_intensity: mix(a.vignette_intensity, b.vignette_intensity),
            lut_weight: mix(a.lut_weight, b.lut_weight),
        }
        .sanitized()
    }

    /// Maximum absolute component-wise difference between sanitized `self` and `other`
    /// (with `dof_focus_distance` included directly in uu).
    pub fn max_delta(&self, other: &Self) -> f32 {
        let a = self.sanitized();
        let b = other.sanitized();
        let mut d = 0.0f32;
        for i in 0..3 {
            d = d.max((a.scene_highlights[i] - b.scene_highlights[i]).abs());
            d = d.max((a.scene_midtones[i] - b.scene_midtones[i]).abs());
            d = d.max((a.scene_shadows[i] - b.scene_shadows[i]).abs());
        }
        d = d.max((a.bloom_scale - b.bloom_scale).abs());
        d = d.max((a.dof_focus_distance - b.dof_focus_distance).abs());
        d = d.max((a.vignette_intensity - b.vignette_intensity).abs());
        d = d.max((a.lut_weight - b.lut_weight).abs());
        d
    }

    /// Writes the blended colour-grading, bloom-scale, and DOF focus fields into `settings`.
    pub fn apply_to_settings(&self, settings: &mut PostProcessSettings) {
        let s = self.sanitized();
        settings.high_lights = s.scene_highlights;
        settings.mid_tones = s.scene_midtones;
        settings.shadows = s.scene_shadows;
        settings.bloom_scale = s.bloom_scale;
        settings.dof_focus_distance = s.dof_focus_distance;
    }

    /// Applies this target onto `config` without altering `ResolveParams` layout or `#1408` bloom
    /// defaults: writes `Scene_HighLights`, `Scene_MidTones`, `Scene_Shadows`, `Bloom_Scale`, and
    /// `DOF_FocusDistance`, and modulates `vignette_brightness` smoothly (`1.0` intensity preserves
    /// exact `BL2_VIGNETTE_BRIGHTNESS = 0.3`; `0.0` intensity lifts `vignette_brightness` to `1.0`).
    pub fn apply_to_config(&self, config: &mut PostProcessConfig) {
        let s = self.sanitized();
        s.apply_to_settings(&mut config.settings);
        config.vignette_brightness =
            (1.0 - (1.0 - BL2_VIGNETTE_BRIGHTNESS) * s.vignette_intensity).clamp(0.0, 1.0);
    }
}

/// Framerate-independent exponential crossfade blender (`alpha = 1 - exp(-dt / duration)`) for
/// smooth indoor/outdoor `PostProcessVolume` transitions (default `0.35 s` time constant;
/// `Send + Sync`, full `NaN`/`Inf`/zero-dt guards).
///
/// **Status: UNVERIFIED** host blend curve (AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostProcessVolumeBlender {
    current: PostProcessVolumeTarget,
    target: PostProcessVolumeTarget,
    blend_duration_secs: f32,
}

impl Default for PostProcessVolumeBlender {
    fn default() -> Self {
        Self::new(PostProcessVolumeTarget::default())
    }
}

impl PostProcessVolumeBlender {
    /// Creates a blender settled at `initial` with the default `0.35 s` exponential time constant
    /// (**UNVERIFIED** host blend curve).
    pub fn new(initial: PostProcessVolumeTarget) -> Self {
        Self::with_blend_duration(initial, DEFAULT_PP_VOLUME_BLEND_DURATION_SECS)
    }

    /// Creates a blender settled at `initial` with a custom finite `blend_duration_secs`
    /// (`0.0` snaps on the next positive `dt`; non-finite values fall back to `0.35 s`;
    /// **UNVERIFIED** host blend curve).
    pub fn with_blend_duration(initial: PostProcessVolumeTarget, blend_duration_secs: f32) -> Self {
        let clean_initial = initial.sanitized();
        Self {
            current: clean_initial,
            target: clean_initial,
            blend_duration_secs: Self::sanitize_duration(blend_duration_secs),
        }
    }

    fn sanitize_duration(duration_secs: f32) -> f32 {
        if !duration_secs.is_finite() {
            return DEFAULT_PP_VOLUME_BLEND_DURATION_SECS;
        }
        duration_secs.clamp(0.0, MAX_PP_VOLUME_BLEND_DURATION_SECS)
    }

    /// Active exponential crossfade time constant in seconds.
    pub const fn blend_duration_secs(&self) -> f32 {
        self.blend_duration_secs
    }

    /// Updates the exponential crossfade time constant in seconds (sanitized; non-finite falls back
    /// to [`DEFAULT_PP_VOLUME_BLEND_DURATION_SECS`]).
    pub fn set_blend_duration(&mut self, blend_duration_secs: f32) {
        self.blend_duration_secs = Self::sanitize_duration(blend_duration_secs);
    }

    /// Current blended post-process state.
    pub const fn current(&self) -> PostProcessVolumeTarget {
        self.current
    }

    /// Active destination post-process target.
    pub const fn target(&self) -> PostProcessVolumeTarget {
        self.target
    }

    /// Re-targets the blender smoothly from its current state toward `target` (sanitized).
    pub fn set_target(&mut self, target: PostProcessVolumeTarget) {
        self.target = target.sanitized();
    }

    /// Immediately snaps both `current` and `target` to `target` (sanitized; e.g. on level load,
    /// fast travel, or respawn).
    pub fn snap_to(&mut self, target: PostProcessVolumeTarget) {
        let clean = target.sanitized();
        self.current = clean;
        self.target = clean;
    }

    /// Advances the exponential crossfade by `dt_secs` and returns the updated blended state.
    ///
    /// Non-finite or `<= 0.0` deltas are a strict no-op, preserving `current` bit-identically with
    /// zero `NaN`/`Inf` propagation.
    pub fn update(&mut self, dt_secs: f32) -> PostProcessVolumeTarget {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return self.current;
        }
        if self.blend_duration_secs <= 1e-6 {
            self.current = self.target;
            return self.current;
        }
        let exponent = -(f64::from(dt_secs) / f64::from(self.blend_duration_secs)).min(80.0);
        let alpha = (1.0 - exp_f64(exponent)).clamp(0.0, 1.0) as f32;
        if alpha >= 1.0 - 1e-7 {
            self.current = self.target;
        } else {
            self.current = PostProcessVolumeTarget::lerp(self.current, self.target, alpha);
        }
        self.current
    }

    /// Returns `true` when every blended channel of `current` is within `tolerance` of `target`
    /// (`tolerance <= 0.0` or non-finite defaults to `1e-4`).
    pub fn is_settled(&self, tolerance: f32) -> bool {
        let eps = if tolerance.is_finite() && tolerance > 0.0 {
            tolerance
        } else {
            1e-4
        };
        self.current.max_delta(&self.target) <= eps
    }

    /// Applies [`Self::current`] onto `config`.
    pub fn apply_current_to_config(&self, config: &mut PostProcessConfig) {
        self.current.apply_to_config(config);
    }
}

/// Host-fitted far-field Depth-of-Field transition span in UE3 uu (**UNVERIFIED** against the
/// running game; scales with `DOF_FocusDistance` and `DOF_FocusInnerRadius` so far geometry blends
/// smoothly into `dof_tex` across `focus_distance + inner_radius .. + span`).
pub fn world_dof_far_transition_span_uu(focus_distance_uu: f32, focus_inner_radius_uu: f32) -> f32 {
    let fd = if focus_distance_uu.is_finite() {
        focus_distance_uu.max(0.0)
    } else {
        0.0
    };
    let ir = if focus_inner_radius_uu.is_finite() {
        focus_inner_radius_uu.max(0.0)
    } else {
        2000.0
    };
    (fd * WORLD_DOF_FAR_SPAN_RATIO)
        .max(ir)
        .max(WORLD_DOF_MIN_FAR_SPAN_UU)
        .clamp(WORLD_DOF_MIN_FAR_SPAN_UU, WORLD_DOF_MAX_DEPTH_UU)
}

/// CPU mirror of WGSL `eval_world_dof_coc`: distance-based World Depth-of-Field far CoC blend
/// weight in `[0.0, 1.0]` (**UNVERIFIED** host-fitted curve approximating UE3 `FOCUS_Distance`).
///
/// Returns `0.0` when `enable_dof == false`, `dof_max_far_blur_amount <= 1e-4`, `z_uu` is non-finite
/// or `<= focus_distance + focus_inner_radius`.
pub fn eval_world_dof_coc(z_uu: f32, settings: &PostProcessSettings) -> f32 {
    let s = settings.sanitized();
    if !s.enable_dof
        || s.dof_max_far_blur_amount <= 1e-4
        || s.dof_focus_inner_radius <= 1e-3
        || s.dof_falloff_exponent <= 1e-4
        || !z_uu.is_finite()
        || z_uu <= 0.0
    {
        return 0.0;
    }
    let z = z_uu.min(WORLD_DOF_MAX_DEPTH_UU);
    let far_start = s.dof_focus_distance + s.dof_focus_inner_radius;
    if z <= far_start {
        return 0.0;
    }
    let far_span = world_dof_far_transition_span_uu(s.dof_focus_distance, s.dof_focus_inner_radius);
    let far_t = ((z - far_start) / far_span.max(1.0)).clamp(0.0, 1.0);
    (pow_f32(far_t, s.dof_falloff_exponent) * s.dof_max_far_blur_amount).clamp(0.0, 1.0)
}

/// Decodes cooked `Common_Textures.Gray.Vignette_Gray` (`256x128` mirrored `PF_G8` -> RGBA8) from
/// an installed Borderlands 2 `CookedPCConsole` directory or install root (`Startup.upk`),
/// returning `None` gracefully with zero panics when `Startup.upk` or the export is missing or
/// unreadable.
pub fn decode_cooked_vignette_gray_from_dir(cooked_or_root: &Path) -> Option<TextureAsset> {
    if !cooked_or_root.is_dir() {
        return None;
    }
    let cooked_dir = if ow_core::install::resolve_child(cooked_or_root, "Startup.upk")
        .ok()
        .flatten()
        .is_some()
    {
        cooked_or_root.to_path_buf()
    } else {
        ow_core::install::cooked_folder(cooked_or_root).ok().flatten()?
    };
    let startup_path = ow_core::install::resolve_child(&cooked_dir, "Startup.upk")
        .ok()
        .flatten()?;
    let pkg = ow_package::package::Package::load(&startup_path).ok()?;
    decode_cooked_vignette_gray_from_package(&pkg, &cooked_dir)
}

/// Decodes `Common_Textures.Gray.Vignette_Gray` from an already-loaded `Startup.upk` [`ow_package::package::Package`],
/// returning `None` gracefully on missing/malformed exports.
pub fn decode_cooked_vignette_gray_from_package(
    pkg: &ow_package::package::Package,
    tfc_root: &Path,
) -> Option<TextureAsset> {
    let count = i32::try_from(pkg.exports.len()).ok()?;
    let mut fallback_exp: Option<i32> = None;
    let mut exact_exp: Option<i32> = None;
    for exp in 1..=count {
        let Ok(obj) = pkg.object(exp) else {
            continue;
        };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        if cls.rsplit('.').next() != Some("Texture2D") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else {
            continue;
        };
        if path.eq_ignore_ascii_case("Common_Textures.Gray.Vignette_Gray") {
            exact_exp = Some(exp);
            break;
        }
        if fallback_exp.is_none()
            && path
                .rsplit('.')
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case("Vignette_Gray"))
        {
            fallback_exp = Some(exp);
        }
    }
    let exp_idx = exact_exp.or(fallback_exp)?;
    let tex = ow_assets::texture::read_texture(
        pkg,
        exp_idx,
        ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
        &ow_package::props::NoArrayTypes,
        tfc_root,
    )
    .ok()?;
    let has_valid_mip = tex.mips.iter().any(|m| {
        m.width > 0
            && m.height > 0
            && m.rgba.len()
                == (m.width as usize)
                    .saturating_mul(m.height as usize)
                    .saturating_mul(4)
    });
    has_valid_mip.then_some(tex)
}

/// Builds a 256x16 RGBA8 identity colour-grading LUT (16 blue slices of 16x16 R-by-G).
pub fn identity_lut_256x16_rgba() -> Vec<u8> {
    let mut out = vec![0u8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
    for g in 0..16u32 {
        let gb = ((g * 255 + 7) / 15) as u8;
        for b in 0..16u32 {
            let bb = ((b * 255 + 7) / 15) as u8;
            for r in 0..16u32 {
                let rb = ((r * 255 + 7) / 15) as u8;
                let x = b * 16 + r;
                let off = ((g * LUT_WIDTH + x) * 4) as usize;
                out[off] = rb;
                out[off + 1] = gb;
                out[off + 2] = bb;
                out[off + 3] = 255;
            }
        }
    }
    out
}

/// Extracts top-mip RGBA8 bytes from a 256x16 `TextureAsset` colour-grading LUT, returning `None` if
/// the texture does not have a valid 256x16 mip.
pub fn extract_lut_256x16_rgba(tex: &TextureAsset) -> Option<&[u8]> {
    let mip = tex
        .mips
        .iter()
        .find(|m| m.width == LUT_WIDTH && m.height == LUT_HEIGHT)?;
    let expected = (LUT_WIDTH * LUT_HEIGHT * 4) as usize;
    if mip.rgba.len() == expected {
        Some(&mip.rgba)
    } else {
        None
    }
}

/// CPU mirror of the WGSL knee-calibrated emissive bloom gather ramp (`bloom_gather_tap`:
/// `peak <= bloom_threshold` stays exact `0.0` protecting midtones; `peak > bloom_threshold`
/// ramps cleanly across `max(bloom_knee * 2.5, 0.5)`; **UNVERIFIED** live calibration).
pub fn eval_bloom_halo_gather_weight(
    sample_rgb: [f32; 3],
    bloom_threshold: f32,
    bloom_knee: f32,
) -> f32 {
    let peak = sample_rgb[0].max(sample_rgb[1]).max(sample_rgb[2]).max(0.0);
    let knee = if bloom_knee.is_finite() {
        bloom_knee.max(0.05)
    } else {
        0.45
    };
    let ramp_width = (knee * 2.5).max(0.5);
    ((peak - bloom_threshold) / ramp_width).clamp(0.0, 1.0)
}

/// CPU mirror of BL2 `TBloomGather` 2.0-wide linear ramp gather weight (`UNVERIFIED` live).
pub fn eval_bloom_gather_weight(sample_rgb: [f32; 3], bloom_threshold: f32) -> f32 {
    let peak = sample_rgb[0].max(sample_rgb[1]).max(sample_rgb[2]).max(0.0);
    ((peak - bloom_threshold) * 0.5).clamp(0.0, 1.0)
}

/// CPU mirror of BL2 `FUberPostProcessBlend` luminance-attenuated bloom factor
/// `clamp(exp2(-3.0 * luma) * screen_blend_threshold, 0.0, 1.0)` with Rec.601 weights
/// `(0.3, 0.59, 0.11)` (`UNVERIFIED` live).
pub fn eval_bloom_attenuation(scene_rgb: [f32; 3], screen_blend_threshold: f32) -> f32 {
    let r = scene_rgb[0].max(0.0);
    let g = scene_rgb[1].max(0.0);
    let b = scene_rgb[2].max(0.0);
    let luma = 0.3 * r + 0.59 * g + 0.11 * b;
    (pow_f32(2.0, -3.0 * luma) * screen_blend_threshold).clamp(0.0, 1.0)
}

/// Computes exact BL2 `Tonemapper_Customizable` per-frame CPU constants `(A, B, Z)` from
/// dynamic `scale` (`S = max(TonemapperScale, 1e-4)`) and `range` (`R = max(TonemapperRange, 1e-4)`):
/// `A = 0.22 / S`, `B = 1.0 + A / R`, `Z = sqrt(B * A / S) - A`.
pub fn compute_bl2_tonemapper_constants(scale: f32, range: f32) -> (f32, f32, f32) {
    let s = if scale.is_finite() && scale > 1e-4 {
        f64::from(scale)
    } else {
        f64::from(BL2_TONEMAPPER_DEFAULT_SCALE)
    };
    let r = if range.is_finite() && range > 1e-4 {
        f64::from(range)
    } else {
        f64::from(BL2_TONEMAPPER_RANGE)
    };
    let a = 0.22 / s;
    let b = 1.0 + a / r;
    let z = sqrt_f64((b * a / s).max(0.0)) - a;
    (a as f32, b as f32, z as f32)
}

/// CPU mirror of exact BL2 `Tonemapper_Customizable` (`FUberPostProcessBlendPixelShader0200`)
/// with dynamic `scale` (`S`), `range` (`R`), and `toe_factor` (`T`), outputting gamma-encoded `[0, 1]`.
pub fn eval_tonemap_customizable_channel_params(
    c: f32,
    scale: f32,
    range: f32,
    toe_factor: f32,
) -> f32 {
    if !c.is_finite() || c <= 0.0 {
        return 0.0;
    }
    let s = if scale.is_finite() && scale > 1e-4 {
        scale
    } else {
        BL2_TONEMAPPER_DEFAULT_SCALE
    };
    let t = if toe_factor.is_finite() {
        toe_factor.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (a, b, z) = compute_bl2_tonemapper_constants(s, range);
    let c64 = f64::from(c);
    let a64 = f64::from(a);
    let b64 = f64::from(b);
    let shoulder = ((c64 / (c64 + a64).abs().max(1e-6)) * b64) as f32;
    let cs = (f64::from(c) * f64::from(s)).max(1e-6);
    let toe = if cs <= f64::from(f32::MAX) {
        pow_f32(cs as f32, 1.0 / 2.2)
    } else {
        1.0
    };
    let blend_t = ((c - z) * 10_000.0).clamp(0.0, 1.0);
    let piecewise = if blend_t >= 1.0 {
        shoulder
    } else if blend_t <= 0.0 {
        toe
    } else {
        toe + (shoulder - toe) * blend_t
    };
    let out = if t >= 1.0 {
        shoulder
    } else if t <= 0.0 {
        piecewise
    } else {
        piecewise + (shoulder - piecewise) * t
    };
    if out.is_finite() {
        out.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// CPU mirror of BL2 `Tonemapper_Customizable` evaluated at `Startup.upk` defaults
/// (`S = 1.1`, `R = 14.0`, `T = 0.0`), outputting gamma-encoded `[0, 1]`.
pub fn eval_tonemap_customizable_channel(c: f32) -> f32 {
    eval_tonemap_customizable_channel_params(
        c,
        BL2_TONEMAPPER_DEFAULT_SCALE,
        BL2_TONEMAPPER_RANGE,
        BL2_TONEMAPPER_TOE_FACTOR,
    )
}

/// Analytic quadrant fallback matching all 4 measured control points of cooked
/// `Common_Textures.Gray.Vignette_Gray` (`256x128` mirrored `PF_G8`: `(0,0) = 0.110`,
/// `(0,0.5) = 0.384`, `(0.5,0) = 0.769`, `(0.5,0.5) = 1.000`; **UNVERIFIED** fallback when cooked
/// texture is not uploaded).
pub fn eval_vignette_gray_analytic(uv: [f32; 2]) -> f32 {
    let u = if uv[0].is_finite() {
        uv[0].clamp(0.0, 1.0)
    } else {
        0.5
    };
    let v = if uv[1].is_finite() {
        uv[1].clamp(0.0, 1.0)
    } else {
        0.5
    };
    // TA_Mirror(uv * 2.0) == 1.0 - abs(uv * 2.0 - 1.0); dx/dy measure normalized distance from center.
    let dx = (u * 2.0 - 1.0).abs();
    let dy = (v * 2.0 - 1.0).abs();
    let dx2 = dx * dx;
    let dy2 = dy * dy;
    (1.0 - 0.616 * dx2 - 0.231 * dy2 - 0.043 * dx2 * dy2).clamp(0.0, 1.0)
}

/// Builds a `256x128` RGBA8 analytic fallback texture matching `Common_Textures.Gray.Vignette_Gray`
/// (`(0,0)` corner = `28/255`, `(0,1)` mid-left = `98/255`, `(1,0)` top-center = `196/255`,
/// `(1,1)` screen center = `255/255`; **UNVERIFIED** fallback when cooked texture is absent).
pub fn analytic_vignette_gray_256x128_rgba() -> Vec<u8> {
    let mut out = vec![0u8; (VIGNETTE_WIDTH * VIGNETTE_HEIGHT * 4) as usize];
    for y in 0..VIGNETTE_HEIGHT {
        // Quadrant UV qy in [0, 1]: 0 at screen top/bottom edge, 1 at screen center (v = 0.5 * qy).
        let qy = if VIGNETTE_HEIGHT > 1 {
            y as f32 / (VIGNETTE_HEIGHT - 1) as f32
        } else {
            1.0
        };
        let v = 0.5 * qy;
        for x in 0..VIGNETTE_WIDTH {
            let qx = if VIGNETTE_WIDTH > 1 {
                x as f32 / (VIGNETTE_WIDTH - 1) as f32
            } else {
                1.0
            };
            let u = 0.5 * qx;
            let gray = (eval_vignette_gray_analytic([u, v]) * 255.0).round().clamp(0.0, 255.0) as u8;
            let off = ((y * VIGNETTE_WIDTH + x) * 4) as usize;
            out[off] = gray;
            out[off + 1] = gray;
            out[off + 2] = gray;
            out[off + 3] = 255;
        }
    }
    out
}

/// CPU mirror of WGSL `apply_bl2_hdr_vignette`: exact BL2 pre-tonemap linear-HDR quadratic
/// darkening (`dark = hdr * lerp(hdr * VignetteColor, hdr, uv.y)`, blended by
/// `saturate(vignette_gray + vignette_brightness)`).
pub fn eval_bl2_hdr_vignette_rgb(
    hdr: [f32; 3],
    uv: [f32; 2],
    vignette_gray: f32,
    vignette_color: [f32; 3],
    vignette_brightness: f32,
) -> [f32; 3] {
    let v = if uv[1].is_finite() {
        uv[1].clamp(0.0, 1.0)
    } else {
        0.5
    };
    let vg = if vignette_gray.is_finite() {
        vignette_gray.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let vb = if vignette_brightness.is_finite() {
        vignette_brightness.clamp(0.0, 1.0)
    } else {
        BL2_VIGNETTE_BRIGHTNESS
    };
    let mask = (vg + vb).clamp(0.0, 1.0);
    let mut out = [0.0f32; 3];
    for i in 0..3 {
        let h = if hdr[i].is_finite() {
            hdr[i].clamp(0.0, 64.0)
        } else {
            0.0
        };
        let vc = if vignette_color[i].is_finite() {
            vignette_color[i].max(0.0)
        } else {
            BL2_VIGNETTE_COLOR[i]
        };
        let tint_grad = (h * vc) + (h - h * vc) * v;
        let darkened = h * tint_grad;
        out[i] = (darkened + (h - darkened) * mask).max(0.0);
    }
    out
}

/// Exact IEC 61966-2-1 sRGB-to-linear transfer function matching WGSL `srgb_to_linear_exact`.
pub fn srgb_to_linear_exact_f32(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        pow_f32((c + 0.055) / 1.055, 2.4)
    }
}

/// CPU mirror of exact BL2 `FLUTBlender` post-tonemap gamma-space grading:
/// `c1 = clamp(c0 - Scene_Shadows, 0.0, 1.0) / max(Scene_HighLights, 1e-4)` (saturating
/// `c0 - Scene_Shadows` to `[0.0, 1.0]` before dividing by `Scene_HighLights`, leaving `c1`
/// unclamped into `pow(max(c1, 1e-6), Scene_MidTones)`), Rec.601 `Desaturation`, and `Colorize`,
/// returning gamma-encoded `C_4` in `[0, 1]`.
pub fn eval_flut_blender_grade_gamma(c0: [f32; 3], settings: &PostProcessSettings) -> [f32; 3] {
    let s = settings.sanitized();
    let mut c2 = [0.0f32; 3];
    for i in 0..3 {
        let highlights = s.high_lights[i].max(1e-4);
        let c1 = (c0[i] - s.shadows[i]).clamp(0.0, 1.0) / highlights;
        let mid = s.mid_tones[i].clamp(0.25, 4.0);
        c2[i] = if c1 <= 0.0 {
            0.0
        } else {
            pow_f32(c1.max(1e-6), mid)
        };
    }
    let desat = s.desaturation.clamp(0.0, 1.0);
    let luma = 0.3 * c2[0] + 0.59 * c2[1] + 0.11 * c2[2];
    let mut c4 = [0.0f32; 3];
    for i in 0..3 {
        let c3 = c2[i] * (1.0 - desat) + luma * desat;
        c4[i] = (c3 * s.colorize[i]).clamp(0.0, 1.0);
    }
    c4
}

fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Resolves effective `(linear_start_uu, linear_end_uu, dissolve_weight)` for far-distance horizon
/// comic-ink dissolve, shared identically by [`pack_resolve_params_with_ink`] and
/// [`eval_dual_fog_ink_attenuation`] (**UNVERIFIED** live calibration).
///
/// - Explicit `linear_end_uu > linear_start_uu` takes priority and works even when exponential fog
///   density is `0.0` (e.g. `SouthernShelf_P` distant ridges), while protecting `< 500 uu`
///   foreground silhouettes whenever `linear_end_uu > 500.0`.
/// - When no explicit far range is set, dense primary fog (`> 3e-5`, e.g. `Glacial_P`) ramps
///   smoothly into the `1200..4200 uu` horizon dissolve, while near-zero fog (`Sanctuary_P`
///   `~4e-6` or `0.0`) stays strictly `0.0`.
fn resolve_fog_ink_dissolve_params(
    primary_density: f32,
    linear_start_uu: f32,
    linear_end_uu: f32,
) -> (f32, f32, f32) {
    let raw_start = if linear_start_uu.is_finite() && linear_start_uu > 0.0 {
        linear_start_uu.clamp(0.0, FOG_INK_MAX_DEPTH_UU)
    } else {
        0.0
    };
    let raw_end = if linear_end_uu.is_finite() && linear_end_uu > 0.0 {
        linear_end_uu.clamp(0.0, FOG_INK_MAX_DEPTH_UU)
    } else {
        0.0
    };
    if raw_end > raw_start && raw_end > 1e-3 {
        let eff_start = if raw_end > FOG_INK_FOREGROUND_PROTECT_UU {
            raw_start.max(FOG_INK_FOREGROUND_PROTECT_UU)
        } else {
            raw_start
        };
        if raw_end > eff_start {
            return (eff_start, raw_end, 1.0);
        }
    }
    if primary_density.is_finite() && primary_density > FOG_INK_IMPLICIT_HORIZON_MIN_DENSITY {
        let weight = smoothstep_f32(
            FOG_INK_IMPLICIT_HORIZON_MIN_DENSITY,
            FOG_INK_IMPLICIT_HORIZON_FULL_DENSITY,
            primary_density,
        );
        if weight > 1e-4 {
            return (FOG_INK_HORIZON_START_UU, FOG_INK_HORIZON_END_UU, weight);
        }
    }
    (0.0, 0.0, 0.0)
}

/// CPU mirror of the WGSL dual-fog + far-horizon comic ink dissolve (`fs_resolve`):
/// combines primary Beer-Lambert optical depth (`FOG_INK_OPTICAL_SCALE = 0.95` past `550 uu`),
/// optional secondary height-fog Beer-Lambert optical depth (`max(secondary_start_uu, 500 uu)`,
/// clamped to `secondary_max_opacity`), and optional far-distance linear horizon dissolve via
/// exact transmittance product, then attenuates via `pow(1.0 - combined_fog_t, 2.2)`
/// (**UNVERIFIED** live calibration; exact `1.0` when all fog/dissolve parameters are `0.0`).
#[allow(clippy::too_many_arguments)]
pub fn eval_dual_fog_ink_attenuation(
    z_ink_uu: f32,
    primary_density: f32,
    secondary_density: f32,
    secondary_start_uu: f32,
    secondary_max_opacity: f32,
    linear_start_uu: f32,
    linear_end_uu: f32,
) -> f32 {
    if !z_ink_uu.is_finite() || z_ink_uu <= 0.0 {
        return 1.0;
    }
    let fog_1_d = if primary_density.is_finite() && primary_density > 0.0 {
        primary_density.clamp(0.0, 0.01)
    } else {
        0.0
    };
    let fog_2_d = if secondary_density.is_finite() && secondary_density > 0.0 {
        secondary_density.clamp(0.0, 0.01)
    } else {
        0.0
    };
    let fog_2_max_op = if secondary_max_opacity.is_finite() && secondary_max_opacity > 0.0 {
        secondary_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fog_2_start = if secondary_start_uu.is_finite() && secondary_start_uu > 0.0 {
        secondary_start_uu
            .clamp(0.0, FOG_INK_MAX_DEPTH_UU)
            .max(FOG_INK_FOREGROUND_PROTECT_UU)
    } else {
        FOG_INK_FOREGROUND_PROTECT_UU
    };
    let (lin_start, lin_end, lin_weight) =
        resolve_fog_ink_dissolve_params(fog_1_d, linear_start_uu, linear_end_uu);
    let has_lin = lin_end > lin_start && lin_end > 1e-3 && lin_weight > 1e-4;
    if fog_1_d <= 1e-6 && !(fog_2_d > 1e-6 && fog_2_max_op > 1e-6) && !has_lin {
        return 1.0;
    }

    let z = z_ink_uu.min(FOG_INK_MAX_DEPTH_UU);
    let fog_t1 = if fog_1_d > 1e-6 {
        let z_fog_1 = (z - FOG_INK_START_UU).max(0.0);
        let tau_1 = (f64::from(fog_1_d) * f64::from(z_fog_1) * f64::from(FOG_INK_OPTICAL_SCALE)).min(20.0);
        (1.0 - exp_f64(-tau_1)) as f32
    } else {
        0.0
    };
    let fog_t2 = if fog_2_d > 1e-6 && fog_2_max_op > 1e-6 {
        let z_fog_2 = (z - fog_2_start).max(0.0);
        let tau_2 = (f64::from(fog_2_d) * f64::from(z_fog_2) * f64::from(FOG_INK_OPTICAL_SCALE)).min(20.0);
        ((1.0 - exp_f64(-tau_2)) as f32).min(fog_2_max_op)
    } else {
        0.0
    };
    let mut combined_fog_t = 1.0 - (1.0 - fog_t1) * (1.0 - fog_t2);
    if has_lin {
        let lin_t = ((z - lin_start) / (lin_end - lin_start).max(1.0)).clamp(0.0, 1.0) * lin_weight;
        combined_fog_t = 1.0 - (1.0 - combined_fog_t) * (1.0 - lin_t);
    }
    let one_minus_fog = (1.0 - combined_fog_t).clamp(0.0, 1.0);
    if one_minus_fog <= 1e-4 {
        0.0
    } else {
        pow_f32(one_minus_fog.max(1e-6), FOG_INK_POWER_EXPONENT).clamp(0.0, 1.0)
    }
}

/// CPU mirror of primary-only world fog-ink attenuation (`fs_resolve`) delegating to
/// [`eval_dual_fog_ink_attenuation`] (**UNVERIFIED** live; exact `1.0` when `fog_ink_density <= 1e-6`).
pub fn eval_fog_ink_attenuation(z_ink_uu: f32, fog_ink_density: f32) -> f32 {
    eval_dual_fog_ink_attenuation(z_ink_uu, fog_ink_density, 0.0, 0.0, 0.0, 0.0, 0.0)
}

/// CPU mirror of the WGSL always-on gameplay `Vignette_Gray` corner falloff (`eval_gameplay_vignette`;
/// **UNVERIFIED** live calibration keeping center `r <= 0.35` strictly `1.0` while darkening extreme
/// corners ~5-6% past Loop 9 toward `Real02`/`Real05` `TL/TC`).
pub fn eval_gameplay_vignette(uv: [f32; 2]) -> f32 {
    let smooth = |edge0: f32, edge1: f32, x: f32| -> f32 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let dx = (uv[0] - 0.5) * 2.0;
    let dy = (uv[1] - 0.5) * 2.0;
    let r2 = dx * dx + dy * dy;
    let radial = smooth(0.30, 2.0, r2);
    let top_weight = (1.0 - uv[1] * 1.4).clamp(0.0, 1.0);
    let top_corner = top_weight * smooth(0.15, 1.0, dx * dx);
    let vig_dark = (radial * 0.23 + top_corner * 0.14).clamp(0.0, 0.42);
    1.0 - vig_dark
}

/// CPU mirror of the WGSL shadow-preserving per-channel filmic contrast S-curve
/// (`apply_filmic_contrast_s_curve`; C1-continuous, `f(0) = 0`, `f(1) = 1`, strictly monotonic on
/// `[0, 1]` with `f'(c) >= 1 - FILMIC_CONTRAST_STRENGTH * FILMIC_CONTRAST_PIVOT > 0.63`; **UNVERIFIED**).
pub fn eval_filmic_contrast_s_curve_channel(c: f32) -> f32 {
    if !c.is_finite() || c <= 0.0 {
        return 0.0;
    }
    let x = c.clamp(0.0, 1.0);
    let delta = x * (1.0 - x) * (x - FILMIC_CONTRAST_PIVOT);
    (x + delta * FILMIC_CONTRAST_STRENGTH).clamp(0.0, 1.0)
}

/// CPU mirror of WGSL `apply_filmic_contrast_s_curve` including the shadow-cool / highlight-warm
/// red contrast split (`FILMIC_WARM_COOL_SPLIT`) and live-tune `contrast_scale` / `saturation_scale`
/// multipliers (**UNVERIFIED** live calibration).
pub fn eval_filmic_contrast_s_curve_rgb(
    c: [f32; 3],
    contrast_scale: f32,
    saturation_scale: f32,
) -> [f32; 3] {
    let cs = if contrast_scale.is_finite() {
        contrast_scale.clamp(0.0, 2.0)
    } else {
        1.0
    };
    let sat = if saturation_scale.is_finite() {
        saturation_scale.clamp(0.0, 2.5)
    } else {
        1.0
    };
    let base_s = FILMIC_CONTRAST_STRENGTH * cs;
    let split_s = [
        (base_s * (1.0 + FILMIC_WARM_COOL_SPLIT)).min(1.68),
        base_s.min(1.56),
        base_s.min(1.56),
    ];
    let mut out = [0.0f32; 3];
    for i in 0..3 {
        let x = if c[i].is_finite() {
            c[i].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let delta = x * (1.0 - x) * (x - FILMIC_CONTRAST_PIVOT);
        out[i] = (x + delta * split_s[i]).clamp(0.0, 1.0);
    }
    if (sat - 1.0).abs() > 1e-4 {
        let luma = 0.3 * out[0] + 0.59 * out[1] + 0.11 * out[2];
        for ch in &mut out {
            *ch = (luma + (*ch - luma) * sat).clamp(0.0, 1.0);
        }
    }
    out
}

/// CPU mirror of the WGSL exact BL2 dynamic `Tonemapper_Customizable` + `FLUTBlender` grading
/// chain (converted to linear for `Rgba8UnormSrgb` swapchain output via exact IEC sRGB-to-linear
/// transfer, with zero invented post-LUT filmic contrast S-curve).
pub fn eval_tonemap_and_grade_rgb(linear_rgb: [f32; 3], config: &PostProcessConfig) -> [f32; 3] {
    let exp = config.effective_hdr_exposure();
    let tm_scale = config.effective_tonemapper_scale();
    let tm_range = config.effective_tonemapper_range();
    let tm_toe = config.effective_tonemapper_toe_factor();
    let c0 = [
        eval_tonemap_customizable_channel_params(linear_rgb[0] * exp, tm_scale, tm_range, tm_toe),
        eval_tonemap_customizable_channel_params(linear_rgb[1] * exp, tm_scale, tm_range, tm_toe),
        eval_tonemap_customizable_channel_params(linear_rgb[2] * exp, tm_scale, tm_range, tm_toe),
    ];
    let c4 = eval_flut_blender_grade_gamma(c0, &config.settings);
    [
        srgb_to_linear_exact_f32(c4[0]),
        srgb_to_linear_exact_f32(c4[1]),
        srgb_to_linear_exact_f32(c4[2]),
    ]
}

/// CPU mirror of the WGSL exact BL2 dynamic `Tonemapper_Customizable` + `FLUTBlender` grading
/// chain for sky pixels (`d_c <= 1e-6`, using [`PostProcessConfig::effective_sky_exposure`])
/// converted to linear for `Rgba8UnormSrgb` output via exact IEC sRGB-to-linear transfer.
pub fn eval_tonemap_and_grade_sky_rgb(linear_rgb: [f32; 3], config: &PostProcessConfig) -> [f32; 3] {
    let exp = config.effective_sky_exposure();
    let tm_scale = config.effective_tonemapper_scale();
    let tm_range = config.effective_tonemapper_range();
    let tm_toe = config.effective_tonemapper_toe_factor();
    let c0 = [
        eval_tonemap_customizable_channel_params(linear_rgb[0] * exp, tm_scale, tm_range, tm_toe),
        eval_tonemap_customizable_channel_params(linear_rgb[1] * exp, tm_scale, tm_range, tm_toe),
        eval_tonemap_customizable_channel_params(linear_rgb[2] * exp, tm_scale, tm_range, tm_toe),
    ];
    let c4 = eval_flut_blender_grade_gamma(c0, &config.settings);
    [
        srgb_to_linear_exact_f32(c4[0]),
        srgb_to_linear_exact_f32(c4[1]),
        srgb_to_linear_exact_f32(c4[2]),
    ]
}

/// Packs `SsaoParams` (`32` bytes) for the half-resolution reverse-Z SSAO pass (`fs_ssao_half`).
pub fn pack_ssao_params(
    full_size: (u32, u32),
    half_size: (u32, u32),
    near_plane: f32,
    ssao_strength: f32,
) -> [u8; SSAO_PARAMS_BYTES as usize] {
    let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
    let words = [
        full_size.0.max(1) as f32,
        full_size.1.max(1) as f32,
        finite(near_plane, 10.0).clamp(1e-4, 10_000.0),
        finite(ssao_strength, DEFAULT_SSAO_STRENGTH).clamp(0.0, 1.0),
        half_size.0.max(1) as f32,
        half_size.1.max(1) as f32,
        0.0,
        0.0,
    ];
    let mut out = [0u8; SSAO_PARAMS_BYTES as usize];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// Packs `BloomParams` (`32` bytes) for Pass 1 (bright extract + downsample) or Passes 2 & 3 (blur).
pub fn pack_bloom_params(
    src_size: (u32, u32),
    threshold: f32,
    knee: f32,
    direction: [f32; 2],
    exposure_gain: f32,
    max_bright: f32,
) -> [u8; BLOOM_PARAMS_BYTES as usize] {
    let inv_w = 1.0 / src_size.0.max(1) as f32;
    let inv_h = 1.0 / src_size.1.max(1) as f32;
    let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
    let words = [
        inv_w,
        inv_h,
        finite(threshold, 1.0).max(0.1),
        finite(knee, 0.45).max(0.01),
        finite(direction[0], 0.0),
        finite(direction[1], 0.0),
        finite(exposure_gain, 1.0).clamp(0.0, 8.0),
        finite(max_bright, 8.0).clamp(1.0, 64.0),
    ];
    let mut out = [0u8; BLOOM_PARAMS_BYTES as usize];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// Projects a world-space unit direction pointing toward the sun (`dir_toward_sun`) through
/// `view_proj` into screen-space UV (`[0, 1]^2`, top-left origin matching `vs_resolve`) and
/// `view_dot_sun = dot(camera_forward, dir_toward_sun)` in `(0, 1]`.
///
/// Returns `None` when `dir_toward_sun` or `view_proj` contains non-finite values, when
/// `dir_toward_sun` has zero length, or when the sun lies behind or perpendicular to the camera
/// (`clip.w <= 1e-4`).
pub fn project_sun_direction_to_screen(
    dir_toward_sun: [f32; 3],
    view_proj: &Mat4,
) -> Option<([f32; 2], f32)> {
    if !view_proj.is_finite() || !dir_toward_sun.iter().all(|v| v.is_finite()) {
        return None;
    }
    let len_sq = f64::from(dir_toward_sun[0]) * f64::from(dir_toward_sun[0])
        + f64::from(dir_toward_sun[1]) * f64::from(dir_toward_sun[1])
        + f64::from(dir_toward_sun[2]) * f64::from(dir_toward_sun[2]);
    if !len_sq.is_finite() || len_sq <= 1e-10 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let d = [
        (f64::from(dir_toward_sun[0]) * inv) as f32,
        (f64::from(dir_toward_sun[1]) * inv) as f32,
        (f64::from(dir_toward_sun[2]) * inv) as f32,
    ];
    let clip = view_proj.apply([d[0], d[1], d[2], 0.0]);
    if !clip.iter().all(|v| v.is_finite()) || clip[3] <= 1e-4 {
        return None;
    }
    let ndc_x = clip[0] / clip[3];
    let ndc_y = clip[1] / clip[3];
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    let u = ndc_x * 0.5 + 0.5;
    let v = 0.5 - ndc_y * 0.5;
    if !u.is_finite() || !v.is_finite() {
        return None;
    }
    Some(([u, v], clip[3].clamp(0.0, 1.0)))
}

/// Packs `LightShaftParams` (`48` bytes) for `@group(0) @binding(10)` in `fs_resolve`.
///
/// Outputs a disabled (`enabled_flag = 0.0`, exact 0.0 delta) uniform block whenever HDR is off,
/// `light_shafts_enabled` is false (e.g. integrated GPU profile), `light_shafts.enabled` is false,
/// `bloom_scale <= 0.0`, `radial_blur_percent <= 0.0`, or the camera is facing away from the sun
/// (`view_dot_sun <= 0.0`).
pub fn pack_light_shaft_params(
    config: &PostProcessConfig,
    view_proj: &Mat4,
) -> [u8; LIGHT_SHAFT_PARAMS_BYTES as usize] {
    if !config.effective_light_shafts_enabled() {
        return LightShaftParams::default().to_le_bytes();
    }
    let ls = config.light_shafts.sanitized();
    let sun_state = if let Some(dir) = config.light_shaft_sun_direction {
        project_sun_direction_to_screen(dir, view_proj)
    } else if config.light_shaft_sun_uv.iter().all(|v| v.is_finite())
        && config.light_shaft_view_dot_sun.is_finite()
        && config.light_shaft_view_dot_sun > 1e-4
    {
        Some((
            [
                config.light_shaft_sun_uv[0].clamp(-4.0, 5.0),
                config.light_shaft_sun_uv[1].clamp(-4.0, 5.0),
            ],
            config.light_shaft_view_dot_sun.clamp(0.0, 1.0),
        ))
    } else {
        None
    };
    let Some((sun_uv, view_dot_sun)) = sun_state else {
        return LightShaftParams::default().to_le_bytes();
    };
    if view_dot_sun <= 1e-4 {
        return LightShaftParams::default().to_le_bytes();
    }
    let params = LightShaftParams {
        sun_uv_dot_enabled: [
            sun_uv[0].clamp(-4.0, 5.0),
            sun_uv[1].clamp(-4.0, 5.0),
            view_dot_sun.clamp(0.0, 1.0),
            1.0,
        ],
        tint_bloom_scale: [
            ls.bloom_tint_rgb[0],
            ls.bloom_tint_rgb[1],
            ls.bloom_tint_rgb[2],
            ls.bloom_scale,
        ],
        depth_blur_dark_decay: [
            ls.occlusion_depth_range,
            (ls.radial_blur_percent / 100.0).clamp(0.0, 1.0),
            ls.occlusion_mask_darkness,
            LIGHT_SHAFT_DEFAULT_DECAY,
        ],
    };
    params.to_le_bytes()
}

/// Packs `ResolveParams` (`352` bytes) for the final HDR resolve pass using default-FOV [`InkParams`].
pub fn pack_resolve_params(
    size: (u32, u32),
    near_plane: f32,
    config: &PostProcessConfig,
    has_lut: bool,
) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
    let ink = InkParams::with_default_fov(size.0, size.1, near_plane, config.ink_strength);
    pack_resolve_params_with_ink(ink, config, has_lut)
}

/// Packs `ResolveParams` (`288` bytes) for the final HDR resolve pass with explicit [`InkParams`]
/// (carrying exact view-projection half-extents `inv_fx`/`inv_fy`, `near_plane`, comic ink weights,
/// optional [`InventoryBackdropParams`], optional [`DownPostProcessParams`], dual-fog ink dissolve
/// parameters, and integrated-GPU 4-tap fast ink flag).
pub fn pack_resolve_params_with_ink(
    ink: InkParams,
    config: &PostProcessConfig,
    has_lut: bool,
) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
    pack_resolve_params_with_ink_and_overrides(ink, config, has_lut, PostProcessLiveOverrides::default())
}

/// Packs `ResolveParams` (`288` bytes) combining [`InkParams`], [`PostProcessConfig`], and real-time
/// [`PostProcessLiveOverrides`] (`--live-tune`; **UNVERIFIED** host calibration).
pub fn pack_resolve_params_with_ink_and_overrides(
    ink: InkParams,
    config: &PostProcessConfig,
    has_lut: bool,
    overrides: PostProcessLiveOverrides,
) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
    let s = config.settings.sanitized();
    let ov = overrides.sanitized();
    let ink_ov = ov.ink_overrides.unwrap_or_default();
    let ink = ink_ov.apply_to_ink_params(ink);
    let bd = config.inventory_backdrop.sanitized();
    let down = config.down_post_process.sanitized();
    let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
    let hdr_flag = if config.hdr_enabled { 1.0 } else { 0.0 };
    let lut_flag = if config.hdr_enabled && has_lut { 1.0 } else { 0.0 };
    let ssao = if config.hdr_enabled && config.ssao_enabled {
        ov.ssao_strength
            .unwrap_or_else(|| finite(config.ssao_strength, DEFAULT_SSAO_STRENGTH).clamp(0.0, 1.0))
            .clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bloom_scale = if config.hdr_enabled && config.bloom_enabled {
        ov.bloom_intensity
            .unwrap_or_else(|| config.effective_bloom_composite_scale())
            .clamp(0.0, 2.0)
    } else {
        0.0
    };
    let exp_mul = ov.resolved_exposure_scale();
    let hdr_exp = (config.effective_hdr_exposure() * exp_mul).clamp(0.05, 12.0);
    let sky_exp = (config.effective_sky_exposure() * exp_mul).clamp(0.05, 12.0);
    let tm_scale = config.effective_tonemapper_scale();
    let tm_range = config.effective_tonemapper_range();
    let tm_toe = config.effective_tonemapper_toe_factor();
    let (tm_a, tm_b, tm_z) = compute_bl2_tonemapper_constants(tm_scale, tm_range);
    let bloom_screen_blend = config.effective_bloom_screen_blend_threshold();
    let vig_enabled = if config.vignette_enabled { 1.0 } else { 0.0 };
    let vig_color = [
        finite(config.vignette_color[0], BL2_VIGNETTE_COLOR[0]).clamp(0.0, 8.0),
        finite(config.vignette_color[1], BL2_VIGNETTE_COLOR[1]).clamp(0.0, 8.0),
        finite(config.vignette_color[2], BL2_VIGNETTE_COLOR[2]).clamp(0.0, 8.0),
    ];
    let vig_brightness = finite(config.vignette_brightness, BL2_VIGNETTE_BRIGHTNESS).clamp(0.0, 1.0);
    let ink_pre_fog = if config.ink_applied_pre_fog { 1.0 } else { 0.0 };
    let bd_enabled = if bd.enabled { 1.0 } else { 0.0 };
    let bd_glass_alpha = if bd.glass_enabled {
        bd.glass_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bd_inspect = if bd.inspect_mode { 1.0 } else { 0.0 };
    let ink_fog_density = if config.ink_fog_density.is_finite() && config.ink_fog_density > 0.0 {
        config.ink_fog_density.clamp(0.0, 0.01)
    } else {
        0.0
    };
    let raw_sec_density = if config.secondary_fog_ink_density.is_finite()
        && config.secondary_fog_ink_density > 0.0
    {
        config.secondary_fog_ink_density.clamp(0.0, 0.01)
    } else {
        0.0
    };
    let raw_sec_max_op = if config.secondary_fog_ink_max_opacity.is_finite()
        && config.secondary_fog_ink_max_opacity > 0.0
    {
        config.secondary_fog_ink_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (sec_density, sec_start, sec_max_op) = if raw_sec_density > 1e-6 && raw_sec_max_op > 1e-6 {
        let start = if config.secondary_fog_ink_start.is_finite()
            && config.secondary_fog_ink_start > 0.0
        {
            config.secondary_fog_ink_start.clamp(0.0, FOG_INK_MAX_DEPTH_UU)
        } else {
            0.0
        };
        (raw_sec_density, start, raw_sec_max_op)
    } else {
        (0.0, 0.0, 0.0)
    };
    let fast_ink_flag = if config.fast_ink_4tap { 1.0 } else { 0.0 };
    let (lin_start, lin_end, lin_weight) = resolve_fog_ink_dissolve_params(
        ink_fog_density,
        config.linear_fog_ink_start,
        config.linear_fog_ink_end,
    );
    let (ink_fade_start, ink_fade_end) = ink_ov.resolved_far_fade_range();
    let world_dof_active = config.effective_world_dof_active();
    let world_dof_flag = if world_dof_active { 1.0 } else { 0.0 };
    let world_dof_far_span =
        world_dof_far_transition_span_uu(s.dof_focus_distance, s.dof_focus_inner_radius);
    let params = ResolveParams {
        size_near_ink: [ink.width as f32, ink.height as f32, ink.near_plane, ink.strength],
        flags: [hdr_flag, lut_flag, ssao, bloom_scale],
        bloom_tint_exp: [s.bloom_tint[0], s.bloom_tint[1], s.bloom_tint[2], hdr_exp],
        grade_params: [tm_scale, s.desaturation, sky_exp, ink_fog_density],
        shadows: [s.shadows[0], s.shadows[1], s.shadows[2], s.colorize[0]],
        mid_tones: [s.mid_tones[0], s.mid_tones[1], s.mid_tones[2], s.colorize[1]],
        high_lights: [s.high_lights[0], s.high_lights[1], s.high_lights[2], s.colorize[2]],
        ink_proj_weights: [ink.inv_fx, ink.inv_fy, ink.normal_weight, ink.detail_weight],
        backdrop_flags: [bd_enabled, bd_glass_alpha, bd_inspect, bd.glass_opacity],
        backdrop_grade: [bd.world_gain, bd.desaturation, bd.vignette_strength, bd.blur_strength],
        down_grade: [
            down.world_gain,
            down.desaturation,
            down.tunnel_vignette,
            down.blur_strength,
        ],
        down_edge: [
            down.edge_tint_rgb[0],
            down.edge_tint_rgb[1],
            down.edge_tint_rgb[2],
            down.edge_tint_strength,
        ],
        down_flash: [
            down.flash_rgb[0],
            down.flash_rgb[1],
            down.flash_rgb[2],
            down.flash_alpha,
        ],
        down_tunnel: [
            down.new_u_tunnel_alpha,
            down.new_u_tunnel_time,
            down.rerez_flash_alpha,
            vig_enabled,
        ],
        fog_ink_secondary: [sec_density, sec_start, sec_max_op, fast_ink_flag],
        fog_ink_dissolve: [lin_start, lin_end, lin_weight, ink_pre_fog],
        live_grade: [
            ov.resolved_contrast(),
            ov.resolved_saturation(),
            tm_toe,
            bloom_screen_blend,
        ],
        live_ink: [
            ink_ov.resolved_depth_threshold_scale(),
            ink_ov.resolved_normal_threshold_scale(),
            ink_fade_start,
            ink_fade_end,
        ],
        tonemap_abz_s: [tm_a, tm_b, tm_z, tm_scale],
        vignette_params: [vig_color[0], vig_color[1], vig_color[2], vig_brightness],
        world_dof_params_0: [
            world_dof_flag,
            s.dof_focus_distance,
            s.dof_focus_inner_radius,
            s.dof_falloff_exponent,
        ],
        world_dof_params_1: [
            s.dof_max_far_blur_amount,
            s.dof_max_near_blur_amount,
            s.dof_blur_kernel_size,
            world_dof_far_span,
        ],
    };
    params.to_le_bytes()
}

/// Resolution-dependent offscreen textures and bind groups owned by [`PostProcessPass`].
struct Targets {
    width: u32,
    height: u32,
    bloom_width: u32,
    bloom_height: u32,
    bloom_wide_width: u32,
    bloom_wide_height: u32,
    ssao_width: u32,
    ssao_height: u32,
    scene_color: wgpu::TextureView,
    scene_depth: wgpu::TextureView,
    bloom_a: wgpu::TextureView,
    bloom_b: wgpu::TextureView,
    bloom_wide_a: wgpu::TextureView,
    bloom_wide_b: wgpu::TextureView,
    dof_a: wgpu::TextureView,
    dof_b: wgpu::TextureView,
    ssao_view: wgpu::TextureView,
    bright_group: wgpu::BindGroup,
    blur_h_group: wgpu::BindGroup,
    blur_v_group: wgpu::BindGroup,
    bloom_wide_down_group: wgpu::BindGroup,
    bloom_wide_blur_h_group: wgpu::BindGroup,
    bloom_wide_blur_v_group: wgpu::BindGroup,
    bloom_wide_combine_group: wgpu::BindGroup,
    dof_down_group: wgpu::BindGroup,
    dof_blur_h_group: wgpu::BindGroup,
    dof_blur_v_group: wgpu::BindGroup,
    ssao_group: wgpu::BindGroup,
    resolve_group: wgpu::BindGroup,
}

/// Cached viewmodel-depth resolve bind group keyed by `(targets_gen, vm_depth_gen, vm_depth_view)`
/// so steady-state frames avoid per-frame `device.create_bind_group` allocations. Holding a cloned
/// `wgpu::TextureView` keeps its underlying refcounted handle alive until evicted so handle
/// equality (`==`) cannot suffer ABA reuse.
struct CachedVmResolveGroup {
    targets_gen: u64,
    vm_depth_gen: Option<u64>,
    vm_depth_view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

/// Fullscreen HDR post-processing pipeline (`Rgba16Float` scene target -> quarter-res separable
/// Gaussian bloom + optional quarter-res inventory DOF blur + half-res reverse-Z SSAO -> bilateral
/// SSAO upsample + shadow-preserving filmic tonemap + BL2 colour grading/LUT + comic ink -> swapchain).
pub struct PostProcessPass {
    output_format: wgpu::TextureFormat,
    config: PostProcessConfig,
    live_overrides: PostProcessLiveOverrides,
    has_lut: bool,
    has_cooked_vignette: bool,
    linear_sampler: wgpu::Sampler,
    lut_view: wgpu::TextureView,
    vignette_view: wgpu::TextureView,
    empty_vm_depth: wgpu::TextureView,
    bloom_layout: wgpu::BindGroupLayout,
    ssao_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    bright_pipeline: wgpu::RenderPipeline,
    dof_downsample_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    bloom_combine_pipeline: wgpu::RenderPipeline,
    ssao_pipeline: wgpu::RenderPipeline,
    resolve_pipeline: wgpu::RenderPipeline,
    bright_params: wgpu::Buffer,
    blur_h_params: wgpu::Buffer,
    blur_v_params: wgpu::Buffer,
    bloom_wide_down_params: wgpu::Buffer,
    bloom_wide_blur_h_params: wgpu::Buffer,
    bloom_wide_blur_v_params: wgpu::Buffer,
    bloom_wide_combine_params: wgpu::Buffer,
    dof_down_params: wgpu::Buffer,
    dof_blur_h_params: wgpu::Buffer,
    dof_blur_v_params: wgpu::Buffer,
    ssao_params: wgpu::Buffer,
    resolve_params: wgpu::Buffer,
    light_shaft_params: wgpu::Buffer,
    last_bloom_pass_count: u32,
    last_dof_pass_count: u32,
    last_ssao_pass_count: u32,
    integrated_gpu_profile: bool,
    world_dof_suppressed: bool,
    targets_gen: u64,
    targets: Option<Targets>,
    cached_vm_resolve: Option<CachedVmResolveGroup>,
    vm_resolve_bind_group_creations: u64,
    global_sm3: Option<crate::global_sm3::GlobalSm3PostRuntime>,
    global_sm3_lut_view: Option<wgpu::TextureView>,
    last_baked_lut_key: Option<[u32; 13]>,
}

impl PostProcessPass {
    /// Creates the post-process pipelines targeting `output_format` (must be an 8-bit RGBA/BGRA
    /// format accepted by [`capture_order`]).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        if capture_order(output_format).is_none() {
            return Err(format!("unsupported post-process output format {output_format:?}"));
        }
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("postprocess linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let identity = identity_lut_256x16_rgba();
        let lut_view = upload_lut_256x16(device, queue, &identity);
        let analytic_vig = analytic_vignette_gray_256x128_rgba();
        let vignette_view = upload_vignette_rgba(
            device,
            queue,
            VIGNETTE_WIDTH,
            VIGNETTE_HEIGHT,
            &analytic_vig,
        );

        // Internal 1x1 zero-cleared reverse-Z Depth32Float fallback bound at slot 8 whenever no
        // foreground viewmodel depth view is supplied (keeps all existing callers working unchanged).
        let empty_vm_depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("postprocess empty vm depth"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let empty_vm_depth = empty_vm_depth_tex.create_view(&Default::default());
        {
            let mut clear_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("postprocess clear empty vm depth"),
            });
            let _clear_pass = clear_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear empty vm depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &empty_vm_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            drop(_clear_pass);
            queue.submit([clear_enc.finish()]);
        }

        let bloom_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess bloom shader"),
            source: wgpu::ShaderSource::Wgsl(BLOOM_SHADER.into()),
        });
        let ssao_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess ssao shader"),
            source: wgpu::ShaderSource::Wgsl(SSAO_SHADER.into()),
        });
        let resolve_wgsl = resolve_shader_wgsl_for_format(output_format.is_srgb());
        let resolve_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess resolve shader"),
            source: wgpu::ShaderSource::Wgsl(resolve_wgsl.into()),
        });

        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("postprocess bloom"),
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
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let bloom_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("postprocess bloom"),
            bind_group_layouts: &[Some(&bloom_layout)],
            immediate_size: 0,
        });

        let make_bloom_pipeline = |label: &str, entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&bloom_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &bloom_shader,
                    entry_point: Some("vs_full"),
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
                    module: &bloom_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let bright_pipeline = make_bloom_pipeline("postprocess bloom bright", "fs_bright_downsample");
        let dof_downsample_pipeline =
            make_bloom_pipeline("postprocess dof downsample", "fs_copy_downsample");
        let blur_pipeline = make_bloom_pipeline("postprocess bloom blur", "fs_blur");
        let bloom_combine_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("postprocess bloom wide combine"),
                layout: Some(&bloom_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &bloom_shader,
                    entry_point: Some("vs_full"),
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
                    module: &bloom_shader,
                    entry_point: Some("fs_bloom_upsample_add"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::REPLACE,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });

        let ssao_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("postprocess ssao"),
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
        });
        let ssao_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("postprocess ssao"),
            bind_group_layouts: &[Some(&ssao_layout)],
            immediate_size: 0,
        });
        let ssao_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("postprocess ssao half"),
            layout: Some(&ssao_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &ssao_shader,
                entry_point: Some("vs_ssao"),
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
                module: &ssao_shader,
                entry_point: Some("fs_ssao_half"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SSAO_TARGET_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("postprocess resolve"),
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
                        sample_type: wgpu::TextureSampleType::Depth,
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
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
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let resolve_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("postprocess resolve"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("postprocess resolve"),
            layout: Some(&resolve_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &resolve_shader,
                entry_point: Some("vs_resolve"),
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
                module: &resolve_shader,
                entry_point: Some("fs_resolve"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: output_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let make_uniform = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let bright_params = make_uniform("postprocess bloom bright params", BLOOM_PARAMS_BYTES);
        let blur_h_params = make_uniform("postprocess bloom blur h params", BLOOM_PARAMS_BYTES);
        let blur_v_params = make_uniform("postprocess bloom blur v params", BLOOM_PARAMS_BYTES);
        let bloom_wide_down_params =
            make_uniform("postprocess bloom wide down params", BLOOM_PARAMS_BYTES);
        let bloom_wide_blur_h_params =
            make_uniform("postprocess bloom wide blur h params", BLOOM_PARAMS_BYTES);
        let bloom_wide_blur_v_params =
            make_uniform("postprocess bloom wide blur v params", BLOOM_PARAMS_BYTES);
        let bloom_wide_combine_params =
            make_uniform("postprocess bloom wide combine params", BLOOM_PARAMS_BYTES);
        let dof_down_params = make_uniform("postprocess dof downsample params", BLOOM_PARAMS_BYTES);
        let dof_blur_h_params = make_uniform("postprocess dof blur h params", BLOOM_PARAMS_BYTES);
        let dof_blur_v_params = make_uniform("postprocess dof blur v params", BLOOM_PARAMS_BYTES);
        let ssao_params = make_uniform("postprocess ssao params", SSAO_PARAMS_BYTES);
        let resolve_params = make_uniform("postprocess resolve params", RESOLVE_PARAMS_BYTES);
        let light_shaft_params =
            make_uniform("postprocess light shaft params", LIGHT_SHAFT_PARAMS_BYTES);
        queue.write_buffer(&light_shaft_params, 0, &LightShaftParams::default().to_le_bytes());

        let mut config = PostProcessConfig::default();
        if let Some(scale) = env_render_scale_override() {
            config.render_scale = scale;
        }

        Ok(Self {
            output_format,
            config,
            live_overrides: PostProcessLiveOverrides::default(),
            has_lut: false,
            has_cooked_vignette: false,
            linear_sampler,
            lut_view,
            vignette_view,
            empty_vm_depth,
            bloom_layout,
            ssao_layout,
            resolve_layout,
            bright_pipeline,
            dof_downsample_pipeline,
            blur_pipeline,
            bloom_combine_pipeline,
            ssao_pipeline,
            resolve_pipeline,
            bright_params,
            blur_h_params,
            blur_v_params,
            bloom_wide_down_params,
            bloom_wide_blur_h_params,
            bloom_wide_blur_v_params,
            bloom_wide_combine_params,
            dof_down_params,
            dof_blur_h_params,
            dof_blur_v_params,
            ssao_params,
            resolve_params,
            light_shaft_params,
            last_bloom_pass_count: 0,
            last_dof_pass_count: 0,
            last_ssao_pass_count: 0,
            integrated_gpu_profile: false,
            world_dof_suppressed: false,
            targets_gen: 0,
            targets: None,
            cached_vm_resolve: None,
            vm_resolve_bind_group_creations: 0,
            global_sm3: None,
            global_sm3_lut_view: None,
            last_baked_lut_key: None,
        })
    }

    /// Attaches compiled BL2 `GlobalShaderCache-PC-D3D-SM3.bin` post-process pipelines
    /// (`GlobalSm3PostRuntime`) to this `PostProcessPass`, creating a GPU-rendered `256x16`
    /// `Rgba8Unorm` ColorGrading LUT target when `FLUTBlenderPixelShader<1>` is present.
    /// Returns the number of live GPU global SM3 passes compiled.
    pub fn attach_global_sm3(
        &mut self,
        device: &wgpu::Device,
        lib: &crate::global_sm3::GlobalSm3Library,
    ) -> usize {
        let rt = crate::global_sm3::GlobalSm3PostRuntime::build_on_device(
            device,
            lib,
            SCENE_HDR_FORMAT,
        );
        let count = rt.gpu_passes.len();
        if rt.has_lut_blender() {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("postprocess global_sm3 FLUTBlender 256x16"),
                size: wgpu::Extent3d {
                    width: LUT_WIDTH,
                    height: LUT_HEIGHT,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.global_sm3_lut_view = Some(tex.create_view(&wgpu::TextureViewDescriptor::default()));
            self.last_baked_lut_key = None;
            // Rebuild resolve bind group so binding(3) samples the GPU-baked FLUTBlender LUT.
            self.targets = None;
            self.cached_vm_resolve = None;
        }
        self.global_sm3 = Some(rt);
        count
    }

    /// Returns `true` when BL2's compiled `GlobalShaderCache` post-process runtime is attached.
    pub fn has_global_sm3(&self) -> bool {
        self.global_sm3
            .as_ref()
            .is_some_and(|rt| !rt.gpu_passes.is_empty())
    }

    /// Returns `true` when live GPU-baked `FLUTBlenderPixelShader<1>` LUT shading is active
    /// (requires HDR enabled, attached `GlobalSm3PostRuntime` with `LutBlender`, and no authored
    /// 256x16 LUT texture overriding it).
    pub fn is_global_sm3_lut_active(&self) -> bool {
        self.config.hdr_enabled
            && !self.has_lut
            && self.global_sm3_lut_view.is_some()
            && self
                .global_sm3
                .as_ref()
                .is_some_and(|rt| rt.has_lut_blender())
    }

    /// Output swapchain/capture format this resolve pipeline targets.
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.output_format
    }

    /// Current post-process configuration.
    pub fn config(&self) -> &PostProcessConfig {
        &self.config
    }

    /// Mutable access to the current post-process configuration.
    pub fn config_mut(&mut self) -> &mut PostProcessConfig {
        &mut self.config
    }

    /// Updates the real-time `--live-tune` post-process & comic-ink overrides applied on every
    /// frame without rebuilding pipelines; pass [`PostProcessLiveOverrides::default()`] to revert
    /// cleanly to baseline settings (**UNVERIFIED** host live calibration).
    pub fn set_live_overrides(&mut self, overrides: PostProcessLiveOverrides) {
        self.live_overrides = overrides.sanitized();
    }

    /// Returns the currently active real-time `--live-tune` overrides.
    pub fn live_overrides(&self) -> PostProcessLiveOverrides {
        self.live_overrides
    }

    /// Clears all real-time `--live-tune` overrides back to baseline defaults.
    pub fn clear_live_overrides(&mut self) {
        self.live_overrides = PostProcessLiveOverrides::default();
    }

    /// Returns the default composite HDR resolve WGSL source matching this pass's `output_format`
    /// (suitable as a live-reload template for [`Self::reload_composite_shader_wgsl`]).
    pub fn default_composite_shader_wgsl(&self) -> String {
        resolve_shader_wgsl_for_format(self.output_format.is_srgb())
    }

    /// Hot-reloads the fullscreen composite resolve pipeline from `wgsl_source` (`vs_resolve` /
    /// `fs_resolve` targeting [`Self::output_format`]) inside `wgpu` validation + internal error
    /// scopes so broken WGSL NEVER panics and NEVER disrupts the currently working pipeline
    /// (**UNVERIFIED** host live-tune utility).
    pub fn reload_composite_shader_wgsl(
        &mut self,
        device: &wgpu::Device,
        wgsl_source: &str,
    ) -> Result<(), String> {
        if wgsl_source.trim().is_empty() {
            return Err("composite WGSL source is empty".into());
        }
        let internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess resolve shader (reloaded)"),
            source: wgpu::ShaderSource::Wgsl(wgsl_source.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("postprocess resolve (reloaded)"),
            bind_group_layouts: &[Some(&self.resolve_layout)],
            immediate_size: 0,
        });
        let candidate = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("postprocess resolve (reloaded)"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_resolve"),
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
                entry_point: Some("fs_resolve"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.output_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let validation_err = crate::executor::block_on(validation_scope.pop());
        let internal_err = crate::executor::block_on(internal_scope.pop());
        if let Some(err) = validation_err {
            return Err(format!("WGSL validation error: {err}"));
        }
        if let Some(err) = internal_err {
            return Err(format!("WGSL internal error: {err}"));
        }
        self.resolve_pipeline = candidate;
        Ok(())
    }

    /// Current Inventory / Compare / Inspect backdrop configuration.
    pub fn inventory_backdrop(&self) -> InventoryBackdropParams {
        self.config.inventory_backdrop
    }

    /// Updates the Inventory / Compare / Inspect backdrop configuration (`InventoryBackdropParams::disabled()`
    /// incurs zero cost in `fs_resolve` and executes zero DOF passes while the inventory is closed).
    pub fn set_inventory_backdrop(&mut self, backdrop: InventoryBackdropParams) {
        self.config.inventory_backdrop = backdrop.sanitized();
    }

    /// Current FFYL / bleed-out / Second Wind / New-U GPU post-process parameters.
    pub fn down_post_process(&self) -> DownPostProcessParams {
        self.config.down_post_process
    }

    /// Updates the FFYL / bleed-out / Second Wind / New-U GPU post-process parameters
    /// (`DownPostProcessParams::default()` incurs zero pixel cost in `fs_resolve` and executes
    /// zero DOF passes while healthy).
    pub fn set_down_post_process(&mut self, params: DownPostProcessParams) {
        self.config.down_post_process = params.sanitized();
    }

    /// Sets active primary volumetric/height fog density (`1/uu`) for dissolving distant comic ink
    /// outlines into heavy fog (`0.0` disables; **UNVERIFIED**).
    pub fn set_ink_fog_density(&mut self, density: f32) {
        self.config.ink_fog_density = if density.is_finite() && density > 0.0 {
            density.clamp(0.0, 0.01)
        } else {
            0.0
        };
    }

    /// Sets optional secondary stacked height-fog ink dissolve parameters (`density` in `1/uu`,
    /// `start_uu` in UE3 uu with effective foreground floor [`FOG_INK_FOREGROUND_PROTECT_UU`], and
    /// Beer-Lambert `max_opacity` in `0.0..=1.0`; passing `density <= 0.0` or `max_opacity <= 0.0`
    /// disables secondary fog ink dissolve; **UNVERIFIED**).
    pub fn set_secondary_fog_ink_params(&mut self, density: f32, start_uu: f32, max_opacity: f32) {
        if density.is_finite()
            && density > 0.0
            && max_opacity.is_finite()
            && max_opacity > 0.0
        {
            self.config.secondary_fog_ink_density = density.clamp(0.0, 0.01);
            self.config.secondary_fog_ink_start = if start_uu.is_finite() && start_uu > 0.0 {
                start_uu.clamp(0.0, FOG_INK_MAX_DEPTH_UU)
            } else {
                0.0
            };
            self.config.secondary_fog_ink_max_opacity = max_opacity.clamp(0.0, 1.0);
        } else {
            self.config.secondary_fog_ink_density = 0.0;
            self.config.secondary_fog_ink_start = 0.0;
            self.config.secondary_fog_ink_max_opacity = 0.0;
        }
    }

    /// Current secondary fog ink dissolve parameters `(density, start_uu, max_opacity)`.
    pub fn secondary_fog_ink_params(&self) -> (f32, f32, f32) {
        if self.config.secondary_fog_ink_density > 0.0
            && self.config.secondary_fog_ink_max_opacity > 0.0
        {
            (
                self.config.secondary_fog_ink_density,
                self.config.secondary_fog_ink_start,
                self.config.secondary_fog_ink_max_opacity,
            )
        } else {
            (0.0, 0.0, 0.0)
        }
    }

    /// Sets optional far-distance linear horizon ink dissolve range `(start_uu, end_uu)` so
    /// distant ridges dissolve cleanly even when exponential fog density is `0.0` (e.g.
    /// `SouthernShelf_P`; passing `end_uu <= start_uu` or `end_uu <= 0.0` disables explicit far
    /// dissolve; **UNVERIFIED**).
    pub fn set_fog_ink_far_dissolve(&mut self, start_uu: f32, end_uu: f32) {
        if start_uu.is_finite() && end_uu.is_finite() && end_uu > start_uu && end_uu > 1e-3 {
            let start = start_uu.clamp(0.0, FOG_INK_MAX_DEPTH_UU);
            let end = end_uu.clamp(0.0, FOG_INK_MAX_DEPTH_UU);
            if end > start {
                self.config.linear_fog_ink_start = start;
                self.config.linear_fog_ink_end = end;
                return;
            }
        }
        self.config.linear_fog_ink_start = 0.0;
        self.config.linear_fog_ink_end = 0.0;
    }

    /// Current explicit far-distance linear horizon ink dissolve range `(start_uu, end_uu)`.
    pub fn fog_ink_far_dissolve(&self) -> (f32, f32) {
        if self.config.linear_fog_ink_end > self.config.linear_fog_ink_start
            && self.config.linear_fog_ink_end > 1e-3
        {
            (self.config.linear_fog_ink_start, self.config.linear_fog_ink_end)
        } else {
            (0.0, 0.0)
        }
    }

    /// Enables or disables the fast 4-tap cardinal cross Sobel comic ink path (`true` halves depth
    /// texture bandwidth on integrated GPUs; `false` restores full 8-tap Sobel; **UNVERIFIED**).
    pub fn set_fast_ink_4tap(&mut self, enabled: bool) {
        self.config.fast_ink_4tap = enabled;
    }

    /// Whether the fast 4-tap cardinal cross Sobel comic ink path is active.
    pub fn fast_ink_4tap(&self) -> bool {
        self.config.fast_ink_4tap
    }

    /// Sets the internal 3D render scale (clamped to `0.5..=1.0`; non-finite falls back to `1.0`;
    /// **UNVERIFIED** host performance setting).
    pub fn set_render_scale(&mut self, scale: f32) {
        self.config.render_scale = if scale.is_finite() {
            scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE)
        } else {
            DEFAULT_RENDER_SCALE
        };
    }

    /// Current effective internal 3D render scale in `0.5..=1.0`.
    pub fn render_scale(&self) -> f32 {
        if self.config.render_scale.is_finite() {
            self.config
                .render_scale
                .clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE)
        } else {
            DEFAULT_RENDER_SCALE
        }
    }

    /// Enables or disables the half-resolution reverse-Z SSAO pass (`false` skips the SSAO render
    /// pass and forces `ssao_strength = 0.0` during resolve; **UNVERIFIED** host performance setting).
    pub fn set_ssao_enabled(&mut self, enabled: bool) {
        self.config.ssao_enabled = enabled;
    }

    /// Whether the half-resolution reverse-Z SSAO pass is enabled.
    pub fn ssao_enabled(&self) -> bool {
        self.config.ssao_enabled
    }

    /// Sets the host half-resolution reverse-Z SSAO strength (clamped to `0.0..=1.0`; non-finite
    /// falls back to [`DEFAULT_SSAO_STRENGTH`]; setting `0.0` cleanly skips the SSAO pass with
    /// zero shadow darkening; **UNVERIFIED** host setting).
    pub fn set_ssao_strength(&mut self, strength: f32) {
        self.config.ssao_strength = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            DEFAULT_SSAO_STRENGTH
        };
    }

    /// Current effective host SSAO strength in `0.0..=1.0` (`0.0` when SSAO is disabled).
    pub fn ssao_strength(&self) -> f32 {
        if !self.config.ssao_enabled {
            return 0.0;
        }
        if self.config.ssao_strength.is_finite() {
            self.config.ssao_strength.clamp(0.0, 1.0)
        } else {
            DEFAULT_SSAO_STRENGTH
        }
    }

    /// Enables or disables the quarter/eighth-resolution bloom chain (`false` skips all bloom
    /// render passes and forces `bloom_scale = 0.0` during resolve; **UNVERIFIED** host performance
    /// setting).
    pub fn set_bloom_enabled(&mut self, enabled: bool) {
        self.config.bloom_enabled = enabled;
    }

    /// Whether the bloom chain is enabled.
    pub fn bloom_enabled(&self) -> bool {
        self.config.bloom_enabled
    }

    /// Enables or disables the second `1/8`-resolution wide Gaussian bloom octave (`true` by
    /// default on desktop GPUs; `false` restricts bloom to the single `1/4`-resolution octave for
    /// fast-bloom / low-tier / integrated GPU profiles; **UNVERIFIED** host approximation).
    pub fn set_wide_bloom_enabled(&mut self, enabled: bool) {
        self.config.wide_bloom_enabled = enabled;
    }

    /// Whether the second `1/8`-resolution wide Gaussian bloom octave is enabled.
    pub fn wide_bloom_enabled(&self) -> bool {
        self.config.wide_bloom_enabled
    }

    /// Convenience low-spec / fast-bloom toggle (`true` disables the `1/8`-resolution wide bloom
    /// octave; `false` re-enables dual-octave wide bloom; **UNVERIFIED** host performance setting).
    pub fn set_fast_bloom(&mut self, fast: bool) {
        self.config.wide_bloom_enabled = !fast;
    }

    /// Whether fast single-octave (`1/4`-res only) bloom mode is active.
    pub fn fast_bloom(&self) -> bool {
        !self.config.wide_bloom_enabled
    }

    /// Updates the additive blend weight for the `1/8`-resolution wide bloom octave (clamped
    /// finite to `0.0..=MAX_BLOOM_WIDE_OCTAVE_WEIGHT`, fallback
    /// [`DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT`]; **UNVERIFIED** host approximation).
    pub fn set_wide_bloom_weight(&mut self, weight: f32) {
        self.config.wide_bloom_weight = if weight.is_finite() {
            weight.clamp(0.0, MAX_BLOOM_WIDE_OCTAVE_WEIGHT)
        } else {
            DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT
        };
    }

    /// Effective clamped `1/8`-resolution wide bloom octave blend weight (`0.0` when wide bloom is
    /// disabled).
    pub fn wide_bloom_weight(&self) -> f32 {
        self.config.effective_wide_bloom_weight()
    }

    /// Enables or disables distance-based World Depth-of-Field (`false` skips world DOF passes on
    /// low/integrated GPU profiles while keeping Inventory/FFYL/New-U blur intact; **UNVERIFIED**).
    pub fn set_world_dof_enabled(&mut self, enabled: bool) {
        self.config.world_dof_enabled = enabled;
    }

    /// Whether distance-based World Depth-of-Field is enabled by the performance profile.
    pub fn world_dof_enabled(&self) -> bool {
        self.config.world_dof_enabled
    }

    /// Enables or disables screen-space volumetric sun light shafts (`false` guarantees exact 0.0
    /// delta and zero cost on integrated/software GPU profiles; **UNVERIFIED**).
    pub fn set_light_shafts_enabled(&mut self, enabled: bool) {
        self.config.light_shafts_enabled = enabled;
    }

    /// Whether volumetric sun light shafts are enabled by the performance profile.
    pub fn light_shafts_enabled(&self) -> bool {
        self.config.light_shafts_enabled
    }

    /// Updates cooked volumetric sun light-shaft parameters (`Engine.LightShafts` /
    /// `Engine.LightShaftComponent`) with sanitized finite bounds.
    pub fn set_light_shafts(&mut self, settings: LightShaftSettings) {
        self.config.light_shafts = settings.sanitized();
    }

    /// Current volumetric sun light-shaft parameters.
    pub fn light_shafts(&self) -> &LightShaftSettings {
        &self.config.light_shafts
    }

    /// Sets the world-space unit vector pointing toward the sun / light-shaft source (projected
    /// through `view_proj` on every resolve call; `None` reverts to explicit screen-space sun
    /// coordinates from [`Self::set_light_shaft_screen_sun`]).
    pub fn set_light_shaft_sun_direction(&mut self, dir_toward_sun: Option<[f32; 3]>) {
        self.config.light_shaft_sun_direction =
            dir_toward_sun.filter(|d| d.iter().all(|v| v.is_finite()));
    }

    /// Sets explicit screen-space sun coordinates `sun_uv` (`[0, 1]^2`) and `view_dot_sun`
    /// (`dot(camera_forward, dir_toward_sun)` in `[0, 1]`; `<= 0.0` disables shafts with exact
    /// 0.0 delta), clearing any world-space direction override.
    pub fn set_light_shaft_screen_sun(&mut self, sun_uv: [f32; 2], view_dot_sun: f32) {
        self.config.light_shaft_sun_direction = None;
        self.config.light_shaft_sun_uv = [
            if sun_uv[0].is_finite() {
                sun_uv[0].clamp(-4.0, 5.0)
            } else {
                0.5
            },
            if sun_uv[1].is_finite() {
                sun_uv[1].clamp(-4.0, 5.0)
            } else {
                0.5
            },
        ];
        self.config.light_shaft_view_dot_sun = if view_dot_sun.is_finite() {
            view_dot_sun.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Applies the integrated/software GPU (`true`: `0.75x` internal 3D render scale unless
    /// overridden by `OW_RENDER_SCALE`, SSAO, world DOF, light shafts, and the 3-pass bloom chain
    /// skipped, fast 4-tap cardinal cross Sobel ink enabled while keeping BL2 tonemap, grading,
    /// and comic ink intact) or discrete GPU (`false`: `1.0x` unless overridden by
    /// `OW_RENDER_SCALE`, SSAO, world DOF, light shafts, bloom, and full 8-tap Sobel ink enabled)
    /// post-process profile (**UNVERIFIED** host performance profile).
    pub fn set_integrated_gpu_profile(&mut self, integrated: bool) {
        self.integrated_gpu_profile = integrated;
        let base_scale = if integrated {
            INTEGRATED_GPU_RENDER_SCALE
        } else {
            DEFAULT_RENDER_SCALE
        };
        self.config.render_scale = env_render_scale_override().unwrap_or(base_scale);
        self.config.ssao_enabled = !integrated;
        self.config.bloom_enabled = !integrated;
        self.config.wide_bloom_enabled = !integrated;
        self.config.world_dof_enabled = !integrated;
        self.config.light_shafts_enabled = !integrated;
        self.config.fast_ink_4tap = integrated;
    }

    /// Whether the integrated/software GPU fast profile is currently active on this pass
    /// (**UNVERIFIED** host performance profile).
    pub fn is_integrated_gpu_profile(&self) -> bool {
        self.integrated_gpu_profile
    }

    /// Suppresses distance-based World Depth-of-Field passes temporarily (for example during
    /// front-end menu fast mode) without mutating the underlying `world_dof_enabled` profile bit
    /// (**UNVERIFIED** host performance toggle).
    pub fn set_world_dof_suppressed(&mut self, suppressed: bool) {
        self.world_dof_suppressed = suppressed;
    }

    /// Whether distance-based World Depth-of-Field is currently suppressed.
    pub fn world_dof_suppressed(&self) -> bool {
        self.world_dof_suppressed
    }

    /// Enables or disables fast front-end menu mode (suppresses World DOF blur passes cleanly so
    /// zero DOF passes execute when UI backdrop blur is inactive; **UNVERIFIED** host toggle).
    pub fn set_fast_menu_mode(&mut self, enabled: bool) {
        self.world_dof_suppressed = enabled;
    }

    /// Whether fast front-end menu mode is currently enabled on this pass.
    pub fn fast_menu_mode(&self) -> bool {
        self.world_dof_suppressed
    }

    /// Pre-allocates or resizes offscreen HDR scene, SSAO, DOF, and dual-octave (`1/4` + `1/8`)
    /// bloom targets for a native `(width, height)` surface (safely clamped `>= 1x1` with zero
    /// panics on small or non-power-of-two sizes).
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (scene_w, scene_h) = scaled_size(width, height, self.render_scale());
        let _ = self.ensure_targets(device, scene_w, scene_h);
    }

    /// Current allocated offscreen HDR/depth scene texture dimensions, if initialized.
    pub fn scene_size(&self) -> Option<(u32, u32)> {
        self.targets.as_ref().map(|t| (t.width, t.height))
    }

    /// Current allocated `((quarter_w, quarter_h), (eighth_w, eighth_h))` dual-octave bloom
    /// target dimensions, if initialized.
    pub fn bloom_octave_sizes(&self) -> Option<((u32, u32), (u32, u32))> {
        self.targets
            .as_ref()
            .map(|t| ((t.bloom_width, t.bloom_height), (t.bloom_wide_width, t.bloom_wide_height)))
    }

    /// Number of bloom passes executed during the most recent resolve (`0` when disabled, `3` in
    /// single-octave fast-bloom mode, or `7` in dual-octave `1/4` + `1/8` wide-bloom mode).
    pub fn last_bloom_pass_count(&self) -> u32 {
        self.last_bloom_pass_count
    }

    /// Cumulative count of viewmodel-depth resolve `wgpu::BindGroup` allocations performed by this
    /// pass (remains constant across steady-state frames with an unchanged viewmodel depth view).
    pub fn vm_resolve_bind_group_creations(&self) -> u64 {
        self.vm_resolve_bind_group_creations
    }

    /// Explicitly drops any cached viewmodel-depth resolve bind group so the next frame with a
    /// viewmodel depth view rebuilds it.
    pub fn invalidate_vm_depth_cache(&mut self) {
        self.cached_vm_resolve = None;
    }

    /// Monotonic generation counter incremented whenever offscreen HDR scene color/depth targets
    /// are created or resized (`0` before the first [`Self::begin_scene`] call). Used by
    /// `SceneRenderer` to cache resize-invariant fullscreen pass bind groups without per-frame
    /// `create_bind_group` calls.
    pub fn targets_generation(&self) -> u64 {
        self.targets_gen
    }

    /// Number of quarter-resolution DOF passes executed during the most recent resolve (`0` or `3`).
    pub fn last_dof_pass_count(&self) -> u32 {
        self.last_dof_pass_count
    }

    #[cfg(test)]
    pub(crate) fn last_ssao_pass_count(&self) -> u32 {
        self.last_ssao_pass_count
    }

    /// Whether a decoded 256x16 colour-grading LUT texture is currently active.
    pub fn has_lut(&self) -> bool {
        self.has_lut
    }

    /// Marks whether world comic ink (`EdgeApply`) has already been applied pre-fog in linear HDR
    /// (before `HeightFog` in `render.rs`), preventing double-ink in `fs_resolve` while keeping
    /// foreground viewmodel ink active.
    pub fn set_ink_applied_pre_fog(&mut self, applied: bool) {
        self.config.ink_applied_pre_fog = applied;
    }

    /// Whether world comic ink is already applied pre-fog before `PostProcessPass` runs.
    pub fn ink_applied_pre_fog(&self) -> bool {
        self.config.ink_applied_pre_fog
    }

    /// Updates `Bloom_ScreenBlendThreshold` (default `2.0`, e.g. `10.0` in live `Sanctuary_P` /
    /// `Glacial_P`; clamped strictly finite `> 0.0` in `0.05..=64.0`).
    pub fn set_bloom_screen_blend_threshold(&mut self, threshold: f32) {
        let clamped = if threshold.is_finite() {
            threshold.clamp(MIN_BLOOM_SCREEN_BLEND_THRESHOLD, 64.0)
        } else {
            BL2_BLOOM_SCREEN_BLEND_THRESHOLD
        };
        self.config.bloom_screen_blend_threshold = clamped;
        self.config.settings.bloom_screen_blend_threshold = clamped;
    }

    /// Synchronizes active blended World Depth-of-Field (`bEnableDOF`, `DOF_*`) and
    /// `Bloom_ScreenBlendThreshold` fields from `settings` into `self.config` with zero heap
    /// allocations (clamped finite; `Bloom_ScreenBlendThreshold > 0.0`).
    pub fn set_world_dof_and_bloom_from_settings(&mut self, settings: &PostProcessSettings) {
        let s = settings.sanitized();
        let screen_blend = s
            .bloom_screen_blend_threshold
            .clamp(MIN_BLOOM_SCREEN_BLEND_THRESHOLD, 64.0);
        self.config.bloom_screen_blend_threshold = screen_blend;
        self.config.settings.bloom_screen_blend_threshold = screen_blend;
        self.config.settings.enable_dof = s.enable_dof;
        self.config.settings.dof_focus_distance = s.dof_focus_distance;
        self.config.settings.dof_focus_inner_radius = s.dof_focus_inner_radius;
        self.config.settings.dof_falloff_exponent = s.dof_falloff_exponent;
        self.config.settings.dof_max_near_blur_amount = s.dof_max_near_blur_amount;
        self.config.settings.dof_max_far_blur_amount = s.dof_max_far_blur_amount;
        self.config.settings.dof_blur_kernel_size = s.dof_blur_kernel_size;
    }

    /// Enables or disables BL2's pre-tonemap linear-HDR `Vignette_Gray` pass.
    pub fn set_vignette_enabled(&mut self, enabled: bool) {
        self.config.vignette_enabled = enabled;
    }

    /// Whether a cooked `Common_Textures.Gray.Vignette_Gray` texture has been uploaded (vs the
    /// analytic 256x128 fallback).
    pub fn has_cooked_vignette(&self) -> bool {
        self.has_cooked_vignette
    }

    /// Uploads a cooked `Vignette_Gray` `TextureAsset` (reverts to the analytic `256x128`
    /// fallback when `tex` is `None` or has no valid mip). Returns `true` when cooked data was uploaded.
    pub fn set_vignette_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: Option<&TextureAsset>,
    ) -> bool {
        if let Some(mip) = tex.and_then(|t| {
            t.mips.iter().find(|m| {
                m.width > 0
                    && m.height > 0
                    && usize::try_from(m.width)
                        .ok()
                        .zip(usize::try_from(m.height).ok())
                        .and_then(|(w, h)| w.checked_mul(h))
                        .and_then(|px| px.checked_mul(4))
                        .is_some_and(|expected| m.rgba.len() == expected)
            })
        }) {
            self.vignette_view =
                upload_vignette_rgba(device, queue, mip.width, mip.height, &mip.rgba);
            self.has_cooked_vignette = true;
        } else {
            let fallback = analytic_vignette_gray_256x128_rgba();
            self.vignette_view =
                upload_vignette_rgba(device, queue, VIGNETTE_WIDTH, VIGNETTE_HEIGHT, &fallback);
            self.has_cooked_vignette = false;
        }
        self.targets = None;
        self.cached_vm_resolve = None;
        self.has_cooked_vignette
    }

    /// Uploads a raw RGBA8 vignette mask texture directly (useful for cooked `Vignette_Gray` bytes
    /// or synthetic unit tests).
    pub fn set_vignette_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), String> {
        let expected = usize::try_from(width)
            .ok()
            .zip(usize::try_from(height).ok())
            .and_then(|(w, h)| w.checked_mul(h))
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| format!("vignette dimensions {width}x{height} overflow byte size"))?;
        if width == 0 || height == 0 || rgba.len() != expected {
            return Err(format!(
                "expected {expected} bytes for {width}x{height} RGBA8 vignette texture, got {}",
                rgba.len()
            ));
        }
        self.vignette_view = upload_vignette_rgba(device, queue, width, height, rgba);
        self.has_cooked_vignette = true;
        self.targets = None;
        self.cached_vm_resolve = None;
        Ok(())
    }

    /// Replaces the colour-grading LUT with a decoded 256x16 `TextureAsset` (or reverts to procedural
    /// grading when `lut` is `None` or not 256x16). Returns `true` if a 256x16 LUT was uploaded.
    pub fn set_lut(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lut: Option<&TextureAsset>,
    ) -> bool {
        if let Some(rgba) = lut.and_then(extract_lut_256x16_rgba) {
            self.lut_view = upload_lut_256x16(device, queue, rgba);
            self.has_lut = true;
        } else {
            let identity = identity_lut_256x16_rgba();
            self.lut_view = upload_lut_256x16(device, queue, &identity);
            self.has_lut = false;
        }
        // Rebuild resolve bind group on next frame so the updated LUT view is bound.
        self.targets = None;
        self.cached_vm_resolve = None;
        self.has_lut
    }

    /// Uploads a raw 256x16 RGBA8 colour-grading LUT directly (useful in synthetic tests).
    pub fn set_lut_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
    ) -> Result<(), String> {
        let expected = (LUT_WIDTH * LUT_HEIGHT * 4) as usize;
        if rgba.len() != expected {
            return Err(format!(
                "expected {expected} bytes for {LUT_WIDTH}x{LUT_HEIGHT} RGBA8 LUT, got {}",
                rgba.len()
            ));
        }
        self.lut_view = upload_lut_256x16(device, queue, rgba);
        self.has_lut = true;
        self.targets = None;
        self.cached_vm_resolve = None;
        Ok(())
    }

    /// Ensures the offscreen `Rgba16Float` HDR colour target, sampleable reverse-Z `Depth32Float`
    /// depth target, and quarter-res bloom ping-pong targets exist for `(width, height)` scaled by
    /// [`Self::render_scale`], returning `(scene_color_view, scene_depth_view)` for the main scene
    /// render pass.
    pub fn begin_scene(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::TextureView) {
        let (scene_w, scene_h) = scaled_size(width, height, self.render_scale());
        let t = self.ensure_targets(device, scene_w, scene_h);
        (t.scene_color.clone(), t.scene_depth.clone())
    }

    /// Encodes the multi-pass bloom (when HDR & bloom are active) and the final fullscreen resolve
    /// pass with an explicit per-frame [`InventoryBackdropParams`] override (restoring the previous
    /// stored backdrop setting afterwards so callers can opt in per frame without mutating config).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_resolve_with_backdrop(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        near_plane: f32,
        backdrop: InventoryBackdropParams,
    ) {
        self.encode_resolve_with_backdrop_and_vm_depth(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            near_plane,
            backdrop,
            None,
        );
    }

    /// [`Self::encode_resolve_with_backdrop`] with an optional first-person viewmodel reverse-Z
    /// `Depth32Float` texture view (`vm_depth`). When supplied, foreground pixels (`d_vm > 1e-6`)
    /// skip world SSAO, world `is_sky` exposure, and world-depth Willow ink and instead run BL2's
    /// two-sided `FForegroundEdgeDetectionPostProcessBlendPixelShader` on `vm_depth`; when `None`,
    /// binds the internal 1x1 zero-cleared fallback depth view (**UNVERIFIED** live calibration).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_resolve_with_backdrop_and_vm_depth(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        near_plane: f32,
        backdrop: InventoryBackdropParams,
        vm_depth: Option<&wgpu::TextureView>,
    ) {
        let prev = self.config.inventory_backdrop;
        self.config.inventory_backdrop = backdrop.sanitized();
        self.encode_resolve_inner(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            near_plane,
            vm_depth,
            None,
        );
        self.config.inventory_backdrop = prev;
    }

    /// [`Self::encode_resolve_with_backdrop_and_vm_depth`] with an explicit caller-supplied
    /// `vm_depth_gen` generation token for the viewmodel-depth resolve bind group cache: steady
    /// frames with matching `(targets_gen, vm_depth_gen, vm_depth)` reuse the cached bind group
    /// with zero allocations, while bumping `vm_depth_gen` forces an immediate cache rebuild.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_resolve_with_vm_depth_gen(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        near_plane: f32,
        backdrop: InventoryBackdropParams,
        vm_depth: Option<&wgpu::TextureView>,
        vm_depth_gen: u64,
    ) {
        let prev = self.config.inventory_backdrop;
        self.config.inventory_backdrop = backdrop.sanitized();
        self.encode_resolve_inner(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            near_plane,
            vm_depth,
            Some(vm_depth_gen),
        );
        self.config.inventory_backdrop = prev;
    }

    /// Encodes the multi-pass bloom (when HDR & bloom are active) and the final fullscreen resolve
    /// pass (SSAO + bloom composite + filmic tone map + colour grading/LUT + BL2 normal+depth comic ink) into `target`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        near_plane: f32,
    ) {
        self.encode_resolve_inner(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            near_plane,
            None,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_resolve_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        near_plane: f32,
        vm_depth: Option<&wgpu::TextureView>,
        vm_depth_gen: Option<u64>,
    ) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let ov = self.live_overrides.sanitized();
        let bloom_scale = if self.config.hdr_enabled && self.config.bloom_enabled {
            ov.bloom_intensity
                .unwrap_or_else(|| self.config.effective_bloom_composite_scale())
                .clamp(0.0, 2.0)
        } else {
            0.0
        };
        let run_bloom = bloom_scale > 1e-4;
        let bloom_thresh = ov
            .bloom_threshold
            .unwrap_or_else(|| self.config.effective_bloom_threshold())
            .clamp(0.1, 8.0);
        let bloom_knee = bloom_thresh * 0.45;
        let bloom_exp = (self.config.effective_bloom_exposure() * ov.resolved_exposure_scale())
            .clamp(0.05, 12.0);
        let ssao_strength = if self.config.hdr_enabled && self.config.ssao_enabled {
            ov.ssao_strength
                .unwrap_or_else(|| {
                    if self.config.ssao_strength.is_finite() {
                        self.config.ssao_strength.clamp(0.0, 1.0)
                    } else {
                        DEFAULT_SSAO_STRENGTH
                    }
                })
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let run_ssao = self.config.hdr_enabled && self.config.ssao_enabled && ssao_strength > 1e-4;
        let bd = self.config.inventory_backdrop.sanitized();
        let down = self.config.down_post_process.sanitized();
        let run_ui_dof = (bd.enabled && bd.blur_strength > 1e-4) || down.blur_strength > 1e-4;
        let run_world_dof = !self.world_dof_suppressed && self.config.effective_world_dof_active();
        let run_dof = run_ui_dof || run_world_dof;
        self.last_bloom_pass_count = 0;
        self.last_dof_pass_count = 0;
        self.last_ssao_pass_count = 0;
        let scene_size = scaled_size(size.0, size.1, self.render_scale());
        let ink_params = InkParams::from_view_proj(
            scene_size.0,
            scene_size.1,
            view_proj,
            near_plane,
            self.config.ink_strength,
        );

        self.ensure_targets(device, scene_size.0, scene_size.1);
        let Some(t) = self.targets.as_ref() else {
            return;
        };
        let bw = t.bloom_width;
        let bh = t.bloom_height;
        let ww = t.bloom_wide_width;
        let wh = t.bloom_wide_height;
        let sw = t.ssao_width;
        let sh = t.ssao_height;

        if run_ssao {
            let ssao_bytes = pack_ssao_params(scene_size, (sw, sh), ink_params.near_plane, ssao_strength);
            queue.write_buffer(&self.ssao_params, 0, &ssao_bytes);
            // Half-resolution reverse-Z SSAO pass (scene_depth -> ssao_view at 1/4 pixel count)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess ssao half"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.ssao_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 1.0,
                                g: 0.0,
                                b: 0.0,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                pass.set_pipeline(&self.ssao_pipeline);
                pass.set_bind_group(0, &t.ssao_group, &[]);
                pass.draw(0..3, 0..1);
            }
            self.last_ssao_pass_count = 1;
        }

        if run_bloom {
            let bright_bytes = pack_bloom_params(
                scene_size,
                bloom_thresh,
                bloom_knee,
                [0.0, 0.0],
                bloom_exp,
                BLOOM_GATHER_MAX_BRIGHT,
            );
            let blur_h_bytes = pack_bloom_params(
                (bw, bh),
                bloom_thresh,
                bloom_knee,
                [BLOOM_BLUR_STEP_SCALE / bw.max(1) as f32, 0.0],
                1.0,
                BLOOM_GATHER_MAX_BRIGHT,
            );
            let blur_v_bytes = pack_bloom_params(
                (bw, bh),
                bloom_thresh,
                bloom_knee,
                [0.0, BLOOM_BLUR_STEP_SCALE / bh.max(1) as f32],
                1.0,
                BLOOM_GATHER_MAX_BRIGHT,
            );
            queue.write_buffer(&self.bright_params, 0, &bright_bytes);
            queue.write_buffer(&self.blur_h_params, 0, &blur_h_bytes);
            queue.write_buffer(&self.blur_v_params, 0, &blur_v_bytes);

            // Pass 1: Bright extract + 4x downsample (scene_color -> bloom_a)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess bloom bright"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.bloom_a,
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
                pass.set_pipeline(&self.bright_pipeline);
                pass.set_bind_group(0, &t.bright_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // Pass 2: Separable Gaussian blur horizontal (bloom_a -> bloom_b)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess bloom blur h"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.bloom_b,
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
                pass.set_pipeline(&self.blur_pipeline);
                pass.set_bind_group(0, &t.blur_h_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // Pass 3: Separable Gaussian blur vertical (bloom_b -> bloom_a)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess bloom blur v"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.bloom_a,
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
                pass.set_pipeline(&self.blur_pipeline);
                pass.set_bind_group(0, &t.blur_v_group, &[]);
                pass.draw(0..3, 0..1);
            }

            let wide_weight = self.config.effective_wide_bloom_weight();
            if wide_weight > 1e-4 {
                let wide_step = bloom_wide_step_scale_for_kernel(
                    self.config.settings.sanitized().dof_blur_kernel_size,
                );
                let wide_down_bytes = pack_bloom_params(
                    (bw, bh),
                    0.1,
                    0.01,
                    [0.0, 0.0],
                    1.0,
                    BLOOM_GATHER_MAX_BRIGHT,
                );
                let wide_blur_h_bytes = pack_bloom_params(
                    (ww, wh),
                    0.1,
                    0.01,
                    [wide_step / ww.max(1) as f32, 0.0],
                    1.0,
                    BLOOM_GATHER_MAX_BRIGHT,
                );
                let wide_blur_v_bytes = pack_bloom_params(
                    (ww, wh),
                    0.1,
                    0.01,
                    [0.0, wide_step / wh.max(1) as f32],
                    1.0,
                    BLOOM_GATHER_MAX_BRIGHT,
                );
                let wide_combine_bytes = pack_bloom_params(
                    (ww, wh),
                    0.1,
                    0.01,
                    [0.0, 0.0],
                    wide_weight,
                    BLOOM_GATHER_MAX_BRIGHT,
                );
                queue.write_buffer(&self.bloom_wide_down_params, 0, &wide_down_bytes);
                queue.write_buffer(&self.bloom_wide_blur_h_params, 0, &wide_blur_h_bytes);
                queue.write_buffer(&self.bloom_wide_blur_v_params, 0, &wide_blur_v_bytes);
                queue.write_buffer(&self.bloom_wide_combine_params, 0, &wide_combine_bytes);

                // Pass 4: 2x box downsample from 1/4-res bloom_a -> 1/8-res bloom_wide_a (UNVERIFIED)
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("postprocess bloom wide downsample"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &t.bloom_wide_a,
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
                    pass.set_pipeline(&self.dof_downsample_pipeline);
                    pass.set_bind_group(0, &t.bloom_wide_down_group, &[]);
                    pass.draw(0..3, 0..1);
                }

                // Pass 5: 1/8-res separable Gaussian blur horizontal (bloom_wide_a -> bloom_wide_b)
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("postprocess bloom wide blur h"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &t.bloom_wide_b,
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
                    pass.set_pipeline(&self.blur_pipeline);
                    pass.set_bind_group(0, &t.bloom_wide_blur_h_group, &[]);
                    pass.draw(0..3, 0..1);
                }

                // Pass 6: 1/8-res separable Gaussian blur vertical (bloom_wide_b -> bloom_wide_a)
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("postprocess bloom wide blur v"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &t.bloom_wide_a,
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
                    pass.set_pipeline(&self.blur_pipeline);
                    pass.set_bind_group(0, &t.bloom_wide_blur_v_group, &[]);
                    pass.draw(0..3, 0..1);
                }

                // Pass 7: Weighted additive upsample of 1/8-res bloom_wide_a onto 1/4-res bloom_a
                // (UNVERIFIED host approximation; keeps ResolveParams strictly 352 bytes).
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("postprocess bloom wide combine"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &t.bloom_a,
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
                    pass.set_pipeline(&self.bloom_combine_pipeline);
                    pass.set_bind_group(0, &t.bloom_wide_combine_group, &[]);
                    pass.draw(0..3, 0..1);
                }

                self.last_bloom_pass_count = 7;
            } else {
                self.last_bloom_pass_count = 3;
            }
        }

        // Quarter-res DOF blur (gated on active inventory backdrop blur, down-state blur, or
        // distance-based World DOF; zero passes and 0.00 ms GPU overhead when all are inactive).
        if run_dof {
            let dof_step_scale = if run_ui_dof {
                DOF_BLUR_STEP_SCALE
            } else {
                let kernel = self.config.settings.sanitized().dof_blur_kernel_size;
                // UNVERIFIED host-fitted quarter-res Gaussian blur step derived from cooked UE3
                // `DOF_BlurKernelSize` / `DOF_BlurBloomKernelSize` (16 -> ~0.91, 200 -> 1.60).
                (0.85 + 0.75 * (kernel / 200.0).clamp(0.0, 1.5)).clamp(0.85, 2.0)
            };
            let dof_down_bytes = pack_bloom_params(scene_size, 0.1, 0.01, [0.0, 0.0], 1.0, 64.0);
            let dof_blur_h_bytes = pack_bloom_params(
                (bw, bh),
                0.1,
                0.01,
                [dof_step_scale / bw.max(1) as f32, 0.0],
                1.0,
                64.0,
            );
            let dof_blur_v_bytes = pack_bloom_params(
                (bw, bh),
                0.1,
                0.01,
                [0.0, dof_step_scale / bh.max(1) as f32],
                1.0,
                64.0,
            );
            queue.write_buffer(&self.dof_down_params, 0, &dof_down_bytes);
            queue.write_buffer(&self.dof_blur_h_params, 0, &dof_blur_h_bytes);
            queue.write_buffer(&self.dof_blur_v_params, 0, &dof_blur_v_bytes);

            // DOF Pass 1: 4x bilinear box downsample with zero bright-pass threshold (scene_color -> dof_a)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess dof downsample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.dof_a,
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
                pass.set_pipeline(&self.dof_downsample_pipeline);
                pass.set_bind_group(0, &t.dof_down_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // DOF Pass 2: Separable Gaussian blur horizontal at ~1.6x step (dof_a -> dof_b)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess dof blur h"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.dof_b,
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
                pass.set_pipeline(&self.blur_pipeline);
                pass.set_bind_group(0, &t.dof_blur_h_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // DOF Pass 3: Separable Gaussian blur vertical at ~1.6x step (dof_b -> dof_a)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postprocess dof blur v"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.dof_a,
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
                pass.set_pipeline(&self.blur_pipeline);
                pass.set_bind_group(0, &t.dof_blur_v_group, &[]);
                pass.draw(0..3, 0..1);
            }

            self.last_dof_pass_count = 3;
        }

        // Pass 3.5: When BL2's compiled `FLUTBlenderPixelShader<1>` is attached (and no authored
        // 256x16 LUT overrides it), bake the live `256x16` `Rgba8Unorm` ColorGrading LUT on the GPU
        // whenever PostProcessSettings grading vectors change.
        let use_global_sm3_lut = self.is_global_sm3_lut_active();
        if use_global_sm3_lut
            && let (Some(rt), Some(lut_v)) =
                (self.global_sm3.as_ref(), self.global_sm3_lut_view.as_ref())
        {
            let s = self.config.settings.sanitized();
            let key = [
                s.shadows[0].to_bits(),
                s.shadows[1].to_bits(),
                s.shadows[2].to_bits(),
                s.high_lights[0].to_bits(),
                s.high_lights[1].to_bits(),
                s.high_lights[2].to_bits(),
                s.mid_tones[0].to_bits(),
                s.mid_tones[1].to_bits(),
                s.mid_tones[2].to_bits(),
                s.desaturation.to_bits(),
                s.colorize[0].to_bits(),
                s.colorize[1].to_bits(),
                s.colorize[2].to_bits(),
            ];
            if self.last_baked_lut_key != Some(key)
                && rt.encode_lut_blender_1(queue, encoder, lut_v, &self.config.settings)
            {
                self.last_baked_lut_key = Some(key);
            }
        }

        // Pass 4: Final fullscreen resolve (Bilateral SSAO upsample + Bloom + Light Shafts + DOF + Filmic Tonemap + Grading/LUT + BL2 Ink -> target)
        let prev_world_dof_enabled = self.config.world_dof_enabled;
        if self.world_dof_suppressed {
            self.config.world_dof_enabled = false;
        }
        let mut resolve_bytes =
            pack_resolve_params_with_ink_and_overrides(ink_params, &self.config, self.has_lut, ov);
        self.config.world_dof_enabled = prev_world_dof_enabled;
        if use_global_sm3_lut {
            // `flags.y = 2.0` selects the GPU-baked `FLUTBlenderPixelShader<1>` 256x16 LUT directly.
            // `flags` is vec4 #1 -> byte offset 16, `.y` is offset 20..24.
            resolve_bytes[20..24].copy_from_slice(&2.0f32.to_le_bytes());
        }
        let light_shaft_bytes = pack_light_shaft_params(&self.config, view_proj);
        queue.write_buffer(&self.resolve_params, 0, &resolve_bytes);
        queue.write_buffer(&self.light_shaft_params, 0, &light_shaft_bytes);
        let resolve_group = if let Some(vm_view) = vm_depth {
            let targets_gen = self.targets_gen;
            let cache_hit = self.cached_vm_resolve.as_ref().is_some_and(|c| {
                c.targets_gen == targets_gen
                    && c.vm_depth_gen == vm_depth_gen
                    && c.vm_depth_view == *vm_view
            });
            if !cache_hit {
                let Some(t) = self.targets.as_ref() else {
                    return;
                };
                let bind_group = self.create_resolve_bind_group(
                    device,
                    &t.scene_color,
                    &t.scene_depth,
                    &t.bloom_a,
                    &t.ssao_view,
                    &t.dof_a,
                    vm_view,
                );
                self.vm_resolve_bind_group_creations =
                    self.vm_resolve_bind_group_creations.saturating_add(1);
                self.cached_vm_resolve = Some(CachedVmResolveGroup {
                    targets_gen,
                    vm_depth_gen,
                    vm_depth_view: vm_view.clone(),
                    bind_group,
                });
            }
            let Some(cached) = self.cached_vm_resolve.as_ref() else {
                return;
            };
            &cached.bind_group
        } else {
            let Some(t) = self.targets.as_ref() else {
                return;
            };
            &t.resolve_group
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("postprocess resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.resolve_pipeline);
            pass.set_bind_group(0, resolve_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_resolve_bind_group(
        &self,
        device: &wgpu::Device,
        scene_color: &wgpu::TextureView,
        scene_depth: &wgpu::TextureView,
        bloom_a: &wgpu::TextureView,
        ssao_view: &wgpu::TextureView,
        dof_a: &wgpu::TextureView,
        vm_depth: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let active_lut_view = if !self.has_lut
            && let Some(ref sm3_lut) = self.global_sm3_lut_view
        {
            sm3_lut
        } else {
            &self.lut_view
        };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("postprocess resolve group"),
            layout: &self.resolve_layout,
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
                    resource: wgpu::BindingResource::TextureView(bloom_a),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(active_lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.resolve_params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(ssao_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(dof_a),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(vm_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&self.vignette_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: self.light_shaft_params.as_entire_binding(),
                },
            ],
        })
    }

    fn build_targets(&self, device: &wgpu::Device, width: u32, height: u32) -> Targets {
        let ((bloom_width, bloom_height), (bloom_wide_width, bloom_wide_height)) =
            bloom_mip_sizes(width, height);
        let ssao_width = (width / 2).max(1);
        let ssao_height = (height / 2).max(1);

        let make_hdr = |label: &str, w: u32, h: u32| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SCENE_HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            tex.create_view(&Default::default())
        };

        let scene_color = make_hdr("postprocess hdr scene color", width, height);
        let bloom_a = make_hdr("postprocess bloom a", bloom_width, bloom_height);
        let bloom_b = make_hdr("postprocess bloom b", bloom_width, bloom_height);
        let bloom_wide_a = make_hdr("postprocess bloom wide a", bloom_wide_width, bloom_wide_height);
        let bloom_wide_b = make_hdr("postprocess bloom wide b", bloom_wide_width, bloom_wide_height);
        let dof_a = make_hdr("postprocess dof a", bloom_width, bloom_height);
        let dof_b = make_hdr("postprocess dof b", bloom_width, bloom_height);

        let ssao_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("postprocess ssao half"),
            size: wgpu::Extent3d {
                width: ssao_width,
                height: ssao_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SSAO_TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ssao_view = ssao_tex.create_view(&Default::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("postprocess scene depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_depth = depth_tex.create_view(&Default::default());

        let make_bloom_group = |label: &str, src: &wgpu::TextureView, buf: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.bloom_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buf.as_entire_binding(),
                    },
                ],
            })
        };

        let bright_group =
            make_bloom_group("postprocess bright group", &scene_color, &self.bright_params);
        let blur_h_group =
            make_bloom_group("postprocess blur h group", &bloom_a, &self.blur_h_params);
        let blur_v_group =
            make_bloom_group("postprocess blur v group", &bloom_b, &self.blur_v_params);
        let bloom_wide_down_group = make_bloom_group(
            "postprocess bloom wide down group",
            &bloom_a,
            &self.bloom_wide_down_params,
        );
        let bloom_wide_blur_h_group = make_bloom_group(
            "postprocess bloom wide blur h group",
            &bloom_wide_a,
            &self.bloom_wide_blur_h_params,
        );
        let bloom_wide_blur_v_group = make_bloom_group(
            "postprocess bloom wide blur v group",
            &bloom_wide_b,
            &self.bloom_wide_blur_v_params,
        );
        let bloom_wide_combine_group = make_bloom_group(
            "postprocess bloom wide combine group",
            &bloom_wide_a,
            &self.bloom_wide_combine_params,
        );
        let dof_down_group =
            make_bloom_group("postprocess dof down group", &scene_color, &self.dof_down_params);
        let dof_blur_h_group =
            make_bloom_group("postprocess dof blur h group", &dof_a, &self.dof_blur_h_params);
        let dof_blur_v_group =
            make_bloom_group("postprocess dof blur v group", &dof_b, &self.dof_blur_v_params);

        let ssao_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("postprocess ssao group"),
            layout: &self.ssao_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.ssao_params.as_entire_binding(),
                },
            ],
        });

        let resolve_group = self.create_resolve_bind_group(
            device,
            &scene_color,
            &scene_depth,
            &bloom_a,
            &ssao_view,
            &dof_a,
            &self.empty_vm_depth,
        );

        Targets {
            width,
            height,
            bloom_width,
            bloom_height,
            bloom_wide_width,
            bloom_wide_height,
            ssao_width,
            ssao_height,
            scene_color,
            scene_depth,
            bloom_a,
            bloom_b,
            bloom_wide_a,
            bloom_wide_b,
            dof_a,
            dof_b,
            ssao_view,
            bright_group,
            blur_h_group,
            blur_v_group,
            bloom_wide_down_group,
            bloom_wide_blur_h_group,
            bloom_wide_blur_v_group,
            bloom_wide_combine_group,
            dof_down_group,
            dof_blur_h_group,
            dof_blur_v_group,
            ssao_group,
            resolve_group,
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) -> &Targets {
        let targets = match self.targets.take() {
            Some(t) if (t.width, t.height) == (width, height) => t,
            _ => {
                self.targets_gen = self.targets_gen.wrapping_add(1);
                self.cached_vm_resolve = None;
                self.build_targets(device, width, height)
            }
        };
        self.targets.insert(targets)
    }
}

/// Uploads a 256x16 RGBA8 colour-grading LUT as a linear-sampled `Rgba8Unorm` 2D texture.
fn upload_lut_256x16(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: &[u8],
) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("postprocess color grading lut"),
        size: wgpu::Extent3d {
            width: LUT_WIDTH,
            height: LUT_HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(LUT_WIDTH * 4),
            rows_per_image: Some(LUT_HEIGHT),
        },
        wgpu::Extent3d {
            width: LUT_WIDTH,
            height: LUT_HEIGHT,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&Default::default())
}

/// Uploads an RGBA8 `Vignette_Gray` mask texture as a linear-sampled `Rgba8Unorm` 2D texture.
fn upload_vignette_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    let w = width.max(1);
    let h = height.max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("postprocess vignette gray"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&Default::default())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod backdrop_tests {
    use super::*;
    use crate::executor::block_on;

    fn read_word(bytes: &[u8], idx: usize) -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn inventory_backdrop_default_is_disabled_and_packs_zero_flags() {
        let bd = InventoryBackdropParams::default();
        assert_eq!(bd, InventoryBackdropParams::disabled());
        assert!(!bd.enabled);
        assert!(!bd.glass_enabled);
        assert!(!bd.inspect_mode);
        assert_eq!(bd.blur_strength, 0.0);

        let cfg = PostProcessConfig::default();
        assert_eq!(cfg.inventory_backdrop, InventoryBackdropParams::disabled());

        let bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(bytes.len(), RESOLVE_PARAMS_BYTES as usize);
        // Row 8: backdrop_flags = (0, 0, 0, 0) -> zero-cost skipped branch in fs_resolve.
        assert_eq!(read_word(&bytes, 32), 0.0);
        assert_eq!(read_word(&bytes, 33), 0.0);
        assert_eq!(read_word(&bytes, 34), 0.0);
        assert_eq!(read_word(&bytes, 35), 0.0);
        // Row 9: backdrop_grade = (1.0, 0.0, 0.0, 0.0) -> neutral identity + zero DOF blur.
        assert_eq!(read_word(&bytes, 36), 1.0);
        assert_eq!(read_word(&bytes, 37), 0.0);
        assert_eq!(read_word(&bytes, 38), 0.0);
        assert_eq!(read_word(&bytes, 39), 0.0);
    }

    #[test]
    fn inventory_and_inspect_backdrop_pack_and_sanitize_cleanly() {
        let mut cfg = PostProcessConfig::default();
        cfg.inventory_backdrop = InventoryBackdropParams::inventory();
        let inv_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(read_word(&inv_bytes, 32), 1.0); // enabled
        assert_eq!(read_word(&inv_bytes, 33), 1.0); // glass_alpha
        assert_eq!(read_word(&inv_bytes, 34), 0.0); // inspect_mode
        assert!((read_word(&inv_bytes, 35) - 1.0).abs() < 1e-6); // glass_opacity
        assert!((0.35..=0.45).contains(&read_word(&inv_bytes, 36))); // world_gain
        assert!((read_word(&inv_bytes, 37) - DEFAULT_INVENTORY_DESATURATION).abs() < 1e-6);
        assert!((read_word(&inv_bytes, 38) - DEFAULT_INVENTORY_VIGNETTE).abs() < 1e-6);
        assert!((read_word(&inv_bytes, 39) - DEFAULT_INVENTORY_BLUR).abs() < 1e-6);
        assert!((0.12..=0.25).contains(&read_word(&inv_bytes, 39)));

        // Inspect mode suppresses glass sheet even if glass_enabled was left true, and darkens further.
        let mut noisy = InventoryBackdropParams::inspect();
        noisy.glass_enabled = true;
        noisy.world_gain = f32::NAN;
        noisy.desaturation = 5.0;
        noisy.vignette_strength = f32::INFINITY;
        noisy.blur_strength = f32::NAN;
        cfg.inventory_backdrop = noisy;
        let insp_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(read_word(&insp_bytes, 32), 1.0); // enabled
        assert_eq!(read_word(&insp_bytes, 33), 0.0); // glass suppressed in inspect
        assert_eq!(read_word(&insp_bytes, 34), 1.0); // inspect_mode
        assert_eq!(read_word(&insp_bytes, 35), 0.0); // glass_opacity zeroed
        assert!((read_word(&insp_bytes, 36) - DEFAULT_INSPECT_WORLD_GAIN).abs() < 1e-6);
        assert_eq!(read_word(&insp_bytes, 37), 1.0);
        assert!((read_word(&insp_bytes, 38) - DEFAULT_INSPECT_VIGNETTE).abs() < 1e-6);
        assert!((read_word(&insp_bytes, 39) - DEFAULT_INSPECT_BLUR).abs() < 1e-6);
    }

    #[test]
    fn inventory_backdrop_with_transition_lerps_smoothly_and_packs_glass_alpha() {
        let inv = InventoryBackdropParams::inventory();
        assert_eq!(inv.with_transition(0.0), InventoryBackdropParams::disabled());
        assert_eq!(inv.with_transition(-0.5), InventoryBackdropParams::disabled());
        assert_eq!(inv.with_transition(0.0005), InventoryBackdropParams::disabled());
        assert_eq!(inv.with_transition(f32::NAN), InventoryBackdropParams::disabled());
        assert_eq!(inv.with_transition(1.0), inv);
        assert_eq!(inv.with_transition(0.9995), inv);
        assert_eq!(inv.with_transition(2.5), inv);
        assert_eq!(
            InventoryBackdropParams::disabled().with_transition(0.5),
            InventoryBackdropParams::disabled()
        );

        let mid = inv.with_transition(0.5);
        assert!(mid.enabled);
        assert!(mid.glass_enabled);
        assert!(!mid.inspect_mode);
        assert!((mid.world_gain - (1.0 + (inv.world_gain - 1.0) * 0.5)).abs() < 1e-6);
        assert!((mid.desaturation - inv.desaturation * 0.5).abs() < 1e-6);
        assert!((mid.vignette_strength - inv.vignette_strength * 0.5).abs() < 1e-6);
        assert!((mid.blur_strength - inv.blur_strength * 0.5).abs() < 1e-6);
        assert!((mid.glass_opacity - 0.5).abs() < 1e-6);

        // Verify continuous glass_alpha in backdrop_flags.y and blur_strength in backdrop_grade.w.
        let mut cfg = PostProcessConfig::default();
        cfg.inventory_backdrop = mid;
        let bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(bytes.len(), RESOLVE_PARAMS_BYTES as usize);
        assert_eq!(read_word(&bytes, 32), 1.0); // enabled
        assert!((read_word(&bytes, 33) - 0.5).abs() < 1e-6); // continuous glass_alpha
        assert_eq!(read_word(&bytes, 34), 0.0); // inspect_mode
        assert!((read_word(&bytes, 35) - 0.5).abs() < 1e-6); // glass_opacity
        assert!((read_word(&bytes, 36) - mid.world_gain).abs() < 1e-6);
        assert!((read_word(&bytes, 37) - mid.desaturation).abs() < 1e-6);
        assert!((read_word(&bytes, 38) - mid.vignette_strength).abs() < 1e-6);
        assert!((read_word(&bytes, 39) - mid.blur_strength).abs() < 1e-6);

        // Inspect transition ramps gain/desat/vignette/blur while keeping glass off.
        let insp = InventoryBackdropParams::inspect();
        assert_eq!(insp.with_transition(0.0), InventoryBackdropParams::disabled());
        assert_eq!(insp.with_transition(1.0), insp);
        let insp_mid = insp.with_transition(0.5);
        assert!(insp_mid.enabled);
        assert!(!insp_mid.glass_enabled);
        assert!(insp_mid.inspect_mode);
        assert_eq!(insp_mid.glass_opacity, 0.0);
        assert!((insp_mid.world_gain - (1.0 + (insp.world_gain - 1.0) * 0.5)).abs() < 1e-6);
        assert!((insp_mid.blur_strength - insp.blur_strength * 0.5).abs() < 1e-6);
        cfg.inventory_backdrop = insp_mid;
        let insp_mid_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(read_word(&insp_mid_bytes, 33), 0.0);
        assert!((read_word(&insp_mid_bytes, 39) - insp.blur_strength * 0.5).abs() < 1e-6);
    }

    #[test]
    fn resolve_shader_wgsl_includes_inventory_backdrop_and_glass_helpers() {
        let wgsl = resolve_shader_wgsl();
        assert!(BLOOM_SHADER.contains("fn fs_copy_downsample("));
        assert!(wgsl.contains("@group(0) @binding(7) var dof_tex: texture_2d<f32>;"));
        assert!(wgsl.contains("backdrop_flags: vec4<f32>"));
        assert!(wgsl.contains("backdrop_grade: vec4<f32>"));
        assert!(wgsl.contains("fn cubic_bezier_solve_t("));
        assert!(wgsl.contains("fn apply_inventory_backdrop("));
        assert!(wgsl.contains("if (pp.backdrop_flags.x > 0.5)"));
        assert!(wgsl.contains("1.0 - dof_blur * 0.85"));
        assert!(wgsl.contains("let side_fade = smoothstep(0.0, 0.045, uv.x)"));
        assert!(wgsl.contains("let wing = pow(max(clamp(abs(uv.x - 0.5) * 2.0, 0.0, 1.0), 1e-6), 1.35);"));
    }

    #[test]
    fn postprocess_backdrop_shader_compiles_and_disabled_matches_identity() {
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

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        assert_eq!(pass.inventory_backdrop(), InventoryBackdropParams::disabled());
        pass.set_inventory_backdrop(InventoryBackdropParams::inventory());
        assert_eq!(pass.inventory_backdrop(), InventoryBackdropParams::inventory());
        pass.set_inventory_backdrop(InventoryBackdropParams::disabled());
        assert_eq!(pass.inventory_backdrop(), InventoryBackdropParams::disabled());

        // Render a solid mid-gray HDR clear and verify disabled vs inventory vs inspect execute cleanly,
        // and strictly assert 0 DOF passes when disabled vs 3 DOF passes when blur is active.
        let (w, h) = (64u32, 64u32);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("backdrop test out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        let mut no_blur_inv = InventoryBackdropParams::inventory();
        no_blur_inv.blur_strength = 0.0;

        for (mode, expected_dof_passes) in [
            (InventoryBackdropParams::disabled(), 0u32),
            (InventoryBackdropParams::inventory(), 3u32),
            (InventoryBackdropParams::inventory().with_transition(0.5), 3u32),
            (InventoryBackdropParams::inspect(), 3u32),
            (no_blur_inv, 0u32),
            (InventoryBackdropParams::disabled(), 0u32),
        ] {
            let (hdr_color, hdr_depth) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("backdrop unit test"),
            });
            {
                let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("seed hdr"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.45,
                                g: 0.35,
                                b: 0.25,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
            pass.encode_resolve_with_backdrop(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0, mode);
            assert_eq!(
                pass.last_dof_pass_count(),
                expected_dof_passes,
                "unexpected DOF pass count for backdrop {mode:?}"
            );
            queue.submit([enc.finish()]);
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dof test readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dof test copy"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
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
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    fn interior_edge_energy(rgba: &[u8], w: usize, h: usize) -> f64 {
        let luma = |x: usize, y: usize| -> f64 {
            let o = (y * w + x) * 4;
            0.2126 * rgba[o] as f64 + 0.7152 * rgba[o + 1] as f64 + 0.0722 * rgba[o + 2] as f64
        };
        let x0 = w / 6;
        let x1 = (w * 5) / 6;
        let y0 = h / 4;
        let y1 = (h * 3) / 4;
        let mut sum = 0.0;
        let mut count = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let c = luma(x, y);
                let dx = (luma(x + 1, y) - c).abs();
                let dy = (luma(x, y + 1) - c).abs();
                sum += dx + dy;
                count += 1;
            }
        }
        sum / count.max(1) as f64
    }

    #[test]
    fn postprocess_dof_blurs_high_contrast_checkerboard_and_writes_visual_proof() {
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

        // Synthetic high-contrast checkerboard HDR + depth-step generator targeting SCENE_HDR_FORMAT + DEPTH_FORMAT.
        const CHECKER_WGSL: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}
struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn fs_main(in: VsOut) -> FsOut {
    var out: FsOut;
    // Crisp 8x8 px high-contrast warm/dark checkerboard over a blue-sky upper band so both
    // world DOF blur and depth-edge BL2 comic ink attenuation are clearly visible.
    let cell = vec2<i32>(floor(in.pos.xy / 8.0));
    let odd = ((cell.x + cell.y) & 1) != 0;
    if (in.uv.y < 0.18) {
        out.color = vec4<f32>(0.25, 0.52, 0.95, 1.0);
        out.depth = 0.0; // sky
        return out;
    }
    let hi = vec3<f32>(0.95, 0.78, 0.52);
    let lo = vec3<f32>(0.04, 0.05, 0.07);
    // Add a foreground pillar silhouette on the left-center to exercise BL2 comic ink outlines.
    let in_pillar = in.uv.x > 0.28 && in.uv.x < 0.40 && in.uv.y > 0.24 && in.uv.y < 0.82;
    let base = select(lo, hi, odd);
    out.color = vec4<f32>(select(base, mix(base, vec3<f32>(0.85, 0.42, 0.18), 0.45), in_pillar), 1.0);
    out.depth = select(0.02, 0.14, in_pillar);
    return out;
}
"#;
        let checker_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dof test checkerboard shader"),
            source: wgpu::ShaderSource::Wgsl(CHECKER_WGSL.into()),
        });
        let checker_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dof test checkerboard layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let checker_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("dof test checkerboard pipeline"),
            layout: Some(&checker_layout),
            vertex: wgpu::VertexState {
                module: &checker_mod,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &checker_mod,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let (w, h) = (640u32, 360u32);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dof test out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut settings = PostProcessSettings::default();
        settings.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(settings);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = DEFAULT_WORLD_INK_STRENGTH;

        let vp = crate::frame::perspective_reverse_z_infinite(60.0, w as f32 / h as f32, 10.0)
            .unwrap();

        let render_mode = |pass: &mut PostProcessPass, mode: InventoryBackdropParams| -> (Vec<u8>, u32) {
            let (hdr_color, hdr_depth) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("dof checkerboard test"),
            });
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("render hdr checkerboard"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&checker_pipeline);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve_with_backdrop(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0, mode);
            let dof_passes = pass.last_dof_pass_count();
            queue.submit([enc.finish()]);
            let rgba = readback_rgba8(&device, &queue, &out_tex, w, h);
            (rgba, dof_passes)
        };

        let (rgba_disabled, disabled_passes) =
            render_mode(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(disabled_passes, 0, "disabled inventory must execute 0 DOF passes");

        // Pure-blur isolation: no dimming/desat/vignette/glass and full blur_strength=1.0 so edge
        // energy reduction proves the quarter-res GPU DOF blur pipeline.
        let mut pure_blur = InventoryBackdropParams::inventory();
        pure_blur.glass_enabled = false;
        pure_blur.glass_opacity = 0.0;
        pure_blur.world_gain = 1.0;
        pure_blur.desaturation = 0.0;
        pure_blur.vignette_strength = 0.0;
        pure_blur.blur_strength = 1.0;
        let (rgba_pure_blur, pure_blur_passes) = render_mode(&mut pass, pure_blur);
        assert_eq!(pure_blur_passes, 3, "active DOF blur must execute 3 quarter-res passes");

        let (rgba_inventory, inv_passes) =
            render_mode(&mut pass, InventoryBackdropParams::inventory());
        assert_eq!(inv_passes, 3, "inventory() must execute 3 quarter-res DOF passes");

        let sharp_edges = interior_edge_energy(&rgba_disabled, w as usize, h as usize);
        let pure_blur_edges = interior_edge_energy(&rgba_pure_blur, w as usize, h as usize);
        let inv_edges = interior_edge_energy(&rgba_inventory, w as usize, h as usize);

        assert!(
            sharp_edges > 25.0,
            "sharp checkerboard baseline must have high edge contrast, got {sharp_edges:?}"
        );
        assert!(
            pure_blur_edges < sharp_edges * 0.40,
            "quarter-res DOF blur alone must reduce checkerboard edge contrast by >60%: sharp={sharp_edges:?}, pure_blur={pure_blur_edges:?}"
        );
        assert!(
            inv_edges < sharp_edges * 0.75,
            "InventoryBackdropParams::inventory() must darken and soften checkerboard edges: sharp={sharp_edges:?}, inv={inv_edges:?}"
        );

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");

        // Compose side-by-side 1280x360 visual proof PNG (left = disabled sharp, right = inventory DOF + soft ECHO glass).
        let out_w = w * 2;
        let out_h = h;
        let mut combined = vec![0u8; (out_w * out_h * 4) as usize];
        for y in 0..h as usize {
            let row_bytes = (w as usize) * 4;
            let src_off = y * row_bytes;
            let dst_left = (y * out_w as usize) * 4;
            let dst_right = dst_left + row_bytes;
            combined[dst_left..dst_left + row_bytes]
                .copy_from_slice(&rgba_disabled[src_off..src_off + row_bytes]);
            combined[dst_right..dst_right + row_bytes]
                .copy_from_slice(&rgba_inventory[src_off..src_off + row_bytes]);
            // Crisp 2 px cyan divider between disabled (left) and inventory (right).
            for dx in [w as usize - 1, w as usize] {
                let d = (y * out_w as usize + dx) * 4;
                combined[d] = 90;
                combined[d + 1] = 210;
                combined[d + 2] = 240;
                combined[d + 3] = 255;
            }
        }
        let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap();
        let out_dir = repo_root.join("local");
        std::fs::create_dir_all(&out_dir).unwrap();
        let out_path = out_dir.join("t1_dof_proof.png");
        let png_bytes = ow_assets::png::encode(out_w, out_h, &combined).unwrap();
        std::fs::write(&out_path, png_bytes).unwrap();
    }
}

#[cfg(test)]
mod down_post_process_tests {
    use super::*;
    use crate::executor::block_on;

    fn read_word(bytes: &[u8], idx: usize) -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn down_post_process_default_is_inactive_and_sanitizes_non_finite_and_out_of_range() {
        let neutral = DownPostProcessParams::default();
        assert_eq!(neutral.desaturation, 0.0);
        assert_eq!(neutral.world_gain, 1.0);
        assert_eq!(neutral.tunnel_vignette, 0.0);
        assert_eq!(neutral.blur_strength, 0.0);
        assert_eq!(neutral.edge_tint_rgb, [0.0, 0.0, 0.0]);
        assert_eq!(neutral.edge_tint_strength, 0.0);
        assert_eq!(neutral.flash_rgb, [0.0, 0.0, 0.0]);
        assert_eq!(neutral.flash_alpha, 0.0);
        assert_eq!(neutral.new_u_tunnel_alpha, 0.0);
        assert_eq!(neutral.new_u_tunnel_time, 0.0);
        assert_eq!(neutral.rerez_flash_alpha, 0.0);
        assert!(!neutral.is_active());

        let dirty = DownPostProcessParams {
            desaturation: f32::NAN,
            world_gain: f32::INFINITY,
            tunnel_vignette: -2.0,
            blur_strength: 3.5,
            edge_tint_rgb: [-0.5, f32::NAN, 4.0],
            edge_tint_strength: f32::NEG_INFINITY,
            flash_rgb: [f32::INFINITY, 0.5, -1.0],
            flash_alpha: 1.75,
            new_u_tunnel_alpha: 2.5,
            new_u_tunnel_time: -4.0,
            rerez_flash_alpha: f32::NAN,
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.desaturation, 0.0);
        assert_eq!(clean.world_gain, 1.0);
        assert_eq!(clean.tunnel_vignette, 0.0);
        assert_eq!(clean.blur_strength, 1.0);
        assert_eq!(clean.edge_tint_rgb, [0.0, 0.0, 1.0]);
        assert_eq!(clean.edge_tint_strength, 0.0);
        assert_eq!(clean.flash_rgb, [0.0, 0.5, 0.0]);
        assert_eq!(clean.flash_alpha, 1.0);
        assert_eq!(clean.new_u_tunnel_alpha, 1.0);
        assert_eq!(clean.new_u_tunnel_time, 0.0);
        assert_eq!(clean.rerez_flash_alpha, 0.0);
        assert!(clean.is_active());

        // Non-finite and huge tunnel times clamp safely; all-NaN returns neutral inactive defaults.
        let mut huge_time = DownPostProcessParams::default();
        huge_time.new_u_tunnel_time = 9.0e9;
        assert_eq!(huge_time.sanitized().new_u_tunnel_time, 1_000_000.0);
        assert!(!huge_time.is_active());

        let all_nan = DownPostProcessParams {
            desaturation: f32::NAN,
            world_gain: f32::NAN,
            tunnel_vignette: f32::NAN,
            blur_strength: f32::NAN,
            edge_tint_rgb: [f32::NAN; 3],
            edge_tint_strength: f32::NAN,
            flash_rgb: [f32::NAN; 3],
            flash_alpha: f32::NAN,
            new_u_tunnel_alpha: f32::NAN,
            new_u_tunnel_time: f32::INFINITY,
            rerez_flash_alpha: f32::NEG_INFINITY,
        };
        assert_eq!(all_nan.sanitized(), DownPostProcessParams::default());
        assert!(!all_nan.is_active());
    }

    #[test]
    fn down_post_process_is_active_tracks_each_effect_channel() {
        // Color-only tint/flash or tunnel_time with zero strength/alpha stays inactive.
        let mut p = DownPostProcessParams::default();
        p.edge_tint_rgb = [0.8, 0.1, 0.1];
        p.flash_rgb = [0.2, 0.8, 1.0];
        p.new_u_tunnel_time = 12.5;
        assert!(!p.is_active());

        let mut p_desat = DownPostProcessParams::default();
        p_desat.desaturation = 0.25;
        assert!(p_desat.is_active());

        let mut p_gain = DownPostProcessParams::default();
        p_gain.world_gain = 0.85;
        assert!(p_gain.is_active());

        let mut p_tunnel = DownPostProcessParams::default();
        p_tunnel.tunnel_vignette = 0.4;
        assert!(p_tunnel.is_active());

        let mut p_blur = DownPostProcessParams::default();
        p_blur.blur_strength = 0.2;
        assert!(p_blur.is_active());

        let mut p_edge = DownPostProcessParams::default();
        p_edge.edge_tint_strength = 0.3;
        assert!(p_edge.is_active());

        let mut p_flash = DownPostProcessParams::default();
        p_flash.flash_alpha = 0.5;
        assert!(p_flash.is_active());

        let mut p_wormhole = DownPostProcessParams::default();
        p_wormhole.new_u_tunnel_alpha = 0.85;
        assert!(p_wormhole.is_active());

        let mut p_rerez = DownPostProcessParams::default();
        p_rerez.rerez_flash_alpha = 0.45;
        assert!(p_rerez.is_active());
    }

    #[test]
    fn resolve_params_size_and_down_uniform_packing() {
        assert_eq!(
            std::mem::size_of::<ResolveParams>(),
            RESOLVE_PARAMS_BYTES as usize,
            "Rust #[repr(C)] ResolveParams must exactly match RESOLVE_PARAMS_BYTES (352)"
        );
        assert_eq!(RESOLVE_PARAMS_BYTES, 352);
        assert_eq!(RESOLVE_PARAMS_BYTES % 16, 0, "uniform block must stay 16-byte aligned");

        let mut cfg = PostProcessConfig::default();
        assert_eq!(cfg.down_post_process, DownPostProcessParams::default());
        let neutral_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(neutral_bytes.len(), RESOLVE_PARAMS_BYTES as usize);
        // Row 10: down_grade = [1.0, 0.0, 0.0, 0.0]
        assert_eq!(read_word(&neutral_bytes, 40), 1.0);
        assert_eq!(read_word(&neutral_bytes, 41), 0.0);
        assert_eq!(read_word(&neutral_bytes, 42), 0.0);
        assert_eq!(read_word(&neutral_bytes, 43), 0.0);
        // Row 11: down_edge = [0.0, 0.0, 0.0, 0.0]
        for idx in 44..48 {
            assert_eq!(read_word(&neutral_bytes, idx), 0.0);
        }
        // Row 12: down_flash = [0.0, 0.0, 0.0, 0.0]
        for idx in 48..52 {
            assert_eq!(read_word(&neutral_bytes, idx), 0.0);
        }
        // Row 13: down_tunnel = [0.0, 0.0, 0.0, vignette_enabled(1.0)]
        for idx in 52..55 {
            assert_eq!(read_word(&neutral_bytes, idx), 0.0);
        }
        assert_eq!(read_word(&neutral_bytes, 55), 1.0);

        // Pack active FFYL + New-U wormhole + ReRez parameters alongside inventory backdrop.
        cfg.inventory_backdrop = InventoryBackdropParams::inventory();
        cfg.down_post_process = DownPostProcessParams {
            desaturation: 0.85,
            world_gain: 0.42,
            tunnel_vignette: 0.74,
            blur_strength: 0.28,
            edge_tint_rgb: [0.55, 0.04, 0.04],
            edge_tint_strength: 0.52,
            flash_rgb: [0.12, 0.70, 1.0],
            flash_alpha: 0.35,
            new_u_tunnel_alpha: 0.96,
            new_u_tunnel_time: 1.75,
            rerez_flash_alpha: 0.48,
        };
        let active_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(active_bytes.len(), RESOLVE_PARAMS_BYTES as usize);
        // Inventory rows 8-9 preserved.
        assert_eq!(read_word(&active_bytes, 32), 1.0);
        assert!((read_word(&active_bytes, 39) - DEFAULT_INVENTORY_BLUR).abs() < 1e-6);
        // Row 10: down_grade = [world_gain, desaturation, tunnel_vignette, blur_strength]
        assert!((read_word(&active_bytes, 40) - 0.42).abs() < 1e-6);
        assert!((read_word(&active_bytes, 41) - 0.85).abs() < 1e-6);
        assert!((read_word(&active_bytes, 42) - 0.74).abs() < 1e-6);
        assert!((read_word(&active_bytes, 43) - 0.28).abs() < 1e-6);
        // Row 11: down_edge = [edge_r, edge_g, edge_b, edge_strength]
        assert!((read_word(&active_bytes, 44) - 0.55).abs() < 1e-6);
        assert!((read_word(&active_bytes, 45) - 0.04).abs() < 1e-6);
        assert!((read_word(&active_bytes, 46) - 0.04).abs() < 1e-6);
        assert!((read_word(&active_bytes, 47) - 0.52).abs() < 1e-6);
        // Row 12: down_flash = [flash_r, flash_g, flash_b, flash_alpha]
        assert!((read_word(&active_bytes, 48) - 0.12).abs() < 1e-6);
        assert!((read_word(&active_bytes, 49) - 0.70).abs() < 1e-6);
        assert!((read_word(&active_bytes, 50) - 1.0).abs() < 1e-6);
        assert!((read_word(&active_bytes, 51) - 0.35).abs() < 1e-6);
        // Row 13: down_tunnel = [new_u_tunnel_alpha, new_u_tunnel_time, rerez_flash_alpha, vignette_enabled]
        assert!((read_word(&active_bytes, 52) - 0.96).abs() < 1e-6);
        assert!((read_word(&active_bytes, 53) - 1.75).abs() < 1e-6);
        assert!((read_word(&active_bytes, 54) - 0.48).abs() < 1e-6);
        assert_eq!(read_word(&active_bytes, 55), 1.0);
    }

    #[test]
    fn resolve_shader_wgsl_includes_down_post_process_and_compiles() {
        let wgsl = resolve_shader_wgsl();
        assert!(wgsl.contains("down_grade: vec4<f32>"));
        assert!(wgsl.contains("down_edge: vec4<f32>"));
        assert!(wgsl.contains("down_flash: vec4<f32>"));
        assert!(wgsl.contains("down_tunnel: vec4<f32>"));
        assert!(wgsl.contains("fn render_new_u_tunnel("));
        assert!(wgsl.contains("fn apply_down_post_process("));
        assert!(wgsl.contains("let ui_dof_blur = max(inv_blur, down_blur);"));
        assert!(wgsl.contains("let world_dof_blur = eval_world_dof_coc(d_c, is_vm);"));
        assert!(wgsl.contains("let dof_blur = max(ui_dof_blur, world_dof_blur);"));

        let down_call = wgsl
            .find("apply_down_post_process(rgb, in.uv)")
            .expect("fs_resolve must invoke apply_down_post_process");
        let inv_call = wgsl
            .find("apply_inventory_backdrop(rgb, in.uv, in.pos.xy)")
            .expect("fs_resolve must invoke apply_inventory_backdrop");
        assert!(
            down_call < inv_call,
            "apply_down_post_process must run immediately before apply_inventory_backdrop"
        );

        // Compile and run through wgpu when an adapter (hardware or software fallback) is present.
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

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        assert_eq!(pass.down_post_process(), DownPostProcessParams::default());

        let ffyl_params = DownPostProcessParams {
            desaturation: 0.85,
            world_gain: 0.45,
            tunnel_vignette: 0.72,
            blur_strength: 0.25,
            edge_tint_rgb: [0.55, 0.04, 0.04],
            edge_tint_strength: 0.45,
            flash_rgb: [0.0, 0.0, 0.0],
            flash_alpha: 0.0,
            new_u_tunnel_alpha: 0.0,
            new_u_tunnel_time: 0.0,
            rerez_flash_alpha: 0.0,
        };
        pass.set_down_post_process(ffyl_params);
        assert_eq!(pass.down_post_process(), ffyl_params);

        let (w, h) = (64u32, 64u32);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("down postprocess test out"),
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
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        // Active down blur executes 3 quarter-res DOF passes even when inventory backdrop is disabled;
        // full cobalt-blue New-U wormhole tunnel and ReRez holographic bloom execute cleanly with 0 DOF passes.
        for (params, expected_dof_passes) in [
            (DownPostProcessParams::default(), 0u32),
            (ffyl_params, 3u32),
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: 1.0,
                    new_u_tunnel_time: 1.4,
                    ..DownPostProcessParams::default()
                },
                0u32,
            ),
            (
                DownPostProcessParams {
                    rerez_flash_alpha: 0.55,
                    ..DownPostProcessParams::default()
                },
                0u32,
            ),
        ] {
            pass.set_down_post_process(params);
            let (_hdr_color, _hdr_depth) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("down postprocess test"),
            });
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            assert_eq!(pass.last_dof_pass_count(), expected_dof_passes);
            queue.submit([enc.finish()]);
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
    }
}
#[cfg(test)]
mod igpu_render_scale_tests {
    //! Lane PERF-R2-DEPTH-PREPASS-IGPU synthetic unit and live `wgpu` tests for internal 3D
    //! render scaling (`0.5..=1.0`), `OW_RENDER_SCALE` parsing, SSAO bypass, and integrated GPU
    //! post-process profiles (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn read_word(bytes: &[u8], idx: usize) -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn scaled_size_and_env_parser_clamp_safely() {
        assert_eq!(scaled_size(1280, 720, 1.0), (1280, 720));
        assert_eq!(scaled_size(1280, 720, 0.75), (960, 540));
        assert_eq!(scaled_size(1280, 720, 0.5), (640, 360));
        // Clamps out-of-range scales to 0.5..=1.0 and handles non-finite safely.
        assert_eq!(scaled_size(1280, 720, 0.1), (640, 360));
        assert_eq!(scaled_size(1280, 720, 2.5), (1280, 720));
        assert_eq!(scaled_size(1280, 720, f32::NAN), (1280, 720));
        assert_eq!(scaled_size(1, 1, 0.5), (1, 1));
        assert_eq!(scaled_size(0, 0, 0.75), (1, 1));

        assert_eq!(parse_render_scale("1.0"), Some(1.0));
        assert_eq!(parse_render_scale(" 0.65 "), Some(0.65));
        assert_eq!(parse_render_scale("0.25"), Some(0.5));
        assert_eq!(parse_render_scale("1.8"), Some(1.0));
        assert_eq!(parse_render_scale("NaN"), None);
        assert_eq!(parse_render_scale("inf"), None);
        assert_eq!(parse_render_scale("bad"), None);
    }

    #[test]
    fn ssao_disabled_packs_zero_ssao_strength_in_resolve_params() {
        let mut cfg = PostProcessConfig::hdr(PostProcessSettings::default());
        assert!(cfg.ssao_enabled);
        assert_eq!(cfg.render_scale, 1.0);
        let on_bytes = pack_resolve_params((960, 540), 10.0, &cfg, false);
        assert!((read_word(&on_bytes, 6) - DEFAULT_SSAO_STRENGTH).abs() < 1e-6);

        cfg.ssao_enabled = false;
        let off_bytes = pack_resolve_params((960, 540), 10.0, &cfg, false);
        assert_eq!(read_word(&off_bytes, 6), 0.0);
        assert_eq!(read_word(&off_bytes, 0), 960.0);
        assert_eq!(read_word(&off_bytes, 1), 540.0);
    }

    #[test]
    fn render_scale_075_resolves_to_native_1280x720_with_zero_wgpu_errors_and_skips_ssao_on_igpu() {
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

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        *pass.config_mut() = PostProcessConfig::hdr(PostProcessSettings::default());
        pass.set_integrated_gpu_profile(true);
        assert!(!pass.ssao_enabled());
        assert!(!pass.bloom_enabled());
        if env_render_scale_override().is_none() {
            assert_eq!(pass.render_scale(), 0.75);
        }
        // Explicitly force 0.75x for deterministic target allocation check even if env var is set.
        pass.set_render_scale(0.75);
        assert_eq!(pass.render_scale(), 0.75);

        let (target_w, target_h) = (1280u32, 720u32);
        let (hdr_color, hdr_depth) = pass.begin_scene(&device, target_w, target_h);
        assert_eq!(
            pass.scene_size(),
            Some((960, 540)),
            "0.75x render scale on 1280x720 must allocate 960x540 offscreen HDR+depth targets"
        );

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("igpu scale test out"),
            size: wgpu::Extent3d {
                width: target_w,
                height: target_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp =
            crate::frame::perspective_reverse_z_infinite(60.0, 16.0 / 9.0, 10.0).unwrap();

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("igpu render scale resolve test"),
        });
        {
            let _seed = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed scaled hdr"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &hdr_color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.65,
                            g: 0.42,
                            b: 0.22,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &hdr_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.05),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        }
        pass.encode_resolve_with_backdrop(
            &device,
            &queue,
            &mut enc,
            &out_view,
            (target_w, target_h),
            &vp,
            10.0,
            InventoryBackdropParams::disabled(),
        );
        assert_eq!(
            pass.last_ssao_pass_count(),
            0,
            "integrated GPU profile must skip half-res SSAO pass completely"
        );
        assert_eq!(
            pass.last_bloom_pass_count(),
            0,
            "integrated GPU profile must skip 3-pass bloom chain completely"
        );
        queue.submit([enc.finish()]);

        // Read back full 1280x720 resolved target and confirm valid non-zero upscaled output
        // across all 4 quadrants (especially bottom-right beyond 960x540!).
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = target_w * 4;
        let padded = unpadded.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("igpu scale readback"),
            size: (padded * target_h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut copy_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("igpu scale copy"),
        });
        copy_enc.copy_texture_to_buffer(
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
                    rows_per_image: Some(target_h),
                },
            },
            wgpu::Extent3d {
                width: target_w,
                height: target_h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([copy_enc.finish()]);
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
        let top_left = px(64, 64);
        let top_right = px(target_w - 1 - 64, 64);
        let center_left = px(600, 360);
        let center = px(640, 360);
        let center_right = px(680, 360);
        let bottom_right = px(1200, 680);
        for (label, c) in [
            ("top_left", top_left),
            ("center", center),
            ("bottom_right", bottom_right),
        ] {
            assert!(
                c[0] > 40 && c[1] > 20 && c[2] > 10 && c[3] == 255,
                "expected valid non-zero upscaled HDR colour at {label}, got {c:?}"
            );
        }
        // Uniform HDR clear upscales uniformly across the un-vignetted center region, and always-on
        // gameplay Vignette_Gray darkens outer corners symmetrically relative to center.
        assert_eq!(center_left, center);
        assert_eq!(center, center_right);
        assert!(
            top_left[0].abs_diff(top_right[0]) <= 1
                && top_left[1].abs_diff(top_right[1]) <= 1
                && top_left[2].abs_diff(top_right[2]) <= 1,
            "top-left and top-right vignette must stay left-right symmetric: tl={top_left:?} tr={top_right:?}"
        );
        assert!(
            top_left[0] < center[0] && bottom_right[0] < center[0],
            "outer corners must reflect always-on gameplay vignette vs center: tl={top_left:?} center={center:?} br={bottom_right:?}"
        );
        drop(data);
        readback.unmap();

        // Switching back to discrete GPU profile re-enables SSAO and bloom.
        pass.set_integrated_gpu_profile(false);
        assert!(pass.ssao_enabled());
        assert!(pass.bloom_enabled());
        if env_render_scale_override().is_none() {
            assert_eq!(pass.render_scale(), 1.0);
        }
        let (_c2, _d2) = pass.begin_scene(&device, 64, 64);
        let small_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dgpu test out"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let small_view = small_tex.create_view(&Default::default());
        let mut enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dgpu ssao re-enable"),
        });
        pass.encode_resolve(&device, &queue, &mut enc2, &small_view, (64, 64), &vp, 10.0);
        assert_eq!(pass.last_ssao_pass_count(), 1);
        assert_eq!(pass.last_bloom_pass_count(), 7);
        queue.submit([enc2.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
    }
}

#[cfg(test)]
mod l7_uber_postprocess_tests {
    //! Loop 7 Lane L7-1 synthetic unit and headless GPU tests verifying BL2's compiled D3D9
    //! `TBloomGather`, `FUberPostProcessBlend`, `Tonemapper_Customizable`, and `FLUTBlender`
    //! equations (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn headless() -> Option<(wgpu::Device, wgpu::Queue, std::sync::Arc<std::sync::Mutex<Vec<String>>>)> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("l7 postprocess readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("l7 postprocess copy"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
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
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    fn tonemap_customizable_is_c1_continuous_strictly_monotonic_and_reaches_range_14() {
        assert_eq!(eval_tonemap_customizable_channel(0.0), 0.0);
        assert_eq!(eval_tonemap_customizable_channel(-1.0), 0.0);
        assert_eq!(eval_tonemap_customizable_channel(f32::NAN), 0.0);

        // Verify exact Startup.upk defaults (S = 1.1, R = 14.0, T = 0.0):
        // A = 0.22 / 1.1 = 0.200000, B = 1 + A/14 = 1.014286, Z = sqrt(B*A/S) - A = 0.229436.
        let (a, b, z) = compute_bl2_tonemapper_constants(BL2_TONEMAPPER_DEFAULT_SCALE, BL2_TONEMAPPER_RANGE);
        assert!((a - TONEMAP_SHOULDER_A).abs() < 1e-5, "A={a}");
        assert!((b - TONEMAP_SHOULDER_B).abs() < 1e-5, "B={b}");
        assert!((z - TONEMAP_SPLICE_Z).abs() < 1e-5, "Z={z}");

        // Strict monotonicity across [0.0, 14.0] for dynamic S = 1.0, 1.1, 1.5 and hits 1.0 at Range = 14.0.
        for s in [1.0f32, 1.1, 1.5] {
            let mut prev = 0.0f32;
            for step in 1..=280 {
                let c = (step as f32) * (BL2_TONEMAPPER_RANGE / 280.0);
                let cur = eval_tonemap_customizable_channel_params(c, s, BL2_TONEMAPPER_RANGE, 0.0);
                assert!(
                    cur > prev,
                    "must stay strictly monotonic at S={s} c={c}: {prev} -> {cur}"
                );
                prev = cur;
            }
            let at_range = eval_tonemap_customizable_channel_params(
                BL2_TONEMAPPER_RANGE,
                s,
                BL2_TONEMAPPER_RANGE,
                0.0,
            );
            assert!(
                (at_range - 1.0).abs() < 1e-5,
                "f(Range=14, S={s}) must hit 1.0 cleanly, got {at_range}"
            );
        }
        assert_eq!(eval_tonemap_customizable_channel(100.0), 1.0);
    }

    #[test]
    fn bloom_gather_linear_ramp_and_exp2_luma_attenuation_protect_snow_vs_dark_embers() {
        // TBloomGather 2.0-wide linear ramp: zero <= threshold, 0.5 at threshold+1, 1.0 at threshold+2.
        assert_eq!(eval_bloom_gather_weight([0.8, 0.8, 0.8], 1.0), 0.0);
        assert_eq!(eval_bloom_gather_weight([1.0, 0.2, 0.1], 1.0), 0.0);
        assert!((eval_bloom_gather_weight([2.0, 0.0, 0.0], 1.0) - 0.5).abs() < 1e-6);
        assert_eq!(eval_bloom_gather_weight([3.0, 0.0, 0.0], 1.0), 1.0);
        assert_eq!(eval_bloom_gather_weight([8.0, 0.0, 0.0], 1.0), 1.0);

        // FUberPostProcessBlend `exp2(-3 * luma) * Bloom_ScreenBlendThreshold`: dark embers get
        // near-100% bloom while bright snow is attenuated at cooked volume override 2.0, and at
        // the live default 10.0 (`RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1) mid-bright snow is not
        // prematurely over-screened while high-HDR snow (`[2.0, 2.0, 2.0]`) is strongly attenuated.
        let ember_atten_1 = eval_bloom_attenuation([0.02, 0.01, 0.01], 1.0);
        let snow_atten_1 = eval_bloom_attenuation([0.85, 0.90, 0.98], 1.0);
        assert!(ember_atten_1 > 0.95 && snow_atten_1 < 0.20 && ember_atten_1 > snow_atten_1 * 5.0);

        let ember_atten_2 = eval_bloom_attenuation([0.02, 0.01, 0.01], 2.0);
        let snow_atten_2 = eval_bloom_attenuation([0.85, 0.90, 0.98], 2.0);
        assert_eq!(ember_atten_2, 1.0, "dark embers clamp cleanly to 1.0 at threshold=2.0: {ember_atten_2}");
        assert!(snow_atten_2 < 0.35, "explicit threshold=2.0 attenuates snow: {snow_atten_2}");
        assert!(ember_atten_2 > snow_atten_2 * 3.0);

        assert_eq!(BL2_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0);
        let ember_atten = eval_bloom_attenuation([0.02, 0.01, 0.01], BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
        let hdr_snow_atten = eval_bloom_attenuation([2.0, 2.0, 2.0], BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
        assert_eq!(ember_atten, 1.0, "dark embers clamp cleanly to 1.0 at default threshold=10.0: {ember_atten}");
        assert!(hdr_snow_atten < 0.35, "bright HDR snow must still attenuate bloom at threshold=10.0: {hdr_snow_atten}");
        assert!(ember_atten > hdr_snow_atten * 3.0);
    }

    #[test]
    fn flut_blender_exact_order_and_midtones_1_1_08_behavior() {
        // 1. Exact BL2 FLUTBlender formula: `c1 = max(c0 - Shadows, 0.0) / max(HighLights, 1e-4)`
        //    (divides by HighLights alone, NOT HighLights - Shadows, and NO upper clamp before pow!).
        let mut s = PostProcessSettings::default();
        s.shadows = [0.1, 0.1, 0.1];
        s.high_lights = [0.9, 0.9, 0.9];
        let edge = eval_flut_blender_grade_gamma([0.05, 0.10, 0.95], &s);
        assert_eq!(edge[0], 0.0);
        assert_eq!(edge[1], 0.0);
        assert!(
            (edge[2] - (0.85 / 0.9)).abs() < 1e-5,
            "FLUTBlender must divide by HighLights alone ((0.95 - 0.1) / 0.9 = 0.94444), got {edge:?}"
        );
        let mid = eval_flut_blender_grade_gamma([0.5, 0.5, 0.5], &s);
        assert!((mid[0] - (0.4 / 0.9)).abs() < 1e-6);

        // No upper saturate clamp before pow(..., MidTones): with HighLights = 0.8 and MidTones = 2.0,
        // c0 = 0.9 -> c1 = 1.125 -> c2 = 1.265625 -> with Colorize = 0.5 -> c4 = 0.6328125 (> 0.5!).
        let mut boost = PostProcessSettings::default();
        boost.high_lights = [0.8, 0.8, 0.8];
        boost.mid_tones = [2.0, 2.0, 2.0];
        boost.colorize = [0.5, 0.5, 0.5];
        let b_out = eval_flut_blender_grade_gamma([0.9, 0.9, 0.9], &boost);
        let expected_boost = ((0.9f32 / 0.8) * (0.9 / 0.8)) * 0.5;
        assert!(
            (b_out[0] - expected_boost).abs() < 1e-5,
            "FLUTBlender must NOT clamp c1 <= 1.0 before pow: expected {expected_boost}, got {:?}",
            b_out
        );

        // 2. Exact Glacial_P Scene_MidTones = [1.0, 1.0, 0.8] boosts blue midtones cleanly.
        let mut glacial = PostProcessSettings::default();
        glacial.mid_tones = [1.0, 1.0, 0.8];
        let g_out = eval_flut_blender_grade_gamma([0.5, 0.5, 0.5], &glacial);
        assert!((g_out[0] - 0.5).abs() < 1e-6);
        assert!((g_out[1] - 0.5).abs() < 1e-6);
        let expected_b = pow_f32(0.5, 0.8);
        assert!(
            (g_out[2] - expected_b).abs() < 1e-6 && g_out[2] > 0.57,
            "Scene_MidTones=[1,1,0.8] must compute exact pow(0.5, 0.8)={expected_b}, got {:?}",
            g_out
        );

        // 3. Rec.601 desaturation weights (0.3, 0.59, 0.11) + Colorize applied last.
        let mut desat_s = PostProcessSettings::default();
        desat_s.desaturation = 1.0;
        desat_s.colorize = [0.8, 1.0, 1.2];
        let d_out = eval_flut_blender_grade_gamma([1.0, 0.0, 0.0], &desat_s);
        assert!((d_out[0] - 0.3 * 0.8).abs() < 1e-5, "{d_out:?}");
        assert!((d_out[1] - 0.3 * 1.0).abs() < 1e-5, "{d_out:?}");
        assert!((d_out[2] - 0.3 * 1.2).abs() < 1e-5, "{d_out:?}");

        // 4. WGSL check: FLUTBlender always runs after optional LUT sample; no ACES or soft_threshold left.
        let wgsl_srgb = resolve_shader_wgsl_for_format(true);
        let wgsl_unorm = resolve_shader_wgsl_for_format(false);
        assert!(wgsl_srgb.contains("const OUTPUT_IS_SRGB: bool = true;"));
        assert!(wgsl_unorm.contains("const OUTPUT_IS_SRGB: bool = false;"));
        assert!(wgsl_srgb.contains("fn tonemap_customizable("));
        assert!(wgsl_srgb.contains("fn apply_flut_blender_grade("));
        assert!(wgsl_srgb.contains("exp2(-3.0 * scene_luma)"));
        assert!(!wgsl_srgb.contains("fn aces_filmic("));
        assert!(!BLOOM_SHADER.contains("fn soft_threshold("));
        assert!(BLOOM_SHADER.contains("fn bloom_gather_tap("));
        let lut_pos = wgsl_srgb.find("sample_lut_256x16_gamma(c0)").expect("LUT sample present");
        let grade_pos = wgsl_srgb.find("apply_flut_blender_grade(c0)").expect("FLUTBlender grade present");
        assert!(lut_pos < grade_pos, "LUT must be sampled BEFORE FLUTBlender grading");
    }

    #[test]
    fn gpu_flut_blender_applies_over_bound_lut_and_matches_unorm_vs_srgb_without_double_gamma() {
        let Some((device, queue, errors)) = headless() else {
            return;
        };
        let (w, h) = (32u32, 32u32);
        let vp = Mat4::IDENTITY;

        // Build R<->B channel-swapping 256x16 LUT so red input becomes blue after LUT.
        let mut swap_rb = vec![0u8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
        for g in 0..16u32 {
            let gb = ((g * 255 + 7) / 15) as u8;
            for b in 0..16u32 {
                let bb = ((b * 255 + 7) / 15) as u8;
                for r in 0..16u32 {
                    let rb = ((r * 255 + 7) / 15) as u8;
                    let off = ((g * LUT_WIDTH + b * 16 + r) * 4) as usize;
                    swap_rb[off] = bb;
                    swap_rb[off + 1] = gb;
                    swap_rb[off + 2] = rb;
                    swap_rb[off + 3] = 255;
                }
            }
        }

        let render_solid = |format: wgpu::TextureFormat,
                            settings: PostProcessSettings,
                            with_lut: bool,
                            clear_rgb: [f64; 3]|
         -> [u8; 4] {
            let mut pass = PostProcessPass::new(&device, &queue, format).unwrap();
            *pass.config_mut() = PostProcessConfig::hdr(settings);
            pass.config_mut().ssao_strength = 0.0;
            pass.config_mut().ink_strength = 0.0;
            if with_lut {
                pass.set_lut_rgba(&device, &queue, &swap_rb).unwrap();
            }
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let out_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("l7 lut/format out"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let out_view = out_tex.create_view(&Default::default());
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("l7 lut/format test"),
            });
            {
                let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear hdr"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: clear_rgb[0],
                                g: clear_rgb[1],
                                b: clear_rgb[2],
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.05),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            let rgba = readback_rgba8(&device, &queue, &out_tex, w, h);
            let off = ((h / 2) * w + (w / 2)) as usize * 4;
            [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
        };

        // 1. With R<->B swap LUT bound: red HDR input becomes blue; THEN Scene_MidTones=[1,1,0.8]
        //    and Scene_Desaturation=1.0 MUST still apply on top of the LUT!
        let mut s_base = PostProcessSettings::default();
        s_base.enable_bloom = false;
        let lut_only = render_solid(wgpu::TextureFormat::Rgba8UnormSrgb, s_base.clone(), true, [0.4, 0.0, 0.0]);
        assert!(lut_only[2] > 150 && lut_only[0] < 20, "swap LUT must turn red into blue: {lut_only:?}");

        let mut s_mid = s_base.clone();
        s_mid.mid_tones = [1.0, 1.0, 0.8];
        let lut_plus_mid = render_solid(wgpu::TextureFormat::Rgba8UnormSrgb, s_mid.clone(), true, [0.2, 0.0, 0.0]);
        let lut_no_mid = render_solid(wgpu::TextureFormat::Rgba8UnormSrgb, s_base.clone(), true, [0.2, 0.0, 0.0]);
        assert!(
            lut_plus_mid[2] > lut_no_mid[2] + 8,
            "FLUTBlender Scene_MidTones=[1,1,0.8] must boost blue ON TOP of bound LUT: base={lut_no_mid:?}, mid={lut_plus_mid:?}"
        );

        let mut s_desat = s_base.clone();
        s_desat.desaturation = 1.0;
        let lut_plus_desat = render_solid(wgpu::TextureFormat::Rgba8UnormSrgb, s_desat, true, [0.4, 0.0, 0.0]);
        assert!(
            lut_plus_desat[0].abs_diff(lut_plus_desat[1]) <= 2 && lut_plus_desat[1].abs_diff(lut_plus_desat[2]) <= 2,
            "FLUTBlender desaturation=1.0 must neutralize LUT-swapped blue to grey: {lut_plus_desat:?}"
        );

        // 2. Zero double-gamma proof: Rgba8UnormSrgb and Rgba8Unorm display bytes must match within <= 1 LSB!
        let px_srgb = render_solid(wgpu::TextureFormat::Rgba8UnormSrgb, s_mid.clone(), false, [0.25, 0.18, 0.12]);
        let px_unorm = render_solid(wgpu::TextureFormat::Rgba8Unorm, s_mid, false, [0.25, 0.18, 0.12]);
        for ch in 0..3 {
            assert!(
                px_srgb[ch].abs_diff(px_unorm[ch]) <= 1,
                "Rgba8UnormSrgb ({px_srgb:?}) and Rgba8Unorm ({px_unorm:?}) must match within 1 LSB on ch {ch}"
            );
        }

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn gpu_bloom_exp2_attenuation_glows_on_dark_embers_without_washing_out_bright_snow() {
        let Some((device, queue, errors)) = headless() else {
            return;
        };

        // Synthetic 128x64 HDR scene:
        //   - Left half (x < 64): dark ember backdrop [0.02, 0.02, 0.02] with bright red emissive bar [6, 0, 0] at x in [28..36]
        //   - Right half (x >= 64): bright snow backdrop [0.85, 0.85, 0.85] with identical bright red emissive bar [6, 0, 0] at x in [92..100]
        const BLOOM_SCENE_WGSL: &str = r#"
@vertex
fn vs_b(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn fs_b(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    out.depth = 0.05;
    let x = pos.x;
    if ((x >= 28.0 && x < 36.0) || (x >= 92.0 && x < 100.0)) {
        out.color = vec4<f32>(6.0, 0.0, 0.0, 1.0);
    } else if (x < 64.0) {
        out.color = vec4<f32>(0.02, 0.02, 0.02, 1.0);
    } else {
        out.color = vec4<f32>(0.85, 0.85, 0.85, 1.0);
    }
    return out;
}
"#;
        let (w, h) = (128u32, 64u32);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("l7 bloom test scene"),
            source: wgpu::ShaderSource::Wgsl(BLOOM_SCENE_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("l7 bloom test layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("l7 bloom test pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_b"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_b"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("l7 bloom test out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        let run_pass = |enable_bloom: bool| -> Vec<u8> {
            let mut pass =
                PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
            let mut s = PostProcessSettings::default();
            s.enable_bloom = enable_bloom;
            s.bloom_scale = 1.0;
            s.bloom_threshold = 1.0;
            *pass.config_mut() = PostProcessConfig::hdr(s);
            pass.config_mut().ssao_strength = 0.0;
            pass.config_mut().ink_strength = 0.0;
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("l7 bloom run"),
            });
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("render bloom scene"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&pipeline);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };

        let img_on = run_pass(true);
        let img_off = run_pass(false);
        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let off = ((y * w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        // Compare red halo 6 px beside each emissive bar (x=22 on dark embers vs x=86 on bright snow).
        let dark_on = px(&img_on, 22, 32);
        let dark_off = px(&img_off, 22, 32);
        let snow_on = px(&img_on, 86, 32);
        let snow_off = px(&img_off, 86, 32);

        let dark_delta = dark_on[0].saturating_sub(dark_off[0]);
        let snow_delta = snow_on[0].saturating_sub(snow_off[0]);
        assert!(
            dark_delta >= 25,
            "dark ember backdrop beside bright emissive must bloom strongly: on={dark_on:?} off={dark_off:?}"
        );
        // With live default `BL2_BLOOM_SCREEN_BLEND_THRESHOLD = 10.0`
        // (`RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1) + dual-octave wide bloom, bright snow still
        // stays strongly compressed vs dark embers (dark_delta ~190 vs snow_delta ~34).
        assert!(
            snow_delta <= 40 && dark_delta > snow_delta * 4,
            "exp2(-3*luma) must keep bright snow strongly attenuated vs dark embers: dark_delta={dark_delta} snow_delta={snow_delta} (snow on={snow_on:?} off={snow_off:?})"
        );

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn tonemapper_scale_headroom_guards_bloom_and_keeps_glacial_bit_identical() {
        // 1. Glacial_P baseline (`Scene_TonemapperScale = 1.0`): exact SceneExposure = 1.0,
        //    clipping headroom = 14.0, and dynamic Tonemapper_Customizable(S = 1.0).
        let mut glacial_pp = PostProcessSettings::default();
        glacial_pp.tonemapper_scale = 1.0;
        glacial_pp.bloom_threshold = 1.0;
        let glacial_cfg = PostProcessConfig::hdr(glacial_pp);
        assert_eq!(glacial_cfg.effective_hdr_exposure(), 1.0);
        assert_eq!(glacial_cfg.effective_bloom_exposure(), 1.0);
        assert!((glacial_cfg.tonemapper_clip_radiance() - BL2_TONEMAPPER_RANGE).abs() < 1e-4);
        let glacial_mid = eval_tonemap_and_grade_rgb([0.18; 3], &glacial_cfg);
        assert!(glacial_mid[0] > 0.15 && glacial_mid[0] < 0.25, "{glacial_mid:?}");

        // 2. Sanctuary_P `WorldInfo_2` (`S = 1.5`) & interior `PostProcessVolume_0` (`S = 2.0`):
        //    - Bloom gather uses exact SceneExposure = 1.0 so diffuse walls (L = 0.55) stay below
        //      Bloom_Threshold = 1.0 (zero diffuse bloom blowout), while emissive highlights (L = 2.0)
        //      gather bloom cleanly (`(2.0 - 1.0) * 0.5 = 0.5`).
        //    - Dynamic `S` in `Tonemapper_Customizable` lifts Sanctuary brighter than Glacial while
        //      keeping Range = 14.0 headroom intact!
        for tm in [1.5f32, 2.0f32] {
            let mut s = PostProcessSettings::default();
            s.tonemapper_scale = tm;
            s.bloom_threshold = 1.0;
            s.shadows = [0.025, 0.025, 0.025];
            s.mid_tones = [1.1, 1.0, 1.0];
            let cfg = PostProcessConfig::hdr(s);
            assert_eq!(cfg.effective_bloom_exposure(), 1.0);
            let wall_scaled = [0.55 * cfg.effective_bloom_exposure(); 3];
            assert_eq!(
                eval_bloom_gather_weight(wall_scaled, cfg.effective_bloom_threshold()),
                0.0,
                "sunlit diffuse wall must not trigger bloom blowout at tm={tm}"
            );
            let neon_scaled = [2.0 * cfg.effective_bloom_exposure(); 3];
            assert!(
                eval_bloom_gather_weight(neon_scaled, cfg.effective_bloom_threshold()) >= 0.50,
                "HDR emissive must still gather bloom cleanly at tm={tm}"
            );
            assert!(
                (cfg.tonemapper_clip_radiance() - BL2_TONEMAPPER_RANGE).abs() < 1e-4,
                "tonemapper headroom must stay exact Range=14.0 at tm={tm}: {}",
                cfg.tonemapper_clip_radiance()
            );
            let wall_out = eval_tonemap_and_grade_rgb([0.50; 3], &cfg);
            let hdr_out = eval_tonemap_and_grade_rgb([3.0; 3], &cfg);
            assert!(wall_out[1] < 0.80, "sunlit wall must not blow out at tm={tm}: {wall_out:?}");
            assert!(hdr_out[1] > wall_out[1] && hdr_out[1] < 0.995, "{hdr_out:?}");
        }

        // 3. Dimmed volume (`S = 0.9`) maps lower than `S = 1.0` inside dynamic Tonemapper_Customizable
        //    while SceneExposure stays exact 1.0.
        let mut dim_pp = PostProcessSettings::default();
        dim_pp.tonemapper_scale = 0.9;
        let dim_cfg = PostProcessConfig::hdr(dim_pp);
        assert_eq!(dim_cfg.effective_hdr_exposure(), 1.0);
        assert_eq!(dim_cfg.effective_bloom_exposure(), 1.0);
        assert!(
            eval_tonemap_and_grade_rgb([0.18; 3], &dim_cfg)[0] < glacial_mid[0],
            "S=0.9 must tonemap darker than S=1.0"
        );

        // 4. WGSL fs_resolve uses pp.tonemap_abz_s (dynamic S) and never double-applies grade_params.x.
        let wgsl = resolve_shader_wgsl();
        assert!(wgsl.contains("pp.tonemap_abz_s"));
        assert!(
            !wgsl.contains("pp.grade_params.x"),
            "fs_resolve must never double-apply Scene_TonemapperScale via pp.grade_params.x"
        );
    }
}

#[cfg(test)]
mod l8_viewmodel_ink_vignette_fog_tests {
    //! Loop 8/9/10 unit & headless GPU readback tests proving:
    //! 1. Foreground viewmodel (`d_vm > 1e-6`) receives zero world-depth ink bleed / zero sky
    //!    exposure shift and crisp two-sided `FForegroundEdgeDetection` contour ink.
    //! 2. Two-part fog-ink attenuation preserves `>= 0.80` ink at `z <= 960 uu` (boss titlecard KD
    //!    hold) under Glacial fog while softening mid-far wreckage ribs (`<= 0.30` at `z = 1800 uu`),
    //!    dissolving cleanly to `0.0` at `z >= 2350 uu` (far wreckage & mountains), and staying
    //!    exact `1.0` when `fog_ink_density == 0.0`.
    //! 3. Always-on gameplay `Vignette_Gray` darkens corners (`TL/TC ~ 0.70-0.82` on uniform
    //!    synthetic backdrop, targeting `0.86-0.90` on live Glacial sky) while leaving center
    //!    (`r <= 0.35`) at exact `1.0`, and gates off cleanly under menu/FFYL overrides.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn headless() -> Option<(wgpu::Device, wgpu::Queue, std::sync::Arc<std::sync::Mutex<Vec<String>>>)> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("l8 postprocess readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("l8 postprocess copy"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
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
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    fn fog_ink_attenuation_and_gameplay_vignette_cpu_mirrors_and_wgsl_contracts() {
        let wgsl = resolve_shader_wgsl();
        assert!(wgsl.contains("@group(0) @binding(8) var vm_depth_tex: texture_depth_2d;"));
        assert!(wgsl.contains("compute_bl2_foreground_ink_alpha("));
        assert!(wgsl.contains("eval_gameplay_vignette("));
        assert!(
            !wgsl.contains("z_fog_ink * 5.5"),
            "legacy 5.5x fog-ink erase multiplier must be completely removed"
        );
        assert!(
            !wgsl.contains("), 0.35, 1.0)"),
            "Loop 8 0.35 fog-ink floor must be removed so distant mountains dissolve cleanly"
        );
        assert!(
            wgsl.contains("min(pp.size_near_ink.z / d_c, 64000.0)"),
            "fog-ink depth clamp must reach 64000 uu for distant horizon mountains"
        );
        assert!(
            wgsl.contains("fog_ink_secondary: vec4<f32>"),
            "ResolveParams must expose secondary fog ink & fast 4-tap uniform row"
        );
        assert!(
            wgsl.contains("fog_ink_dissolve: vec4<f32>"),
            "ResolveParams must expose far-distance linear horizon dissolve uniform row"
        );
        assert!(
            wgsl.contains("compute_bl2_ink_alpha_4tap("),
            "fs_resolve must dispatch fast 4-tap cardinal ink on iGPU profile"
        );
        assert!(
            wgsl.contains("pow(max(one_minus_fog, 1e-6), 2.2)"),
            "dual-fog ink dissolve must attenuate via pow(1 - combined_fog_t, 2.2)"
        );
        assert!(crate::ink::WILLOW_FOREGROUND_INK_NEAR_UU > 0.0);
        assert!((FOG_INK_OPTICAL_SCALE - 0.95).abs() < 1e-6);

        // Fog-ink attenuation (`FOG_INK_OPTICAL_SCALE = 0.95`, `pow(1 - combined_fog_t, 2.2)`):
        // - z <= 550 uu -> exact 1.0 (100% razor-crisp foreground)
        // - fog_density == 0.0 -> exact 1.0 at all depths (Sanctuary crisp & unchanged)
        // - z = 960 uu -> retains strong charcoal silhouette (0.64..=0.90 across Glacial densities)
        // - z = 2500 uu -> strongly softens fogged distant wreckage (<= 0.20)
        // - z >= 4200 uu (distant cliffs, masts, wreckage & peaks) -> dissolves cleanly to 0.0
        assert_eq!(eval_fog_ink_attenuation(400.0, 0.0005), 1.0);
        assert_eq!(eval_fog_ink_attenuation(550.0, 0.0005), 1.0);
        assert_eq!(eval_fog_ink_attenuation(960.0, 0.0), 1.0);
        assert_eq!(eval_fog_ink_attenuation(1_800.0, 0.0), 1.0);
        assert_eq!(eval_fog_ink_attenuation(2_400.0, 0.0), 1.0);
        assert_eq!(eval_fog_ink_attenuation(6_000.0, 0.0), 1.0);
        assert_eq!(eval_fog_ink_attenuation(60_000.0, 0.0), 1.0);
        for density in [0.00018f32, 0.00025, 0.0004, 0.0005] {
            let att_kd = eval_fog_ink_attenuation(960.0, density);
            assert!(
                (0.64..=0.90).contains(&att_kd),
                "z=960 uu with Glacial density={density} must keep strong ink attenuation (0.64..=0.90), got {att_kd}"
            );
            let att_mid = eval_fog_ink_attenuation(2_500.0, density);
            assert!(
                att_mid <= 0.20,
                "z=2500 uu with Glacial density={density} must strongly attenuate fogged wreckage (<= 0.20), got {att_mid}"
            );
            for far_z in [4_200.0f32, 6_500.0, 8_000.0, 25_000.0, 60_000.0] {
                let far = eval_fog_ink_attenuation(far_z, density);
                assert!(
                    far <= FOG_INK_ATMOSPHERIC_FLOOR,
                    "distant cliff/mast at z={far_z} uu with density={density} must dissolve cleanly (<= 0.04), got {far}"
                );
            }
        }
        // Smooth monotonic falloff across the horizon dissolve band (1200..4200 uu).
        let att_1200 = eval_fog_ink_attenuation(1_200.0, 0.00025);
        let att_2000 = eval_fog_ink_attenuation(2_000.0, 0.00025);
        let att_3000 = eval_fog_ink_attenuation(3_000.0, 0.00025);
        let att_3800 = eval_fog_ink_attenuation(3_800.0, 0.00025);
        let att_4200 = eval_fog_ink_attenuation(4_200.0, 0.00025);
        assert!(
            att_1200 > att_2000 && att_2000 > att_3000 && att_3000 > att_3800 && att_3800 >= att_4200
        );
        assert_eq!(att_4200, 0.0);

        // Exact BL2 1.0 net HDR bloom composite scale capped at MAX_EFFECTIVE_BLOOM_SCALE (2.0).
        let mut bloom_s = PostProcessSettings::default();
        bloom_s.enable_bloom = true;
        bloom_s.bloom_scale = 1.0;
        let bloom_cfg = PostProcessConfig::hdr(bloom_s.clone());
        assert!((BLOOM_COMPOSITE_SCALE_GAIN - 1.0).abs() < 1e-6);
        assert!((bloom_cfg.effective_bloom_composite_scale() - 1.0).abs() < 1e-6);
        bloom_s.bloom_scale = 3.0;
        let bloom_hi = PostProcessConfig::hdr(bloom_s);
        assert!((bloom_hi.effective_bloom_composite_scale() - MAX_EFFECTIVE_BLOOM_SCALE).abs() < 1e-6);
        assert!(wgsl.contains("fn apply_bl2_hdr_vignette("));

        // Always-on gameplay vignette: strictly 1.0 throughout center (r <= 0.35 in NDC),
        // left-right symmetric, and final corner calibration (~5-6% darker than Loop 9 at extreme
        // corners: TL/TC in 0.70..=0.82 on uniform backdrop, extreme top corners ~ 0.63).
        for uv in [
            [0.50f32, 0.50],
            [0.50 + 0.175, 0.50], // r = 0.35 right
            [0.50 - 0.175, 0.50], // r = 0.35 left
            [0.50, 0.50 + 0.175], // r = 0.35 bottom
            [0.50, 0.50 - 0.175], // r = 0.35 top
            [0.50 + 0.12, 0.50 - 0.12], // r = 0.339 diagonal
            [0.50 - 0.12, 0.50 + 0.12],
        ] {
            assert_eq!(
                eval_gameplay_vignette(uv),
                1.0,
                "center r <= 0.35 must stay strictly 1.0 at uv={uv:?}"
            );
        }
        let tl_extreme = eval_gameplay_vignette([0.0, 0.0]);
        let tr_extreme = eval_gameplay_vignette([1.0, 0.0]);
        let bl_extreme = eval_gameplay_vignette([0.0, 1.0]);
        assert!((tl_extreme - tr_extreme).abs() < 1e-6);
        assert!(
            (0.60..=0.66).contains(&tl_extreme),
            "extreme top corner must darken ~5-6% past Loop 9's 0.69 (expected ~0.63), got {tl_extreme}"
        );
        assert!(
            (0.74..=0.80).contains(&bl_extreme),
            "extreme bottom corner must darken subtly (~0.77), got {bl_extreme}"
        );
        for (tl_uv, tc_uv) in [
            ([0.05, 0.05], [0.50, 0.05]),
            ([0.08, 0.08], [0.50, 0.08]),
            ([0.10, 0.10], [0.50, 0.10]),
        ] {
            let tl = eval_gameplay_vignette(tl_uv);
            let tr = eval_gameplay_vignette([1.0 - tl_uv[0], tl_uv[1]]);
            let tc = eval_gameplay_vignette(tc_uv);
            assert!((tl - tr).abs() < 1e-6, "left-right symmetry failed at {tl_uv:?}");
            let ratio = tl / tc;
            assert!(
                (0.70..=0.82).contains(&ratio),
                "TL/TC at {tl_uv:?} must land in 0.70..=0.82, got {ratio} (tl={tl}, tc={tc})"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn gpu_vm_depth_eliminates_world_ink_bleed_and_draws_foreground_silhouette_ink() {
        let Some((device, queue, errors)) = headless() else {
            panic!("no GPU or software adapter available");
        };

        // Synthetic 160x120 scene:
        //   - World scene_depth has a massive vertical silhouette cliff at x = 80 (z = 120 uu on
        //     left vs sky z = inf / d = 0 on right). Without VM depth isolation, this sharp world
        //     cliff slices a pitch-black Willow ink stripe straight down x = 79 across the center
        //     viewmodel box AND gives the right half sky exposure!
        //   - Foreground viewmodel box covers x in [48..112], y in [30..90] at flat VM depth z = 20 uu
        //     (`d_vm = 1.0 / 20.0`), straddling the x = 80 world cliff!
        const WORLD_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    // Uniform neutral pistol/world color so any ink line or exposure shift stands out immediately.
    out.color = vec4<f32>(0.45, 0.45, 0.45, 1.0);
    // Sharp world depth cliff at x = 80: near Bullymong (z=120 uu) on left, sky (d=0) on right.
    out.depth = select(0.0, 10.0 / 120.0, pos.x < 80.0);
    return out;
}
"#;
        const VM_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    if (pos.x >= 48.0 && pos.x < 112.0 && pos.y >= 30.0 && pos.y < 90.0) {
        out.color = vec4<f32>(0.50, 0.48, 0.46, 1.0);
        out.depth = 1.0 / 20.0;
    } else {
        discard;
    }
    return out;
}
"#;
        let (w, h) = (160u32, 120u32);
        let make_pipe = |label: &str, src: &str| {
            let m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let l = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&l),
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let world_pipe = make_pipe("l8 world cliff", WORLD_WGSL);
        let vm_pipe = make_pipe("l8 vm box", VM_WGSL);

        let vm_depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("l8 vm depth"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let vm_depth_view = vm_depth_tex.create_view(&Default::default());
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("l8 vm resolve out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = crate::frame::perspective_reverse_z_infinite(70.0, w as f32 / h as f32, 10.0)
            .unwrap();

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(pp);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = DEFAULT_WORLD_INK_STRENGTH;

        let run = |pass: &mut PostProcessPass, bind_vm_depth: bool| -> Vec<u8> {
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("world pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&world_pipe);
                rp.draw(0..3, 0..1);
            }
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("vm pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &vm_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&vm_pipe);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve_with_backdrop_and_vm_depth(
                &device,
                &queue,
                &mut enc,
                &out_view,
                (w, h),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                bind_vm_depth.then_some(&vm_depth_view),
            );
            queue.submit([enc.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };

        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let off = ((y * w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        // Without VM depth isolation: background world cliff bleeds dark charcoal ink across x=79 on the pistol!
        let unisolated = run(&mut pass, false);
        assert!(
            px(&unisolated, 79, 60)[0] < 70,
            "control without vm_depth must reproduce world-ink bleed at x=79: {:?}",
            px(&unisolated, 79, 60)
        );

        // With VM depth isolation:
        let isolated = run(&mut pass, true);
        let vm_left_interior = px(&isolated, 64, 60);
        let vm_over_world_cliff = px(&isolated, 79, 60);
        let vm_over_world_sky = px(&isolated, 96, 60);
        let vm_outer_contour = px(&isolated, 48, 60);
        let world_cliff_above_vm = px(&isolated, 79, 15);

        // 1. ZERO world-ink bleed across the pistol at x=79 (matches interior brightness!).
        assert!(
            vm_over_world_cliff[0].abs_diff(vm_left_interior[0]) <= 2 && vm_over_world_cliff[0] > 170,
            "VM pixel over sharp world cliff must have ZERO world-ink bleed: cliff={vm_over_world_cliff:?} interior={vm_left_interior:?}"
        );
        // 2. ZERO sky-exposure shift on VM pixels over background sky!
        assert!(
            vm_over_world_sky[0].abs_diff(vm_left_interior[0]) <= 3,
            "VM pixel over world sky must keep uniform world exposure (not sky_exposure): over_sky={vm_over_world_sky:?} interior={vm_left_interior:?}"
        );
        // 3. Crisp FForegroundEdgeDetection charcoal silhouette ink along VM outer contour (x=48)!
        assert!(
            (35..=70).contains(&vm_outer_contour[0])
                && (35..=70).contains(&vm_outer_contour[1])
                && (35..=70).contains(&vm_outer_contour[2]),
            "VM outer silhouette at x=48 must receive tinted charcoal foreground ink (no #000000 crush): {vm_outer_contour:?}"
        );
        // 4. World pixels outside the viewmodel STILL receive normal world-depth Willow ink!
        assert!(
            (35..=70).contains(&world_cliff_above_vm[0]),
            "world silhouette above VM (y=15, x=79) must keep world Willow charcoal ink: {world_cliff_above_vm:?}"
        );

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn gpu_mid_distance_fog_preserves_ink_and_gameplay_vignette_darkens_corners() {
        let Some((device, queue, errors)) = headless() else {
            panic!("no GPU or software adapter available");
        };

        // Part A: Three-band depth readback under fog (`fog_ink_density = 0.0005`):
        // - Bottom band (y >= 64): boss titlecard KD hold at z = 960 uu keeps strong charcoal ink.
        // - Middle band (32 <= y < 64): mid-far rib at z = 1800 uu softens gently.
        // - Top band (y < 32): distant cliff/turbine at z = 6800 uu retains subtle atmospheric ink floor (~0.18).
        const ACTOR_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    out.color = vec4<f32>(0.55, 0.55, 0.55, 1.0);
    // Top band (y < 32): distant cliff/turbine (z = 6800 uu) on left bordering sky (d = 0) on right.
    // Middle band (32 <= y < 64): mid-far rib (z = 1800 uu) on left bordering sky on right.
    // Bottom band (y >= 64): boss titlecard KD hold (z = 960 uu) on left bordering sky on right.
    var z = 960.0;
    if (pos.y < 32.0) {
        z = 6800.0;
    } else if (pos.y < 64.0) {
        z = 1800.0;
    }
    out.depth = select(0.0, 10.0 / z, pos.x < 64.0);
    return out;
}
"#;
        let (w, h) = (128u32, 96u32);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("l8 actor fog ink"),
            source: wgpu::ShaderSource::Wgsl(ACTOR_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("l8 actor fog ink layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("l8 actor fog ink pipe"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("l8 fog/vig out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = crate::frame::perspective_reverse_z_infinite(70.0, w as f32 / h as f32, 10.0)
            .unwrap();

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(pp);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = DEFAULT_WORLD_INK_STRENGTH;
        pass.set_ink_fog_density(0.0005);

        let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("actor fog ink scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &hdr_c,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &hdr_d,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&pipe);
            rp.draw(0..3, 0..1);
        }
        pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        queue.submit([enc.finish()]);
        let img = readback_rgba8(&device, &queue, &out_tex, w, h);
        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let off = ((y * w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };
        let actor_interior = px(&img, 58, 80);
        let actor_silhouette = px(&img, 63, 80);
        let effective_atten =
            1.0 - (f32::from(actor_silhouette[0]) / f32::from(actor_interior[0].max(1)));
        assert!(
            (0.44..=0.70).contains(&effective_atten),
            "world silhouette at z=960 uu with fog_ink_density=0.0005 must keep strong charcoal ink (0.44..=0.70), got {effective_atten:?} (sil={actor_silhouette:?}, interior={actor_interior:?})"
        );
        let wreck_interior = px(&img, 58, 48);
        let wreck_silhouette = px(&img, 63, 48);
        let wreck_atten =
            1.0 - (f32::from(wreck_silhouette[0]) / f32::from(wreck_interior[0].max(1)));
        assert!(
            (0.08..=0.25).contains(&wreck_atten) && wreck_atten < effective_atten,
            "mid-far rib at z=1800 uu with fog_ink_density=0.0005 must strongly soften below near ink (0.08..=0.25), got {wreck_atten:?} (sil={wreck_silhouette:?}, interior={wreck_interior:?})"
        );
        let mountain_interior = px(&img, 58, 16);
        let mountain_silhouette = px(&img, 63, 16);
        let mountain_atten =
            1.0 - (f32::from(mountain_silhouette[0]) / f32::from(mountain_interior[0].max(1)));
        assert!(
            mountain_atten <= 0.05,
            "distant cliff/turbine at z=6800 uu under fog must dissolve cleanly (<= 0.05), got {mountain_atten:?} (sil={mountain_silhouette:?}, interior={mountain_interior:?})"
        );

        // Part B: Uniform HDR sky/backdrop readback verifies always-on gameplay Vignette_Gray:
        // TL/TC in 0.71..=0.79 while center luminance stays unchanged (~1.0), and gates OFF cleanly
        // when InventoryBackdropParams or FFYL/DownPostProcessParams is active!
        pass.config_mut().ink_strength = 0.0;
        let run_uniform = |pass: &mut PostProcessPass, bd: InventoryBackdropParams| -> Vec<u8> {
            let (hc, hd) = pass.begin_scene(&device, w, h);
            let mut e = device.create_command_encoder(&Default::default());
            {
                let _clear = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("uniform hdr"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hc,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.40,
                                g: 0.45,
                                b: 0.55,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hd,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.05),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
            pass.encode_resolve_with_backdrop(&device, &queue, &mut e, &out_view, (w, h), &vp, 10.0, bd);
            queue.submit([e.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };

        let luma = |c: [u8; 4]| -> f32 {
            0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])
        };
        let gameplay = run_uniform(&mut pass, InventoryBackdropParams::disabled());
        let tl_luma = luma(px(&gameplay, 8, 6)); // uv ~ (0.066, 0.068)
        let tc_luma = luma(px(&gameplay, w / 2, 6));
        let center_luma = luma(px(&gameplay, w / 2, h / 2));
        let tl_over_tc = tl_luma / tc_luma;
        assert!(
            (0.71..=0.79).contains(&tl_over_tc),
            "always-on gameplay vignette TL/TC must fall in 0.71..=0.79, got {tl_over_tc:?} (tl={tl_luma:?}, tc={tc_luma:?}, center={center_luma:?})"
        );

        // When menu backdrop override is active (with its own vignette=0, gain=1), gameplay vignette gates OFF!
        let mut neutral_bd = InventoryBackdropParams::inventory();
        neutral_bd.glass_enabled = false;
        neutral_bd.glass_opacity = 0.0;
        neutral_bd.world_gain = 1.0;
        neutral_bd.desaturation = 0.0;
        neutral_bd.vignette_strength = 0.0;
        neutral_bd.blur_strength = 0.0;
        let gated_off = run_uniform(&mut pass, neutral_bd);
        let gated_center = luma(px(&gated_off, w / 2, h / 2));
        let gated_tl = luma(px(&gated_off, 8, 6));
        assert!(
            (center_luma - gated_center).abs() <= 2.5,
            "gameplay vignette must leave center luminance unchanged (~1.0): gameplay={center_luma:?} gated_off={gated_center:?}"
        );
        assert!(
            (gated_tl - gated_center).abs() <= 2.5,
            "menu backdrop override must gate off gameplay vignette: gated_tl={gated_tl:?} gated_center={gated_center:?}"
        );

        // When FFYL/down post-process is active (with minimal world_gain delta, zero tunnel),
        // always-on gameplay vignette ALSO gates OFF cleanly!
        pass.set_down_post_process(DownPostProcessParams {
            world_gain: 0.999,
            ..DownPostProcessParams::default()
        });
        let ffyl_off = run_uniform(&mut pass, InventoryBackdropParams::disabled());
        let ffyl_center = luma(px(&ffyl_off, w / 2, h / 2));
        let ffyl_tl = luma(px(&ffyl_off, 8, 6));
        assert!(
            (ffyl_tl - ffyl_center).abs() <= 2.5,
            "FFYL/down override must gate off gameplay vignette: ffyl_tl={ffyl_tl:?} ffyl_center={ffyl_center:?}"
        );
        pass.set_down_post_process(DownPostProcessParams::default());

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}

#[cfg(test)]
mod w7_5_bind_group_cache_and_igpu_bloom_tests {
    use super::*;
    use crate::executor::block_on;

    fn headless_gpu() -> Option<(
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    )> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn make_depth_view(device: &wgpu::Device, w: u32, h: u32, label: &str) -> wgpu::TextureView {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        tex.create_view(&Default::default())
    }

    fn make_color_view(
        device: &wgpu::Device,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        label: &str,
    ) -> wgpu::TextureView {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        tex.create_view(&Default::default())
    }

    #[test]
    fn vm_depth_bind_group_caches_on_steady_frames_and_invalidates_on_resize_and_gen_bump() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };
        let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pass = PostProcessPass::new(&device, &queue, fmt).unwrap();
        *pass.config_mut() = PostProcessConfig::hdr(PostProcessSettings::default());
        pass.set_render_scale(1.0);

        let vp = crate::frame::perspective_reverse_z_infinite(60.0, 16.0 / 9.0, 10.0).unwrap();
        let out_128 = make_color_view(&device, 128, 72, fmt, "w7_5 out 128");
        let vm_a = make_depth_view(&device, 128, 72, "w7_5 vm depth a");

        // 5 consecutive steady frames with the same vm_depth handle: exactly 1 bind group created!
        assert_eq!(pass.vm_resolve_bind_group_creations(), 0);
        for _ in 0..5 {
            let _ = pass.begin_scene(&device, 128, 72);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_backdrop_and_vm_depth(
                &device,
                &queue,
                &mut enc,
                &out_128,
                (128, 72),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_a),
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(
            pass.vm_resolve_bind_group_creations(),
            1,
            "steady frames with unchanged vm_depth must allocate 0 additional bind groups"
        );

        // Passing None and returning to the same vm_depth keeps the cached bind group warm.
        {
            let _ = pass.begin_scene(&device, 128, 72);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve(&device, &queue, &mut enc, &out_128, (128, 72), &vp, 10.0);
            queue.submit([enc.finish()]);
        }
        {
            let _ = pass.begin_scene(&device, 128, 72);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_backdrop_and_vm_depth(
                &device,
                &queue,
                &mut enc,
                &out_128,
                (128, 72),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_a),
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(pass.vm_resolve_bind_group_creations(), 1);

        // Resizing scene targets invalidates the cache once, then steady frames hit cache again.
        let out_160 = make_color_view(&device, 160, 90, fmt, "w7_5 out 160");
        let vm_b = make_depth_view(&device, 160, 90, "w7_5 vm depth b");
        for _ in 0..3 {
            let _ = pass.begin_scene(&device, 160, 90);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_backdrop_and_vm_depth(
                &device,
                &queue,
                &mut enc,
                &out_160,
                (160, 90),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_b),
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(
            pass.vm_resolve_bind_group_creations(),
            2,
            "resize must invalidate and rebuild exactly once"
        );

        // Replacing the LUT invalidates targets & vm resolve cache cleanly.
        let lut = identity_lut_256x16_rgba();
        pass.set_lut_rgba(&device, &queue, &lut).unwrap();
        for _ in 0..2 {
            let _ = pass.begin_scene(&device, 160, 90);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_backdrop_and_vm_depth(
                &device,
                &queue,
                &mut enc,
                &out_160,
                (160, 90),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_b),
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(pass.vm_resolve_bind_group_creations(), 3);

        // Explicit vm_depth_gen API caches on matching gen and rebuilds cleanly on gen bump.
        for _ in 0..3 {
            let _ = pass.begin_scene(&device, 160, 90);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_vm_depth_gen(
                &device,
                &queue,
                &mut enc,
                &out_160,
                (160, 90),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_b),
                1,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(pass.vm_resolve_bind_group_creations(), 4);

        for _ in 0..3 {
            let _ = pass.begin_scene(&device, 160, 90);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_vm_depth_gen(
                &device,
                &queue,
                &mut enc,
                &out_160,
                (160, 90),
                &vp,
                10.0,
                InventoryBackdropParams::disabled(),
                Some(&vm_b),
                2,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(
            pass.vm_resolve_bind_group_creations(),
            5,
            "bumping vm_depth_gen must rebuild once and then hit cache"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn igpu_bloom_fast_path_packs_zero_bloom_scale_and_toggles_cleanly() {
        let mut cfg = PostProcessConfig::hdr(PostProcessSettings::default());
        assert!(cfg.bloom_enabled);
        assert!(cfg.effective_bloom_composite_scale() > 0.0);
        assert!(cfg.effective_bloom_scale() > 0.0);

        cfg.bloom_enabled = false;
        assert_eq!(cfg.effective_bloom_composite_scale(), 0.0);
        assert_eq!(cfg.effective_bloom_scale(), 0.0);
        let bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        let packed_bloom_scale = f32::from_le_bytes(bytes[7 * 4..8 * 4].try_into().unwrap());
        assert_eq!(
            packed_bloom_scale, 0.0,
            "disabling bloom must pack flags.w = 0.0 so fs_resolve skips bloom_tex sampling"
        );
    }
}

#[cfg(test)]
mod wa4_ink_dual_fog_tests {
    //! Wave A Lane WA-4 synthetic unit and headless GPU tests verifying:
    //! 1. `ResolveParams` 256-byte (`16 x vec4<f32>`) uniform alignment & packing for dual-fog ink
    //!    and iGPU 4-tap fast ink toggle.
    //! 2. Dual-fog + far-horizon comic ink dissolve (`pow(1 - combined_fog_t, 2.2)`,
    //!    `FOG_INK_OPTICAL_SCALE = 0.95`) strongly attenuates distant `1500..2500 uu` fogged
    //!    outlines while keeping foreground `200 uu` silhouettes `>= 0.95` and `Sanctuary_P`
    //!    visually crisp and unchanged.
    //! 3. `set_integrated_gpu_profile(true)` enables 4-tap fast ink & `false` restores 8-tap ink,
    //!    with live `wgpu` shader compilation, pipeline creation, and pixel readback proof.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn read_word(bytes: &[u8], idx: usize) -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    }

    fn headless_gpu() -> Option<(
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    )> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wa4 readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    fn resolve_params_256_byte_alignment_and_dual_fog_uniform_packing() {
        assert_eq!(std::mem::size_of::<ResolveParams>(), 352);
        assert_eq!(RESOLVE_PARAMS_BYTES, 352);
        assert_eq!(std::mem::size_of::<ResolveParams>() % 16, 0);

        // Default config packs zero secondary fog, zero far dissolve, and 8-tap (fast_ink_4tap = 0).
        let mut cfg = PostProcessConfig::default();
        let def_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert_eq!(def_bytes.len(), 352);
        for idx in 56..64 {
            assert_eq!(read_word(&def_bytes, idx), 0.0, "default word {idx} must be 0.0");
        }

        // Active secondary fog + explicit far dissolve + iGPU 4-tap flag pack into rows 14..15.
        cfg.secondary_fog_ink_density = 0.00045;
        cfg.secondary_fog_ink_start = 350.0;
        cfg.secondary_fog_ink_max_opacity = 0.85;
        cfg.linear_fog_ink_start = 1_400.0;
        cfg.linear_fog_ink_end = 4_200.0;
        cfg.fast_ink_4tap = true;
        let active_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert!((read_word(&active_bytes, 56) - 0.00045).abs() < 1e-7);
        assert!((read_word(&active_bytes, 57) - 350.0).abs() < 1e-5);
        assert!((read_word(&active_bytes, 58) - 0.85).abs() < 1e-6);
        assert_eq!(read_word(&active_bytes, 59), 1.0);
        assert!((read_word(&active_bytes, 60) - 1_400.0).abs() < 1e-4);
        assert!((read_word(&active_bytes, 61) - 4_200.0).abs() < 1e-4);
        assert_eq!(read_word(&active_bytes, 62), 1.0);
        assert_eq!(read_word(&active_bytes, 63), 0.0);

        // Non-finite and out-of-range inputs sanitize cleanly without emitting NaN/Inf.
        cfg.secondary_fog_ink_density = f32::NAN;
        cfg.secondary_fog_ink_start = f32::INFINITY;
        cfg.secondary_fog_ink_max_opacity = -3.0;
        cfg.linear_fog_ink_start = f32::NAN;
        cfg.linear_fog_ink_end = f32::INFINITY;
        cfg.fast_ink_4tap = false;
        let bad_bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        for idx in 56..64 {
            let v = read_word(&bad_bytes, idx);
            assert!(v.is_finite() && v == 0.0, "sanitized word {idx} must be finite 0.0, got {v}");
        }
    }

    #[test]
    fn dual_fog_ink_dissolve_attenuates_distant_wreckage_and_preserves_foreground_and_sanctuary() {
        // 1. Glacial_P dual-fog (primary 0.00025 + dense low blizzard secondary slab 0.00045 @ start 0.0,
        //    max_opacity 0.85): foreground 200 uu & < 500 uu stay >= 0.95 (exact 1.0), while distant
        //    1500..2500 uu Hyperion wreckage outlines dissolve strongly!
        let fg_200 = eval_dual_fog_ink_attenuation(200.0, 0.00025, 0.00045, 0.0, 0.85, 0.0, 0.0);
        let fg_499 = eval_dual_fog_ink_attenuation(499.0, 0.00025, 0.00045, 0.0, 0.85, 0.0, 0.0);
        let mid_1500 = eval_dual_fog_ink_attenuation(1_500.0, 0.00025, 0.00045, 0.0, 0.85, 0.0, 0.0);
        let far_2200 = eval_dual_fog_ink_attenuation(2_200.0, 0.00025, 0.00045, 0.0, 0.85, 0.0, 0.0);
        let far_2500 = eval_dual_fog_ink_attenuation(2_500.0, 0.00025, 0.00045, 0.0, 0.85, 0.0, 0.0);
        assert!(fg_200 >= 0.95 && (fg_200 - 1.0).abs() < 1e-6, "foreground 200 uu must stay >= 0.95, got {fg_200}");
        assert!(fg_499 >= 0.95 && (fg_499 - 1.0).abs() < 1e-6, "foreground 499 uu must stay >= 0.95, got {fg_499}");
        assert!(mid_1500 <= 0.25, "1500 uu dual-fogged wreckage must attenuate strongly (<= 0.25), got {mid_1500}");
        assert!(far_2200 <= 0.06, "2200 uu dual-fogged wreckage must dissolve near cutoff (<= 0.06), got {far_2200}");
        assert!(far_2500 <= 0.03, "2500 uu dual-fogged wreckage must dissolve completely (<= 0.03), got {far_2500}");
        assert!(fg_200 > mid_1500 && mid_1500 > far_2200 && far_2200 > far_2500);

        // 2. SouthernShelf_P linear far-horizon dissolve (primary = 0.0, secondary = 0.0,
        //    linear_fog_ink_start = 1400 uu, linear_fog_ink_end = 4200 uu): dissolves distant ridges
        //    even when exponential fog density is 0.0 while keeping foreground 200 uu at 1.0!
        let ss_200 = eval_dual_fog_ink_attenuation(200.0, 0.0, 0.0, 0.0, 0.0, 1_400.0, 4_200.0);
        let ss_1400 = eval_dual_fog_ink_attenuation(1_400.0, 0.0, 0.0, 0.0, 0.0, 1_400.0, 4_200.0);
        let ss_2500 = eval_dual_fog_ink_attenuation(2_500.0, 0.0, 0.0, 0.0, 0.0, 1_400.0, 4_200.0);
        let ss_4200 = eval_dual_fog_ink_attenuation(4_200.0, 0.0, 0.0, 0.0, 0.0, 1_400.0, 4_200.0);
        assert_eq!(ss_200, 1.0);
        assert_eq!(ss_1400, 1.0);
        assert!(ss_2500 < 0.40, "SouthernShelf 2500 uu ridge must soften strongly, got {ss_2500}");
        assert_eq!(ss_4200, 0.0, "SouthernShelf 4200 uu ridge must dissolve completely");

        // 3. Sanctuary_P (zero or near-zero ~4e-6 fog, no secondary, no linear dissolve): crisp & unchanged!
        for z in [200.0f32, 960.0, 1_500.0, 2_500.0, 4_200.0] {
            assert_eq!(eval_dual_fog_ink_attenuation(z, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0), 1.0);
        }
        assert!(eval_dual_fog_ink_attenuation(200.0, 4.0e-6, 0.0, 0.0, 0.0, 0.0, 0.0) >= 0.999);
        assert!(eval_dual_fog_ink_attenuation(2_500.0, 4.0e-6, 0.0, 0.0, 0.0, 0.0, 0.0) >= 0.98);
        assert!(eval_dual_fog_ink_attenuation(4_200.0, 4.0e-6, 0.0, 0.0, 0.0, 0.0, 0.0) >= 0.96);

        // 4. Secondary-only max_opacity cap bounds far attenuation cleanly.
        let capped = eval_dual_fog_ink_attenuation(20_000.0, 0.0, 0.005, 500.0, 0.50, 0.0, 0.0);
        let expected_capped = pow_f32(0.50, FOG_INK_POWER_EXPONENT);
        assert!(
            (capped - expected_capped).abs() < 1e-4,
            "secondary max_opacity=0.50 must bound far attenuation to pow(0.5, 2.2)={expected_capped}, got {capped}"
        );
    }

    #[test]
    fn integrated_gpu_profile_toggles_4tap_fast_ink_and_dual_fog_resolves_on_gpu() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        // Compile both sRGB and unorm resolve shaders / pipelines with zero validation errors.
        let _unorm_pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();

        // 1. Default discrete profile uses 8-tap Sobel; integrated profile enables 4-tap & restores 8-tap.
        assert!(!pass.fast_ink_4tap(), "default discrete profile must use 8-tap Sobel");
        assert_eq!(pass.secondary_fog_ink_params(), (0.0, 0.0, 0.0));
        assert_eq!(pass.fog_ink_far_dissolve(), (0.0, 0.0));

        pass.set_integrated_gpu_profile(true);
        assert!(pass.fast_ink_4tap(), "set_integrated_gpu_profile(true) must enable 4-tap fast ink");
        assert!(!pass.ssao_enabled());
        assert!(!pass.bloom_enabled());

        pass.set_integrated_gpu_profile(false);
        assert!(!pass.fast_ink_4tap(), "set_integrated_gpu_profile(false) must restore 8-tap ink");
        assert!(pass.ssao_enabled());
        assert!(pass.bloom_enabled());

        // Setters sanitize cleanly.
        pass.set_secondary_fog_ink_params(0.00045, 0.0, 0.85);
        assert_eq!(pass.secondary_fog_ink_params(), (0.00045, 0.0, 0.85));
        pass.set_fog_ink_far_dissolve(1_400.0, 4_200.0);
        assert_eq!(pass.fog_ink_far_dissolve(), (1_400.0, 4_200.0));
        pass.set_secondary_fog_ink_params(0.0, 100.0, 0.85);
        assert_eq!(pass.secondary_fog_ink_params(), (0.0, 0.0, 0.0));
        pass.set_fog_ink_far_dissolve(3_000.0, 2_000.0);
        assert_eq!(pass.fog_ink_far_dissolve(), (0.0, 0.0));

        // 2. Live GPU readback: two vertical silhouette bands against sky:
        //    - Bottom half (y >= 48): foreground z = 200 uu (left) vs sky (right)
        //    - Top half (y < 48): distant fogged wreckage z = 2200 uu (left) vs sky (right)
        const SCENE_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    out.color = vec4<f32>(0.55, 0.55, 0.55, 1.0);
    let z = select(200.0, 2200.0, pos.y < 48.0);
    out.depth = select(0.0, 10.0 / z, pos.x < 64.0);
    return out;
}
"#;
        let (w, h) = (128u32, 96u32);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wa4 scene"),
            source: wgpu::ShaderSource::Wgsl(SCENE_WGSL.into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wa4 scene pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wa4 scene layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wa4 out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = crate::frame::perspective_reverse_z_infinite(70.0, w as f32 / h as f32, 10.0)
            .unwrap();

        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(pp);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = DEFAULT_WORLD_INK_STRENGTH;
        pass.set_ink_fog_density(0.00025);
        pass.set_secondary_fog_ink_params(0.00045, 0.0, 0.85);
        pass.set_render_scale(1.0);

        for fast_4tap in [false, true] {
            pass.set_fast_ink_4tap(fast_4tap);
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("wa4 seed"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&pipe);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            let img = readback_rgba8(&device, &queue, &out_tex, w, h);
            let luma = |x: u32, y: u32| -> u8 { img[((y * w + x) * 4) as usize] };

            let fg_interior = luma(50, 72);
            let fg_edge = luma(63, 72);
            let fg_darken = 1.0 - f32::from(fg_edge) / f32::from(fg_interior.max(1));
            assert!(
                fg_darken >= 0.70,
                "fast_4tap={fast_4tap}: foreground 200 uu silhouette must keep full charcoal ink, got darken={fg_darken} (edge={fg_edge}, int={fg_interior})"
            );

            let far_interior = luma(50, 24);
            let far_edge = luma(63, 24);
            let far_darken = 1.0 - f32::from(far_edge) / f32::from(far_interior.max(1));
            assert!(
                far_darken <= 0.05,
                "fast_4tap={fast_4tap}: distant 2200 uu dual-fogged wreckage must dissolve cleanly (<= 0.05), got darken={far_darken} (edge={far_edge}, int={far_interior})"
            );
        }

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}

#[cfg(test)]
mod p5_09_env_postprocess_parity_tests {
    //! Wave 5A Lane P5-09 synthetic unit tests verifying sky exposure modulation with
    //! `Scene_TonemapperScale`, negative `Scene_Shadows` channel lifting, and BL2 `FLUTBlender`
    //! grading profiles (invented synthetic inputs only, AGENTS.md rule 9; AI-assisted:
    //! Antigravity / Gemini 4 Neon).

    use super::*;

    fn read_word(bytes: &[u8], idx: usize) -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn effective_sky_exposure_scales_with_tonemapper_scale_and_packs_into_resolve_params() {
        // 1. Exact BL2 SceneExposure = 1.0 for both world and sky (no invented 1.58 / 1.32 gains),
        //    while dynamic S = Scene_TonemapperScale drives Tonemapper_Customizable directly.
        let mut s_unit = PostProcessSettings::default();
        s_unit.tonemapper_scale = 1.0;
        let cfg_unit = PostProcessConfig::hdr(s_unit);
        assert_eq!(cfg_unit.effective_sky_exposure(), 1.0);
        assert_eq!(cfg_unit.effective_hdr_exposure(), 1.0);

        // 2. Bright plaza S = 1.5 packs exact sky exposure (1.0) and dynamic S = 1.5 in tonemap_abz_s.w.
        let mut s_bright = PostProcessSettings::default();
        s_bright.tonemapper_scale = 1.5;
        let cfg_bright = PostProcessConfig::hdr(s_bright);
        let bytes_bright = pack_resolve_params((1280, 720), 10.0, &cfg_bright, false);
        assert!(
            (read_word(&bytes_bright, 14) - 1.0).abs() < 1e-5,
            "grade_params.z (word 14) must pack exact sky exposure 1.0"
        );
        assert!(
            (read_word(&bytes_bright, 75) - 1.5).abs() < 1e-5,
            "tonemap_abz_s.w (word 75) must pack dynamic S = 1.5"
        );

        // 3. Dimmed interior volume S = 0.8 packs dynamic S = 0.8.
        let mut s_dim = PostProcessSettings::default();
        s_dim.tonemapper_scale = 0.8;
        let cfg_dim = PostProcessConfig::hdr(s_dim);
        let bytes_dim = pack_resolve_params((1280, 720), 10.0, &cfg_dim, false);
        assert!((read_word(&bytes_dim, 75) - 0.8).abs() < 1e-5);

        // 4. Non-finite sky_exposure_gain degrades safely to DEFAULT_SKY_EXPOSURE_GAIN (1.0).
        let mut cfg_bad = cfg_unit.clone();
        cfg_bad.sky_exposure_gain = f32::NAN;
        assert!((cfg_bad.effective_sky_exposure() - DEFAULT_SKY_EXPOSURE_GAIN).abs() < 1e-6);

        // 5. Sky CPU mirror stays strictly monotonic and lifts smoothly from S=0.8 -> 1.0 -> 1.5.
        let sky_lin = [0.12, 0.42, 0.72];
        let out_dim = eval_tonemap_and_grade_sky_rgb(sky_lin, &cfg_dim);
        let out_unit = eval_tonemap_and_grade_sky_rgb(sky_lin, &cfg_unit);
        let out_bright = eval_tonemap_and_grade_sky_rgb(sky_lin, &cfg_bright);
        for c in 0..3 {
            assert!(out_dim[c] < out_unit[c] && out_unit[c] < out_bright[c] && out_bright[c] < 1.0);
        }
    }

    #[test]
    fn flut_blender_handles_negative_scene_shadows_and_arctic_vs_town_profiles_cleanly() {
        // 1. Negative green Scene_Shadows (e.g. [0.01, -0.02, 0.0]) stays finite and lifts green
        //    in deep shadows while keeping red crisp and blue neutral; mid_tones=[1.2, 1.0, 0.8]
        //    plus desat=0.2 produces cool bleached arctic daylight contrast.
        let mut arctic_day = PostProcessSettings::default();
        arctic_day.bloom_scale = 0.6;
        arctic_day.desaturation = 0.2;
        arctic_day.mid_tones = [1.2, 1.0, 0.8];
        arctic_day.shadows = [0.01, -0.02, 0.0];
        arctic_day.high_lights = [1.0, 1.0, 1.0];
        arctic_day.tonemapper_scale = 1.0;
        let day_cfg = PostProcessConfig::hdr(arctic_day.clone());

        let zero_grade = eval_flut_blender_grade_gamma([0.0, 0.0, 0.0], &arctic_day);
        assert!(zero_grade.iter().all(|c| c.is_finite() && *c >= 0.0));
        assert!(
            zero_grade[1] > zero_grade[0] && zero_grade[1] > zero_grade[2],
            "negative green shadow offset must lift green channel cleanly without NaN: {zero_grade:?}"
        );
        let mid_snow = eval_tonemap_and_grade_rgb([0.30, 0.30, 0.30], &day_cfg);
        assert!(
            mid_snow[2] > mid_snow[1] && mid_snow[1] > mid_snow[0],
            "mid_tones=[1.2, 1.0, 0.8] must cool neutral snow (B > G > R): {mid_snow:?}"
        );

        // 2. Negative blue Scene_Shadows ([0.05, 0.05, -0.05]) with asymmetric Scene_HighLights
        //    ([0.9, 1.1, 1.1]) and Scene_Colorize ([0.95, 1.0, 1.0]) stays finite & monotonic.
        let mut indoor = PostProcessSettings::default();
        indoor.shadows = [0.05, 0.05, -0.05];
        indoor.high_lights = [0.9, 1.1, 1.1];
        indoor.mid_tones = [1.0, 0.9, 1.0];
        indoor.desaturation = 0.2;
        indoor.colorize = [0.95, 1.0, 1.0];
        indoor.tonemapper_scale = 1.2;
        let indoor_cfg = PostProcessConfig::hdr(indoor);
        let dark_in = eval_tonemap_and_grade_rgb([0.002; 3], &indoor_cfg);
        let mid_in = eval_tonemap_and_grade_rgb([0.25; 3], &indoor_cfg);
        let hi_in = eval_tonemap_and_grade_rgb([1.2; 3], &indoor_cfg);
        assert!(dark_in[2] > dark_in[0], "negative blue shadow must stay cooler in deep shadow: {dark_in:?}");
        for c in 0..3 {
            assert!(
                dark_in[c].is_finite()
                    && mid_in[c].is_finite()
                    && hi_in[c].is_finite()
                    && dark_in[c] <= mid_in[c]
                    && mid_in[c] < hi_in[c],
                "ch {c} failed monotonicity: dark={dark_in:?} mid={mid_in:?} hi={hi_in:?}"
            );
        }

        // 3. Arctic twilight mid_tones=[1.0, 0.8, 0.6] + highlights=[1.05, 1.05, 1.0] + desat=0.05
        //    produces stronger icy-cyan green+blue lift on neutral midtones than [1.0, 1.0, 0.8].
        let mut twilight_light = PostProcessSettings::default();
        twilight_light.mid_tones = [1.0, 0.8, 0.6];
        twilight_light.high_lights = [1.05, 1.05, 1.0];
        twilight_light.desaturation = 0.05;
        let mut twilight_inner = PostProcessSettings::default();
        twilight_inner.mid_tones = [1.0, 1.0, 0.8];
        twilight_inner.desaturation = 0.0;
        let g_light = eval_flut_blender_grade_gamma([0.45, 0.45, 0.45], &twilight_light);
        let g_inner = eval_flut_blender_grade_gamma([0.45, 0.45, 0.45], &twilight_inner);
        assert!(
            g_light[1] > g_inner[1] + 0.04 && g_light[2] > g_inner[2] + 0.05,
            "arctic twilight mid_tones=[1,0.8,0.6] must lift icy-cyan G & B over [1,1,0.8]: light={g_light:?} inner={g_inner:?}"
        );
    }
}

#[cfg(test)]
mod w6_7_contrast_crevice_tests {
    //! Wave 6 Lane W6-7 synthetic unit tests verifying the shadow-preserving filmic contrast
    //! S-curve, calibrated exposure gain, and extended-range half-res SSAO crevice parameters
    //! across Sanctuary, Southern Shelf, and Glacial profiles (invented synthetic inputs only,
    //! AGENTS.md rule 9; AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;

    #[test]
    fn filmic_contrast_s_curve_is_strictly_monotonic_deepens_shadows_and_lifts_highlights() {
        assert_eq!(eval_filmic_contrast_s_curve_channel(0.0), 0.0);
        assert_eq!(eval_filmic_contrast_s_curve_channel(1.0), 1.0);
        assert_eq!(eval_filmic_contrast_s_curve_channel(-0.5), 0.0);
        assert_eq!(eval_filmic_contrast_s_curve_channel(f32::NAN), 0.0);
        assert_eq!(eval_filmic_contrast_s_curve_channel(2.0), 1.0);
        assert!(
            (eval_filmic_contrast_s_curve_channel(FILMIC_CONTRAST_PIVOT) - FILMIC_CONTRAST_PIVOT)
                .abs()
                < 1e-6,
            "curve must pass cleanly through pivot"
        );

        // Strictly monotonic across [0, 1] with smooth C1 derivative everywhere.
        let mut prev = 0.0f32;
        for step in 1..=200 {
            let x = (step as f32) / 200.0;
            let y = eval_filmic_contrast_s_curve_channel(x);
            assert!(
                y.is_finite() && y > prev,
                "filmic S-curve must stay strictly monotonic at x={x:?}: {prev:?} -> {y:?}"
            );
            prev = y;
        }

        // Shadow troughs below pivot deepen smoothly without crushing to zero; highlights above
        // pivot lift cleanly for crisper directional sunlight contrast.
        let shadow_in = 0.22f32;
        let shadow_out = eval_filmic_contrast_s_curve_channel(shadow_in);
        assert!(
            shadow_out > 0.14 && shadow_out < shadow_in - 0.02,
            "shadow trough must deepen cleanly without crushing: {shadow_in:?} -> {shadow_out:?}"
        );
        let sun_in = 0.78f32;
        let sun_out = eval_filmic_contrast_s_curve_channel(sun_in);
        assert!(
            sun_out > sun_in + 0.02 && sun_out < 0.88,
            "sunlit highlight must lift cleanly below clip: {sun_in:?} -> {sun_out:?}"
        );
    }

    #[test]
    fn extended_ssao_and_contrast_preserve_sanctuary_southern_shelf_and_glacial_bounds() {
        // Verify WGSL shader contracts for extended 4400 uu rock/plaza SSAO range, gentle 0.38
        // darkening cap (preventing deep-shadow double-crush), and S-curve.
        assert!(SSAO_SHADER.contains("smoothstep(2200.0, 4400.0, z_c)"));
        assert!(SSAO_SHADER.contains("clamp(avg_occ * ao_strength * dist_fade, 0.0, 0.38)"));
        let wgsl = resolve_shader_wgsl();
        assert!(wgsl.contains("if (z_c < 4400.0)"));
        assert!(wgsl.contains("apply_filmic_contrast_s_curve("));

        // 1. Sanctuary Plaza sunlit vs shadowed dynamic range under exact BL2 Tonemapper_Customizable(S=1.5)
        //    + FLUTBlender (no invented 1.58 exposure gain or post-LUT S-curve).
        let mut sanc = PostProcessSettings::default();
        sanc.shadows = [0.025, 0.025, 0.025];
        sanc.mid_tones = [1.1, 1.0, 1.0];
        sanc.tonemapper_scale = 1.5;
        let sanc_cfg = PostProcessConfig::hdr(sanc);
        let sanc_sun = eval_tonemap_and_grade_rgb([0.36, 0.34, 0.28], &sanc_cfg);
        let sanc_shd = eval_tonemap_and_grade_rgb([0.025, 0.028, 0.032], &sanc_cfg);
        assert!(sanc_sun[0] > 0.35 && sanc_sun[0] < 0.65, "sunlit plaza: {sanc_sun:?}");
        assert!(sanc_shd[0] > 0.015 && sanc_shd[0] < 0.06, "shadowed plaza: {sanc_shd:?}");
        assert!(sanc_sun[0] - sanc_shd[0] > 0.32);

        // 2. Southern Shelf rock crevice stays deep navy (B > G > R, never grey-washed or black)
        //    while sunlit snow stays crisp arctic bright.
        let mut ss = PostProcessSettings::default();
        ss.shadows = [0.01, -0.02, 0.0];
        ss.mid_tones = [1.2, 1.0, 0.8];
        ss.desaturation = 0.2;
        ss.tonemapper_scale = 1.0;
        let ss_cfg = PostProcessConfig::hdr(ss);
        let ss_rock = eval_tonemap_and_grade_rgb([0.004, 0.007, 0.012], &ss_cfg);
        let ss_snow = eval_tonemap_and_grade_rgb([0.35, 0.38, 0.42], &ss_cfg);
        assert!(
            ss_rock[2] > ss_rock[1] && ss_rock[1] > ss_rock[0] && ss_rock[2] > 0.015 && ss_rock[2] < 0.06,
            "Southern Shelf rock crevice must sit in deep navy range: {ss_rock:?}"
        );
        assert!(
            ss_snow[2] > 0.35 && ss_snow[2] < 0.65,
            "Southern Shelf sunlit snow must stay bright below clip: {ss_snow:?}"
        );

        // 3. Glacial twilight midtones and dark embers stay legible with zero dark crush.
        let mut glacial = PostProcessSettings::default();
        glacial.mid_tones = [1.0, 1.0, 0.8];
        glacial.tonemapper_scale = 1.0;
        let gl_cfg = PostProcessConfig::hdr(glacial);
        let gl_dark = eval_tonemap_and_grade_rgb([0.02, 0.02, 0.02], &gl_cfg);
        let gl_snow = eval_tonemap_and_grade_rgb([0.18, 0.22, 0.28], &gl_cfg);
        assert!(gl_dark[0] > 0.015 && gl_dark[2] > gl_dark[0], "glacial dark: {gl_dark:?}");
        assert!(gl_snow[2] > 0.28 && gl_snow[2] < 0.55, "glacial snow: {gl_snow:?}");
    }
}

#[cfg(test)]
mod w7_2_live_tune_bloom_and_shader_reload_tests {
    //! Wave 7 Lane W7-2 synthetic unit and headless GPU tests verifying:
    //! 1. Every WGSL `pow()` call across `postprocess.rs` guards its base with `max(..., 1e-6)`.
    //! 2. Calibrated emissive bloom halo gather + shadow-cool / highlight-warm filmic contrast.
    //! 3. `PostProcessLiveOverrides` & `InkLiveOverrides` deterministically change GPU luminance,
    //!    bloom, saturation, and ink outlines and revert bit-for-bit cleanly when cleared.
    //! 4. `PostProcessPass::reload_composite_shader_wgsl` succeeds on valid WGSL and returns
    //!    `Err(...)` without panicking while preserving working rendering on invalid WGSL.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn headless_gpu() -> Option<(
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    )> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w7-2 readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    fn w7_2_all_wgsl_pow_bases_guarded_with_max_1e_6() {
        let srgb_wgsl = resolve_shader_wgsl_for_format(true);
        let unorm_wgsl = resolve_shader_wgsl_for_format(false);
        for (name, src) in [
            ("BLOOM_SHADER", BLOOM_SHADER),
            ("SSAO_SHADER", SSAO_SHADER),
            ("resolve_srgb", srgb_wgsl.as_str()),
            ("resolve_unorm", unorm_wgsl.as_str()),
        ] {
            let code_only: String = src
                .lines()
                .map(|line| line.split("//").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            for (idx, chunk) in code_only.split("pow(").skip(1).enumerate() {
                let first_arg = chunk.split(',').next().unwrap_or("");
                assert!(
                    first_arg.trim_start().starts_with("max(") && chunk.contains("1e-6"),
                    "{name} pow() #{idx} must guard base with max(..., 1e-6): {chunk:?}"
                );
            }
        }
    }

    #[test]
    fn w7_2_bloom_halo_and_warm_cool_filmic_contrast_calibration() {
        // 1. Midtones <= threshold produce exact 0.0 gather weight (zero midtone washout), while
        //    super-bright emissives (> threshold) ramp smoothly into rich bloom energy.
        assert_eq!(eval_bloom_halo_gather_weight([0.85, 0.85, 0.85], 1.0, 0.45), 0.0);
        assert_eq!(eval_bloom_halo_gather_weight([1.0, 0.4, 0.2], 1.0, 0.45), 0.0);
        let neon_w = eval_bloom_halo_gather_weight([1.6, 0.2, 1.5], 1.0, 0.45);
        let beacon_w = eval_bloom_halo_gather_weight([0.2, 3.0, 0.2], 1.0, 0.45);
        assert!(neon_w > 0.50 && neon_w < 1.0, "bright neon must ramp strongly: {neon_w}");
        assert_eq!(beacon_w, 1.0, "super-bright antenna beacon must reach full halo gather weight");

        // 2. Shadow-cool / highlight-warm filmic contrast:
        //    - Shadows (< pivot) cool slightly (R < G == B).
        //    - Highlights (> pivot) warm slightly (R > G == B).
        //    - contrast=0.0 yields exact identity; saturation=0.0 yields neutral grey.
        let shd = eval_filmic_contrast_s_curve_rgb([0.25, 0.25, 0.25], 1.0, 1.0);
        assert!(
            shd[0] < shd[1] && (shd[1] - shd[2]).abs() < 1e-6 && shd[1] < 0.25,
            "shadow trough must deepen and cool slightly (R < G == B): {shd:?}"
        );
        let hi = eval_filmic_contrast_s_curve_rgb([0.78, 0.78, 0.78], 1.0, 1.0);
        assert!(
            hi[0] > hi[1] && (hi[1] - hi[2]).abs() < 1e-6 && hi[1] > 0.78,
            "sunlit highlight must lift and warm slightly (R > G == B): {hi:?}"
        );
        let flat = eval_filmic_contrast_s_curve_rgb([0.25, 0.50, 0.78], 0.0, 1.0);
        assert!(
            (flat[0] - 0.25).abs() < 1e-6
                && (flat[1] - 0.50).abs() < 1e-6
                && (flat[2] - 0.78).abs() < 1e-6,
            "contrast=0.0 must be identity: {flat:?}"
        );
        let grey = eval_filmic_contrast_s_curve_rgb([0.80, 0.30, 0.10], 1.0, 0.0);
        assert!(
            (grey[0] - grey[1]).abs() < 1e-6 && (grey[1] - grey[2]).abs() < 1e-6,
            "saturation=0.0 must neutralize chroma: {grey:?}"
        );

        // 3. PostProcessLiveOverrides sanitization drops NaN/Inf and clamps finite fields.
        let dirty = PostProcessLiveOverrides {
            exposure_scale: Some(10.0),
            bloom_intensity: Some(-1.0),
            bloom_threshold: Some(f32::NAN),
            ssao_strength: Some(2.5),
            contrast: Some(f32::INFINITY),
            saturation: Some(5.0),
            ink_overrides: Some(InkLiveOverrides {
                ink_strength: Some(f32::NAN),
                ..Default::default()
            }),
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.exposure_scale, Some(4.0));
        assert_eq!(clean.bloom_intensity, Some(0.0));
        assert_eq!(clean.bloom_threshold, None);
        assert_eq!(clean.ssao_strength, Some(1.0));
        assert_eq!(clean.contrast, None);
        assert_eq!(clean.saturation, Some(2.5));
        assert_eq!(clean.ink_overrides, None);
    }

    #[test]
    fn w7_2_live_overrides_change_gpu_luminance_bloom_ink_and_revert_cleanly() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        // Synthetic 128x64 HDR + depth scene:
        // - Left half (x < 64): dark backdrop [0.02, 0.02, 0.02] with super-bright green emissive
        //   beacon [0.1, 6.0, 0.1] at x in [26..34], y in [24..40] (z = 250 uu).
        // - Right half (x >= 64): warm coloured mid-tone slab [0.35, 0.16, 0.08] at z = 200 uu for
        //   x in [64..96], bordering sky (d = 0) at x >= 96 to exercise exposure, saturation,
        //   contrast, and foreground comic ink silhouette at x = 95!
        const LIVE_SCENE_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    if (pos.x < 64.0) {
        out.depth = 10.0 / 250.0;
        let in_beacon = pos.x >= 26.0 && pos.x < 34.0 && pos.y >= 24.0 && pos.y < 40.0;
        out.color = select(
            vec4<f32>(0.02, 0.02, 0.02, 1.0),
            vec4<f32>(0.10, 6.0, 0.10, 1.0),
            in_beacon,
        );
    } else if (pos.x < 96.0) {
        out.depth = 10.0 / 200.0;
        out.color = vec4<f32>(0.35, 0.16, 0.08, 1.0);
    } else {
        out.depth = 0.0; // sky
        out.color = vec4<f32>(0.18, 0.30, 0.50, 1.0);
    }
    return out;
}
"#;
        let (w, h) = (128u32, 64u32);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w7-2 live scene"),
            source: wgpu::ShaderSource::Wgsl(LIVE_SCENE_WGSL.into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w7-2 live scene pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w7-2 live scene layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w7-2 live out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = crate::frame::perspective_reverse_z_infinite(70.0, w as f32 / h as f32, 10.0)
            .unwrap();

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = true;
        pp.bloom_scale = 0.8;
        pp.bloom_threshold = 1.0;
        *pass.config_mut() = PostProcessConfig::hdr(pp);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = DEFAULT_WORLD_INK_STRENGTH;

        let render = |pass: &mut PostProcessPass| -> Vec<u8> {
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("w7-2 render scene"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&pipe);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };
        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let off = ((y * w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        let baseline = render(&mut pass);
        assert_eq!(pass.last_bloom_pass_count(), 7);
        let base_halo = px(&baseline, 18, 32); // 8 px left of green emissive beacon
        let base_slab = px(&baseline, 80, 32); // warm coloured mid-tone slab
        let base_ink = px(&baseline, 95, 32);  // slab silhouette bordering sky
        assert!(
            base_halo[1] > base_halo[0] + 18,
            "baseline emissive beacon must produce a soft green bloom halo: {base_halo:?}"
        );
        assert!(
            base_ink[0] + 50 < base_slab[0],
            "baseline slab silhouette must be inked: ink={base_ink:?} slab={base_slab:?}"
        );

        // 1. Exposure override visibly raises & lowers GPU output luminance deterministically.
        pass.set_live_overrides(PostProcessLiveOverrides {
            exposure_scale: Some(1.8),
            ..Default::default()
        });
        let bright = render(&mut pass);
        let bright_slab = px(&bright, 80, 32);
        assert!(
            bright_slab[0] > base_slab[0] + 15,
            "exposure_scale=1.8 must brighten output: bright={bright_slab:?} base={base_slab:?}"
        );

        pass.set_live_overrides(PostProcessLiveOverrides {
            exposure_scale: Some(0.35),
            ..Default::default()
        });
        let dim = render(&mut pass);
        let dim_slab = px(&dim, 80, 32);
        assert!(
            dim_slab[0] + 25 < base_slab[0],
            "exposure_scale=0.35 must darken output: dim={dim_slab:?} base={base_slab:?}"
        );

        // 2. Bloom intensity & threshold overrides toggle and scale halo energy cleanly.
        pass.set_live_overrides(PostProcessLiveOverrides {
            bloom_intensity: Some(0.0),
            ..Default::default()
        });
        let no_bloom = render(&mut pass);
        assert_eq!(pass.last_bloom_pass_count(), 0);
        let no_bloom_halo = px(&no_bloom, 18, 32);
        assert!(
            no_bloom_halo[1] + 15 < base_halo[1],
            "bloom_intensity=0.0 must remove beacon halo: off={no_bloom_halo:?} base={base_halo:?}"
        );

        pass.set_live_overrides(PostProcessLiveOverrides {
            bloom_intensity: Some(1.8),
            bloom_threshold: Some(0.6),
            ..Default::default()
        });
        let hi_bloom = render(&mut pass);
        assert_eq!(pass.last_bloom_pass_count(), 7);
        let hi_bloom_halo = px(&hi_bloom, 18, 32);
        assert!(
            hi_bloom_halo[1] > base_halo[1] + 15,
            "bloom_intensity=1.8 must boost beacon halo: hi={hi_bloom_halo:?} base={base_halo:?}"
        );

        // 3. Saturation override neutralizes warm slab to grey at 0.0 cleanly.
        pass.set_live_overrides(PostProcessLiveOverrides {
            saturation: Some(0.0),
            ..Default::default()
        });
        let grey = render(&mut pass);
        let grey_slab = px(&grey, 80, 32);
        assert!(
            grey_slab[0].abs_diff(grey_slab[1]) <= 2 && grey_slab[1].abs_diff(grey_slab[2]) <= 2,
            "saturation=0.0 must produce neutral grey slab: {grey_slab:?}"
        );

        // 4. InkLiveOverrides through PostProcessLiveOverrides removes silhouette ink cleanly.
        pass.set_live_overrides(PostProcessLiveOverrides {
            ink_overrides: Some(InkLiveOverrides {
                ink_strength: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        });
        let no_ink = render(&mut pass);
        let no_ink_edge = px(&no_ink, 95, 32);
        assert!(
            no_ink_edge[0].abs_diff(base_slab[0]) <= 3,
            "ink_strength=0.0 live override must clear silhouette ink: edge={no_ink_edge:?} slab={base_slab:?}"
        );

        // 5. Clearing overrides reverts GPU output bit-for-bit identical to baseline!
        pass.clear_live_overrides();
        assert_eq!(pass.live_overrides(), PostProcessLiveOverrides::default());
        let reverted = render(&mut pass);
        assert_eq!(
            reverted, baseline,
            "clearing PostProcessLiveOverrides must revert GPU output bit-for-bit to baseline"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w7_2_reload_composite_shader_wgsl_succeeds_on_valid_and_preserves_pipeline_on_invalid() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        let (w, h) = (64u32, 64u32);
        let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pass = PostProcessPass::new(&device, &queue, fmt).unwrap();
        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(pp);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = 0.0;

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w7-2 reload out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        let render_solid = |pass: &mut PostProcessPass| -> Vec<u8> {
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("w7-2 reload seed"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.40,
                                g: 0.15,
                                b: 0.10,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.05),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };
        let center_px = |buf: &[u8]| -> [u8; 4] {
            let off = ((h / 2) * w + (w / 2)) as usize * 4;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        let baseline = render_solid(&mut pass);
        let base_c = center_px(&baseline);
        assert!(base_c[0] > base_c[2] + 40, "baseline warm clear must have R > B: {base_c:?}");

        // 1. Invalid WGSL cases (empty, syntax error, missing entry point) must return Err(...)
        //    without panicking, without uncaptured device errors, and preserve working rendering!
        for (label, bad_wgsl) in [
            ("empty", ""),
            ("syntax_error", "fn vs_resolve( { @@@ broken wgsl !!!"),
            (
                "missing_entry_point",
                "@vertex fn wrong_name(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }",
            ),
        ] {
            let res = pass.reload_composite_shader_wgsl(&device, bad_wgsl);
            assert!(
                res.is_err(),
                "invalid WGSL ({label}) must return Err(...), got {res:?}"
            );
            let after_bad = render_solid(&mut pass);
            assert_eq!(
                after_bad, baseline,
                "previous working pipeline must be preserved bit-for-bit after failed reload ({label})"
            );
        }

        // 2. Valid custom WGSL (swapping R <-> B in fs_resolve return) must succeed and visibly
        //    change rendered GPU output!
        let default_wgsl = pass.default_composite_shader_wgsl();
        let swapped_wgsl = default_wgsl.replace(
            "return vec4<f32>(rgb, center.a);",
            "return vec4<f32>(rgb.bgr, center.a);",
        );
        assert_ne!(swapped_wgsl, default_wgsl);
        pass.reload_composite_shader_wgsl(&device, &swapped_wgsl)
            .expect("valid modified composite WGSL must reload cleanly");
        let swapped = render_solid(&mut pass);
        let swap_c = center_px(&swapped);
        assert!(
            swap_c[2] > swap_c[0] + 40 && swap_c[2].abs_diff(base_c[0]) <= 1,
            "reloaded swapped-RB composite shader must swap R and B: swap={swap_c:?} base={base_c:?}"
        );

        // 3. Reloading default_composite_shader_wgsl restores baseline output bit-for-bit!
        pass.reload_composite_shader_wgsl(&device, &default_wgsl)
            .expect("default composite WGSL must reload cleanly");
        let restored = render_solid(&mut pass);
        assert_eq!(
            restored, baseline,
            "reloading default composite WGSL must restore baseline output bit-for-bit"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}

#[cfg(test)]
mod w8_1_exact_uber_postprocess_tests {
    //! Wave 8 Lane W8-1 synthetic regression tests verifying exact BL2 `UberPostProcess`:
    //! 1. Dynamic `Tonemapper_Customizable` (`S = 1.0, 1.1, 1.5`, `R = 14.0`, `T = 0.0 / 0.5 / 1.0`).
    //! 2. Exact `FLUTBlender` (`max(c0 - Shadows, 0) / max(HighLights, 1e-4)` unclamped into
    //!    `pow(max(c1, 1e-6), MidTones)` + Rec.601 `Desaturation` + `Colorize`).
    //! 3. Pre-tonemap linear-HDR `Vignette_Gray` quadratic darkening (warm amber top corners,
    //!    neutral bottom corners, identity center) + optional `set_vignette_rgba` upload.
    //! 4. `PostProcessPass::set_ink_applied_pre_fog(true)` preventing world double-ink on GPU.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::executor::block_on;

    fn headless_gpu() -> Option<(
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    )> {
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
        })?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w8-1 readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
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
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (unpadded * h) as usize];
        for y in 0..h as usize {
            let src_off = y * padded as usize;
            let dst_off = y * unpadded as usize;
            out[dst_off..dst_off + unpadded as usize]
                .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    fn w8_1_dynamic_tonemapper_customizable_and_flut_blender_exact_equations() {
        // 1. Dynamic Tonemapper_Customizable constants for S = 1.0 (Glacial/Shelf), 1.1 (Startup.upk), 1.5 (Sanctuary).
        let (a10, b10, z10) = compute_bl2_tonemapper_constants(1.0, 14.0);
        assert!((a10 - 0.22).abs() < 1e-6);
        assert!((b10 - (1.0 + 0.22 / 14.0)).abs() < 1e-6);
        assert!((z10 - (sqrt_f64(f64::from(b10) * f64::from(a10)) as f32 - a10)).abs() < 1e-5);

        let (a11, b11, z11) = compute_bl2_tonemapper_constants(1.1, 14.0);
        assert!((a11 - 0.200_000).abs() < 1e-5, "S=1.1 A={a11}");
        assert!((b11 - 1.014_286).abs() < 1e-5, "S=1.1 B={b11}");
        assert!((z11 - 0.229_436).abs() < 1e-5, "S=1.1 Z={z11}");

        let (a15, b15, z15) = compute_bl2_tonemapper_constants(1.5, 14.0);
        assert!((a15 - (0.22 / 1.5)).abs() < 1e-6, "S=1.5 A={a15}");
        assert!((b15 - (1.0 + a15 / 14.0)).abs() < 1e-6, "S=1.5 B={b15}");
        assert!(
            (z15 - (sqrt_f64(f64::from(b15) * f64::from(a15) / 1.5) as f32 - a15)).abs() < 1e-5,
            "S=1.5 Z={z15}"
        );

        // 2. Toe uses `pow(max(c * S, 1e-6), 1 / 2.2)` and shoulder uses `(c / (c + A)) * B`.
        for (s, a, b) in [(1.0f32, a10, b10), (1.1, a11, b11), (1.5, a15, b15)] {
            let c_toe = 0.05f32;
            let expected_toe = pow_f32(c_toe * s, 1.0 / 2.2);
            let actual_toe = eval_tonemap_customizable_channel_params(c_toe, s, 14.0, 0.0);
            assert!(
                (actual_toe - expected_toe).abs() < 1e-5,
                "toe S={s}: expected {expected_toe}, got {actual_toe}"
            );

            let c_sh = 1.25f32;
            let expected_sh = (c_sh / (c_sh + a)) * b;
            let actual_sh = eval_tonemap_customizable_channel_params(c_sh, s, 14.0, 0.0);
            assert!(
                (actual_sh - expected_sh).abs() < 1e-5,
                "shoulder S={s}: expected {expected_sh}, got {actual_sh}"
            );

            // ToeFactor T = 1.0 evaluates pure rational shoulder even inside the toe band!
            let expected_pure_sh = (c_toe / (c_toe + a)) * b;
            let actual_t1 = eval_tonemap_customizable_channel_params(c_toe, s, 14.0, 1.0);
            assert!(
                (actual_t1 - expected_pure_sh).abs() < 1e-5,
                "T=1.0 S={s}: expected {expected_pure_sh}, got {actual_t1}"
            );
            let actual_t05 = eval_tonemap_customizable_channel_params(c_toe, s, 14.0, 0.5);
            assert!(
                (actual_t05 - 0.5 * (expected_toe + expected_pure_sh)).abs() < 1e-5,
                "T=0.5 S={s}: expected mid lerp, got {actual_t05}"
            );
        }

        // 3. Exact FLUTBlender: Glacial_Light.PostProcessVolume_0 settings (`Shadows=0`,
        //    `HighLights=(1.05,1.05,1.0)`, `MidTones=(1.0,0.8,0.6)`, `Desat=0.05`).
        let mut glacial = PostProcessSettings::default();
        glacial.shadows = [0.0, 0.0, 0.0];
        glacial.high_lights = [1.05, 1.05, 1.0];
        glacial.mid_tones = [1.0, 0.8, 0.6];
        glacial.desaturation = 0.05;
        let c0 = [0.5f32, 0.5, 0.5];
        let c2_r = pow_f32(0.5 / 1.05, 1.0);
        let c2_g = pow_f32(0.5 / 1.05, 0.8);
        let c2_b = pow_f32(0.5 / 1.0, 0.6);
        let luma = 0.3 * c2_r + 0.59 * c2_g + 0.11 * c2_b;
        let expected = [
            c2_r * 0.95 + luma * 0.05,
            c2_g * 0.95 + luma * 0.05,
            c2_b * 0.95 + luma * 0.05,
        ];
        let actual = eval_flut_blender_grade_gamma(c0, &glacial);
        for i in 0..3 {
            assert!(
                (actual[i] - expected[i]).abs() < 1e-5,
                "Glacial FLUTBlender ch {i}: expected {}, got {}",
                expected[i],
                actual[i]
            );
        }
    }

    #[test]
    fn w8_1_vignette_gray_quadratic_pre_tonemap_and_pre_fog_ink_flag_on_gpu() {
        // 1. Analytic Vignette_Gray fallback matches all 4 measured Startup.upk corner/edge values.
        assert!((eval_vignette_gray_analytic([0.0, 0.0]) - 0.110).abs() < 1e-3);
        assert!((eval_vignette_gray_analytic([0.0, 0.5]) - 0.384).abs() < 1e-3);
        assert!((eval_vignette_gray_analytic([0.5, 0.0]) - 0.769).abs() < 1e-3);
        assert!((eval_vignette_gray_analytic([0.5, 0.5]) - 1.000).abs() < 1e-6);

        // 2. CPU pre-tonemap linear-HDR quadratic Vignette_Gray darkening:
        //    - Center (0.5, 0.5): mask = clamp(1.0 + 0.3, 0, 1) = 1.0 -> exact identity.
        //    - Top-left corner (0, 0): quadratic darkening with warm amber VignetteColor (R > G > B).
        //    - Bottom-left corner (0, 1): quadratic darkening neutral (R == G == B < hdr).
        let hdr = [0.5f32, 0.5, 0.5];
        let center = eval_bl2_hdr_vignette_rgb(
            hdr,
            [0.5, 0.5],
            eval_vignette_gray_analytic([0.5, 0.5]),
            BL2_VIGNETTE_COLOR,
            BL2_VIGNETTE_BRIGHTNESS,
        );
        assert_eq!(center, hdr);

        let top_left = eval_bl2_hdr_vignette_rgb(
            hdr,
            [0.0, 0.0],
            eval_vignette_gray_analytic([0.0, 0.0]),
            BL2_VIGNETTE_COLOR,
            BL2_VIGNETTE_BRIGHTNESS,
        );
        assert!(
            top_left[0] > top_left[1] && top_left[1] > top_left[2] && top_left[2] < hdr[2],
            "top-left pre-tonemap Vignette_Gray must darken quadratically with warm amber tint: {top_left:?}"
        );

        let bot_left = eval_bl2_hdr_vignette_rgb(
            hdr,
            [0.0, 1.0],
            eval_vignette_gray_analytic([0.0, 1.0]),
            BL2_VIGNETTE_COLOR,
            BL2_VIGNETTE_BRIGHTNESS,
        );
        assert!(
            (bot_left[0] - bot_left[1]).abs() < 1e-6
                && (bot_left[1] - bot_left[2]).abs() < 1e-6
                && bot_left[0] < hdr[0] * 0.75,
            "bottom-left pre-tonemap Vignette_Gray must darken quadratically neutral: {bot_left:?}"
        );

        // 3. Headless GPU verification of Vignette_Gray corner darkening, set_vignette_rgba upload,
        //    and PostProcessPass::set_ink_applied_pre_fog(true) preventing double-ink!
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };
        let (w, h) = (64u32, 64u32);
        const SCENE_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
struct FsOut { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 };
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    var out: FsOut;
    out.color = vec4<f32>(0.50, 0.50, 0.50, 1.0);
    // Crisp world depth step at x = 32 (z = 250 uu left vs sky right).
    out.depth = select(0.0, 10.0 / 250.0, pos.x < 32.0);
    return out;
}
"#;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w8-1 scene"),
            source: wgpu::ShaderSource::Wgsl(SCENE_WGSL.into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w8-1 scene pipe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("w8-1 scene layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w8-1 out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut s = PostProcessSettings::default();
        s.enable_bloom = false;
        *pass.config_mut() = PostProcessConfig::hdr(s);
        pass.config_mut().ssao_strength = 0.0;
        pass.config_mut().ink_strength = 1.0;

        let render = |pass: &mut PostProcessPass| -> Vec<u8> {
            let (hdr_c, hdr_d) = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("w8-1 seed"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &hdr_d,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                rp.set_pipeline(&pipe);
                rp.draw(0..3, 0..1);
            }
            pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
            queue.submit([enc.finish()]);
            readback_rgba8(&device, &queue, &out_tex, w, h)
        };
        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let off = ((y * w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        // Default (`ink_applied_pre_fog = false`, `vignette_enabled = true`):
        // - Silhouette at x=31 hits exact pure jet black `[0, 0, 0]`!
        // - Top-left corner (0, 0) is darker than center (16, 32) and warm-amber tinted (R > G > B)!
        // - Bottom-left corner (0, 63) is darker than center and neutral (R == G == B)!
        assert!(!pass.ink_applied_pre_fog());
        assert!(!pass.has_cooked_vignette());
        let with_ink_and_vig = render(&mut pass);
        let sil_px = px(&with_ink_and_vig, 31, 32);
        let center_px = px(&with_ink_and_vig, 24, 32);
        let tl_px = px(&with_ink_and_vig, 0, 0);
        let bl_px = px(&with_ink_and_vig, 0, 63);
        assert_eq!(
            [sil_px[0], sil_px[1], sil_px[2]],
            [0, 0, 0],
            "HDR resolve world silhouette must hit exact #000000 pure jet black: {sil_px:?}"
        );
        assert!(
            tl_px[0] > tl_px[1] && tl_px[1] > tl_px[2] && tl_px[2] + 30 < center_px[2],
            "GPU top-left pre-tonemap Vignette_Gray must darken quadratically with warm tint: tl={tl_px:?} center={center_px:?}"
        );
        assert!(
            bl_px[0].abs_diff(bl_px[1]) <= 1
                && bl_px[1].abs_diff(bl_px[2]) <= 1
                && bl_px[0] + 15 < center_px[0],
            "GPU bottom-left pre-tonemap Vignette_Gray must darken neutral: bl={bl_px:?} center={center_px:?}"
        );

        // `set_ink_applied_pre_fog(true)` skips world ink in `fs_resolve` (prevents double-ink!).
        pass.set_ink_applied_pre_fog(true);
        assert!(pass.ink_applied_pre_fog());
        let pre_fog_skip = render(&mut pass);
        let sil_skipped = px(&pre_fog_skip, 31, 32);
        assert!(
            sil_skipped[0].abs_diff(center_px[0]) <= 2,
            "set_ink_applied_pre_fog(true) must suppress world ink in fs_resolve: sil={sil_skipped:?} center={center_px:?}"
        );

        // Uploading a solid white cooked/custom vignette mask via `set_vignette_rgba` neutralizes corners cleanly.
        let white_vig = vec![255u8; 4 * 4 * 4];
        pass.set_vignette_rgba(&device, &queue, 4, 4, &white_vig)
            .expect("valid 4x4 vignette upload");
        assert!(pass.has_cooked_vignette());
        let no_vig_corners = render(&mut pass);
        let tl_white = px(&no_vig_corners, 0, 0);
        assert!(
            tl_white[0].abs_diff(center_px[0]) <= 2 && tl_white[2].abs_diff(center_px[2]) <= 2,
            "all-white uploaded vignette mask must leave corners identical to center: tl={tl_white:?} center={center_px:?}"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn perf_lane2_light_shaft_10tap_and_zero_dof_ssao_passes_when_disabled() {
        assert_eq!(LIGHT_SHAFT_NUM_TAPS, 10);
        let srgb_wgsl = resolve_shader_wgsl_for_format(true);
        assert!(
            srgb_wgsl.contains("light_shafts.sun_uv_dot_enabled.z > 1e-4"),
            "fs_resolve must guard crepuscular light shafts on sun_uv_dot_enabled.z > 1e-4 before texture reads"
        );
        assert!(
            srgb_wgsl.contains("for (var i = 0; i < 10; i = i + 1)"),
            "apply_crepuscular_light_shafts must use 10 radial depth taps"
        );

        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };
        let (w, h) = (64u32, 64u32);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lane2 pp perf out"),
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
        let out_view = out_tex.create_view(&Default::default());
        let vp = Mat4::IDENTITY;

        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let mut settings = PostProcessSettings::default();
        settings.enable_bloom = true;
        settings.enable_dof = true;
        settings.dof_focus_distance = 500.0;
        settings.dof_focus_inner_radius = 1_500.0;
        settings.dof_falloff_exponent = 2.0;
        settings.dof_max_far_blur_amount = 0.8;
        *pass.config_mut() = PostProcessConfig::hdr(settings);
        pass.set_ssao_strength(0.5);

        let run_resolve = |pass: &mut PostProcessPass, backdrop: InventoryBackdropParams| {
            let _ = pass.begin_scene(&device, w, h);
            let mut enc = device.create_command_encoder(&Default::default());
            pass.encode_resolve_with_backdrop(
                &device,
                &queue,
                &mut enc,
                &out_view,
                (w, h),
                &vp,
                10.0,
                backdrop,
            );
            queue.submit([enc.finish()]);
        };

        // 1. Discrete baseline: SSAO=1, World DOF=3.
        assert!(!pass.is_integrated_gpu_profile());
        assert!(!pass.fast_menu_mode());
        run_resolve(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(pass.last_ssao_pass_count(), 1);
        assert_eq!(pass.last_dof_pass_count(), 3);

        // 2. Fast menu mode suppresses World DOF cleanly without mutating world_dof_enabled().
        pass.set_fast_menu_mode(true);
        assert!(pass.fast_menu_mode());
        assert!(pass.world_dof_suppressed());
        assert!(pass.world_dof_enabled());
        run_resolve(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(
            pass.last_dof_pass_count(),
            0,
            "fast_menu_mode / world_dof_suppressed must run ZERO DOF passes when UI blur is inactive"
        );
        pass.set_fast_menu_mode(false);
        run_resolve(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(pass.last_dof_pass_count(), 3);

        // 3. Integrated GPU profile skips SSAO, Bloom, and World DOF completely.
        pass.set_integrated_gpu_profile(true);
        assert!(pass.is_integrated_gpu_profile());
        run_resolve(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(pass.last_ssao_pass_count(), 0);
        assert_eq!(pass.last_bloom_pass_count(), 0);
        assert_eq!(pass.last_dof_pass_count(), 0);

        // 4. Discrete profile with ssao_enabled = false & world_dof_enabled = false skips both.
        pass.set_integrated_gpu_profile(false);
        assert!(!pass.is_integrated_gpu_profile());
        pass.set_ssao_enabled(false);
        pass.set_world_dof_enabled(false);
        run_resolve(&mut pass, InventoryBackdropParams::disabled());
        assert_eq!(pass.last_ssao_pass_count(), 0);
        assert_eq!(pass.last_dof_pass_count(), 0);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}
