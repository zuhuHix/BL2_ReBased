//! Owner: lane V2-TERRAIN-RENDER (Track V: Sanctuary Visuals Polish). Self-contained `wgpu 30.0.1`
//! terrain mesh and multi-layer blend renderer designed to compose cleanly inside `render.rs` /
//! `play.rs`'s scene render pass (`SceneRenderer::encode_with`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Written from the `wgpu 30.0.1` API, matching
//! `crate::render`'s reverse-Z infinite-perspective depth buffer (`Depth32Float`,
//! `CompareFunction::Greater`, clear 0.0), front-face winding (`FRONT_FACE = FrontFace::Ccw`),
//! target formats (`capture_order`), and hemisphere-sky + sun lighting conventions. Decision:
//! `docs/decisions/2026-12/2026-12-07-14-visual-terrain-decode-and-draw.md`.
//!
//! **Visual status:** multi-layer blending (`w0*t0 + w1*t1 + w2*t2 + w3*t3`, normalized), per-layer
//! UV scale/pan/rotation, neutral snow/rock fallback textures, hemisphere sky + directional sun
//! shading, and linear distance fog are host approximations and remain **UNVERIFIED** against the
//! running game.

use std::fmt;
use std::sync::{Arc, Mutex};

use ow_assets::terrain::{MAX_BLEND_LAYERS, TerrainLayerInfo, TerrainMesh, TerrainVertex};
use ow_assets::texture::TextureAsset;
use ow_core::DetMap;
use ow_core::num::{cos_f64, sin_f64};
use wgpu::util::DeviceExt;

use crate::frame::Mat4;
use crate::render::{
    CLEAR, DEFAULT_RIM_COLOR_BLEND, DEPTH_FORMAT, FRONT_FACE, FogLayerParams, FogParams, Lighting,
    capture_order, sanitize_rim_color, supports_scene_target,
};

/// Bytes per packed GPU terrain vertex:
/// `position: vec3<f32>` (12) + `normal: vec3<f32>` (12) + `uv: vec2<f32>` (8)
/// + `layer_weights: vec4<f32>` (16) + `layer_indices: vec4<u32>` (16) = 64 bytes.
pub const TERRAIN_VERTEX_BYTES: usize = 64;

/// Bytes of the per-frame terrain uniform buffer (`view_proj` + 11 `vec4<f32>` rows = 240 bytes).
pub const TERRAIN_FRAME_UNIFORM_BYTES: usize = 240;

/// Bytes of the per-mesh layer UV parameter uniform buffer (8 `vec4<f32>` rows = 128 bytes).
pub const TERRAIN_LAYER_PARAMS_BYTES: usize = 128;

/// Neutral snow/rock sRGB fallback colours used when a terrain layer has no diffuse texture or its
/// texture fails to decode (UNVERIFIED host stand-in).
pub const FALLBACK_LAYER_COLORS: [[u8; 4]; MAX_BLEND_LAYERS] = [
    [214, 218, 224, 255], // Layer 0: pale snow neutral
    [136, 132, 126, 255], // Layer 1: cool grey rock
    [112, 104, 96, 255],  // Layer 2: weathered slate/dirt
    [88, 92, 98, 255],    // Layer 3: dark cliff stone
];

const TERRAIN_SHADER: &str = r#"
struct FrameUniforms {
    view_proj: mat4x4<f32>,
    // xyz = camera world position (uu), w = exposure
    camera_pos_exposure: vec4<f32>,
    // xyz = direction toward sun (Z-up), w = fog_start (uu)
    sun_dir_fog_start: vec4<f32>,
    // xyz = sun linear colour * brightness, w = fog_end (uu)
    sun_color_fog_end: vec4<f32>,
    // xyz = sky upper hemisphere linear colour * brightness, w = fog_max_opacity
    sky_upper_fog_max: vec4<f32>,
    // xyz = sky lower hemisphere linear colour * brightness, w = fog_height (world Z uu)
    sky_lower: vec4<f32>,
    // xyz = fog linear colour, w = fog_density (1/uu; >0 enables UE3 exponential height fog)
    fog_color: vec4<f32>,
    // x = fog_height_falloff (1/uu), y = fog_inscatter_strength, z = fog_is_slab (0/1), w = fog_extinction_distance (uu)
    fog_height_params: vec4<f32>,
    // xyz = cooked PostProcessSettings.RimShader_Color linear RGB, w = blend weight (0.0 disables; UNVERIFIED)
    rim_color: vec4<f32>,
    // xyz = secondary stacked height-fog linear RGB colour, w = secondary fog_max_opacity (0.0 disables)
    fog2_color_max: vec4<f32>,
    // x = fog2_start (uu), y = fog2_density (1/uu), z = fog2_height (world Z uu), w = fog2_height_falloff (1/uu)
    fog2_params: vec4<f32>,
    // x = fog2_is_slab (0/1), y = fog2_extinction_distance (uu), z/w = unused
    fog2_extra: vec4<f32>,
};

struct LayerParams {
    // xy = uv scale, zw = uv pan
    uv_scale_pan: array<vec4<f32>, 4>,
    // x = cos(rot), y = sin(rot), z = unused, w = unused
    uv_rot: array<vec4<f32>, 4>,
};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(1) @binding(0) var layer_tex_0: texture_2d<f32>;
@group(1) @binding(1) var layer_tex_1: texture_2d<f32>;
@group(1) @binding(2) var layer_tex_2: texture_2d<f32>;
@group(1) @binding(3) var layer_tex_3: texture_2d<f32>;
@group(1) @binding(4) var layer_sampler: sampler;
@group(1) @binding(5) var<uniform> layer_params: LayerParams;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) weights: vec4<f32>,
    @location(4) layer_indices: vec4<u32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) weights: vec4<f32>,
    @location(4) @interpolate(flat) layer_indices: vec4<u32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(v.position, 1.0);
    out.world_pos = v.position;
    out.normal = v.normal;
    out.uv = v.uv;
    out.weights = v.weights;
    out.layer_indices = v.layer_indices;
    return out;
}

