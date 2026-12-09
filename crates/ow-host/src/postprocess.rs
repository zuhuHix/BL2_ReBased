//! Owner: lane VP1 (Visual Parity Phase 1). HDR render target (`Rgba16Float`), multi-pass separable
//! Gaussian bloom, fast reverse-Z screen-space ambient occlusion (SSAO), filmic tone mapping, BL2
//! colour grading (`Scene_Shadows` / `Scene_MidTones` / `Scene_HighLights` / `Scene_Desaturation`
//! and optional 256x16 `ColorGrading_LookupTable` 3D LUT), and comic ink resolve pass for `ow-host`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-08-hdr-bloom-tonemap-grading-and-ssao.md`.
//!
//! **Status: UNVERIFIED** in the running game. All exposure gains, bloom soft-knee curves, SSAO
//! radius/falloff constants, ACES filmic tone curve coefficients, colour-grading curves, and comic
//! ink weights are clean-room host visual approximations written from the `wgpu` 30.0.1 API and
//! public rendering maths, not confirmed against live `Borderlands2.exe` captures.

use ow_assets::texture::TextureAsset;
use ow_core::num::pow_f32;

use crate::frame::Mat4;
pub use crate::ink::DEFAULT_WORLD_INK_STRENGTH;
use crate::ink::{BL2_INK_HELPERS_WGSL, InkParams};
use crate::lighting::PostProcessSettings;
use crate::render::{CLEAR, DEPTH_FORMAT, capture_order};

/// Offscreen HDR scene colour target format (`Rgba16Float`): preserves linear radiance > 1.0 for
/// sunlit highlights, neon emissives, and additive VFX without 8-bit SDR clipping.
pub const SCENE_HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Expected dimensions of a UE3 unwrapped 16x16x16 colour-grading lookup table (`ColorGrading_LookupTable`).
pub const LUT_WIDTH: u32 = 256;
pub const LUT_HEIGHT: u32 = 16;

/// Default reverse-Z SSAO strength in `[0.0, 1.0]` (**UNVERIFIED** host approximation; capped to keep
/// crevice darkening subtle at ~0.28-0.36 max without crushing shadows).
pub const DEFAULT_SSAO_STRENGTH: f32 = 0.34;

/// Default base pre-tonemap HDR exposure multiplier for world geometry, scaled by
/// `Scene_TonemapperScale` (**UNVERIFIED** host calibration: for Sanctuary's `Scene_TonemapperScale = 1.5`,
/// `0.96 * 1.5 = 1.44` lifts sunlit linear highlights above 1.0 so ACES filmic rolloff stays crisp and
/// sunlit speculars + emissives bloom cleanly without washing out diffuse walls).
pub const DEFAULT_HDR_EXPOSURE_GAIN: f32 = 0.96;

/// Default pre-tonemap exposure multiplier for sky pixels (`d <= 1e-6`), kept gentler than world
/// geometry so sky domes remain vivid blue/gold without clipping to white (**UNVERIFIED**).
pub const DEFAULT_SKY_EXPOSURE_GAIN: f32 = 1.08;

/// Maximum effective bloom composite scale (**UNVERIFIED** safety clamp against blown-out bloom).
pub const MAX_EFFECTIVE_BLOOM_SCALE: f32 = 0.65;

/// Minimum effective bloom luminance threshold (**UNVERIFIED** safety clamp so diffuse walls do not bloom).
pub const MIN_EFFECTIVE_BLOOM_THRESHOLD: f32 = 0.90;

/// Offscreen half-resolution reverse-Z SSAO target format (`Rg16Float`): stores `.r = ao in [0, 1]`
/// and `.g = linear view-space depth in uu` (`0.0` sentinel for sky) so the resolve pass executes a
/// fast 2x2 depth-aware bilateral upsample without bleeding across depth discontinuities.
pub const SSAO_TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// Bytes of `BloomParams` uniform (`2 x vec4<f32>`).
const BLOOM_PARAMS_BYTES: u64 = 32;

/// Bytes of `SsaoParams` uniform (`2 x vec4<f32>`).
const SSAO_PARAMS_BYTES: u64 = 32;

/// Bytes of `ResolveParams` uniform (`8 x vec4<f32>`).
const RESOLVE_PARAMS_BYTES: u64 = 128;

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