fn layer_uv(base_uv: vec2<f32>, slot: u32) -> vec2<f32> {
    let sp = layer_params.uv_scale_pan[slot];
    let rot = layer_params.uv_rot[slot];
    let scaled = base_uv * sp.xy;
    let rx = scaled.x * rot.x - scaled.y * rot.y;
    let ry = scaled.x * rot.y + scaled.y * rot.x;
    return vec2<f32>(rx, ry) + sp.zw;
}

// Clean-room multi-layer UE3 Height Fog (slab + exponential) + directional sun inscattering matching render.rs (UNVERIFIED).
const SLAB_TAPER_RATE: f32 = 1.0 / 900.0;

fn eval_height_fog_factor(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    fog_start: f32,
    fog_end: f32,
    fog_max: f32,
    fog_height: f32,
    fog_falloff: f32,
    fog_density: f32,
    is_slab: f32,
    extinction_dist: f32,
) -> f32 {
    if (fog_max <= 0.0 || dist <= fog_start) {
        return 0.0;
    }
    let eff_dist = select(dist, min(dist, extinction_dist), extinction_dist > fog_start);
    let d_eff = max(eff_dist - fog_start, 0.0);
    if (d_eff <= 0.0) {
        return 0.0;
    }
    if (fog_density <= 0.0) {
        if (fog_end <= fog_start) {
            return 0.0;
        }
        return clamp(d_eff / (fog_end - fog_start), 0.0, 1.0) * fog_max;
    }
    let ray_z = (frag_z - eye_z) / max(dist, 1e-4);
    let start_z = eye_z + ray_z * fog_start;
    let end_z = eye_z + ray_z * eff_dist;
    if (is_slab > 0.5) {
        let z_min = min(start_z, end_z);
        let z_max = max(start_z, end_z);
        let dz_abs = z_max - z_min;
        var avg_weight = 1.0;
        if (z_max <= fog_height) {
            avg_weight = 1.0;
        } else if (z_min >= fog_height) {
            let base_atten = exp(-clamp(SLAB_TAPER_RATE * (z_min - fog_height), 0.0, 20.0));
            let x = clamp(SLAB_TAPER_RATE * dz_abs, 0.0, 20.0);
            var seg = 1.0;
            if (x < 1e-4) {
                seg = 1.0 - 0.5 * x + (x * x) / 6.0;
            } else {
                seg = (1.0 - exp(-x)) / x;
            }
            avg_weight = base_atten * seg;
        } else if (dz_abs < 1e-4) {
            avg_weight = 1.0;
        } else {
            let w_below = (fog_height - z_min) / dz_abs;
            let w_above = (z_max - fog_height) / dz_abs;
            let x = clamp(SLAB_TAPER_RATE * (z_max - fog_height), 0.0, 20.0);
            var seg = 1.0;
            if (x < 1e-4) {
                seg = 1.0 - 0.5 * x + (x * x) / 6.0;
            } else {
                seg = (1.0 - exp(-x)) / x;
            }
            avg_weight = w_below + w_above * seg;
        }
        let optical_depth = max(fog_density * d_eff * avg_weight, 0.0);
        let factor = 1.0 - exp(-min(optical_depth, 40.0));
        return clamp(factor, 0.0, fog_max);
    }
    let dz = end_z - start_z;
    let falloff = max(fog_falloff, 0.0);
    let start_exp = clamp(falloff * (start_z - fog_height), -2.0, 20.0);
    let start_density = fog_density * exp(-start_exp);
    let x = clamp(falloff * dz, -20.0, 20.0);
    var line_integral = 1.0;
    if (abs(x) < 1e-4) {
        line_integral = 1.0 - 0.5 * x + (x * x) / 6.0;
    } else {
        line_integral = (1.0 - exp(-x)) / x;
    }
    let optical_depth = max(start_density * d_eff * line_integral, 0.0);
    let factor = 1.0 - exp(-min(optical_depth, 40.0));
    return clamp(factor, 0.0, fog_max);
}

fn eval_fog_inscatter_color(
    fog_color: vec3<f32>,
    ray_dir: vec3<f32>,
    sun_dir_raw: vec3<f32>,
    sun_rgb: vec3<f32>,
    exposure: f32,
    inscatter_strength: f32,
) -> vec3<f32> {
    if (inscatter_strength <= 0.0) {
        return fog_color;
    }
    let sun_len = length(sun_dir_raw);
    if (sun_len <= 1e-6) {
        return fog_color;
    }
    let sun_dir = sun_dir_raw / sun_len;
    let cos_angle = max(dot(ray_dir, sun_dir), 0.0);
    let scatter = pow(cos_angle, 6.0) * clamp(inscatter_strength, 0.0, 1.0);
    let sun_lit = clamp(sun_rgb * exposure * vec3<f32>(1.15, 0.98, 0.78), vec3<f32>(0.0), vec3<f32>(1.2));
    let inscatter_target = max(fog_color, sun_lit);
    return mix(fog_color, inscatter_target, scatter);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Sample all four layer textures in uniform control flow for valid derivatives.
    let s0 = textureSample(layer_tex_0, layer_sampler, layer_uv(in.uv, 0u)).rgb;
    let s1 = textureSample(layer_tex_1, layer_sampler, layer_uv(in.uv, 1u)).rgb;
    let s2 = textureSample(layer_tex_2, layer_sampler, layer_uv(in.uv, 2u)).rgb;
    let s3 = textureSample(layer_tex_3, layer_sampler, layer_uv(in.uv, 3u)).rgb;
    var samples = array<vec3<f32>, 4>(s0, s1, s2, s3);

    let i0 = min(in.layer_indices.x, 3u);
    let i1 = min(in.layer_indices.y, 3u);
    let i2 = min(in.layer_indices.z, 3u);
    let i3 = min(in.layer_indices.w, 3u);

    let w_clamped = max(in.weights, vec4<f32>(0.0));
    let w_sum = w_clamped.x + w_clamped.y + w_clamped.z + w_clamped.w;
    var w = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    if (w_sum > 1e-6) {
        w = w_clamped / w_sum;
    }
    let albedo = samples[i0] * w.x + samples[i1] * w.y + samples[i2] * w.z + samples[i3] * w.w;

    var n = in.normal;
    if (!front) {
        n = -n;
    }
    let n_len = length(n);
    var unit_n = vec3<f32>(0.0, 0.0, 1.0);
    if (n_len > 1e-6) {
        unit_n = n / n_len;
    }
    let view_raw = frame.camera_pos_exposure.xyz - in.world_pos;
    let view_len = length(view_raw);
    var view_dir = vec3<f32>(0.0, 0.0, 1.0);
    if (view_len > 1e-6) {
        view_dir = view_raw / view_len;
    }
    // Screen-space derivatives in uniform control flow for subtle snow/rock micro-bump relief
    // even when a terrain layer carries no separate normal texture (soft powdery gain 3.2,
    // fades cleanly by 1100 uu so snow reads smooth rather than gritty gravel; UNVERIFIED).
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let luma = dot(albedo, vec3<f32>(0.299, 0.587, 0.114));
    let dl1 = dpdx(luma);
    let dl2 = dpdy(luma);
    let bump_fade = 1.0 - smoothstep(350.0, 1100.0, view_len);
    if (bump_fade > 1e-3) {
        let r1 = cross(dp2, unit_n);
        let r2 = cross(unit_n, dp1);
        let det = dot(dp1, r1);
        if (abs(det) > 1e-5) {
            let surf_grad = (r1 * dl1 + r2 * dl2) / det;
            let grad_len = length(surf_grad);
            let clamped_grad = surf_grad * (min(grad_len, 0.04) / max(grad_len, 1e-6));
            unit_n = normalize(unit_n - clamped_grad * (3.2 * bump_fade));
        }
    }
    let ndotv = clamp(dot(unit_n, view_dir), 0.0, 1.0);
    let one_minus_nv = 1.0 - ndotv;
    let one_minus_nv2 = one_minus_nv * one_minus_nv;
    let fresnel_schlick = 0.04 + 0.96 * (one_minus_nv2 * one_minus_nv2 * one_minus_nv);

    let sun_len = length(frame.sun_dir_fog_start.xyz);
    var sun_term = vec3<f32>(0.0);
    var spec_term = vec3<f32>(0.0);
    var sun_rim_weight = 0.0;
    if (sun_len > 1e-6) {
        let sun_dir = frame.sun_dir_fog_start.xyz / sun_len;
        let sun_ndotl = max(dot(unit_n, sun_dir), 0.0);
        sun_term = frame.sun_color_fog_end.rgb * sun_ndotl;
        sun_rim_weight = clamp(dot(unit_n, sun_dir) * 0.5 + 0.5, 0.0, 1.0);
        // Subtle matte dielectric Blinn-Phong specular on snow/rock terrain matching render.rs (UNVERIFIED).
        if (sun_ndotl > 0.0) {
            let half_raw = sun_dir + view_dir;
            let half_len = length(half_raw);
            if (half_len > 1e-6) {
                let half_vec = half_raw / half_len;
                let ndoth = max(dot(unit_n, half_vec), 0.0);
                let spec_lobe = pow(ndoth, 16.0);
                let spec_norm = (16.0 + 8.0) / 25.1327412;
                spec_term = frame.sun_color_fog_end.rgb * (0.10 * spec_lobe * spec_norm * fresnel_schlick);
            }
        }
    }
    let sky_term = mix(frame.sky_lower.rgb, frame.sky_upper_fog_max.rgb, unit_n.z * 0.5 + 0.5);
    let exposure = frame.camera_pos_exposure.w;
    // Subtle BL2 comic rim matching render.rs, luminance-gated so dark areas stay natural (UNVERIFIED).
    let rim_pow = one_minus_nv2 * one_minus_nv;
    let up_weight = clamp(unit_n.z * 0.5 + 0.5, 0.0, 1.0);
    let lit_luma = max(dot(sky_term + sun_term, vec3<f32>(0.299, 0.587, 0.114)), 0.0);
    let ambient_gate = clamp(lit_luma * 2.0, 0.0, 1.0);
    var rim_base = (frame.sky_upper_fog_max.rgb * (up_weight * 0.45)
        + frame.sun_color_fog_end.rgb * (sun_rim_weight * 0.55))
        * exposure;
    if (frame.rim_color.w > 0.0) {
        let rim_w = clamp(frame.rim_color.w, 0.0, 1.0);
        let rim_tint = frame.rim_color.rgb * (0.45 + 0.55 * up_weight);
        rim_base = mix(rim_base, rim_tint, rim_w);
    }
    let rim_term = rim_base * (rim_pow * 0.14 * ambient_gate);
    var lit = albedo * (sky_term + sun_term) * exposure + spec_term * exposure + rim_term;

    let fog_start = frame.sun_dir_fog_start.w;
    let fog_end = frame.sun_color_fog_end.w;
    let fog_max = clamp(frame.sky_upper_fog_max.w, 0.0, 1.0);
    let fog_height = frame.sky_lower.w;
    let fog_density = frame.fog_color.w;
    let fog_falloff = frame.fog_height_params.x;
    let fog_inscatter = frame.fog_height_params.y;
    let fog_is_slab = frame.fog_height_params.z;
    let fog_extinction = frame.fog_height_params.w;
    let fog2_max = clamp(frame.fog2_color_max.w, 0.0, 1.0);
    if (fog_max > 0.0 || fog2_max > 0.0) {
        let to_frag = in.world_pos - frame.camera_pos_exposure.xyz;
        let dist = length(to_frag);
        let f1 = eval_height_fog_factor(
            frame.camera_pos_exposure.z,
            in.world_pos.z,
            dist,
            fog_start,
            fog_end,
            fog_max,
            fog_height,
            fog_falloff,
            fog_density,
            fog_is_slab,
            fog_extinction,
        );
        var f2 = 0.0;
        if (fog2_max > 0.0) {
            f2 = eval_height_fog_factor(
                frame.camera_pos_exposure.z,
                in.world_pos.z,
                dist,
                frame.fog2_params.x,
                frame.fog2_params.x + 25000.0,
                fog2_max,
                frame.fog2_params.z,
                frame.fog2_params.w,
                frame.fog2_params.y,
                frame.fog2_extra.x,
                frame.fog2_extra.y,
            );
        }
        let combined_cap = select(
            fog_max,
            clamp(1.0 - (1.0 - fog_max) * (1.0 - fog2_max), 0.0, 0.98),
            fog2_max > 0.0,
        );
        let fog_factor = clamp(1.0 - (1.0 - f1) * (1.0 - f2), 0.0, combined_cap);
        if (fog_factor > 0.0) {
            var ray_dir = vec3<f32>(1.0, 0.0, 0.0);
            if (dist > 1e-4) {
                ray_dir = to_frag / dist;
            }
            let w_sum = max(f1 + f2, 1e-5);
            let base_fog_color = (frame.fog_color.rgb * f1 + frame.fog2_color_max.rgb * f2) / w_sum;
            let fog_rgb = eval_fog_inscatter_color(
                base_fog_color,
                ray_dir,
                frame.sun_dir_fog_start.xyz,
                frame.sun_color_fog_end.rgb,
                exposure,
                fog_inscatter,
            );
            lit = mix(lit, fog_rgb, fog_factor);
        }
    }
    return vec4<f32>(lit, 1.0);
}
"#;