fn soft_threshold(rgb: vec3<f32>, threshold: f32, knee: f32) -> vec3<f32> {
    let br = max(rgb.r, max(rgb.g, rgb.b));
    let k = max(knee, 1e-4);
    let rq = clamp(br - threshold + k, 0.0, 2.0 * k);
    let soft = (rq * rq) / (4.0 * k);
    let contrib = max(soft, br - threshold) / max(br, 1e-4);
    return rgb * max(contrib, 0.0);
}

// Pass 1: 4-tap bilinear box downsample from full-res HDR to quarter-res + soft-knee bright extract (UNVERIFIED).
@fragment
fn fs_bright_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let d = params.texel_thresh.xy;
    let s0 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x, -d.y), 0.0).rgb;
    let s1 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x, -d.y), 0.0).rgb;
    let s2 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-d.x,  d.y), 0.0).rgb;
    let s3 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( d.x,  d.y), 0.0).rgb;
    let avg = (sanitize_hdr(s0) + sanitize_hdr(s1) + sanitize_hdr(s2) + sanitize_hdr(s3)) * 0.25;
    let exposed = avg * params.dir_exp_clamp.z;
    let bright = soft_threshold(exposed, params.texel_thresh.z, params.texel_thresh.w);
    return vec4<f32>(min(bright, vec3<f32>(params.dir_exp_clamp.w)), 1.0);
}

// Passes 2 & 3: Separable 9-tap Gaussian blur using 5 hardware-bilinear taps (UNVERIFIED).
@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let step_uv = params.dir_exp_clamp.xy;
    let o1 = step_uv * 1.3846153846;
    let o2 = step_uv * 3.2307692308;
    var sum = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0).rgb * 0.2270270270;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + o1, 0.0).rgb * 0.3162162162;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - o1, 0.0).rgb * 0.3162162162;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv + o2, 0.0).rgb * 0.0702702703;
    sum = sum + textureSampleLevel(src_tex, linear_sampler, in.uv - o2, 0.0).rgb * 0.0702702703;
    return vec4<f32>(max(sum, vec3<f32>(0.0)), 1.0);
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
    let dist_fade = 1.0 - smoothstep(1400.0, 2800.0, z_c);
    if (!(ao_strength > 1e-4) || dist_fade <= 1e-3) {
        return vec4<f32>(1.0, z_c, 0.0, 1.0);
    }

    let scale_y = max(full_h, 64.0) / 720.0;
    let radius_px = clamp((2800.0 * scale_y) / max(z_c, 60.0), 3.0, 22.0);
    let range_uu = clamp(z_c * 0.28, 48.0, 160.0);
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
    // x = tonemapper_scale, y = desaturation, z = sky_exposure_gain, w = unused
    grade_params: vec4<f32>,
    // xyz = Scene_Shadows, w = unused
    shadows: vec4<f32>,
    // xyz = Scene_MidTones, w = unused
    mid_tones: vec4<f32>,
    // xyz = Scene_HighLights, w = unused
    high_lights: vec4<f32>,
    // x = inv_fx, y = inv_fy, z = normal_weight, w = detail_weight (from crate::ink::InkParams)
    ink_proj_weights: vec4<f32>,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var lut_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var<uniform> pp: ResolveParams;
@group(0) @binding(6) var ssao_tex: texture_2d<f32>;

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

// Shadow-preserving ACES filmic tone curve (UNVERIFIED host visual approximation): keeps Narkowicz
// ACES midtone contrast and smooth highlight rolloff (> 1.0) while lifting the dark toe below 0.08
// linear (~0.78x linear slope vs ACES's steep 0.214x crush) so dark shadows stay rich and legible.
fn aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let v = max(x, vec3<f32>(0.0));
    let num = v * (2.51 * v + vec3<f32>(0.03));
    let den = v * (2.43 * v + vec3<f32>(0.59)) + vec3<f32>(0.14);
    let aces = clamp(num / max(den, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0));
    let toe_t = smoothstep(vec3<f32>(0.0), vec3<f32>(0.08), v);
    return mix(v * 0.78, aces, toe_t);
}

fn linear_to_srgb_approx(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(v, vec3<f32>(1.0 / 2.2));
}