/// Typed error returned by [`TerrainRenderer`] setup, packing, and drawing.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainDrawError {
    UnsupportedTargetFormat(wgpu::TextureFormat),
    BufferTooLarge {
        what: &'static str,
        bytes: u64,
        limit: u64,
    },
    NonFiniteData(&'static str),
    IndexOutOfRange {
        index: u32,
        vertex_count: usize,
    },
    NonTriangleIndexCount(usize),
    InvalidCaptureSize(u32, u32),
    Gpu(String),
}

impl fmt::Display for TerrainDrawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TerrainDrawError::UnsupportedTargetFormat(fmt_kind) => {
                write!(f, "terrain renderer requires 8-bit RGBA/BGRA target, not {fmt_kind:?}")
            }
            TerrainDrawError::BufferTooLarge { what, bytes, limit } => {
                write!(f, "terrain {what} buffer ({bytes} bytes) exceeds device limit ({limit})")
            }
            TerrainDrawError::NonFiniteData(what) => {
                write!(f, "non-finite float in terrain {what}")
            }
            TerrainDrawError::IndexOutOfRange {
                index,
                vertex_count,
            } => write!(
                f,
                "terrain index {index} out of range for {vertex_count} vertices"
            ),
            TerrainDrawError::NonTriangleIndexCount(n) => {
                write!(f, "terrain index count {n} is not a multiple of 3")
            }
            TerrainDrawError::InvalidCaptureSize(w, h) => {
                write!(f, "invalid terrain capture size {w}x{h}")
            }
            TerrainDrawError::Gpu(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for TerrainDrawError {}

/// Per-frame camera inputs for [`TerrainRenderer::draw`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainCameraUniform {
    /// Combined reverse-Z infinite perspective view-projection matrix (`crate::frame`).
    pub view_proj: Mat4,
    /// Camera world position in UE3 uu (used for distance fog).
    pub camera_pos: [f32; 3],
}

/// Per-frame lighting and distance-fog inputs for [`TerrainRenderer::draw`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainLightingUniform {
    /// Direction toward the sun (Z-up, normalized in shader).
    pub sun_direction: [f32; 3],
    /// Sun linear RGB * brightness.
    pub sun_color: [f32; 3],
    /// Upper hemisphere sky linear RGB * brightness.
    pub sky_upper: [f32; 3],
    /// Lower hemisphere sky linear RGB * brightness.
    pub sky_lower: [f32; 3],
    /// Exposure multiplier.
    pub exposure: f32,
    /// Linear distance-fog colour.
    pub fog_color: [f32; 3],
    /// Distance fog start in UE3 uu.
    pub fog_start: f32,
    /// Distance fog end in UE3 uu (when `fog_end <= fog_start` or `fog_max_opacity <= 0`, fog is off).
    pub fog_end: f32,
    /// Maximum fog blend factor in `0.0..=1.0`.
    pub fog_max_opacity: f32,
    /// Reference height-fog plane world Z in UE3 uu.
    pub fog_height: f32,
    /// Exponential height-fog vertical falloff rate in `1/uu`.
    pub fog_height_falloff: f32,
    /// Exponential fog density in `1/uu` (`0.0` selects linear `fog_start..fog_end`).
    pub fog_density: f32,
    /// Warm directional sun inscattering weight in `0.0..=1.0`.
    pub fog_inscatter_strength: f32,
    /// `true` for classic UE3 `HeightFogComponent` uniform-below-ceiling slab evaluation.
    pub fog_is_slab: bool,
    /// Maximum world distance (uu) over which primary height fog integrates.
    pub fog_extinction_distance: f32,
    /// Optional secondary stacked height-fog layer.
    pub fog_secondary: Option<FogLayerParams>,
    /// Optional cooked `PostProcessSettings.RimShader_Color` linear RGB tint (**UNVERIFIED**).
    pub rim_color: Option<[f32; 3]>,
}

impl TerrainLightingUniform {
    /// Builds terrain lighting matching `crate::render::Lighting` with distance fog disabled.
    pub fn from_lighting(lighting: &Lighting) -> Self {
        TerrainLightingUniform {
            sun_direction: lighting.sun_direction,
            sun_color: lighting.sun,
            sky_upper: lighting.sky_upper,
            sky_lower: lighting.sky_lower,
            exposure: lighting.exposure,
            fog_color: [0.55, 0.65, 0.78],
            fog_start: 0.0,
            fog_end: 0.0,
            fog_max_opacity: 0.0,
            fog_height: crate::render::DEFAULT_FOG_HEIGHT,
            fog_height_falloff: 0.0,
            fog_density: 0.0,
            fog_inscatter_strength: 0.0,
            fog_is_slab: false,
            fog_extinction_distance: 100_000.0,
            fog_secondary: None,
            rim_color: lighting.rim_color(),
        }
    }

    /// Stage-2 viewer defaults (`Lighting::viewer()`), fog disabled.
    pub fn viewer() -> Self {
        Self::from_lighting(&Lighting::viewer())
    }

    /// Applies shared [`FogParams`] verbatim so terrain matches static meshes and BSP (**UNVERIFIED**).
    pub fn with_fog_params(mut self, fog: &FogParams) -> Self {
        let fog = fog.sanitized();
        self = self
            .with_fog(fog.color, fog.start, fog.end, fog.max_opacity)
            .with_height_fog(
                fog.height,
                fog.height_falloff,
                fog.density,
                fog.inscatter_strength,
            );
        self.fog_is_slab = fog.is_slab;
        self.fog_extinction_distance = fog.extinction_distance;
        self.fog_secondary = fog.secondary;
        // When a dynamic Day/Night twilight cycle is active (`sky_twilight_weight > 0`), harmonize
        // unlightmapped terrain indirect hemisphere bounce with the static-mesh `lightmap_tint`
        // chromaticity so snow terrain and baked snowdrift meshes blend into one cohesive sheet
        // instead of creating a dark cobalt seam (zero effect on static maps like Sanctuary_P where
        // sky_twilight_weight == 0; UNVERIFIED host calibration).
        let tw = if fog.sky_twilight_weight.is_finite() {
            fog.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if tw > 0.0
            && let Some(lm_tint) = fog.lightmap_tint
            && lm_tint.iter().all(|c| c.is_finite() && *c > 0.0)
        {
            let sky_max = self.sky_upper[0].max(self.sky_upper[1]).max(self.sky_upper[2]);
            let tint_max = lm_tint[0].max(lm_tint[1]).max(lm_tint[2]).max(1e-4);
            if sky_max > 0.05 {
                let blend = (tw * 0.48).clamp(0.0, 0.48);
                for k in 0..3 {
                    let target_u = (lm_tint[k] / tint_max) * (sky_max * 0.88);
                    self.sky_upper[k] = self.sky_upper[k] * (1.0 - blend) + target_u * blend;
                    self.sky_lower[k] = self.sky_lower[k] * (1.0 - blend * 0.8)
                        + (target_u * 0.55) * (blend * 0.8);
                }
                // Balance twilight terrain snow radiance so unlightmapped terrain matches live
                // BL2's powdery periwinkle snow ground (~[65, 118, 210]) and blends seamlessly with
                // baked snowdrift meshes (zero effect when tw == 0; UNVERIFIED).
                let scales = [1.0 + 0.68 * tw, 1.0 + 0.24 * tw, 1.0 - 0.26 * tw];
                for k in 0..3 {
                    self.sky_upper[k] *= scales[k];
                    self.sky_lower[k] *= scales[k];
                    self.sun_color[k] *= scales[k];
                }
                let sun_b = self.sun_color[2];
                if sun_b > self.sun_color[0] * 2.0 {
                    let lift_r = (sun_b * 0.11 * tw).min(0.32);
                    self.sun_color[0] += lift_r;
                }
            }
        }
        self
    }

    /// Attaches an optional cooked `PostProcessSettings.RimShader_Color` tint (**UNVERIFIED**).
    pub fn with_rim_color(mut self, rim_color: Option<[f32; 3]>) -> Self {
        self.rim_color = rim_color;
        self
    }

    /// Enables linear distance fog on top of this lighting preset.
    pub fn with_fog(
        mut self,
        fog_color: [f32; 3],
        fog_start: f32,
        fog_end: f32,
        fog_max_opacity: f32,
    ) -> Self {
        self.fog_color = fog_color;
        self.fog_start = fog_start;
        self.fog_end = fog_end;
        self.fog_max_opacity = fog_max_opacity;
        self
    }

    /// Configures UE3 Exponential Height Fog + directional sun inscattering parameters matching `render.rs`.
    pub fn with_height_fog(
        mut self,
        fog_height: f32,
        fog_height_falloff: f32,
        fog_density: f32,
        fog_inscatter_strength: f32,
    ) -> Self {
        self.fog_height = fog_height;
        self.fog_height_falloff = fog_height_falloff;
        self.fog_density = fog_density;
        self.fog_inscatter_strength = fog_inscatter_strength;
        self
    }
}

/// Upload statistics reported by [`TerrainRenderer::stats`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerrainDrawStats {
    pub meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub textures_uploaded: usize,
    pub textures_fallback: usize,
    pub texture_bytes: u64,
}

// ----------------------------------------------------------------------------------------- pure CPU packing