fn srgb_to_linear_approx(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(v, vec3<f32>(2.2));
}

// Samples a UE3 256x16 unwrapped 16x16x16 3D colour-grading LUT with trilinear interpolation (UNVERIFIED).
fn sample_lut_256x16(linear_rgb: vec3<f32>) -> vec3<f32> {
    let srgb = linear_to_srgb_approx(linear_rgb);
    let b_scaled = clamp(srgb.b, 0.0, 1.0) * 15.0;
    let slice0 = floor(b_scaled);
    let slice1 = min(slice0 + 1.0, 15.0);
    let frac_b = b_scaled - slice0;
    let u_local = (0.5 + clamp(srgb.r, 0.0, 1.0) * 15.0) / 256.0;
    let v = (0.5 + clamp(srgb.g, 0.0, 1.0) * 15.0) / 16.0;
    let c0 = textureSampleLevel(lut_tex, linear_sampler, vec2<f32>(slice0 / 16.0 + u_local, v), 0.0).rgb;
    let c1 = textureSampleLevel(lut_tex, linear_sampler, vec2<f32>(slice1 / 16.0 + u_local, v), 0.0).rgb;
    let graded_srgb = mix(c0, c1, frac_b);
    return srgb_to_linear_approx(graded_srgb);
}

// Applies decoded Scene_Shadows / Scene_MidTones / Scene_HighLights / Scene_Desaturation (UNVERIFIED).
// Scene_Shadows is applied in linear space through a smooth shadow-preserving toe (zero dead zone) so
// small positive values like Sanctuary's 0.025 deepen shadow contrast smoothly without hard-clipping
// dark shadow pixels to pure black.
fn apply_procedural_grade(linear_rgb: vec3<f32>) -> vec3<f32> {
    let lin = clamp(linear_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let s = pp.shadows.rgb;
    let hi = pp.high_lights.rgb;
    let s_pos = max(s, vec3<f32>(0.0));
    let s_neg = min(s, vec3<f32>(0.0));
    let k = max(s_pos * 2.5, vec3<f32>(0.08));
    let lin_toe = lin - s_pos * (lin / (lin + k)) - s_neg;
    let s_top = s_pos / (vec3<f32>(1.0) + k) + s_neg;
    let range = max(hi - s_top, vec3<f32>(0.08));
    let graded_lin = clamp(lin_toe / range, vec3<f32>(0.0), vec3<f32>(1.0));

    let srgb = linear_to_srgb_approx(graded_lin);
    let inv_mid = 1.0 / clamp(pp.mid_tones.rgb, vec3<f32>(0.25), vec3<f32>(4.0));
    var graded_srgb = pow(srgb, inv_mid);
    let desat = clamp(pp.grade_params.y, 0.0, 1.0);
    if (desat > 1e-4) {
        let luma = dot(graded_srgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        graded_srgb = mix(graded_srgb, vec3<f32>(luma), desat);
    }
    return srgb_to_linear_approx(graded_srgb);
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
"#;

const RESOLVE_SHADER_ENTRY: &str = r#"
@fragment
fn fs_resolve(in: VsOut) -> @location(0) vec4<f32> {
    let max_c = vec2<i32>(max(i32(pp.size_near_ink.x) - 1, 0), max(i32(pp.size_near_ink.y) - 1, 0));
    let c = clamp_coord(vec2<i32>(in.pos.xy), max_c);
    let center = textureLoad(scene_color, c, 0);
    let d_c = load_depth(c, max_c);

    var rgb = center.rgb;
    if (pp.flags.x > 0.5) {
        let is_sky = !(d_c > 1e-6);
        let bloom_rgb = textureSampleLevel(bloom_tex, linear_sampler, in.uv, 0.0).rgb
            * pp.bloom_tint_exp.rgb
            * pp.flags.w;
        var hdr = max(rgb, vec3<f32>(0.0));
        if (!is_sky) {
            let z_c = min(pp.size_near_ink.z / d_c, 12000.0);
            var ao = 1.0;
            if (pp.flags.z > 1e-4 && z_c < 2800.0) {
                let ao_raw = sample_ssao_bilateral(in.uv, z_c);
                // Attenuate SSAO gently on already-dark shadow pixels so recessed overhangs and
                // doorways retain crisp contact shading without blacking out (UNVERIFIED).
                let hdr_luma = dot(hdr, vec3<f32>(0.2126, 0.7152, 0.0722));
                let ao_luma_scale = mix(0.35, 1.0, smoothstep(0.002, 0.06, hdr_luma));
                ao = 1.0 - (1.0 - ao_raw) * ao_luma_scale;
            }
            hdr = hdr * ao * pp.bloom_tint_exp.w + bloom_rgb;
        } else {
            hdr = hdr * pp.grade_params.z + bloom_rgb * 0.65;
        }
        // Shadow-preserving filmic ACES tone mapping (pre-exposure incorporates Scene_TonemapperScale).
        rgb = aces_filmic(hdr);
        if (pp.flags.y > 0.5) {
            rgb = sample_lut_256x16(rgb);
        } else {
            rgb = apply_procedural_grade(rgb);
        }
    }

    let ink_alpha = compute_bl2_ink_alpha(
        c,
        max_c,
        d_c,
        pp.size_near_ink.x,
        pp.size_near_ink.y,
        pp.size_near_ink.z,
        pp.size_near_ink.w,
        pp.ink_proj_weights.x,
        pp.ink_proj_weights.y,
        pp.ink_proj_weights.z,
        pp.ink_proj_weights.w,
    );
    rgb = apply_bl2_ink(rgb, ink_alpha);
    return vec4<f32>(rgb, center.a);
}
"#;

/// Composes the unified HDR resolve WGSL shader (SSAO + Bloom + ACES + BL2 Grading/LUT + `crate::ink` 2nd-order
/// normal+depth comic ink).
fn resolve_shader_wgsl() -> String {
    format!("{RESOLVE_SHADER_PREFIX}\n{BL2_INK_HELPERS_WGSL}\n{RESOLVE_SHADER_ENTRY}")
}

/// Runtime configuration for [`PostProcessPass`] (derived from decoded [`PostProcessSettings`] plus
/// host toggles for HDR post-processing, SSAO, and comic ink outlines; **UNVERIFIED**).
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
    /// Comic ink outline strength (`0.0` disables ink outlines).
    pub ink_strength: f32,
    /// Pre-tonemap HDR exposure gain for world geometry.
    pub hdr_exposure_gain: f32,
    /// Pre-tonemap HDR exposure gain for sky pixels.
    pub sky_exposure_gain: f32,
}

impl Default for PostProcessConfig {
    fn default() -> Self {
        Self {
            settings: PostProcessSettings::default(),
            hdr_enabled: false,
            ssao_strength: DEFAULT_SSAO_STRENGTH,
            ink_strength: DEFAULT_WORLD_INK_STRENGTH,
            hdr_exposure_gain: DEFAULT_HDR_EXPOSURE_GAIN,
            sky_exposure_gain: DEFAULT_SKY_EXPOSURE_GAIN,
        }
    }
}

impl PostProcessConfig {
    /// Full HDR post-process configuration built from decoded `settings` (enabled for live world views).
    pub fn hdr(settings: PostProcessSettings) -> Self {
        Self {
            settings: settings.sanitized(),
            hdr_enabled: true,
            ..Default::default()
        }
    }

    /// Effective clamped bloom composite scale (`0.0` when HDR or bloom is disabled).
    pub fn effective_bloom_scale(&self) -> f32 {
        if !self.hdr_enabled || !self.settings.enable_bloom {
            return 0.0;
        }
        let s = self.settings.sanitized();
        // UE3 Bloom_Scale defaults around 0.5-1.0; scale gently to avoid blowing out highlights (**UNVERIFIED**).
        (s.bloom_scale * 0.50).clamp(0.0, MAX_EFFECTIVE_BLOOM_SCALE)
    }

    /// Effective clamped bright-pass threshold (**UNVERIFIED**).
    pub fn effective_bloom_threshold(&self) -> f32 {
        let s = self.settings.sanitized();
        s.bloom_threshold.clamp(MIN_EFFECTIVE_BLOOM_THRESHOLD, 8.0)
    }

    /// Effective pre-tonemap world HDR exposure gain (`hdr_exposure_gain * clamped Scene_TonemapperScale`;
    /// **UNVERIFIED**).
    pub fn effective_hdr_exposure(&self) -> f32 {
        let s = self.settings.sanitized();
        let base = if self.hdr_exposure_gain.is_finite() {
            self.hdr_exposure_gain.clamp(0.2, 4.0)
        } else {
            DEFAULT_HDR_EXPOSURE_GAIN
        };
        let tm = s.tonemapper_scale.clamp(0.5, 2.0);
        (base * tm).clamp(0.4, 3.0)
    }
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

/// CPU mirror of the WGSL shadow-preserving ACES filmic tone curve + procedural BL2 colour grade
/// (`aces_filmic` followed by `apply_procedural_grade`, including `effective_hdr_exposure` scaling)
/// for deterministic unit verification (**UNVERIFIED** host visual approximation).
pub fn eval_tonemap_and_grade_rgb(linear_rgb: [f32; 3], config: &PostProcessConfig) -> [f32; 3] {
    let exp = config.effective_hdr_exposure();
    let s = config.settings.sanitized();
    let smoothstep = |e0: f32, e1: f32, x: f32| -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut graded_srgb = [0.0f32; 3];
    for i in 0..3 {
        let v = (linear_rgb[i] * exp).max(0.0);
        let num = v * (2.51 * v + 0.03);
        let den = v * (2.43 * v + 0.59) + 0.14;
        let aces = (num / den.max(1e-5)).clamp(0.0, 1.0);
        let toe_t = smoothstep(0.0, 0.08, v);
        let lin = (v * 0.78) * (1.0 - toe_t) + aces * toe_t;

        let s_pos = s.shadows[i].max(0.0);
        let s_neg = s.shadows[i].min(0.0);
        let k = (s_pos * 2.5).max(0.08);
        let lin_toe = lin - s_pos * (lin / (lin + k)) - s_neg;
        let s_top = s_pos / (1.0 + k) + s_neg;
        let range = (s.high_lights[i] - s_top).max(0.08);
        let graded_lin = (lin_toe / range).clamp(0.0, 1.0);

        let srgb = pow_f32(graded_lin, 1.0 / 2.2);
        let inv_mid = 1.0 / s.mid_tones[i].clamp(0.25, 4.0);
        graded_srgb[i] = pow_f32(srgb, inv_mid);
    }
    let desat = s.desaturation.clamp(0.0, 1.0);
    if desat > 1e-4 {
        let luma = 0.2126 * graded_srgb[0] + 0.7152 * graded_srgb[1] + 0.0722 * graded_srgb[2];
        for c in &mut graded_srgb {
            *c = *c * (1.0 - desat) + luma * desat;
        }
    }
    [
        pow_f32(graded_srgb[0].clamp(0.0, 1.0), 2.2),
        pow_f32(graded_srgb[1].clamp(0.0, 1.0), 2.2),
        pow_f32(graded_srgb[2].clamp(0.0, 1.0), 2.2),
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

/// Packs `ResolveParams` (`128` bytes) for the final HDR resolve pass using default-FOV [`InkParams`].
pub fn pack_resolve_params(
    size: (u32, u32),
    near_plane: f32,
    config: &PostProcessConfig,
    has_lut: bool,
) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
    let ink = InkParams::with_default_fov(size.0, size.1, near_plane, config.ink_strength);
    pack_resolve_params_with_ink(ink, config, has_lut)
}

/// Packs `ResolveParams` (`128` bytes) for the final HDR resolve pass with explicit [`InkParams`]
/// (carrying exact view-projection half-extents `inv_fx`/`inv_fy`, `near_plane`, and comic ink weights).
pub fn pack_resolve_params_with_ink(
    ink: InkParams,
    config: &PostProcessConfig,
    has_lut: bool,
) -> [u8; RESOLVE_PARAMS_BYTES as usize] {
    let s = config.settings.sanitized();
    let ink = ink.sanitized();
    let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
    let hdr_flag = if config.hdr_enabled { 1.0 } else { 0.0 };
    let lut_flag = if config.hdr_enabled && has_lut { 1.0 } else { 0.0 };
    let ssao = if config.hdr_enabled {
        finite(config.ssao_strength, DEFAULT_SSAO_STRENGTH).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bloom_scale = config.effective_bloom_scale();
    let hdr_exp = config.effective_hdr_exposure();
    let sky_exp = finite(config.sky_exposure_gain, DEFAULT_SKY_EXPOSURE_GAIN).clamp(0.2, 4.0);
    let tm_scale = s.tonemapper_scale.clamp(0.5, 2.0);
    let words: [f32; 32] = [
        // Row 0: size_near_ink
        ink.width as f32,
        ink.height as f32,
        ink.near_plane,
        ink.strength,
        // Row 1: flags
        hdr_flag,
        lut_flag,
        ssao,
        bloom_scale,
        // Row 2: bloom_tint_exp
        s.bloom_tint[0],
        s.bloom_tint[1],
        s.bloom_tint[2],
        hdr_exp,
        // Row 3: grade_params
        tm_scale,
        s.desaturation,
        sky_exp,
        0.0,
        // Row 4: shadows
        s.shadows[0],
        s.shadows[1],
        s.shadows[2],
        0.0,
        // Row 5: mid_tones
        s.mid_tones[0],
        s.mid_tones[1],
        s.mid_tones[2],
        0.0,
        // Row 6: high_lights
        s.high_lights[0],
        s.high_lights[1],
        s.high_lights[2],
        0.0,
        // Row 7: ink_proj_weights (inv_fx, inv_fy, normal_weight, detail_weight)
        ink.inv_fx,
        ink.inv_fy,
        ink.normal_weight,
        ink.detail_weight,
    ];
    let mut out = [0u8; RESOLVE_PARAMS_BYTES as usize];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// Resolution-dependent offscreen textures and bind groups owned by [`PostProcessPass`].
struct Targets {
    width: u32,
    height: u32,
    bloom_width: u32,
    bloom_height: u32,
    ssao_width: u32,
    ssao_height: u32,
    scene_color: wgpu::TextureView,
    scene_depth: wgpu::TextureView,
    bloom_a: wgpu::TextureView,
    bloom_b: wgpu::TextureView,
    ssao_view: wgpu::TextureView,
    bright_group: wgpu::BindGroup,
    blur_h_group: wgpu::BindGroup,
    blur_v_group: wgpu::BindGroup,
    ssao_group: wgpu::BindGroup,
    resolve_group: wgpu::BindGroup,
}

/// Fullscreen HDR post-processing pipeline (`Rgba16Float` scene target -> quarter-res separable
/// Gaussian bloom + half-res reverse-Z SSAO -> bilateral SSAO upsample + shadow-preserving filmic
/// tonemap + BL2 colour grading/LUT + comic ink -> swapchain).
pub struct PostProcessPass {
    output_format: wgpu::TextureFormat,
    config: PostProcessConfig,
    has_lut: bool,
    linear_sampler: wgpu::Sampler,
    lut_view: wgpu::TextureView,
    bloom_layout: wgpu::BindGroupLayout,
    ssao_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    bright_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    ssao_pipeline: wgpu::RenderPipeline,
    resolve_pipeline: wgpu::RenderPipeline,
    bright_params: wgpu::Buffer,
    blur_h_params: wgpu::Buffer,
    blur_v_params: wgpu::Buffer,
    ssao_params: wgpu::Buffer,
    resolve_params: wgpu::Buffer,
    targets: Option<Targets>,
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

        let bloom_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess bloom shader"),
            source: wgpu::ShaderSource::Wgsl(BLOOM_SHADER.into()),
        });
        let ssao_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("postprocess ssao shader"),
            source: wgpu::ShaderSource::Wgsl(SSAO_SHADER.into()),
        });
        let resolve_wgsl = resolve_shader_wgsl();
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
        let blur_pipeline = make_bloom_pipeline("postprocess bloom blur", "fs_blur");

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
        let ssao_params = make_uniform("postprocess ssao params", SSAO_PARAMS_BYTES);
        let resolve_params = make_uniform("postprocess resolve params", RESOLVE_PARAMS_BYTES);

        Ok(Self {
            output_format,
            config: PostProcessConfig::default(),
            has_lut: false,
            linear_sampler,
            lut_view,
            bloom_layout,
            ssao_layout,
            resolve_layout,
            bright_pipeline,
            blur_pipeline,
            ssao_pipeline,
            resolve_pipeline,
            bright_params,
            blur_h_params,
            blur_v_params,
            ssao_params,
            resolve_params,
            targets: None,
        })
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

    /// Whether a decoded 256x16 colour-grading LUT texture is currently active.
    pub fn has_lut(&self) -> bool {
        self.has_lut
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
        Ok(())
    }

    /// Ensures the offscreen `Rgba16Float` HDR colour target, sampleable reverse-Z `Depth32Float`
    /// depth target, and quarter-res bloom ping-pong targets exist for `(width, height)`, returning
    /// `(scene_color_view, scene_depth_view)` for the main scene render pass.
    pub fn begin_scene(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::TextureView) {
        self.ensure_targets(device, width, height);
        let t = self.targets.as_ref().expect("targets initialized");
        (t.scene_color.clone(), t.scene_depth.clone())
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
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let bloom_scale = self.config.effective_bloom_scale();
        let run_bloom = bloom_scale > 1e-4;
        let bloom_thresh = self.config.effective_bloom_threshold();
        let bloom_knee = bloom_thresh * 0.45;
        let hdr_exp = self.config.effective_hdr_exposure();
        let ssao_strength = if self.config.hdr_enabled {
            if self.config.ssao_strength.is_finite() {
                self.config.ssao_strength.clamp(0.0, 1.0)
            } else {
                DEFAULT_SSAO_STRENGTH
            }
        } else {
            0.0
        };
        let run_ssao = self.config.hdr_enabled && ssao_strength > 1e-4;
        let ink_params = InkParams::from_view_proj(
            size.0,
            size.1,
            view_proj,
            near_plane,
            self.config.ink_strength,
        );

        self.ensure_targets(device, size.0, size.1);
        let t = self.targets.as_ref().expect("targets initialized");
        let bw = t.bloom_width;
        let bh = t.bloom_height;
        let sw = t.ssao_width;
        let sh = t.ssao_height;

        if run_ssao {
            let ssao_bytes = pack_ssao_params(size, (sw, sh), ink_params.near_plane, ssao_strength);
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
        }

        if run_bloom {
            let bright_bytes = pack_bloom_params(
                size,
                bloom_thresh,
                bloom_knee,
                [0.0, 0.0],
                hdr_exp,
                8.0,
            );
            let blur_h_bytes = pack_bloom_params(
                (bw, bh),
                bloom_thresh,
                bloom_knee,
                [1.0 / bw.max(1) as f32, 0.0],
                1.0,
                8.0,
            );
            let blur_v_bytes = pack_bloom_params(
                (bw, bh),
                bloom_thresh,
                bloom_knee,
                [0.0, 1.0 / bh.max(1) as f32],
                1.0,
                8.0,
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
        }

        // Pass 4: Final fullscreen resolve (Bilateral SSAO upsample + Bloom + Filmic Tonemap + Grading/LUT + BL2 Ink -> target)
        let resolve_bytes = pack_resolve_params_with_ink(ink_params, &self.config, self.has_lut);
        queue.write_buffer(&self.resolve_params, 0, &resolve_bytes);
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
            pass.set_bind_group(0, &t.resolve_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let needs_rebuild = match &self.targets {
            Some(t) => (t.width, t.height) != (width, height),
            None => true,
        };
        if needs_rebuild {
            let bloom_width = (width / 4).max(1);
            let bloom_height = (height / 4).max(1);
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

            let make_bloom_group =
                |label: &str, src: &wgpu::TextureView, buf: &wgpu::Buffer| {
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

            let resolve_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("postprocess resolve group"),
                layout: &self.resolve_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&scene_color),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&scene_depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&bloom_a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&self.lut_view),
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
                        resource: wgpu::BindingResource::TextureView(&ssao_view),
                    },
                ],
            });

            self.targets = Some(Targets {
                width,
                height,
                bloom_width,
                bloom_height,
                ssao_width,
                ssao_height,
                scene_color,
                scene_depth,
                bloom_a,
                bloom_b,
                ssao_view,
                bright_group,
                blur_h_group,
                blur_v_group,
                ssao_group,
                resolve_group,
            });
        }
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

#[cfg(test)]
mod tests;