/// Packs `vertices` into [`TERRAIN_VERTEX_BYTES`]-stride little-endian GPU bytes, validating that
/// every floating-point component is finite.
pub fn pack_terrain_vertices(vertices: &[TerrainVertex]) -> Result<Vec<u8>, TerrainDrawError> {
    let total_bytes = vertices
        .len()
        .checked_mul(TERRAIN_VERTEX_BYTES)
        .ok_or(TerrainDrawError::NonFiniteData("vertex byte count overflow"))?;
    let mut out = Vec::with_capacity(total_bytes);
    for v in vertices {
        let floats = v
            .position
            .iter()
            .chain(&v.normal)
            .chain(&v.uv)
            .chain(&v.layer_weights);
        for &f in floats {
            if !f.is_finite() {
                return Err(TerrainDrawError::NonFiniteData("vertex attribute"));
            }
            out.extend_from_slice(&f.to_le_bytes());
        }
        for &idx in &v.layer_indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }
    }
    Ok(out)
}

/// Packs `indices` into `u32` little-endian bytes, validating triangle alignment and vertex bounds.
pub fn pack_terrain_indices(
    indices: &[u32],
    vertex_count: usize,
) -> Result<Vec<u8>, TerrainDrawError> {
    if !indices.len().is_multiple_of(3) {
        return Err(TerrainDrawError::NonTriangleIndexCount(indices.len()));
    }
    let mut out = Vec::with_capacity(indices.len().saturating_mul(4));
    for &idx in indices {
        if idx as usize >= vertex_count {
            return Err(TerrainDrawError::IndexOutOfRange {
                index: idx,
                vertex_count,
            });
        }
        out.extend_from_slice(&idx.to_le_bytes());
    }
    Ok(out)
}

/// Packs [`TerrainCameraUniform`] and [`TerrainLightingUniform`] into the
/// [`TERRAIN_FRAME_UNIFORM_BYTES`]-byte WGSL `FrameUniforms` layout, refusing any non-finite float.
pub fn pack_frame_uniforms(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
) -> Result<[u8; TERRAIN_FRAME_UNIFORM_BYTES], TerrainDrawError> {
    if !camera.view_proj.is_finite()
        || !camera.camera_pos.iter().all(|v| v.is_finite())
        || !lighting.sun_direction.iter().all(|v| v.is_finite())
        || !lighting.sun_color.iter().all(|v| v.is_finite())
        || !lighting.sky_upper.iter().all(|v| v.is_finite())
        || !lighting.sky_lower.iter().all(|v| v.is_finite())
        || !lighting.fog_color.iter().all(|v| v.is_finite())
        || !lighting.exposure.is_finite()
        || !lighting.fog_start.is_finite()
        || !lighting.fog_end.is_finite()
        || !lighting.fog_max_opacity.is_finite()
        || !lighting.fog_height.is_finite()
        || !lighting.fog_height_falloff.is_finite()
        || !lighting.fog_density.is_finite()
        || !lighting.fog_inscatter_strength.is_finite()
        || !lighting.fog_extinction_distance.is_finite()
        || lighting.fog_secondary.is_some_and(|l2| {
            !l2.color.iter().all(|v| v.is_finite())
                || !l2.start.is_finite()
                || !l2.max_opacity.is_finite()
                || !l2.height.is_finite()
                || !l2.height_falloff.is_finite()
                || !l2.density.is_finite()
                || !l2.extinction_distance.is_finite()
        })
        || lighting
            .rim_color
            .is_some_and(|c| !c.iter().all(|v| v.is_finite()))
    {
        return Err(TerrainDrawError::NonFiniteData("frame uniform"));
    }
    let mut out = [0u8; TERRAIN_FRAME_UNIFORM_BYTES];
    let mut pos = 0usize;
    let mut push = |v: f32| {
        out[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
        pos += 4;
    };
    for col in &camera.view_proj.cols {
        for &v in col {
            push(v);
        }
    }
    for &v in &camera.camera_pos {
        push(v);
    }
    push(lighting.exposure);

    for &v in &lighting.sun_direction {
        push(v);
    }
    push(lighting.fog_start);

    for &v in &lighting.sun_color {
        push(v);
    }
    push(lighting.fog_end);

    for &v in &lighting.sky_upper {
        push(v);
    }
    push(lighting.fog_max_opacity);

    for &v in &lighting.sky_lower {
        push(v);
    }
    push(lighting.fog_height);

    for &v in &lighting.fog_color {
        push(v);
    }
    push(lighting.fog_density.max(0.0));

    push(lighting.fog_height_falloff.max(0.0));
    push(lighting.fog_inscatter_strength.clamp(0.0, 1.0));
    push(if lighting.fog_is_slab { 1.0 } else { 0.0 });
    push(lighting.fog_extinction_distance.max(lighting.fog_start));

    match lighting.rim_color.and_then(sanitize_rim_color) {
        Some(c) => {
            push(c[0]);
            push(c[1]);
            push(c[2]);
            push(DEFAULT_RIM_COLOR_BLEND);
        }
        None => {
            push(0.0);
            push(0.0);
            push(0.0);
            push(0.0);
        }
    }

    match lighting.fog_secondary.map(FogLayerParams::sanitized) {
        Some(l2) if l2.max_opacity > 0.0 => {
            push(l2.color[0]);
            push(l2.color[1]);
            push(l2.color[2]);
            push(l2.max_opacity);
            push(l2.start);
            push(l2.density);
            push(l2.height);
            push(l2.height_falloff);
            push(if l2.is_slab { 1.0 } else { 0.0 });
            push(l2.extinction_distance);
            push(0.0);
            push(0.0);
        }
        _ => {
            for _ in 0..12 {
                push(0.0);
            }
        }
    }

    debug_assert_eq!(pos, TERRAIN_FRAME_UNIFORM_BYTES);
    Ok(out)
}

/// Packs per-layer UV scale/pan/rotation metadata for up to 4 layers into the
/// [`TERRAIN_LAYER_PARAMS_BYTES`]-byte WGSL `LayerParams` layout.
pub fn pack_layer_params(
    layers: &[TerrainLayerInfo],
) -> Result<[u8; TERRAIN_LAYER_PARAMS_BYTES], TerrainDrawError> {
    let mut out = [0u8; TERRAIN_LAYER_PARAMS_BYTES];
    let mut pos = 0usize;
    let mut push = |v: f32| {
        out[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
        pos += 4;
    };
    let mut rots = [[1.0f32, 0.0f32]; MAX_BLEND_LAYERS];
    for (slot, rot_slot) in rots.iter_mut().enumerate() {
        let uv = layers.get(slot).map(|l| l.uv).unwrap_or_default();
        if !uv.scale.iter().all(|v| v.is_finite())
            || !uv.pan.iter().all(|v| v.is_finite())
            || !uv.rotation_deg.is_finite()
        {
            return Err(TerrainDrawError::NonFiniteData("layer UV mapping"));
        }
        push(uv.scale[0]);
        push(uv.scale[1]);
        push(uv.pan[0]);
        push(uv.pan[1]);
        let rad = f64::from(uv.rotation_deg) * (std::f64::consts::PI / 180.0);
        let c = cos_f64(rad) as f32;
        let s = sin_f64(rad) as f32;
        if !c.is_finite() || !s.is_finite() {
            return Err(TerrainDrawError::NonFiniteData("layer UV rotation"));
        }
        *rot_slot = [c, s];
    }
    for [c, s] in rots {
        push(c);
        push(s);
        push(0.0);
        push(0.0);
    }
    debug_assert_eq!(pos, TERRAIN_LAYER_PARAMS_BYTES);
    Ok(out)
}

// ----------------------------------------------------------------------------------------- GPU helpers

/// Valid mip chain matching `crate::render::mip_chain`: largest resident mip within
/// `max_dimension` followed by each halving level.
fn mip_chain(texture: &TextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        if size.0 == 0 || size.1 == 0 {
            break;
        }
        let expected_bytes = (size.0 as usize)
            .checked_mul(size.1 as usize)
            .and_then(|v| v.checked_mul(4));
        if expected_bytes != Some(mip.rgba.len()) {
            break;
        }
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {}
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

fn upload_rgba_srgb(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    levels: &[(u32, u32, &[u8])],
) -> wgpu::TextureView {
    let (width, height) = levels.first().map_or((1, 1), |l| (l.0, l.1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: u32::try_from(levels.len().max(1)).unwrap_or(1),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, (w, h, rgba)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(*h),
            },
            wgpu::Extent3d {
                width: *w,
                height: *h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&Default::default())
}

// ----------------------------------------------------------------------------------------- TerrainRenderer

struct GpuTerrainMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    layer_group: wgpu::BindGroup,
}

/// Self-contained `wgpu 30.0.1` terrain renderer matching `crate::render`'s reverse-Z depth and
/// lighting pipeline.
pub struct TerrainRenderer {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    meshes: Vec<GpuTerrainMesh>,
    stats: TerrainDrawStats,
}

impl TerrainRenderer {
    /// Uploads `meshes` and up to 4 diffuse layer textures per terrain mesh for drawing into
    /// `format` colour targets with [`DEPTH_FORMAT`] reverse-Z depth.
    ///
    /// Missing or undecodable diffuse textures fall back cleanly to [`FALLBACK_LAYER_COLORS`].
    pub fn from_meshes(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
    ) -> Result<Self, TerrainDrawError> {
        if !supports_scene_target(format) {
            return Err(TerrainDrawError::UnsupportedTargetFormat(format));
        }
        let max_buffer = device.limits().max_buffer_size;
        let check_buf = |what: &'static str, bytes: u64| -> Result<(), TerrainDrawError> {
            if bytes > max_buffer {
                Err(TerrainDrawError::BufferTooLarge {
                    what,
                    bytes,
                    limit: max_buffer,
                })
            } else {
                Ok(())
            }
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain shader"),
            source: wgpu::ShaderSource::Wgsl(TERRAIN_SHADER.into()),
        });

        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain frame layout"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
        });
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain layer layout"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                tex_entry(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(5, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&layer_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terrain pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: TERRAIN_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32x2,
                        3 => Float32x4,
                        4 => Uint32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: FRONT_FACE,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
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

        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain frame uniforms"),
            size: TERRAIN_FRAME_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain frame bind group"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain layer sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });

        // Pre-upload 1x1 neutral snow/rock fallback textures for missing diffuse slots.
        let fallbacks: [wgpu::TextureView; MAX_BLEND_LAYERS] = std::array::from_fn(|i| {
            upload_rgba_srgb(
                device,
                queue,
                "terrain fallback layer",
                &[(1, 1, &FALLBACK_LAYER_COLORS[i][..])],
            )
        });

        let max_dim = device.limits().max_texture_dimension_2d;
        let mut cache: DetMap<String, Option<wgpu::TextureView>> = DetMap::new();
        let mut stats = TerrainDrawStats::default();
        let mut gpu_meshes = Vec::with_capacity(meshes.len());

        for mesh in meshes {
            if mesh.indices.is_empty() || mesh.vertices.is_empty() {
                continue;
            }
            let vertex_bytes = pack_terrain_vertices(&mesh.vertices)?;
            let index_bytes = pack_terrain_indices(&mesh.indices, mesh.vertices.len())?;
            let index_count = u32::try_from(mesh.indices.len()).map_err(|_| {
                TerrainDrawError::BufferTooLarge {
                    what: "index count",
                    bytes: mesh.indices.len() as u64,
                    limit: u64::from(u32::MAX),
                }
            })?;
            check_buf("vertex", vertex_bytes.len() as u64)?;
            check_buf("index", index_bytes.len() as u64)?;

            let layer_params_bytes = pack_layer_params(&mesh.layers)?;
            let layer_params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain layer params"),
                contents: &layer_params_bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });

            let mut slot_views: Vec<wgpu::TextureView> = Vec::with_capacity(MAX_BLEND_LAYERS);
            for slot in 0..MAX_BLEND_LAYERS {
                let path = mesh
                    .layers
                    .get(slot)
                    .and_then(|l| l.diffuse_texture_path.as_deref());
                let resolved_view = match path {
                    Some(p) => {
                        if let Some(cached) = cache.get(p) {
                            cached.clone()
                        } else {
                            let decoded = textures(p).ok();
                            let chain = decoded
                                .as_ref()
                                .map(|t| mip_chain(t, max_dim))
                                .unwrap_or_default();
                            let view = match (&decoded, chain.is_empty()) {
                                (Some(tex), false) => {
                                    let levels: Vec<(u32, u32, &[u8])> = chain
                                        .iter()
                                        .map(|&mi| {
                                            let m = &tex.mips[mi];
                                            (m.width, m.height, m.rgba.as_slice())
                                        })
                                        .collect();
                                    stats.texture_bytes +=
                                        levels.iter().map(|l| l.2.len() as u64).sum::<u64>();
                                    stats.textures_uploaded += 1;
                                    Some(upload_rgba_srgb(device, queue, p, &levels))
                                }
                                _ => None,
                            };
                            cache.insert(p.to_string(), view.clone());
                            view
                        }
                    }
                    None => None,
                };
                match resolved_view {
                    Some(view) => slot_views.push(view),
                    None => {
                        if slot < mesh.layers.len() {
                            stats.textures_fallback += 1;
                        }
                        slot_views.push(fallbacks[slot].clone());
                    }
                }
            }

            let layer_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("terrain layer bind group"),
                layout: &layer_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&slot_views[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&slot_views[1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&slot_views[2]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&slot_views[3]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: layer_params_buf.as_entire_binding(),
                    },
                ],
            });

            let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain vertices"),
                contents: &vertex_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain indices"),
                contents: &index_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });

            stats.meshes += 1;
            stats.vertices += mesh.vertices.len();
            stats.triangles += mesh.indices.len() / 3;
            stats.vertex_bytes += vertex_bytes.len() as u64;
            stats.index_bytes += index_bytes.len() as u64;

            gpu_meshes.push(GpuTerrainMesh {
                vertices,
                indices,
                index_count,
                layer_group,
            });
        }

        Ok(TerrainRenderer {
            format,
            pipeline,
            frame_buffer,
            frame_group,
            meshes: gpu_meshes,
            stats,
        })
    }

    /// Upload statistics for the uploaded terrain meshes and layer textures.
    pub fn stats(&self) -> TerrainDrawStats {
        self.stats
    }

    /// Number of uploaded terrain meshes ready to draw.
    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    /// Writes `camera` and `lighting` into the GPU frame uniform buffer after validating all
    /// floats are finite.
    pub fn update_uniforms(
        &self,
        queue: &wgpu::Queue,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<(), TerrainDrawError> {
        let bytes = pack_frame_uniforms(camera, lighting)?;
        queue.write_buffer(&self.frame_buffer, 0, &bytes);
        Ok(())
    }

    /// Draws all uploaded terrain meshes into `pass` using the most recently uploaded frame
    /// uniforms (`TerrainRenderer::update_uniforms`).
    pub fn draw_prepared<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        if self.meshes.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.frame_group, &[]);
        for mesh in &self.meshes {
            pass.set_bind_group(1, &mesh.layer_group, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..1);
        }
    }

    /// Updates frame uniforms and draws all uploaded terrain meshes into `pass`.
    pub fn draw<'pass>(
        &'pass self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'pass>,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<(), TerrainDrawError> {
        self.update_uniforms(queue, camera, lighting)?;
        self.draw_prepared(pass);
        Ok(())
    }

    /// Renders terrain offscreen into a `width x height` target with reverse-Z depth and reads back
    /// RGBA8 pixels (rows top first), matching `crate::render::SceneRenderer::capture`.
    pub fn capture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<Vec<u8>, TerrainDrawError> {
        let (width, height) = size;
        if width == 0 || height == 0 {
            return Err(TerrainDrawError::InvalidCaptureSize(width, height));
        }
        let bgra = capture_order(self.format)
            .ok_or(TerrainDrawError::UnsupportedTargetFormat(self.format))?;

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain capture color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain capture depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());

        let row = u64::from(width) * 4;
        let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let padded = row.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain capture readback"),
            size: padded * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        self.update_uniforms(queue, camera, lighting)?;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain capture"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("terrain capture pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            self.draw_prepared(&mut pass);
        }

        let bytes_per_row = u32::try_from(padded).map_err(|e| TerrainDrawError::Gpu(e.to_string()))?;
        encoder.copy_texture_to_buffer(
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
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(r);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| TerrainDrawError::Gpu(e.to_string()))?;
        let outcome = mapped
            .lock()
            .map_err(|_| TerrainDrawError::Gpu("capture callback lock poisoned".into()))?
            .take();
        match outcome {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(TerrainDrawError::Gpu(e.to_string())),
            None => return Err(TerrainDrawError::Gpu("capture buffer was not mapped".into())),
        }
        let data = slice
            .get_mapped_range()
            .map_err(|e| TerrainDrawError::Gpu(e.to_string()))?;
        let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
        for y in 0..u64::from(height) {
            let start = (y * padded) as usize;
            for px in data[start..start + row as usize].chunks_exact(4) {
                if bgra {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                } else {
                    out.extend_from_slice(px);
                }
            }
        }
        drop(data);
        readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
