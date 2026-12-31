//! Owner: lane V2-TERRAIN-RENDER (Track V: Sanctuary Visuals Polish; extended by Wave C Lane WC-3).
//! Self-contained `wgpu 30.0.1` terrain mesh and multi-layer blend renderer designed to compose
//! cleanly inside `render.rs` / `play.rs`'s scene render pass (`SceneRenderer::encode_with`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Written from the `wgpu 30.0.1` API, matching
//! `crate::render`'s reverse-Z infinite-perspective depth buffer (`Depth32Float`,
//! `CompareFunction::Greater`, clear 0.0), front-face winding (`FRONT_FACE = FrontFace::Ccw`),
//! target formats (`capture_order`), and hemisphere-sky + sun lighting conventions, plus
//! deduplicated native BC1/BC3 texture uploads (`BTreeMap` + `Arc<wgpu::TextureView>` with CPU
//! RGBA8 fallback) and per-chunk hierarchical reverse-Z frustum culling. Decision:
//! `docs/decisions/2026-12/2026-12-07-14-visual-terrain-decode-and-draw.md`.
//!
//! **Visual status:** multi-layer blending (`w0*t0 + w1*t1 + w2*t2 + w3*t3`, normalized), per-layer
//! UV scale/pan/rotation, neutral snow/rock fallback textures, hemisphere sky + directional sun
//! shading, and linear distance fog are host approximations and remain **UNVERIFIED** against the
//! running game.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use ow_assets::terrain::{MAX_BLEND_LAYERS, TerrainLayerInfo, TerrainMesh, TerrainVertex};
use ow_assets::texture::{CompressedFormat, CompressedTextureAsset, GpuTexture, TextureAsset};
use ow_core::num::{cos_f64, exp_f64, ln_f64, pow_f64, sin_f64, sqrt_f64};
use wgpu::util::DeviceExt;

use crate::draw::Sm3MaterialData;
use crate::frame::Mat4;
use crate::lighting::DynamicLight;
use crate::render::{
    CLEAR, DEFAULT_RIM_COLOR_BLEND, DEPTH_FORMAT, FRONT_FACE, FogLayerParams, FogParams, Frustum,
    LIGHTS_BUFFER_BYTES, Lighting, SCENE_HDR_FORMAT, capture_order, pack_dynamic_lights,
    pack_dynamic_lights_capped, sanitize_rim_color, supports_scene_target,
};
use crate::sm3_runtime::{
    Sm3FallbackViews, Sm3FrameUniforms, Sm3ShaderLibrary, Sm3TerrainBindStats,
    Sm3TerrainLayerInput, Sm3TerrainRuntime, sm3_shaders_enabled_from_env,
};

/// Bytes per packed GPU terrain vertex:
/// `position: vec3<f32>` (12) + `normal: vec3<f32>` (12) + `uv: vec2<f32>` (8)
/// + `layer_weights: vec4<f32>` (16) + `layer_indices: vec4<u32>` (16)
/// + `tangent: vec4<f32>` (16, UV-aligned `TangentX.xyz` + binormal sign `.w`) = 80 bytes.
pub const TERRAIN_VERTEX_BYTES: usize = 80;

/// Bytes of the per-frame terrain uniform buffer (`view_proj` + 13 `vec4<f32>` rows = 272 bytes).
pub const TERRAIN_FRAME_UNIFORM_BYTES: usize = 272;

/// Bytes of the per-mesh layer UV parameter uniform buffer (8 `vec4<f32>` rows = 128 bytes).
pub const TERRAIN_LAYER_PARAMS_BYTES: usize = 128;

/// Bytes of the directional sun shadow uniform buffer: `shadow_view_proj: mat4x4<f32>` (64)
/// + `shadow_params: vec4<f32>` (16) = 80 bytes (16-byte aligned).
pub const TERRAIN_SHADOW_UNIFORM_BYTES: usize = 80;

/// Exact BL2 BasePass linear HDR clamp (`SkyLight + baked static fill`; matches `#1491` & `render/shaders.rs`).
pub const TERRAIN_BASEPASS_HDR_CEILING: f32 = 4.0;

/// Finite linear HDR safety ceiling for additive direct sun, dynamic lights, and HeightFog
/// (`>= TonemapperRange = 14.0`; matches `#1491` & `render/shaders.rs`; **UNVERIFIED** safety ceiling).
pub const TERRAIN_HDR_SAFETY_CEILING: f32 = 16.0;

/// Exact BL2 classic `HeightFogComponent` inscattering scale `1.0 / ln(2.0)` (`render/shaders.rs`).
pub const TERRAIN_FOG_INV_LN2: f32 = 1.442_695_04;

/// Lower world-Z bound (uu) of classic BL2 horizontal `HeightFogComponent` slabs (`render/shaders.rs`).
pub const TERRAIN_FOG_SLAB_BOTTOM_Z: f32 = -262_144.0;

const _: () = assert!(TERRAIN_FRAME_UNIFORM_BYTES.is_multiple_of(16));
const _: () = assert!(TERRAIN_FRAME_UNIFORM_BYTES == 272);
const _: () = assert!(TERRAIN_LAYER_PARAMS_BYTES.is_multiple_of(16));
const _: () = assert!(TERRAIN_SHADOW_UNIFORM_BYTES.is_multiple_of(16));

/// World-space XY span threshold (uu) above which multi-triangle terrain meshes split into spatial
/// frustum-cullable index chunks (**UNVERIFIED** host performance heuristic).
pub const TERRAIN_CHUNK_SPAN_THRESHOLD_UU: f32 = 2048.0;

/// Spatial XY grid cell size (uu) used when chunking large terrain meshes (**UNVERIFIED**).
pub const TERRAIN_CHUNK_CELL_SIZE_UU: f32 = 2048.0;

/// Minimum triangle count before a large-span terrain mesh is split into spatial chunks.
pub const TERRAIN_CHUNK_MIN_TRIANGLES: usize = 64;

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Flat tangent-space normal texel `(0, 0, 1)` encoded as RGBA8 linear bytes for terrain layers
/// without a cooked `*_Nrm` texture.
pub const FLAT_TERRAIN_NORMAL: [u8; 4] = [128, 128, 255, 255];

/// Neutral snow/rock sRGB fallback colours used when a terrain layer has no diffuse texture or its
/// texture fails to decode (UNVERIFIED host stand-in).
pub const FALLBACK_LAYER_COLORS: [[u8; 4]; MAX_BLEND_LAYERS] = [
    [214, 218, 224, 255], // Layer 0: pale snow neutral
    [136, 132, 126, 255], // Layer 1: cool grey rock
    [112, 104, 96, 255],  // Layer 2: weathered slate/dirt
    [88, 92, 98, 255],    // Layer 3: dark cliff stone
];

/// Pass-0 depth-only directional sun shadow-caster shader for terrain meshes matching
/// `crate::render`'s `shadow_globals_layout` (`@group(0) @binding(0)` 64-byte `mat4x4<f32>`).
const TERRAIN_SHADOW_SHADER: &str = r#"
struct TerrainShadowGlobals {
    light_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_globals: TerrainShadowGlobals;

@vertex
fn vs_shadow_terrain(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return shadow_globals.light_view_proj * vec4<f32>(position, 1.0);
}
"#;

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
    // Reserved legacy slot (uniform layout parity; compiled BL2 D3D9 BasePass has zero RimShader_Color)
    rim_color: vec4<f32>,
    // xyz = secondary stacked height-fog linear RGB colour, w = secondary fog_max_opacity (0.0 disables)
    fog2_color_max: vec4<f32>,
    // x = fog2_start (uu), y = fog2_density (1/uu), z = fog2_height (world Z uu), w = fog2_height_falloff (1/uu)
    fog2_params: vec4<f32>,
    // x = fog2_is_slab (0/1), y = fog2_extinction_distance (uu), z = twilight_weight (0..1),
    // w = sun_occluded (1.0 = indoor/sun-occluded terrain sky guard, 0.0 = outdoor)
    fog2_extra: vec4<f32>,
    // xyz = unit camera forward for exact BL2 z_view classic slab & linear fog (zero falls back to Euclidean dist),
    // w = raw_ue3_units (1.0 = raw UE3 ExponentialHeightFogComponent density*0.001 / height_falloff*0.001 / exp2)
    cam_fwd_raw_ue3: vec4<f32>,
    // x = skip_inline_fog (>0.5 disables inline height fog for Pass 2 HDR + Pass 4 fullscreen HeightFog),
    // yzw = reserved (0.0)
    fog_ctrl: vec4<f32>,
};

struct GpuLight {
    // xyz = world position (uu), w = 1.0 / radius
    pos_inv_radius: vec4<f32>,
    // xyz = linear colour * brightness, w = kind (0.0 = point, 1.0 = spot)
    color_kind: vec4<f32>,
    // xyz = unit shine direction (spot), w = cos(outer_cone)
    dir_cos_outer: vec4<f32>,
    // x = cos(inner_cone), y = falloff_exponent, z = is_static_baked (1.0 = baked static, 0.0 = dynamic), w = unused
    cone_params: vec4<f32>,
};

struct LightBuffer {
    // x = active dynamic light count (0..=128)
    count: vec4<u32>,
    lights: array<GpuLight, 128>,
};

struct ShadowUniforms {
    shadow_view_proj: mat4x4<f32>,
    // x = shadow_strength (0..1), y = depth bias, z = 1.0 / shadow_map_size, w = shadow_active (0/1)
    shadow_params: vec4<f32>,
};

struct LayerParams {
    // xy = uv scale, zw = uv pan
    uv_scale_pan: array<vec4<f32>, 4>,
    // x = cos(rot), y = sin(rot), z = normal_map_strength (0.0 disables cooked *_Nrm),
    // w = per-layer has_lightmap (1.0 = layer samples baked FLightMap2D, 0.0 = unlightmapped)
    uv_rot: array<vec4<f32>, 4>,
};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(1) var<uniform> dynamic_lights: LightBuffer;
@group(0) @binding(2) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(3) var dir_shadow_sampler: sampler_comparison;
@group(0) @binding(4) var<uniform> shadow_u: ShadowUniforms;
@group(1) @binding(0) var layer_tex_0: texture_2d<f32>;
@group(1) @binding(1) var layer_tex_1: texture_2d<f32>;
@group(1) @binding(2) var layer_tex_2: texture_2d<f32>;
@group(1) @binding(3) var layer_tex_3: texture_2d<f32>;
@group(1) @binding(4) var layer_sampler: sampler;
@group(1) @binding(5) var<uniform> layer_params: LayerParams;
@group(1) @binding(6) var layer_nrm_0: texture_2d<f32>;
@group(1) @binding(7) var layer_nrm_1: texture_2d<f32>;
@group(1) @binding(8) var layer_nrm_2: texture_2d<f32>;
@group(1) @binding(9) var layer_nrm_3: texture_2d<f32>;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) weights: vec4<f32>,
    @location(4) layer_indices: vec4<u32>,
};

struct VertexOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) weights: vec4<f32>,
    @location(4) @interpolate(flat) layer_indices: vec4<u32>,
};

@vertex
fn vs_depth_prepass(@location(0) position: vec3<f32>) -> @invariant @builtin(position) vec4<f32> {
    return frame.view_proj * vec4<f32>(position, 1.0);
}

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

// Exact BL2 HeightFogComponent (disjoint horizontal slabs with camera-forward z_view, sharp ceiling at Height,
// ExtinctionDistance forcing T = 0.0, and 1/ln(2) inscattering) + ExponentialHeightFogComponent (raw_ue3_units exp2
// + calibrated exp) + sun-directional Mie/horizon phase scattering matching `render/shaders.rs` (`#1503`;
// `basepass_fog_sky_spec.md` §4.1-4.2; zero-cost bypass via `skip_inline_fog` or `FogParams::disabled()`; UNVERIFIED).
const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;
const TERRAIN_HDR_SAFETY_CEILING: f32 = 16.0;

fn safe_terrain_normalize3(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    let ok = len > 1e-6 && len <= 3.0e38;
    return select(fallback, v / max(len, 1e-6), ok);
}

fn sanitize_terrain_hdr_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, min(c.r, TERRAIN_HDR_SAFETY_CEILING), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, TERRAIN_HDR_SAFETY_CEILING), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, TERRAIN_HDR_SAFETY_CEILING), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
}

fn apply_terrain_fog_sun_inscatter(
    inscatter: vec3<f32>,
    t_total: f32,
    view_dir: vec3<f32>,
    sun_dir_raw: vec3<f32>,
    sun_strength_raw: f32,
) -> vec3<f32> {
    let base_insc = sanitize_terrain_hdr_rgb(inscatter);
    let sun_len = length(sun_dir_raw);
    if (!(sun_strength_raw > 0.0 && sun_strength_raw <= 3.0e38)
        || !(sun_len > 0.001 && sun_len <= 3.0e38))
    {
        return base_insc;
    }
    let sun_dir = sun_dir_raw / max(sun_len, 1e-6);
    let unit_view = safe_terrain_normalize3(view_dir, vec3<f32>(1.0, 0.0, 0.0));
    let cos_theta = clamp(dot(unit_view, sun_dir), -1.0, 1.0);
    let fwd = max(cos_theta, 0.0);
    if (fwd <= 1e-6) {
        return base_insc;
    }
    // Host-tuned forward Mie/horizon phase curve matching `render/shaders.rs` (`#1503`, UNVERIFIED).
    let broad = pow(max(fwd, 1e-6), 2.5);
    let tight = pow(max(fwd, 1e-6), 10.0);
    let phase = clamp(broad * 0.65 + tight * 0.85, 0.0, 1.5);
    let horizon_bias = 0.55 + 0.45 * (1.0 - clamp(abs(unit_view.z), 0.0, 1.0));
    let fog_opacity = clamp(1.0 - clamp(t_total, 0.0, 1.0), 0.0, 1.0);
    let strength = clamp(sun_strength_raw, 0.0, 2.0);
    let base_luma = dot(base_insc, vec3<f32>(0.2126, 0.7152, 0.0722));
    let warm_tint = vec3<f32>(1.18, 0.96, 0.72);
    let scatter_amp = max(base_luma, fog_opacity * 0.12) * strength * phase * horizon_bias;
    return sanitize_terrain_hdr_rgb(base_insc + warm_tint * scatter_amp);
}

fn eval_classic_slab_transmittance(
    eye_z: f32,
    dz: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start_dist: f32,
    density: f32,
    ext_dist: f32,
) -> f32 {
    if (density <= 0.0 || h_max <= h_min) {
        return 1.0;
    }
    let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
    let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
    let t_min = clamp((h_min - eye_z) * inv_dz, 0.0, 1.0);
    let t_max = clamp((h_max - eye_z) * inv_dz, 0.0, 1.0);
    let path = abs(t_max - t_min) * max(z_view - start_dist, 0.0);
    if (path <= 0.0) {
        return 1.0;
    }
    if (ext_dist > 0.0 && path >= ext_dist) {
        return 0.0;
    }
    let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
    return clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
}

fn eval_exp_fog_transmittance(
    eye_z: f32,
    dz: f32,
    euclid_dist: f32,
    start_dist: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    max_opacity: f32,
    raw_ue3_units: bool,
) -> f32 {
    if (density <= 0.0 || max_opacity <= 0.0 || euclid_dist <= start_dist) {
        return 1.0;
    }
    if (raw_ue3_units) {
        let d0 = density * 0.001;
        let hf = max(height_falloff, 0.0) * 0.001;
        let d_cam = d0 * exp2(-clamp(hf * (eye_z - height), -20.0, 20.0));
        let vz_safe = select(dz, 0.01, abs(dz) < 0.01);
        let x = clamp(vz_safe * hf, -20.0, 20.0);
        let x_safe = select(x, 1.0, abs(x) < 1e-4);
        let i_line = select((1.0 - exp2(-x_safe)) / x_safe, 0.69314718, abs(x) < 1e-4);
        let tau = max(euclid_dist - start_dist, 0.0) * d_cam * i_line;
        return max(clamp(exp2(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
    }
    let d_eff = max(euclid_dist - start_dist, 0.0);
    let hf = max(height_falloff, 0.0);
    let d_cam = density * exp(-clamp(hf * (eye_z - height), -20.0, 20.0));
    let x = clamp(dz * hf, -20.0, 20.0);
    let safe_x = select(x, 1.0, abs(x) < 1e-4);
    let i_line = select((1.0 - exp(-safe_x)) / safe_x, 1.0, abs(x) < 1e-4);
    let tau = d_eff * d_cam * i_line;
    return max(clamp(exp(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
}

struct CombinedFog {
    transmittance: f32,
    inscatter: vec3<f32>,
};

fn eval_combined_height_fog(
    eye_z: f32,
    frag_z: f32,
    z_view: f32,
    euclid_dist: f32,
    ray_dir: vec3<f32>,
) -> CombinedFog {
    let fog_start = frame.sun_dir_fog_start.w;
    let fog_end = frame.sun_color_fog_end.w;
    let fog_max = clamp(frame.sky_upper_fog_max.w, 0.0, 1.0);
    let fog_height = frame.sky_lower.w;
    let fog_density = frame.fog_color.w;
    let fog_falloff = frame.fog_height_params.x;
    let sun_inscatter = frame.fog_height_params.y;
    let fog_is_slab = frame.fog_height_params.z > 0.5;
    let fog_extinction = frame.fog_height_params.w;
    let sun_dir_raw = frame.sun_dir_fog_start.xyz;

    let fog2_max = clamp(frame.fog2_color_max.w, 0.0, 1.0);
    let fog2_active = fog2_max > 0.0 && frame.fog2_params.y > 0.0;
    if (fog_max <= 0.0 && !fog2_active) {
        return CombinedFog(1.0, vec3<f32>(0.0));
    }

    let dz = frag_z - eye_z;
    if (fog_density <= 0.0 && !fog2_active) {
        if (fog_end <= fog_start || z_view <= fog_start) {
            return CombinedFog(1.0, vec3<f32>(0.0));
        }
        let f = clamp((z_view - fog_start) / (fog_end - fog_start), 0.0, 1.0) * fog_max;
        let t_lin = 1.0 - f;
        let lin_insc = apply_terrain_fog_sun_inscatter(
            frame.fog_color.rgb * f,
            t_lin,
            ray_dir,
            sun_dir_raw,
            sun_inscatter,
        );
        return CombinedFog(t_lin, lin_insc);
    }

    let fog2_is_slab = fog2_active && frame.fog2_extra.x > 0.5;
    if (fog_is_slab && fog2_is_slab) {
        let swap_order = frame.fog2_params.z > fog_height;
        let h_top = select(fog_height, frame.fog2_params.z, swap_order);
        let h_bot = select(frame.fog2_params.z, fog_height, swap_order);
        let top_start = select(fog_start, frame.fog2_params.x, swap_order);
        let top_dens = select(fog_density, frame.fog2_params.y, swap_order);
        let top_ext = select(fog_extinction, frame.fog2_extra.y, swap_order);
        let top_col = select(frame.fog_color.rgb, frame.fog2_color_max.rgb, swap_order);
        let bot_start = select(frame.fog2_params.x, fog_start, swap_order);
        let bot_dens = select(frame.fog2_params.y, fog_density, swap_order);
        let bot_ext = select(frame.fog2_extra.y, fog_extinction, swap_order);
        let bot_col = select(frame.fog2_color_max.rgb, frame.fog_color.rgb, swap_order);

        let t_top = eval_classic_slab_transmittance(eye_z, dz, z_view, h_bot, h_top, top_start, top_dens, top_ext);
        let t_bot = eval_classic_slab_transmittance(eye_z, dz, z_view, SLAB_BOTTOM_Z, h_bot, bot_start, bot_dens, bot_ext);
        let t_total = t_top * t_bot;
        var insc = vec3<f32>(0.0);
        if (eye_z >= h_bot) {
            insc = INV_LN2 * ((1.0 - t_top) * top_col + t_top * (1.0 - t_bot) * bot_col);
        } else {
            insc = INV_LN2 * ((1.0 - t_bot) * bot_col + t_bot * (1.0 - t_top) * top_col);
        }
        let out_insc = apply_terrain_fog_sun_inscatter(insc, t_total, ray_dir, sun_dir_raw, sun_inscatter);
        return CombinedFog(t_total, out_insc);
    }

    let raw_ue3_exp = frame.cam_fwd_raw_ue3.w > 0.5;
    var t_total = 1.0;
    var insc = vec3<f32>(0.0);
    if (fog_max > 0.0 && fog_density > 0.0) {
        if (fog_is_slab) {
            let t0 = eval_classic_slab_transmittance(
                eye_z, dz, z_view, SLAB_BOTTOM_Z, fog_height, fog_start, fog_density, fog_extinction,
            );
            t_total = t0;
            insc = INV_LN2 * (1.0 - t0) * frame.fog_color.rgb;
        } else {
            let t0 = eval_exp_fog_transmittance(
                eye_z, dz, euclid_dist, fog_start, fog_density, fog_height, fog_falloff, fog_max, raw_ue3_exp,
            );
            t_total = t0;
            insc = (1.0 - t0) * frame.fog_color.rgb;
        }
    }
    if (fog2_active) {
        var t1 = 1.0;
        var insc1 = vec3<f32>(0.0);
        if (fog2_is_slab) {
            t1 = eval_classic_slab_transmittance(
                eye_z,
                dz,
                z_view,
                SLAB_BOTTOM_Z,
                frame.fog2_params.z,
                frame.fog2_params.x,
                frame.fog2_params.y,
                frame.fog2_extra.y,
            );
            insc1 = INV_LN2 * (1.0 - t1) * frame.fog2_color_max.rgb;
        } else {
            t1 = eval_exp_fog_transmittance(
                eye_z,
                dz,
                euclid_dist,
                frame.fog2_params.x,
                frame.fog2_params.y,
                frame.fog2_params.z,
                frame.fog2_params.w,
                fog2_max,
                raw_ue3_exp,
            );
            insc1 = (1.0 - t1) * frame.fog2_color_max.rgb;
        }
        insc = insc + t_total * insc1;
        t_total = t_total * t1;
    }
    let out_insc = apply_terrain_fog_sun_inscatter(insc, t_total, ray_dir, sun_dir_raw, sun_inscatter);
    return CombinedFog(t_total, out_insc);
}

// Clean-room guarded screen-space cotangent perturbation matching render.rs (UNVERIFIED).
fn perturb_terrain_normal(
    unit_n: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
    tangent_xy: vec2<f32>,
    tangent_z: f32,
) -> vec3<f32> {
    let dp2_perp = cross(dp2, unit_n);
    let dp1_perp = cross(unit_n, dp1);
    let tangent = dp2_perp * duv1.x + dp1_perp * duv2.x;
    let bitangent = dp2_perp * duv1.y + dp1_perp * duv2.y;
    let max_sq = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if (max_sq <= 1e-8) {
        return unit_n;
    }
    let inv_max = inverseSqrt(max(max_sq, 1e-8));
    let t = tangent * inv_max;
    let b = bitangent * inv_max;
    let perturbed = t * tangent_xy.x + b * tangent_xy.y + unit_n * max(tangent_z, 0.001);
    let p_len = length(perturbed);
    if (p_len <= 1e-6) {
        return unit_n;
    }
    return perturbed / p_len;
}

// 3x3 PCF directional sun shadow map lookup matching render.rs (UNVERIFIED).
fn sample_terrain_directional_shadow(world_pos: vec3<f32>, geom_n: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    if (shadow_u.shadow_params.w < 0.5 || shadow_u.shadow_params.x <= 0.0) {
        return 1.0;
    }
    let n_dot_l = clamp(dot(geom_n, sun_dir), 0.0, 1.0);
    let normal_offset = geom_n * (3.5 + 9.0 * (1.0 - n_dot_l));
    let sc = shadow_u.shadow_view_proj * vec4<f32>(world_pos + normal_offset, 1.0);
    let uv = vec2<f32>(sc.x * 0.5 + 0.5, 0.5 - sc.y * 0.5);
    if (uv.x <= 0.002 || uv.x >= 0.998 || uv.y <= 0.002 || uv.y >= 0.998 || sc.z <= 0.0005 || sc.z >= 0.9995) {
        return 1.0;
    }
    let depth_bias = shadow_u.shadow_params.y * (1.0 + 2.0 * (1.0 - n_dot_l));
    let cmp_z = clamp(sc.z - depth_bias, 0.0, 1.0);
    let texel = shadow_u.shadow_params.z;
    var sum = 0.0;
    for (var oy = -1; oy <= 1; oy = oy + 1) {
        for (var ox = -1; ox <= 1; ox = ox + 1) {
            let offset = vec2<f32>(f32(ox), f32(oy)) * texel;
            sum = sum + textureSampleCompareLevel(dir_shadow_map, dir_shadow_sampler, uv + offset, cmp_z);
        }
    }
    let pcf = sum * (1.0 / 9.0);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let edge_fade = smoothstep(0.002, 0.06, edge_d);
    return mix(1.0, pcf, edge_fade);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Sample all four diffuse and normal layer textures in uniform control flow for valid derivatives.
    let uv0 = layer_uv(in.uv, 0u);
    let uv1 = layer_uv(in.uv, 1u);
    let uv2 = layer_uv(in.uv, 2u);
    let uv3 = layer_uv(in.uv, 3u);

    let s0 = textureSample(layer_tex_0, layer_sampler, uv0).rgb;
    let s1 = textureSample(layer_tex_1, layer_sampler, uv1).rgb;
    let s2 = textureSample(layer_tex_2, layer_sampler, uv2).rgb;
    let s3 = textureSample(layer_tex_3, layer_sampler, uv3).rgb;
    var samples = array<vec3<f32>, 4>(s0, s1, s2, s3);

    let n0 = textureSample(layer_nrm_0, layer_sampler, uv0).xyz;
    let n1 = textureSample(layer_nrm_1, layer_sampler, uv1).xyz;
    let n2 = textureSample(layer_nrm_2, layer_sampler, uv2).xyz;
    let n3 = textureSample(layer_nrm_3, layer_sampler, uv3).xyz;
    var nrm_samples = array<vec3<f32>, 4>(n0, n1, n2, n3);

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
    let geom_n = unit_n;
    let view_raw = frame.camera_pos_exposure.xyz - in.world_pos;
    let view_len = length(view_raw);
    var view_dir = vec3<f32>(0.0, 0.0, 1.0);
    if (view_len > 1e-6) {
        view_dir = view_raw / view_len;
    }
    // Screen-space derivatives in uniform control flow for cooked *_Nrm tangent-space perturbation
    // and subtle micro-bump fallback on layers without cooked normal maps (UNVERIFIED).
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    let luma = dot(albedo, vec3<f32>(0.299, 0.587, 0.114));
    let dl1 = dpdx(luma);
    let dl2 = dpdy(luma);

    // Blend per-layer tangent-space normal maps rotated back into the base terrain UV tangent frame.
    var blend_nrm_xy = vec2<f32>(0.0, 0.0);
    var blend_nrm_z = 0.0;
    var nrm_coverage = 0.0;
    var slot_indices = array<u32, 4>(i0, i1, i2, i3);
    var slot_weights = array<f32, 4>(w.x, w.y, w.z, w.w);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let wt = slot_weights[k];
        if (wt > 0.0) {
            let slot = slot_indices[k];
            let rot = layer_params.uv_rot[slot];
            let strength = rot.z;
            if (strength > 0.0) {
                let ns = nrm_samples[slot];
                let raw_xy = (ns.xy * 2.0 - 1.0) * strength;
                let rot_xy = vec2<f32>(
                    raw_xy.x * rot.x + raw_xy.y * rot.y,
                    -raw_xy.x * rot.y + raw_xy.y * rot.x,
                );
                let raw_z = max(ns.z * 2.0 - 1.0, 0.001);
                blend_nrm_xy = blend_nrm_xy + rot_xy * wt;
                blend_nrm_z = blend_nrm_z + raw_z * wt;
                nrm_coverage = nrm_coverage + wt;
            } else {
                blend_nrm_z = blend_nrm_z + wt;
            }
        }
    }
    if (nrm_coverage > 1e-3) {
        unit_n = perturb_terrain_normal(unit_n, dp1, dp2, duv1, duv2, blend_nrm_xy, blend_nrm_z);
    }

    // Subtle fallback luma micro-relief only on un-normal-mapped layer weight (gain 0.85, fades
    // smoothly 250..900 uu; completely bypassed when cooked *_Nrm maps cover the pixel; UNVERIFIED).
    let unmapped_weight = clamp(1.0 - nrm_coverage, 0.0, 1.0);
    let bump_fade = (1.0 - smoothstep(250.0, 900.0, view_len)) * unmapped_weight;
    if (bump_fade > 1e-3) {
        let r1 = cross(dp2, unit_n);
        let r2 = cross(unit_n, dp1);
        let det = dot(dp1, r1);
        if (abs(det) > 1e-5) {
            let surf_grad = (r1 * dl1 + r2 * dl2) / det;
            let grad_len = length(surf_grad);
            if (grad_len > 1e-6 && grad_len < 1e12) {
                let clamped_grad = surf_grad * (min(grad_len, 0.025) / grad_len);
                let bumped_n = unit_n - clamped_grad * (0.85 * bump_fade);
                let bumped_len = length(bumped_n);
                if (bumped_len > 1e-6 && bumped_len < 1e12) {
                    unit_n = bumped_n / bumped_len;
                }
            }
        }
    }

    // Exact compiled D3D9 quadratic SkyLight hemisphere (0.25 each at horizon N.z = 0).
    let n_up = 0.5 * unit_n.z + 0.5;
    let n_down = 0.5 - 0.5 * unit_n.z;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    let sky_hemi_lm = w_up * frame.sky_upper_fog_max.rgb + w_down * frame.sky_lower.rgb;
    let sun_occluded = frame.fog2_extra.w > 0.5;
    var sky_term = max(sky_hemi_lm, vec3<f32>(0.0));
    if (sun_occluded) {
        // Guard fallback indoor/sun-occluded terrain against outdoor cobalt-blue SkyLight bleed
        // (`UNVERIFIED`, matching Wave 9B's `render/shaders.rs` and `bsp_draw.rs`).
        let sky_hemi_pos = max(sky_hemi_lm, vec3<f32>(0.0));
        let sky_luma = dot(sky_hemi_pos, vec3<f32>(0.299, 0.587, 0.114));
        let sky_neutral = mix(sky_hemi_pos, vec3<f32>(sky_luma), 0.65);
        sky_term = sky_neutral * 0.45;
    }

    // Per-layer baked lightmap coverage (matching `fs_dynamic_lights`): suppresses redundant
    // fallback directional sun shadows and baked static point lights on already-lightmapped
    // terrain patches so they never double-darken (`UNVERIFIED`; live SM3 terrain uses
    // `Sm3TerrainRuntime` distance-faded `LightAttenuationTexture` + `ShadowMap2D`).
    let lm_coverage = clamp(
        layer_params.uv_rot[i0].w * w.x
            + layer_params.uv_rot[i1].w * w.y
            + layer_params.uv_rot[i2].w * w.z
            + layer_params.uv_rot[i3].w * w.w,
        0.0,
        1.0,
    );
    let has_lm = lm_coverage >= 0.999;
    let static_weight = 1.0 - lm_coverage;

    let sun_len = length(frame.sun_dir_fog_start.xyz);
    var sun_term = vec3<f32>(0.0);
    if (!sun_occluded && sun_len > 1e-6) {
        let sun_dir = frame.sun_dir_fog_start.xyz / sun_len;
        let sun_ndotl = max(dot(unit_n, sun_dir), 0.0);
        let eff_shadow_strength = clamp(shadow_u.shadow_params.x, 0.0, 1.0) * static_weight;
        var sun_vis = 1.0;
        if (eff_shadow_strength > 1e-4 && shadow_u.shadow_params.w > 0.5) {
            let rt_shadow = sample_terrain_directional_shadow(in.world_pos, geom_n, sun_dir);
            // Linear directional shadow attenuation matching UE3 `LightAttenuationTexture` semantics
            // (avoids squaring PCF penumbras to `rt_shadow * rt_shadow`).
            sun_vis = mix(1.0, rt_shadow, eff_shadow_strength);
        }
        sun_term = max(frame.sun_color_fog_end.rgb, vec3<f32>(0.0)) * (sun_ndotl * sun_vis);
    }

    // Dynamic point and spot lights: exact compiled D3D9 quadratic radial falloff
    // `pow(1 - clamp(d^2 / r^2, 0, 1), falloff)` and squared linear spot cone matching
    // `render/shaders.rs` (zero invented matte snow/rock Fresnel specular; UNVERIFIED).
    var dynamic_sum = vec3<f32>(0.0, 0.0, 0.0);
    var static_sum = vec3<f32>(0.0, 0.0, 0.0);
    let light_count = min(dynamic_lights.count.x, 128u);
    if (light_count > 0u) {
        for (var i = 0u; i < light_count; i = i + 1u) {
            let dl = dynamic_lights.lights[i];
            let is_static_baked = dl.cone_params.z > 0.5;
            if (has_lm && is_static_baked) {
                continue;
            }
            let to_light = dl.pos_inv_radius.xyz - in.world_pos;
            let dist_sq = dot(to_light, to_light);
            let inv_r = dl.pos_inv_radius.w;
            if (inv_r > 0.0 && dist_sq > 1e-8) {
                let norm_d_sq = dist_sq * (inv_r * inv_r);
                if (norm_d_sq < 1.0) {
                    let n_dot_to_light = dot(unit_n, to_light);
                    if (n_dot_to_light > 0.0) {
                        let inv_dist = inverseSqrt(max(dist_sq, 1e-8));
                        let l_dir = to_light * inv_dist;
                        let ndotl = n_dot_to_light * inv_dist;
                        var spot_atten = 1.0;
                        if (dl.color_kind.w > 0.5) {
                            let spot_dir_len = length(dl.dir_cos_outer.xyz);
                            if (spot_dir_len > 1e-6) {
                                let spot_dir = dl.dir_cos_outer.xyz / spot_dir_len;
                                let cos_theta = dot(l_dir, -spot_dir);
                                let cos_outer = clamp(dl.dir_cos_outer.w, -1.0, 0.9999);
                                if (cos_theta <= cos_outer) {
                                    spot_atten = 0.0;
                                } else {
                                    let cos_inner = clamp(max(dl.cone_params.x, cos_outer + 1e-4), cos_outer + 1e-4, 1.0);
                                    let s = clamp((cos_theta - cos_outer) / max(cos_inner - cos_outer, 1e-4), 0.0, 1.0);
                                    spot_atten = s * s;
                                }
                            } else {
                                spot_atten = 0.0;
                            }
                        }
                        if (spot_atten > 0.0) {
                            let base_atten = 1.0 - clamp(norm_d_sq, 0.0, 1.0);
                            let falloff = clamp(dl.cone_params.y, 0.25, 16.0);
                            var atten = 0.0;
                            if (base_atten > 0.0) {
                                atten = pow(max(base_atten, 1e-6), falloff) * spot_atten;
                            }
                            if (atten > 0.0) {
                                let contrib = max(dl.color_kind.rgb, vec3<f32>(0.0)) * (ndotl * atten);
                                if (is_static_baked) {
                                    static_sum = static_sum + contrib;
                                } else {
                                    dynamic_sum = dynamic_sum + contrib;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let exposure = max(frame.camera_pos_exposure.w, 0.0);
    let safe_albedo = max(albedo, vec3<f32>(0.0));
    let dyn_exposed = max(dynamic_sum, vec3<f32>(0.0)) * exposure;
    let static_exposed = max(static_sum, vec3<f32>(0.0)) * (exposure * 0.25 * static_weight);

    // Clamp ONLY BasePass (SkyLight + baked static fill) to [0.0, 4.0]; let additive
    // DominantDirectionalLight + DynamicLights + HeightFog accumulate above 4.0 up to a
    // finite HDR safety ceiling of 16.0 (>= TonemapperRange = 14.0; UNVERIFIED safety ceiling)
    // so sunlit snow and bright highlights reach Tonemapper_Customizable whitepoint cleanly.
    // Zero invented matte snow/rock Fresnel specular (`basepass_fog_sky_spec.md` §1.4-1.5 & §2.1).
    let base_pass_light = max(sky_term, vec3<f32>(0.0)) * exposure + static_exposed;
    let base_pass = clamp(safe_albedo * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));
    let additive_light = max(sun_term, vec3<f32>(0.0)) * exposure + dyn_exposed;
    var lit = clamp(base_pass + safe_albedo * additive_light, vec3<f32>(0.0), vec3<f32>(16.0));

    let skip_inline_fog = frame.fog_ctrl.x > 0.5;
    let fog_max = clamp(frame.sky_upper_fog_max.w, 0.0, 1.0);
    let fog2_max = clamp(frame.fog2_color_max.w, 0.0, 1.0);
    if (!skip_inline_fog && (fog_max > 0.0 || fog2_max > 0.0)) {
        let to_frag = in.world_pos - frame.camera_pos_exposure.xyz;
        let euclid_dist = length(to_frag);
        let cam_fwd_raw = frame.cam_fwd_raw_ue3.xyz;
        let cam_fwd_len = length(cam_fwd_raw);
        let has_cam_fwd = cam_fwd_len > 0.5 && cam_fwd_len <= 3.0e38;
        let cam_fwd = select(
            vec3<f32>(1.0, 0.0, 0.0),
            cam_fwd_raw / max(cam_fwd_len, 1e-6),
            has_cam_fwd,
        );
        let z_view = select(euclid_dist, max(dot(to_frag, cam_fwd), 0.0), has_cam_fwd);
        let ray_dir = safe_terrain_normalize3(to_frag, cam_fwd);
        let fog_res = eval_combined_height_fog(
            frame.camera_pos_exposure.z,
            in.world_pos.z,
            z_view,
            euclid_dist,
            ray_dir,
        );
        if (fog_res.transmittance < 0.99999) {
            let safe_t = clamp(fog_res.transmittance, 0.0, 1.0);
            let safe_insc = sanitize_terrain_hdr_rgb(fog_res.inscatter);
            lit = sanitize_terrain_hdr_rgb(lit * safe_t + safe_insc);
        }
    }
    return vec4<f32>(lit, 1.0);
}

// Bounded additive point & spot light pass composited over SM3-rendered terrain (capped at 32
// lights, exact UE3 quadratic radial falloff, squared spot cone, per-layer cooked *_Nrm tangent
// perturbation, skipping `is_static_baked` lights on lightmapped terrain, and zero invented matte
// snow/rock Fresnel specular matching `render/shaders.rs` and `bsp_draw.rs`; UNVERIFIED).
@fragment
fn fs_dynamic_lights(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let light_count = min(dynamic_lights.count.x, 32u);
    if (light_count == 0u) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let uv0 = layer_uv(in.uv, 0u);
    let uv1 = layer_uv(in.uv, 1u);
    let uv2 = layer_uv(in.uv, 2u);
    let uv3 = layer_uv(in.uv, 3u);
    let s0 = textureSample(layer_tex_0, layer_sampler, uv0).rgb;
    let s1 = textureSample(layer_tex_1, layer_sampler, uv1).rgb;
    let s2 = textureSample(layer_tex_2, layer_sampler, uv2).rgb;
    let s3 = textureSample(layer_tex_3, layer_sampler, uv3).rgb;
    var samples = array<vec3<f32>, 4>(s0, s1, s2, s3);

    let n0 = textureSample(layer_nrm_0, layer_sampler, uv0).xyz;
    let n1 = textureSample(layer_nrm_1, layer_sampler, uv1).xyz;
    let n2 = textureSample(layer_nrm_2, layer_sampler, uv2).xyz;
    let n3 = textureSample(layer_nrm_3, layer_sampler, uv3).xyz;
    var nrm_samples = array<vec3<f32>, 4>(n0, n1, n2, n3);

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
    var unit_n = select(vec3<f32>(0.0, 0.0, 1.0), n / max(n_len, 1e-6), n_len > 1e-6);

    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    var blend_nrm_xy = vec2<f32>(0.0, 0.0);
    var blend_nrm_z = 0.0;
    var nrm_coverage = 0.0;
    var slot_indices = array<u32, 4>(i0, i1, i2, i3);
    var slot_weights = array<f32, 4>(w.x, w.y, w.z, w.w);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let wt = slot_weights[k];
        if (wt > 0.0) {
            let slot = slot_indices[k];
            let rot = layer_params.uv_rot[slot];
            let strength = rot.z;
            if (strength > 0.0) {
                let ns = nrm_samples[slot];
                let raw_xy = (ns.xy * 2.0 - 1.0) * strength;
                let rot_xy = vec2<f32>(
                    raw_xy.x * rot.x + raw_xy.y * rot.y,
                    -raw_xy.x * rot.y + raw_xy.y * rot.x,
                );
                let raw_z = max(ns.z * 2.0 - 1.0, 0.001);
                blend_nrm_xy = blend_nrm_xy + rot_xy * wt;
                blend_nrm_z = blend_nrm_z + raw_z * wt;
                nrm_coverage = nrm_coverage + wt;
            } else {
                blend_nrm_z = blend_nrm_z + wt;
            }
        }
    }
    if (nrm_coverage > 1e-3) {
        unit_n = perturb_terrain_normal(unit_n, dp1, dp2, duv1, duv2, blend_nrm_xy, blend_nrm_z);
    }

    let lm_coverage = clamp(
        layer_params.uv_rot[i0].w * w.x
            + layer_params.uv_rot[i1].w * w.y
            + layer_params.uv_rot[i2].w * w.z
            + layer_params.uv_rot[i3].w * w.w,
        0.0,
        1.0,
    );
    let has_lm = lm_coverage >= 0.999;
    let static_weight = 1.0 - lm_coverage;
    var dynamic_sum = vec3<f32>(0.0);
    var static_sum = vec3<f32>(0.0);
    for (var i = 0u; i < light_count; i = i + 1u) {
        let dl = dynamic_lights.lights[i];
        let is_static_baked = dl.cone_params.z > 0.5;
        if (has_lm && is_static_baked) {
            continue;
        }
        let to_light = dl.pos_inv_radius.xyz - in.world_pos;
        let dist_sq = dot(to_light, to_light);
        let inv_r = dl.pos_inv_radius.w;
        if (inv_r > 0.0 && dist_sq > 1e-8) {
            let norm_d_sq = dist_sq * (inv_r * inv_r);
            if (norm_d_sq < 1.0) {
                let n_dot_to_light = dot(unit_n, to_light);
                if (n_dot_to_light > 0.0) {
                    let inv_dist = inverseSqrt(max(dist_sq, 1e-8));
                    let l_dir = to_light * inv_dist;
                    let ndotl = n_dot_to_light * inv_dist;
                    var spot_atten = 1.0;
                    if (dl.color_kind.w > 0.5) {
                        let spot_dir_len = length(dl.dir_cos_outer.xyz);
                        if (spot_dir_len > 1e-6) {
                            let spot_dir = dl.dir_cos_outer.xyz / spot_dir_len;
                            let cos_theta = dot(l_dir, -spot_dir);
                            let cos_outer = clamp(dl.dir_cos_outer.w, -1.0, 0.9999);
                            if (cos_theta <= cos_outer) {
                                spot_atten = 0.0;
                            } else {
                                let cos_inner = clamp(max(dl.cone_params.x, cos_outer + 1e-4), cos_outer + 1e-4, 1.0);
                                let s = clamp((cos_theta - cos_outer) / max(cos_inner - cos_outer, 1e-4), 0.0, 1.0);
                                spot_atten = s * s;
                            }
                        } else {
                            spot_atten = 0.0;
                        }
                    }
                    if (spot_atten > 0.0) {
                        let base_atten = 1.0 - clamp(norm_d_sq, 0.0, 1.0);
                        let falloff = clamp(dl.cone_params.y, 0.25, 16.0);
                        let atten = select(0.0, pow(max(base_atten, 1e-6), falloff) * spot_atten, base_atten > 0.0);
                        if (atten > 0.0) {
                            let contrib = max(dl.color_kind.rgb, vec3<f32>(0.0)) * (ndotl * atten);
                            if (is_static_baked) {
                                static_sum = static_sum + contrib;
                            } else {
                                dynamic_sum = dynamic_sum + contrib;
                            }
                        }
                    }
                }
            }
        }
    }
    let exposure = max(frame.camera_pos_exposure.w, 0.0);
    let diffuse_add = max(albedo, vec3<f32>(0.0))
        * (max(dynamic_sum, vec3<f32>(0.0)) * exposure
            + max(static_sum, vec3<f32>(0.0)) * (exposure * 0.25 * static_weight));
    // Additive dynamic-light pass over SM3 terrain BasePass: finite HDR safety ceiling 16.0
    // (>= TonemapperRange = 14.0; UNVERIFIED safety ceiling).
    return vec4<f32>(clamp(diffuse_add, vec3<f32>(0.0), vec3<f32>(16.0)), 0.0);
}
"#;

/// Returns the terrain base/depth/dynamic-light WGSL shader source for validation and testing.
pub fn terrain_wgsl_source() -> &'static str {
    TERRAIN_SHADER
}

/// Returns the terrain Pass-0 directional shadow-caster WGSL shader source for validation and testing.
pub fn terrain_shadow_wgsl_source() -> &'static str {
    TERRAIN_SHADOW_SHADER
}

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
    pub normal_maps_uploaded: usize,
    pub texture_bytes: u64,
    /// Number of layer diffuse/normal lookups satisfied by reusing an already-uploaded cached
    /// [`wgpu::TextureView`] (via path or content key deduplication).
    pub textures_deduplicated: usize,
    /// Number of native compressed BC1/BC3 (`PF_DXT1` / `PF_DXT5`) textures uploaded directly.
    pub bc_textures_uploaded: usize,
    /// Total frustum-cullable spatial chunks across all uploaded terrain meshes.
    pub chunks: usize,
}

/// Tight world-space axis-aligned bounding box (UE3 uu, Z-up) for a terrain mesh or spatial chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainAabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl TerrainAabb {
    /// Builds a tight AABB enclosing every finite position in `positions`. Returns `None` if empty
    /// or if any position contains a non-finite float.
    pub fn from_positions<I>(positions: I) -> Option<Self>
    where
        I: IntoIterator<Item = [f32; 3]>,
    {
        let mut iter = positions.into_iter();
        let first = iter.next()?;
        if !first.iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut min = first;
        let mut max = first;
        for p in iter {
            if !p.iter().all(|v| v.is_finite()) {
                return None;
            }
            for k in 0..3 {
                if p[k] < min[k] {
                    min[k] = p[k];
                }
                if p[k] > max[k] {
                    max[k] = p[k];
                }
            }
        }
        Some(Self { min, max })
    }

    /// Computes a tight world-space AABB enclosing every vertex of `mesh`.
    pub fn from_mesh(mesh: &TerrainMesh) -> Option<Self> {
        Self::from_positions(mesh.vertices.iter().map(|v| v.position))
    }

    /// Extent along each world axis (`max - min`).
    pub fn extent(&self) -> [f32; 3] {
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }

    /// Largest horizontal XY span (`max(dx, dy)`).
    pub fn max_xy_extent(&self) -> f32 {
        let e = self.extent();
        e[0].max(e[1])
    }

    /// Geometric midpoint `(min + max) * 0.5`.
    pub fn center(&self) -> [f32; 3] {
        [
            0.5 * (self.min[0] + self.max[0]),
            0.5 * (self.min[1] + self.max[1]),
            0.5 * (self.min[2] + self.max[2]),
        ]
    }

    /// `true` when all coordinates are finite and `min <= max` on every axis.
    pub fn is_valid(&self) -> bool {
        self.min.iter().all(|v| v.is_finite())
            && self.max.iter().all(|v| v.is_finite())
            && self.min[0] <= self.max[0]
            && self.min[1] <= self.max[1]
            && self.min[2] <= self.max[2]
    }

    /// Conservative frustum intersection test delegating to [`Frustum::intersects_aabb`].
    pub fn intersects_frustum(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.min, self.max)
    }

    /// Returns `true` when this terrain AABB intersects at least one dynamic light sphere
    /// `(center, radius)` (`UNVERIFIED` host culling optimization).
    pub fn intersects_any_sphere(&self, spheres: &[([f32; 3], f32)]) -> bool {
        spheres
            .iter()
            .any(|&(center, radius)| crate::render::aabb_intersects_sphere(self.min, self.max, center, radius))
    }
}

/// Extracts active `(world_center, radius)` light spheres from a packed `LIGHTS_BUFFER_BYTES`
/// buffer so `fs_dynamic_lights` can skip terrain chunks outside every active dynamic light.
fn extract_terrain_light_spheres(
    packed_bytes: &[u8],
    active_count: usize,
    out: &mut Vec<([f32; 3], f32)>,
) {
    out.clear();
    if active_count == 0 || packed_bytes.len() < 16 {
        return;
    }
    let count = active_count.min(crate::lighting::MAX_DYNAMIC_LIGHTS);
    for i in 0..count {
        let off = 16 + i * crate::render::GPU_LIGHT_BYTES;
        let Some(slice) = packed_bytes.get(off..off + 16) else {
            break;
        };
        let x = f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
        let y = f32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]);
        let z = f32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]);
        let inv_r = f32::from_le_bytes([slice[12], slice[13], slice[14], slice[15]]);
        if x.is_finite() && y.is_finite() && z.is_finite() && inv_r.is_finite() && inv_r > 1e-6 {
            let radius = 1.0 / inv_r;
            if radius.is_finite() && radius > 0.0 {
                out.push(([x, y, z], radius));
            }
        }
    }
}

/// Computes the bitmask (`bit k` for `k in 0..MAX_BLEND_LAYERS`) of terrain blend layers with
/// non-zero vertex weight (`> 1e-6`) across one chunk's triangle vertices. Falls back to `0x0F`
/// if all weights are zero so the shader's slot-0 fallback stays drawn cleanly.
#[inline]
fn vertex_active_layer_mask(v: &TerrainVertex) -> u8 {
    let mut mask = 0u8;
    for lane in 0..4 {
        let w = v.layer_weights[lane];
        if w.is_finite() && w > 1e-6 {
            let slot = (v.layer_indices[lane] as usize).min(MAX_BLEND_LAYERS - 1);
            mask |= 1u8 << slot;
        }
    }
    mask
}

/// Extracts the six `wgpu` clip-space frustum planes from a column-major `view_proj` matrix
/// (supporting reverse-Z infinite, reverse-Z finite, and standard `[0, 1]` clip depth).
pub fn extract_frustum(view_proj: &Mat4) -> Frustum {
    Frustum::from_view_proj(view_proj)
}

/// Per-frame frustum-culling counters reported by [`TerrainRenderer::last_cull_stats`] and
/// [`TerrainRenderer::draw_prepared_with_frustum`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerrainCullStats {
    pub total_meshes: usize,
    pub drawn_meshes: usize,
    pub culled_meshes: usize,
    pub total_chunks: usize,
    pub drawn_chunks: usize,
    pub culled_chunks: usize,
    pub drawn_triangles: u64,
    pub culled_triangles: u64,
}

/// Deterministic content-and-format key for deduplicating uploaded terrain GPU textures in a
/// [`BTreeMap`] cache (N7 compliant; zero `HashMap`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerrainTextureCacheKey {
    /// `true` for sRGB diffuse layers, `false` for linear normal/weightmap textures.
    pub srgb: bool,
    /// `None` for RGBA8, `Some(1)` for BC1 (`PF_DXT1`), `Some(3)` for BC3 (`PF_DXT5`).
    pub compressed_format: Option<u8>,
    pub width: u32,
    pub height: u32,
    pub mip_count: usize,
    pub total_bytes: u64,
    pub content_hash: u64,
}

/// One contiguous index-buffer sub-range and tight 3D world AABB for a spatial terrain chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainChunkRange {
    pub first_index: u32,
    pub index_count: u32,
    pub bounds: TerrainAabb,
    /// Bitmask (`bit k` for `k in 0..MAX_BLEND_LAYERS`) of terrain blend layers with any
    /// non-zero vertex weight (`> 1e-6`) in this chunk (allows SM3 terrain to skip zero-weight
    /// layers per chunk; `UNVERIFIED` host optimization).
    pub active_layer_mask: u8,
}

/// Chunk-reordered index bytes, whole-mesh AABB, and per-chunk draw ranges for one [`TerrainMesh`].
#[derive(Debug, Clone, PartialEq)]
pub struct PackedTerrainChunks {
    pub index_bytes: Vec<u8>,
    pub mesh_bounds: TerrainAabb,
    pub chunks: Vec<TerrainChunkRange>,
}

/// Partitions a terrain mesh's validated triangle list into contiguous spatial XY chunks sharing
/// the same vertex buffer, returning tight 3D [`TerrainAabb`]s per chunk with zero triangle loss.
pub fn build_terrain_chunks(
    vertices: &[TerrainVertex],
    indices: &[u32],
) -> Result<PackedTerrainChunks, TerrainDrawError> {
    if !indices.len().is_multiple_of(3) {
        return Err(TerrainDrawError::NonTriangleIndexCount(indices.len()));
    }
    let Some(mesh_bounds) = TerrainAabb::from_positions(vertices.iter().map(|v| v.position)) else {
        return Err(TerrainDrawError::NonFiniteData("vertex position bounds"));
    };
    for &idx in indices {
        if idx as usize >= vertices.len() {
            return Err(TerrainDrawError::IndexOutOfRange {
                index: idx,
                vertex_count: vertices.len(),
            });
        }
    }
    let tri_count = indices.len() / 3;
    if mesh_bounds.max_xy_extent() <= TERRAIN_CHUNK_SPAN_THRESHOLD_UU
        || tri_count <= TERRAIN_CHUNK_MIN_TRIANGLES
    {
        let index_bytes = pack_terrain_indices(indices, vertices.len())?;
        let index_count = u32::try_from(indices.len()).map_err(|_| {
            TerrainDrawError::BufferTooLarge {
                what: "index count",
                bytes: indices.len() as u64,
                limit: u64::from(u32::MAX),
            }
        })?;
        let mut active_layer_mask = 0u8;
        for &idx in indices {
            active_layer_mask |= vertex_active_layer_mask(&vertices[idx as usize]);
        }
        if active_layer_mask == 0 {
            active_layer_mask = 0x0F;
        }
        return Ok(PackedTerrainChunks {
            index_bytes,
            mesh_bounds,
            chunks: vec![TerrainChunkRange {
                first_index: 0,
                index_count,
                bounds: mesh_bounds,
                active_layer_mask,
            }],
        });
    }

    let cell_size = f64::from(TERRAIN_CHUNK_CELL_SIZE_UU);
    let mut cells: BTreeMap<(i32, i32), Vec<[u32; 3]>> = BTreeMap::new();
    for tri in indices.chunks_exact(3) {
        let p0 = vertices[tri[0] as usize].position;
        let p1 = vertices[tri[1] as usize].position;
        let p2 = vertices[tri[2] as usize].position;
        let cx = (f64::from(p0[0]) + f64::from(p1[0]) + f64::from(p2[0])) / 3.0;
        let cy = (f64::from(p0[1]) + f64::from(p1[1]) + f64::from(p2[1])) / 3.0;
        let cell = (
            ((cx - f64::from(mesh_bounds.min[0])) / cell_size).floor() as i32,
            ((cy - f64::from(mesh_bounds.min[1])) / cell_size).floor() as i32,
        );
        cells.entry(cell).or_default().push([tri[0], tri[1], tri[2]]);
    }

    let mut index_bytes = Vec::with_capacity(indices.len().saturating_mul(4));
    let mut chunks = Vec::with_capacity(cells.len());
    let mut cursor = 0u32;

    for tris in cells.into_values() {
        let first_index = cursor;
        let mut cmin = [f32::INFINITY; 3];
        let mut cmax = [f32::NEG_INFINITY; 3];
        let mut active_layer_mask = 0u8;
        for tri in &tris {
            for &idx in tri {
                let v = &vertices[idx as usize];
                let p = v.position;
                for k in 0..3 {
                    if p[k] < cmin[k] {
                        cmin[k] = p[k];
                    }
                    if p[k] > cmax[k] {
                        cmax[k] = p[k];
                    }
                }
                active_layer_mask |= vertex_active_layer_mask(v);
                index_bytes.extend_from_slice(&idx.to_le_bytes());
            }
        }
        if active_layer_mask == 0 {
            active_layer_mask = 0x0F;
        }
        let index_count = u32::try_from(tris.len().saturating_mul(3)).map_err(|_| {
            TerrainDrawError::BufferTooLarge {
                what: "index count",
                bytes: (tris.len() * 3) as u64,
                limit: u64::from(u32::MAX),
            }
        })?;
        cursor = cursor.checked_add(index_count).ok_or(TerrainDrawError::BufferTooLarge {
            what: "index count",
            bytes: u64::from(cursor) + u64::from(index_count),
            limit: u64::from(u32::MAX),
        })?;
        chunks.push(TerrainChunkRange {
            first_index,
            index_count,
            bounds: TerrainAabb { min: cmin, max: cmax },
            active_layer_mask,
        });
    }

    Ok(PackedTerrainChunks {
        index_bytes,
        mesh_bounds,
        chunks,
    })
}

/// Derives companion cooked normal-map texture path candidates (e.g. `*_Dif` -> `*_Nrm`, `*_Norm`)
/// from a terrain layer's diffuse texture object path (**UNVERIFIED** naming convention).
pub fn derive_terrain_normal_candidates(diffuse_path: &str) -> Vec<String> {
    let trimmed = diffuse_path.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let (prefix, leaf) = match trimmed.rfind('.') {
        Some(idx) => (&trimmed[..=idx], &trimmed[idx + 1..]),
        None => ("", trimmed),
    };
    if leaf.is_empty() {
        return Vec::new();
    }
    let lower = leaf.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut push_unique = |stem: &str, suffix: &str| {
        let candidate = format!("{prefix}{stem}{suffix}");
        if candidate != trimmed && !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    if lower.ends_with("_diff") && leaf.len() > 5 {
        let stem = &leaf[..leaf.len() - 5];
        push_unique(stem, "_Nrm");
        push_unique(stem, "_Norm");
    } else if lower.ends_with("_dif") && leaf.len() > 4 {
        let stem = &leaf[..leaf.len() - 4];
        push_unique(stem, "_Nrm");
        push_unique(stem, "_Norm");
    } else if lower.ends_with("_d") && leaf.len() > 2 {
        let stem = &leaf[..leaf.len() - 2];
        push_unique(stem, "_Nrm");
        push_unique(stem, "_N");
    } else {
        push_unique(leaf, "_Nrm");
    }
    out
}

// ----------------------------------------------------------------------------------------- pure CPU packing

/// Packs `vertices` into [`TERRAIN_VERTEX_BYTES`]-stride little-endian GPU bytes, validating that
/// every floating-point component is finite.
/// Computes UV-aligned per-vertex tangents (`[tx, ty, tz, handedness]`) for indexed terrain
/// triangles, falling back smoothly to [`crate::draw::smooth_fallback_tangent`] on degenerate UVs.
pub fn compute_terrain_vertex_tangents(
    vertices: &[TerrainVertex],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let n_verts = vertices.len();
    let mut t_acc = vec![[0.0f64; 3]; n_verts];
    let mut b_acc = vec![[0.0f64; 3]; n_verts];
    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            continue;
        }
        let v0 = &vertices[i0];
        let v1 = &vertices[i1];
        let v2 = &vertices[i2];
        let dp1 = [
            f64::from(v1.position[0]) - f64::from(v0.position[0]),
            f64::from(v1.position[1]) - f64::from(v0.position[1]),
            f64::from(v1.position[2]) - f64::from(v0.position[2]),
        ];
        let dp2 = [
            f64::from(v2.position[0]) - f64::from(v0.position[0]),
            f64::from(v2.position[1]) - f64::from(v0.position[1]),
            f64::from(v2.position[2]) - f64::from(v0.position[2]),
        ];
        let du1 = f64::from(v1.uv[0]) - f64::from(v0.uv[0]);
        let dv1 = f64::from(v1.uv[1]) - f64::from(v0.uv[1]);
        let du2 = f64::from(v2.uv[0]) - f64::from(v0.uv[0]);
        let dv2 = f64::from(v2.uv[1]) - f64::from(v0.uv[1]);
        let det = du1 * dv2 - du2 * dv1;
        if !det.is_finite() || det.abs() <= 1e-12 {
            continue;
        }
        let s = if det > 0.0 { 1.0 } else { -1.0 };
        let tf = [
            (dp1[0] * dv2 - dp2[0] * dv1) * s,
            (dp1[1] * dv2 - dp2[1] * dv1) * s,
            (dp1[2] * dv2 - dp2[2] * dv1) * s,
        ];
        let bf = [
            (dp2[0] * du1 - dp1[0] * du2) * s,
            (dp2[1] * du1 - dp1[1] * du2) * s,
            (dp2[2] * du1 - dp1[2] * du2) * s,
        ];
        if !tf.iter().chain(&bf).all(|v| v.is_finite()) {
            continue;
        }
        for idx in [i0, i1, i2] {
            for k in 0..3 {
                t_acc[idx][k] += tf[k];
                b_acc[idx][k] += bf[k];
            }
        }
    }

    let mut out = Vec::with_capacity(n_verts);
    for (i, v) in vertices.iter().enumerate() {
        let nx = f64::from(if v.normal[0].is_finite() { v.normal[0] } else { 0.0 });
        let ny = f64::from(if v.normal[1].is_finite() { v.normal[1] } else { 0.0 });
        let nz = f64::from(if v.normal[2].is_finite() { v.normal[2] } else { 1.0 });
        let nlen = ow_core::num::sqrt_f64(nx * nx + ny * ny + nz * nz);
        let (ux, uy, uz) = if nlen > 1e-8 {
            (nx / nlen, ny / nlen, nz / nlen)
        } else {
            (0.0, 0.0, 1.0)
        };
        let ta = t_acc[i];
        let dot_nt = ux * ta[0] + uy * ta[1] + uz * ta[2];
        let ox = ta[0] - ux * dot_nt;
        let oy = ta[1] - uy * dot_nt;
        let oz = ta[2] - uz * dot_nt;
        let olen = ow_core::num::sqrt_f64(ox * ox + oy * oy + oz * oz);
        if olen > 1e-8 && olen.is_finite() {
            let tx = ox / olen;
            let ty = oy / olen;
            let tz = oz / olen;
            let cx = uy * tz - uz * ty;
            let cy = uz * tx - ux * tz;
            let cz = ux * ty - uy * tx;
            let ba = b_acc[i];
            let w = if (cx * ba[0] + cy * ba[1] + cz * ba[2]) < 0.0 {
                -1.0f32
            } else {
                1.0f32
            };
            out.push([tx as f32, ty as f32, tz as f32, w]);
        } else {
            out.push(crate::draw::smooth_fallback_tangent(v.normal));
        }
    }
    out
}

/// Packs `vertices` into [`TERRAIN_VERTEX_BYTES`]-stride little-endian GPU vertex bytes using
/// UV-aligned tangents derived from `indices`.
pub fn pack_terrain_vertices_with_indices(
    vertices: &[TerrainVertex],
    indices: &[u32],
) -> Result<Vec<u8>, TerrainDrawError> {
    let total_bytes = vertices
        .len()
        .checked_mul(TERRAIN_VERTEX_BYTES)
        .ok_or(TerrainDrawError::NonFiniteData("vertex byte count overflow"))?;
    let tangents = compute_terrain_vertex_tangents(vertices, indices);
    let mut out = Vec::with_capacity(total_bytes);
    for (v, t) in vertices.iter().zip(&tangents) {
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
        for &f in t {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    Ok(out)
}

pub fn pack_terrain_vertices(vertices: &[TerrainVertex]) -> Result<Vec<u8>, TerrainDrawError> {
    pack_terrain_vertices_with_indices(vertices, &[])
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

/// Optional fog and camera-forward controls for [`pack_frame_uniforms_with_options`] and
/// [`eval_terrain_combined_height_fog`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TerrainFrameFogOptions {
    /// Active twilight near-fog weight (`0.0..=1.0`, bit-invariant at `0.0`).
    pub twilight_weight: f32,
    /// Indoor/sun-occluded `SkyLight` bleed guard flag.
    pub sun_occluded: bool,
    /// `true` for raw UE3 `ExponentialHeightFogComponent` units (`density * 0.001`,
    /// `height_falloff * 0.001`, `exp2`) matching `render/shaders.rs`; `false` for calibrated `1/uu`.
    pub raw_ue3_units: bool,
    /// `true` to suppress inline fragment-shader height fog (preventing double-fogging when
    /// composed ahead of `SceneRenderer`'s fullscreen Pass 4 `HeightFog`).
    pub skip_inline_fog: bool,
    /// Optional explicit camera-forward direction for exact BL2 `z_view` projection; when `None`,
    /// extracted automatically from `camera.view_proj` row 3 (`[cols[0][3], cols[1][3], cols[2][3]]`).
    pub camera_forward_override: Option<[f32; 3]>,
}

impl TerrainFrameFogOptions {
    /// Derives terrain fog options from shared [`FogParams`] (`raw_ue3_units = fog.has_scene_fog`).
    pub fn from_fog_params(fog: &FogParams) -> Self {
        let tw = if fog.sky_twilight_weight.is_finite() {
            fog.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            twilight_weight: tw,
            sun_occluded: false,
            raw_ue3_units: fog.has_scene_fog,
            skip_inline_fog: false,
            camera_forward_override: None,
        }
    }
}

/// CPU-evaluated combined terrain height fog result matching WGSL `CombinedFog`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainCombinedFog {
    /// Multiplicative scene transmittance in `[0.0, 1.0]`.
    pub transmittance: f32,
    /// Additive linear HDR inscatter RGB clamped to `[0.0, TERRAIN_HDR_SAFETY_CEILING]`.
    pub inscatter: [f32; 3],
}

impl Default for TerrainCombinedFog {
    fn default() -> Self {
        Self {
            transmittance: 1.0,
            inscatter: [0.0; 3],
        }
    }
}

/// Extracts the unit camera-forward vector from a perspective `view_proj` matrix
/// (`[cols[0][3], cols[1][3], cols[2][3]]`, matching `render/cache.rs::extract_camera_orientation`).
/// Returns `None` for non-finite, identity, or orthographic matrices where row 3 has zero XYZ norm.
pub fn extract_terrain_camera_forward(view_proj: &Mat4) -> Option<[f32; 3]> {
    if !view_proj.is_finite() {
        return None;
    }
    let fx = f64::from(view_proj.cols[0][3]);
    let fy = f64::from(view_proj.cols[1][3]);
    let fz = f64::from(view_proj.cols[2][3]);
    let len_sq = fx * fx + fy * fy + fz * fz;
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [(fx * inv) as f32, (fy * inv) as f32, (fz * inv) as f32];
    if out.iter().all(|v| v.is_finite()) {
        Some(out)
    } else {
        None
    }
}

fn safe_normalize3_cpu(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let dx = f64::from(v[0]);
    let dy = f64::from(v[1]);
    let dz = f64::from(v[2]);
    let len_sq = dx * dx + dy * dy + dz * dz;
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return fallback;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [(dx * inv) as f32, (dy * inv) as f32, (dz * inv) as f32];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        fallback
    }
}

fn sanitize_terrain_hdr_rgb_cpu(c: [f32; 3]) -> [f32; 3] {
    [
        if c[0].is_finite() && c[0] >= 0.0 {
            c[0].min(TERRAIN_HDR_SAFETY_CEILING)
        } else {
            0.0
        },
        if c[1].is_finite() && c[1] >= 0.0 {
            c[1].min(TERRAIN_HDR_SAFETY_CEILING)
        } else {
            0.0
        },
        if c[2].is_finite() && c[2] >= 0.0 {
            c[2].min(TERRAIN_HDR_SAFETY_CEILING)
        } else {
            0.0
        },
    ]
}

/// Evaluates exact BL2 classic `HeightFogComponent` transmittance `T` for one horizontal slab
/// `[h_min, h_max]` using camera-forward `z_view` (matching `render/shaders.rs` & WGSL
/// `eval_classic_slab_transmittance`).
#[allow(clippy::too_many_arguments)]
pub fn eval_terrain_classic_slab_transmittance(
    eye_z: f32,
    dz: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start_dist: f32,
    density: f32,
    ext_dist: f32,
) -> f32 {
    if !eye_z.is_finite()
        || !dz.is_finite()
        || !z_view.is_finite()
        || !h_min.is_finite()
        || !h_max.is_finite()
        || !start_dist.is_finite()
        || !density.is_finite()
        || density <= 0.0
        || h_max <= h_min
    {
        return 1.0;
    }
    let dz64 = f64::from(dz);
    let inv_dz = if dz64.abs() < 0.001 { 1000.0 } else { 1.0 / dz64 };
    let t_min = ((f64::from(h_min) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let t_max = ((f64::from(h_max) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let path = (t_max - t_min).abs() * (f64::from(z_view) - f64::from(start_dist)).max(0.0);
    if !path.is_finite() || path <= 0.0 {
        return 1.0;
    }
    if ext_dist.is_finite() && ext_dist > 0.0 && path >= f64::from(ext_dist) {
        return 0.0;
    }
    let base = (1.0 - f64::from(density).min(0.999_999)).max(1e-6);
    let log2_t = (path * (ln_f64(base) / std::f64::consts::LN_2)).max(-60.0);
    let t = exp_f64(log2_t * std::f64::consts::LN_2);
    if t.is_finite() {
        (t as f32).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Evaluates exact BL2 `ExponentialHeightFogComponent` transmittance `T` (both `raw_ue3_units`
/// `density * 0.001` / `height_falloff * 0.001` / `exp2` and calibrated `1/uu` `exp`, matching
/// `render/shaders.rs` & WGSL `eval_exp_fog_transmittance`).
#[allow(clippy::too_many_arguments)]
pub fn eval_terrain_exp_fog_transmittance(
    eye_z: f32,
    dz: f32,
    euclid_dist: f32,
    start_dist: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    max_opacity: f32,
    raw_ue3_units: bool,
) -> f32 {
    if !eye_z.is_finite()
        || !dz.is_finite()
        || !euclid_dist.is_finite()
        || !start_dist.is_finite()
        || !density.is_finite()
        || !height.is_finite()
        || !height_falloff.is_finite()
        || !max_opacity.is_finite()
        || density <= 0.0
        || max_opacity <= 0.0
        || euclid_dist <= start_dist
    {
        return 1.0;
    }
    let min_t = 1.0 - f64::from(max_opacity.clamp(0.0, 1.0));
    if raw_ue3_units {
        let ln2 = std::f64::consts::LN_2;
        let d0 = f64::from(density) * 0.001;
        let hf = f64::from(height_falloff.max(0.0)) * 0.001;
        let d_cam = d0 * exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0) * ln2);
        let dz64 = f64::from(dz);
        let vz_safe = if dz64.abs() < 0.01 { 0.01 } else { dz64 };
        let x = (vz_safe * hf).clamp(-20.0, 20.0);
        let i_line = if x.abs() < 1e-4 {
            ln2
        } else {
            (1.0 - exp_f64(-x * ln2)) / x
        };
        let tau = (f64::from(euclid_dist) - f64::from(start_dist)).max(0.0) * d_cam * i_line;
        let t = exp_f64(-tau.clamp(0.0, 40.0) * ln2).clamp(0.0, 1.0);
        return if t.is_finite() {
            (t.max(min_t) as f32).clamp(0.0, 1.0)
        } else {
            (min_t as f32).clamp(0.0, 1.0)
        };
    }
    let d_eff = (f64::from(euclid_dist) - f64::from(start_dist)).max(0.0);
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density)
        * exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = (f64::from(dz) * hf).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 {
        1.0
    } else {
        (1.0 - exp_f64(-x)) / x
    };
    let tau = d_eff * d_cam * i_line;
    let t = exp_f64(-tau.clamp(0.0, 40.0)).clamp(0.0, 1.0);
    if t.is_finite() {
        (t.max(min_t) as f32).clamp(0.0, 1.0)
    } else {
        (min_t as f32).clamp(0.0, 1.0)
    }
}

/// Evaluates directional sun inscattering phase for terrain height fog matching
/// `render/shaders.rs::apply_fog_sun_inscatter` (`#1503`; zero-op when `sun_inscatter_strength <= 0`,
/// `sun_dir` is zero/non-finite, or `dot(view_dir, sun_dir) <= 0`; **UNVERIFIED** phase constants).
pub fn apply_terrain_fog_sun_inscatter(
    inscatter: [f32; 3],
    t_total: f32,
    view_dir: [f32; 3],
    sun_dir: [f32; 3],
    sun_inscatter_strength: f32,
) -> [f32; 3] {
    let base_insc = sanitize_terrain_hdr_rgb_cpu(inscatter);
    if !sun_inscatter_strength.is_finite()
        || sun_inscatter_strength <= 0.0
        || !sun_dir.iter().all(|c| c.is_finite())
    {
        return base_insc;
    }
    let sun_len_sq = f64::from(sun_dir[0]) * f64::from(sun_dir[0])
        + f64::from(sun_dir[1]) * f64::from(sun_dir[1])
        + f64::from(sun_dir[2]) * f64::from(sun_dir[2]);
    if !sun_len_sq.is_finite() || sun_len_sq <= 1e-6 {
        return base_insc;
    }
    let inv_sun = 1.0 / sqrt_f64(sun_len_sq);
    let sun_u = [
        f64::from(sun_dir[0]) * inv_sun,
        f64::from(sun_dir[1]) * inv_sun,
        f64::from(sun_dir[2]) * inv_sun,
    ];
    let unit_view = safe_normalize3_cpu(view_dir, [1.0, 0.0, 0.0]);
    let cos_theta = (f64::from(unit_view[0]) * sun_u[0]
        + f64::from(unit_view[1]) * sun_u[1]
        + f64::from(unit_view[2]) * sun_u[2])
        .clamp(-1.0, 1.0);
    let fwd = cos_theta.max(0.0);
    if !fwd.is_finite() || fwd <= 1e-6 {
        return base_insc;
    }
    let broad = pow_f64(fwd.max(1e-6), 2.5);
    let tight = pow_f64(fwd.max(1e-6), 10.0);
    let phase = (broad * 0.65 + tight * 0.85).clamp(0.0, 1.5);
    let horizon_bias = 0.55 + 0.45 * (1.0 - f64::from(unit_view[2]).abs().clamp(0.0, 1.0));
    let safe_t = if t_total.is_finite() {
        f64::from(t_total).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let fog_opacity = (1.0 - safe_t).clamp(0.0, 1.0);
    let strength = f64::from(sun_inscatter_strength).clamp(0.0, 2.0);
    let base_luma = 0.2126 * f64::from(base_insc[0])
        + 0.7152 * f64::from(base_insc[1])
        + 0.0722 * f64::from(base_insc[2]);
    let scatter_amp = base_luma.max(fog_opacity * 0.12) * strength * phase * horizon_bias;
    let warm_tint = [1.18_f64, 0.96_f64, 0.72_f64];
    sanitize_terrain_hdr_rgb_cpu([
        (f64::from(base_insc[0]) + warm_tint[0] * scatter_amp) as f32,
        (f64::from(base_insc[1]) + warm_tint[1] * scatter_amp) as f32,
        (f64::from(base_insc[2]) + warm_tint[2] * scatter_amp) as f32,
    ])
}

/// Evaluates combined terrain height fog on CPU matching WGSL `eval_combined_height_fog` and
/// `fs_main` (`skip_inline_fog`, camera-forward `z_view`, `raw_ue3_units` `exp2`, and
/// sun-directional phase scattering).
pub fn eval_terrain_combined_height_fog(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
    world_pos: [f32; 3],
    options: TerrainFrameFogOptions,
) -> TerrainCombinedFog {
    if options.skip_inline_fog
        || !camera.camera_pos.iter().all(|c| c.is_finite())
        || !world_pos.iter().all(|c| c.is_finite())
    {
        return TerrainCombinedFog::default();
    }
    let fog_max = if lighting.fog_max_opacity.is_finite() {
        lighting.fog_max_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fog2 = lighting.fog_secondary.map(FogLayerParams::sanitized);
    let fog2_active = fog2.is_some_and(|l2| l2.max_opacity > 0.0 && l2.density > 0.0);
    if fog_max <= 0.0 && !fog2_active {
        return TerrainCombinedFog::default();
    }

    let to_frag = [
        world_pos[0] - camera.camera_pos[0],
        world_pos[1] - camera.camera_pos[1],
        world_pos[2] - camera.camera_pos[2],
    ];
    let euclid_sq = f64::from(to_frag[0]) * f64::from(to_frag[0])
        + f64::from(to_frag[1]) * f64::from(to_frag[1])
        + f64::from(to_frag[2]) * f64::from(to_frag[2]);
    let euclid_dist = if euclid_sq.is_finite() && euclid_sq > 0.0 {
        sqrt_f64(euclid_sq) as f32
    } else {
        0.0
    };

    let cam_fwd_opt = options
        .camera_forward_override
        .and_then(|v| {
            let norm = safe_normalize3_cpu(v, [0.0; 3]);
            let len_sq = f64::from(norm[0]) * f64::from(norm[0])
                + f64::from(norm[1]) * f64::from(norm[1])
                + f64::from(norm[2]) * f64::from(norm[2]);
            if len_sq > 0.25 { Some(norm) } else { None }
        })
        .or_else(|| extract_terrain_camera_forward(&camera.view_proj));

    let (z_view, fallback_dir) = match cam_fwd_opt {
        Some(fwd) => {
            let dot_f = f64::from(to_frag[0]) * f64::from(fwd[0])
                + f64::from(to_frag[1]) * f64::from(fwd[1])
                + f64::from(to_frag[2]) * f64::from(fwd[2]);
            let zv = if dot_f.is_finite() {
                (dot_f.max(0.0)) as f32
            } else {
                0.0
            };
            (zv, fwd)
        }
        None => (euclid_dist, [1.0, 0.0, 0.0]),
    };
    let ray_dir = safe_normalize3_cpu(to_frag, fallback_dir);

    let eye_z = camera.camera_pos[2];
    let dz = world_pos[2] - eye_z;
    let fog_start = if lighting.fog_start.is_finite() {
        lighting.fog_start
    } else {
        0.0
    };
    let fog_end = if lighting.fog_end.is_finite() {
        lighting.fog_end
    } else {
        0.0
    };
    let fog_height = if lighting.fog_height.is_finite() {
        lighting.fog_height
    } else {
        0.0
    };
    let fog_density = if lighting.fog_density.is_finite() {
        lighting.fog_density.max(0.0)
    } else {
        0.0
    };
    let fog_falloff = if lighting.fog_height_falloff.is_finite() {
        lighting.fog_height_falloff.max(0.0)
    } else {
        0.0
    };
    let fog_extinction = if lighting.fog_extinction_distance.is_finite() {
        lighting.fog_extinction_distance.max(fog_start)
    } else {
        fog_start
    };
    let fog_color = sanitize_terrain_hdr_rgb_cpu(lighting.fog_color);
    let sun_inscatter = if lighting.fog_inscatter_strength.is_finite() {
        lighting.fog_inscatter_strength.clamp(0.0, 2.0)
    } else {
        0.0
    };

    if fog_density <= 0.0 && !fog2_active {
        if fog_end <= fog_start || z_view <= fog_start {
            return TerrainCombinedFog::default();
        }
        let f = ((z_view - fog_start) / (fog_end - fog_start)).clamp(0.0, 1.0) * fog_max;
        let t_lin = (1.0 - f).clamp(0.0, 1.0);
        let insc = apply_terrain_fog_sun_inscatter(
            [fog_color[0] * f, fog_color[1] * f, fog_color[2] * f],
            t_lin,
            ray_dir,
            lighting.sun_direction,
            sun_inscatter,
        );
        return TerrainCombinedFog {
            transmittance: t_lin,
            inscatter: insc,
        };
    }

    let fog2_is_slab = fog2_active && fog2.is_some_and(|l2| l2.is_slab);
    if lighting.fog_is_slab
        && fog2_is_slab
        && let Some(l2) = fog2
    {
        let l2_col = sanitize_terrain_hdr_rgb_cpu(l2.color);
        let swap_order = l2.height > fog_height;
        let (h_top, top_start, top_dens, top_ext, top_col) = if swap_order {
            (l2.height, l2.start, l2.density, l2.extinction_distance, l2_col)
        } else {
            (fog_height, fog_start, fog_density, fog_extinction, fog_color)
        };
        let (h_bot, bot_start, bot_dens, bot_ext, bot_col) = if swap_order {
            (fog_height, fog_start, fog_density, fog_extinction, fog_color)
        } else {
            (l2.height, l2.start, l2.density, l2.extinction_distance, l2_col)
        };
        let t_top = eval_terrain_classic_slab_transmittance(
            eye_z, dz, z_view, h_bot, h_top, top_start, top_dens, top_ext,
        );
        let t_bot = eval_terrain_classic_slab_transmittance(
            eye_z,
            dz,
            z_view,
            TERRAIN_FOG_SLAB_BOTTOM_Z,
            h_bot,
            bot_start,
            bot_dens,
            bot_ext,
        );
        let t_total = (t_top * t_bot).clamp(0.0, 1.0);
        let mut insc = [0.0f32; 3];
        for k in 0..3 {
            insc[k] = if eye_z >= h_bot {
                TERRAIN_FOG_INV_LN2 * ((1.0 - t_top) * top_col[k] + t_top * (1.0 - t_bot) * bot_col[k])
            } else {
                TERRAIN_FOG_INV_LN2 * ((1.0 - t_bot) * bot_col[k] + t_bot * (1.0 - t_top) * top_col[k])
            };
        }
        let out_insc = apply_terrain_fog_sun_inscatter(
            insc,
            t_total,
            ray_dir,
            lighting.sun_direction,
            sun_inscatter,
        );
        return TerrainCombinedFog {
            transmittance: t_total,
            inscatter: out_insc,
        };
    }

    let mut t_total = 1.0f32;
    let mut insc = [0.0f32; 3];
    if fog_max > 0.0 && fog_density > 0.0 {
        if lighting.fog_is_slab {
            let t0 = eval_terrain_classic_slab_transmittance(
                eye_z,
                dz,
                z_view,
                TERRAIN_FOG_SLAB_BOTTOM_Z,
                fog_height,
                fog_start,
                fog_density,
                fog_extinction,
            );
            t_total = t0;
            for k in 0..3 {
                insc[k] = TERRAIN_FOG_INV_LN2 * (1.0 - t0) * fog_color[k];
            }
        } else {
            let t0 = eval_terrain_exp_fog_transmittance(
                eye_z,
                dz,
                euclid_dist,
                fog_start,
                fog_density,
                fog_height,
                fog_falloff,
                fog_max,
                options.raw_ue3_units,
            );
            t_total = t0;
            for k in 0..3 {
                insc[k] = (1.0 - t0) * fog_color[k];
            }
        }
    }
    if fog2_active && let Some(l2) = fog2 {
        let l2_col = sanitize_terrain_hdr_rgb_cpu(l2.color);
        let (t1, insc1) = if l2.is_slab {
            let t = eval_terrain_classic_slab_transmittance(
                eye_z,
                dz,
                z_view,
                TERRAIN_FOG_SLAB_BOTTOM_Z,
                l2.height,
                l2.start,
                l2.density,
                l2.extinction_distance,
            );
            (
                t,
                [
                    TERRAIN_FOG_INV_LN2 * (1.0 - t) * l2_col[0],
                    TERRAIN_FOG_INV_LN2 * (1.0 - t) * l2_col[1],
                    TERRAIN_FOG_INV_LN2 * (1.0 - t) * l2_col[2],
                ],
            )
        } else {
            let t = eval_terrain_exp_fog_transmittance(
                eye_z,
                dz,
                euclid_dist,
                l2.start,
                l2.density,
                l2.height,
                l2.height_falloff,
                l2.max_opacity,
                options.raw_ue3_units,
            );
            (
                t,
                [
                    (1.0 - t) * l2_col[0],
                    (1.0 - t) * l2_col[1],
                    (1.0 - t) * l2_col[2],
                ],
            )
        };
        for k in 0..3 {
            insc[k] += t_total * insc1[k];
        }
        t_total = (t_total * t1).clamp(0.0, 1.0);
    }

    let out_insc = apply_terrain_fog_sun_inscatter(
        insc,
        t_total,
        ray_dir,
        lighting.sun_direction,
        sun_inscatter,
    );
    TerrainCombinedFog {
        transmittance: t_total,
        inscatter: out_insc,
    }
}

/// Evaluates terrain BasePass-only `[0.0, 4.0]` clamp + additive `[0.0, 16.0]` HDR headroom +
/// HeightFog composite on CPU matching WGSL `fs_main` (`#1491` + Wave 38).
pub fn eval_terrain_hdr_composite(
    albedo: [f32; 3],
    base_pass_light: [f32; 3],
    additive_light: [f32; 3],
    fog: TerrainCombinedFog,
) -> [f32; 3] {
    let safe_chan = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let mut lit = [0.0f32; 3];
    for k in 0..3 {
        let a = safe_chan(albedo[k]);
        let bp = (a * safe_chan(base_pass_light[k])).clamp(0.0, TERRAIN_BASEPASS_HDR_CEILING);
        let add = a * safe_chan(additive_light[k]);
        lit[k] = (bp + add).clamp(0.0, TERRAIN_HDR_SAFETY_CEILING);
    }
    let safe_t = if fog.transmittance.is_finite() {
        fog.transmittance.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if safe_t < 0.999_99 {
        let safe_insc = sanitize_terrain_hdr_rgb_cpu(fog.inscatter);
        for k in 0..3 {
            lit[k] = (lit[k] * safe_t + safe_insc[k]).clamp(0.0, TERRAIN_HDR_SAFETY_CEILING);
        }
    }
    sanitize_terrain_hdr_rgb_cpu(lit)
}

/// Packs [`TerrainCameraUniform`] and [`TerrainLightingUniform`] into the
/// [`TERRAIN_FRAME_UNIFORM_BYTES`]-byte WGSL `FrameUniforms` layout, refusing any non-finite float.
///
/// Sets `twilight_weight = 0.0` (bit-invariant near fog on static maps). Use
/// [`pack_frame_uniforms_with_twilight`] to supply an active twilight near-fog weight.
pub fn pack_frame_uniforms(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
) -> Result<[u8; TERRAIN_FRAME_UNIFORM_BYTES], TerrainDrawError> {
    pack_frame_uniforms_with_twilight(camera, lighting, 0.0)
}

/// Packs [`TerrainCameraUniform`], [`TerrainLightingUniform`], and an explicit twilight near-fog
/// weight (`0.0..=1.0`, bit-invariant at `0.0`) into the [`TERRAIN_FRAME_UNIFORM_BYTES`]-byte WGSL
/// `FrameUniforms` layout, refusing any non-finite float.
pub fn pack_frame_uniforms_with_twilight(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
    twilight_weight: f32,
) -> Result<[u8; TERRAIN_FRAME_UNIFORM_BYTES], TerrainDrawError> {
    pack_frame_uniforms_with_twilight_and_occlusion(camera, lighting, twilight_weight, false)
}

/// Packs [`TerrainCameraUniform`], [`TerrainLightingUniform`], an explicit twilight near-fog
/// weight (`0.0..=1.0`), and a `sun_occluded` indoor sky-bleed guard flag into the
/// [`TERRAIN_FRAME_UNIFORM_BYTES`]-byte WGSL `FrameUniforms` layout, refusing any non-finite float.
pub fn pack_frame_uniforms_with_twilight_and_occlusion(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
    twilight_weight: f32,
    sun_occluded: bool,
) -> Result<[u8; TERRAIN_FRAME_UNIFORM_BYTES], TerrainDrawError> {
    pack_frame_uniforms_with_options(
        camera,
        lighting,
        TerrainFrameFogOptions {
            twilight_weight,
            sun_occluded,
            raw_ue3_units: false,
            skip_inline_fog: false,
            camera_forward_override: None,
        },
    )
}

/// Packs [`TerrainCameraUniform`], [`TerrainLightingUniform`], and [`TerrainFrameFogOptions`] into
/// the [`TERRAIN_FRAME_UNIFORM_BYTES`]-byte WGSL `FrameUniforms` layout, refusing any non-finite float.
pub fn pack_frame_uniforms_with_options(
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
    options: TerrainFrameFogOptions,
) -> Result<[u8; TERRAIN_FRAME_UNIFORM_BYTES], TerrainDrawError> {
    let twilight_weight = options.twilight_weight;
    let sun_occluded = options.sun_occluded;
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
        || !twilight_weight.is_finite()
        || options
            .camera_forward_override
            .is_some_and(|c| !c.iter().all(|v| v.is_finite()))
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
    let twilight = twilight_weight.clamp(0.0, 1.0);
    let cam_fwd = options
        .camera_forward_override
        .and_then(|v| {
            let norm = safe_normalize3_cpu(v, [0.0; 3]);
            let len_sq = f64::from(norm[0]) * f64::from(norm[0])
                + f64::from(norm[1]) * f64::from(norm[1])
                + f64::from(norm[2]) * f64::from(norm[2]);
            if len_sq > 0.25 { Some(norm) } else { None }
        })
        .or_else(|| extract_terrain_camera_forward(&camera.view_proj))
        .unwrap_or([0.0; 3]);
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
    push(lighting.fog_inscatter_strength.clamp(0.0, 2.0));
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

    let occ_flag = if sun_occluded { 1.0 } else { 0.0 };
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
            push(twilight);
            push(occ_flag);
        }
        _ => {
            for _ in 0..10 {
                push(0.0);
            }
            push(twilight);
            push(occ_flag);
        }
    }

    // Row 12 (offset 240..256): cam_fwd_raw_ue3
    push(cam_fwd[0]);
    push(cam_fwd[1]);
    push(cam_fwd[2]);
    push(if options.raw_ue3_units { 1.0 } else { 0.0 });

    // Row 13 (offset 256..272): fog_ctrl
    push(if options.skip_inline_fog { 1.0 } else { 0.0 });
    push(0.0);
    push(0.0);
    push(0.0);

    debug_assert_eq!(pos, TERRAIN_FRAME_UNIFORM_BYTES);
    Ok(out)
}

/// Packs per-layer UV scale/pan/rotation metadata for up to 4 layers into the
/// [`TERRAIN_LAYER_PARAMS_BYTES`]-byte WGSL `LayerParams` layout (with normal strengths zeroed).
pub fn pack_layer_params(
    layers: &[TerrainLayerInfo],
) -> Result<[u8; TERRAIN_LAYER_PARAMS_BYTES], TerrainDrawError> {
    pack_layer_params_with_normals(layers, [0.0; MAX_BLEND_LAYERS])
}

/// Packs per-layer UV scale/pan/rotation metadata and per-layer cooked normal-map strengths
/// (`0.0` disables tangent perturbation for that slot) into the [`TERRAIN_LAYER_PARAMS_BYTES`]-byte
/// WGSL `LayerParams` layout.
pub fn pack_layer_params_with_normals(
    layers: &[TerrainLayerInfo],
    normal_strengths: [f32; MAX_BLEND_LAYERS],
) -> Result<[u8; TERRAIN_LAYER_PARAMS_BYTES], TerrainDrawError> {
    pack_layer_params_with_normals_and_lightmap(layers, normal_strengths, false)
}

/// Packs per-layer UV scale/pan/rotation metadata, per-layer cooked normal-map strengths, and the
/// per-mesh `has_lightmap` flag (splatted across all 4 `uv_rot[slot].w` lanes) into the
/// [`TERRAIN_LAYER_PARAMS_BYTES`]-byte WGSL `LayerParams` layout so `fs_dynamic_lights` skips
/// `is_static_baked` point lights on lightmapped terrain layers.
pub fn pack_layer_params_with_normals_and_lightmap(
    layers: &[TerrainLayerInfo],
    normal_strengths: [f32; MAX_BLEND_LAYERS],
    has_lightmap: bool,
) -> Result<[u8; TERRAIN_LAYER_PARAMS_BYTES], TerrainDrawError> {
    pack_layer_params_with_normals_and_layer_lightmaps(
        layers,
        normal_strengths,
        [has_lightmap; MAX_BLEND_LAYERS],
    )
}

/// Packs per-layer UV scale/pan/rotation metadata, per-layer cooked normal-map strengths, and
/// exact per-layer `layer_has_lightmap` flags (packed into `uv_rot[slot].w`) into the
/// [`TERRAIN_LAYER_PARAMS_BYTES`]-byte WGSL `LayerParams` layout so `fs_dynamic_lights` skips
/// `is_static_baked` point lights only on layers that truly sample a baked `FLightMap2D`.
pub fn pack_layer_params_with_normals_and_layer_lightmaps(
    layers: &[TerrainLayerInfo],
    normal_strengths: [f32; MAX_BLEND_LAYERS],
    layer_has_lightmap: [bool; MAX_BLEND_LAYERS],
) -> Result<[u8; TERRAIN_LAYER_PARAMS_BYTES], TerrainDrawError> {
    if !normal_strengths.iter().all(|s| s.is_finite() && *s >= 0.0) {
        return Err(TerrainDrawError::NonFiniteData("layer normal strength"));
    }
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
    for (slot, [c, s]) in rots.into_iter().enumerate() {
        push(c);
        push(s);
        push(normal_strengths[slot]);
        push(if layer_has_lightmap[slot] { 1.0 } else { 0.0 });
    }
    debug_assert_eq!(pos, TERRAIN_LAYER_PARAMS_BYTES);
    Ok(out)
}

/// Sanitizes directional sun shadow matrix and parameters `[shadow_strength, depth_bias, inv_dim, active]`
/// for terrain rendering, degrading cleanly to `(Mat4::IDENTITY, [0.0; 4])` (`1.0` sunlit fallback)
/// whenever no directional shadow map is bound or any input is non-finite (**UNVERIFIED**).
pub fn sanitize_terrain_directional_shadow_params(
    shadow_view_proj: &Mat4,
    shadow_params: [f32; 4],
    shadow_map_bound: bool,
) -> (Mat4, [f32; 4]) {
    if !shadow_map_bound
        || !shadow_view_proj.is_finite()
        || !shadow_params.iter().all(|v| v.is_finite())
    {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    let strength = shadow_params[0].clamp(0.0, 1.0);
    let depth_bias = shadow_params[1].max(0.0);
    let inv_dim = shadow_params[2].max(0.0);
    let active = if shadow_params[3] > 0.5 && strength > 0.0 {
        1.0
    } else {
        0.0
    };
    if active <= 0.5 {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    (*shadow_view_proj, [strength, depth_bias, inv_dim, active])
}

/// Packs directional sun shadow matrix and parameters `[shadow_strength, depth_bias, inv_dim, active]`
/// into the 80-byte 16-byte-aligned WGSL `ShadowUniforms` layout (`@group(0) @binding(4)`),
/// degrading safely to `[0.0; 4]` sunlit fallback when unbound or given non-finite inputs
/// (**UNVERIFIED**).
pub fn pack_terrain_directional_shadow_uniform(
    shadow_view_proj: &Mat4,
    shadow_params: [f32; 4],
    shadow_map_bound: bool,
) -> [u8; TERRAIN_SHADOW_UNIFORM_BYTES] {
    let (vp, params) =
        sanitize_terrain_directional_shadow_params(shadow_view_proj, shadow_params, shadow_map_bound);
    let mut bytes = [0u8; TERRAIN_SHADOW_UNIFORM_BYTES];
    let mut pos = 0usize;
    for col in &vp.cols {
        for &v in col {
            bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
            pos += 4;
        }
    }
    for &v in &params {
        bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
        pos += 4;
    }
    debug_assert_eq!(pos, TERRAIN_SHADOW_UNIFORM_BYTES);
    bytes
}

/// Computes the effective fallback directional sun shadow strength on a terrain fragment given
/// raw `shadow_strength` and per-layer lightmap coverage `lm_coverage`, matching `TERRAIN_SHADER`
/// `fs_main` so already-lightmapped terrain patches avoid redundant dynamic-shadow double-darkening
/// while unlightmapped patches receive full linear shadows (**UNVERIFIED**).
pub fn effective_terrain_shadow_strength(shadow_strength: f32, lm_coverage: f32) -> f32 {
    if !shadow_strength.is_finite() {
        return 0.0;
    }
    let s = shadow_strength.clamp(0.0, 1.0);
    let lm = if lm_coverage.is_finite() {
        lm_coverage.clamp(0.0, 1.0)
    } else {
        0.0
    };
    s * (1.0 - lm)
}

/// Sanitizes a cooked [`TerrainLightmapInfo`] before GPU/SM3 binding so non-finite lightmap scales
/// or UV scale/bias values never propagate `NaN`/`Inf` into terrain lightmap shaders, while keeping
/// valid cooked `#1393` scales and border-padded UV transforms bit-identical (**UNVERIFIED**).
pub fn sanitize_terrain_lightmap_info(info: &TerrainLightmapInfo) -> Option<TerrainLightmapInfo> {
    if info.lm0_path.trim().is_empty() || info.lm1_path.trim().is_empty() {
        return None;
    }
    if !info.lm_scale_0.iter().all(|v| v.is_finite() && *v >= 0.0)
        || !info.lm_scale_1.iter().all(|v| v.is_finite() && *v >= 0.0)
        || !info.lm_uv_scale_bias.iter().all(|v| v.is_finite())
        || !info.sh_uv_scale_bias.iter().all(|v| v.is_finite())
    {
        return None;
    }
    Some(info.clone())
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

fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    levels: &[(u32, u32, &[u8])],
    srgb: bool,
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
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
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

/// Valid 4x4 block-aligned halving BC1/BC3 mip chain fitting within `max_dimension`
/// (matching `crate::render::bc_mip_chain`). Returns empty when the largest fitting mip is not
/// 4x4-aligned or has a mismatched block byte count, triggering CPU RGBA8 fallback.
pub fn usable_bc_mip_chain(texture: &CompressedTextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {
                if size.0 < 4 || size.1 < 4 || size.0 % 4 != 0 || size.1 % 4 != 0 {
                    return Vec::new();
                }
            }
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        if texture.format.expected_bytes(size.0, size.1) != Ok(mip.data.len()) {
            if chain.is_empty() {
                return Vec::new();
            }
            break;
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

fn wgpu_bc_format(format: CompressedFormat, srgb: bool) -> Option<wgpu::TextureFormat> {
    match (format, srgb) {
        (CompressedFormat::Bc1, true) => Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
        (CompressedFormat::Bc1, false) => Some(wgpu::TextureFormat::Bc1RgbaUnorm),
        (CompressedFormat::Bc3, true) => Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb),
        (CompressedFormat::Bc3, false) => Some(wgpu::TextureFormat::Bc3RgbaUnorm),
        _ => None,
    }
}

fn compressed_format_tag(format: CompressedFormat) -> u8 {
    match format {
        CompressedFormat::Bc1 => 1,
        CompressedFormat::Bc3 => 3,
        _ => 255,
    }
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// Builds a deterministic deduplication cache key for a validated mip slice list (either RGBA8 or
/// native BC1/BC3 blocks).
pub fn texture_cache_key(
    srgb: bool,
    compressed_format: Option<CompressedFormat>,
    levels: &[(u32, u32, &[u8])],
) -> TerrainTextureCacheKey {
    let (width, height) = levels.first().map_or((0, 0), |l| (l.0, l.1));
    let fmt_tag = compressed_format.map(compressed_format_tag);
    let mut hash = FNV1A_OFFSET_BASIS;
    hash = fnv1a_update(hash, &[u8::from(srgb), fmt_tag.unwrap_or(0)]);
    hash = fnv1a_update(hash, &(levels.len() as u64).to_le_bytes());
    let mut total_bytes = 0u64;
    for &(w, h, data) in levels {
        hash = fnv1a_update(hash, &w.to_le_bytes());
        hash = fnv1a_update(hash, &h.to_le_bytes());
        hash = fnv1a_update(hash, &(data.len() as u64).to_le_bytes());
        hash = fnv1a_update(hash, data);
        total_bytes = total_bytes.saturating_add(data.len() as u64);
    }
    TerrainTextureCacheKey {
        srgb,
        compressed_format: fmt_tag,
        width,
        height,
        mip_count: levels.len(),
        total_bytes,
        content_hash: hash,
    }
}

/// Computes the deterministic [`TerrainTextureCacheKey`] for an RGBA8 [`TextureAsset`] under
/// `(max_dimension, srgb)`, or `None` if it has no usable mip chain.
pub fn rgba_texture_cache_key(
    texture: &TextureAsset,
    max_dimension: u32,
    srgb: bool,
) -> Option<TerrainTextureCacheKey> {
    let chain = mip_chain(texture, max_dimension);
    if chain.is_empty() {
        return None;
    }
    let levels: Vec<(u32, u32, &[u8])> = chain
        .iter()
        .map(|&idx| {
            let m = &texture.mips[idx];
            (m.width, m.height, m.rgba.as_slice())
        })
        .collect();
    Some(texture_cache_key(srgb, None, &levels))
}

/// Computes the deterministic [`TerrainTextureCacheKey`] for a [`CompressedTextureAsset`] uploaded
/// directly as BC1/BC3 under `(max_dimension, srgb)`, or `None` if it must fall back to RGBA8.
pub fn bc_texture_cache_key(
    texture: &CompressedTextureAsset,
    max_dimension: u32,
    srgb: bool,
) -> Option<TerrainTextureCacheKey> {
    let chain = usable_bc_mip_chain(texture, max_dimension);
    if chain.is_empty() {
        return None;
    }
    let levels: Vec<(u32, u32, &[u8])> = chain
        .iter()
        .map(|&idx| {
            let m = &texture.mips[idx];
            (m.width, m.height, m.data.as_slice())
        })
        .collect();
    Some(texture_cache_key(srgb, Some(texture.format), &levels))
}

fn upload_bc(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: CompressedFormat,
    wgpu_format: wgpu::TextureFormat,
    levels: &[(u32, u32, &[u8])],
) -> wgpu::TextureView {
    let (width, height) = levels.first().map_or((4, 4), |l| (l.0, l.1));
    let block_bytes = format.block_bytes() as u32;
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
        format: wgpu_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, &(w, h, blocks)) in levels.iter().enumerate() {
        let blocks_x = w.div_ceil(4);
        let blocks_y = h.div_ceil(4);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            blocks,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(blocks_x * block_bytes),
                rows_per_image: Some(blocks_y),
            },
            wgpu::Extent3d {
                width: blocks_x * 4,
                height: blocks_y * 4,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&Default::default())
}

enum TerrainTexUpload {
    Uploaded {
        view: Arc<wgpu::TextureView>,
        bytes: u64,
        is_bc: bool,
    },
    Reused(Arc<wgpu::TextureView>),
}

fn upload_or_reuse_rgba_terrain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut BTreeMap<TerrainTextureCacheKey, Arc<wgpu::TextureView>>,
    label: &str,
    tex: &TextureAsset,
    max_dim: u32,
    srgb: bool,
) -> Option<TerrainTexUpload> {
    let chain = mip_chain(tex, max_dim);
    if chain.is_empty() {
        return None;
    }
    let levels: Vec<(u32, u32, &[u8])> = chain
        .iter()
        .map(|&mi| {
            let m = &tex.mips[mi];
            (m.width, m.height, m.rgba.as_slice())
        })
        .collect();
    let key = texture_cache_key(srgb, None, &levels);
    if let Some(existing) = cache.get(&key) {
        return Some(TerrainTexUpload::Reused(Arc::clone(existing)));
    }
    let bytes = key.total_bytes;
    let view = Arc::new(upload_rgba(device, queue, label, &levels, srgb));
    cache.insert(key, Arc::clone(&view));
    Some(TerrainTexUpload::Uploaded {
        view,
        bytes,
        is_bc: false,
    })
}

fn upload_or_reuse_gpu_terrain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut BTreeMap<TerrainTextureCacheKey, Arc<wgpu::TextureView>>,
    label: &str,
    tex: GpuTexture,
    max_dim: u32,
    srgb: bool,
    supports_bc: bool,
) -> Option<TerrainTexUpload> {
    match tex {
        GpuTexture::Rgba(rgba) => {
            upload_or_reuse_rgba_terrain(device, queue, cache, label, &rgba, max_dim, srgb)
        }
        GpuTexture::Compressed(compressed) => {
            if supports_bc
                && let Some(wgpu_fmt) = wgpu_bc_format(compressed.format, srgb)
            {
                let chain = usable_bc_mip_chain(&compressed, max_dim);
                if !chain.is_empty() {
                    let levels: Vec<(u32, u32, &[u8])> = chain
                        .iter()
                        .map(|&mi| {
                            let m = &compressed.mips[mi];
                            (m.width, m.height, m.data.as_slice())
                        })
                        .collect();
                    let key = texture_cache_key(srgb, Some(compressed.format), &levels);
                    if let Some(existing) = cache.get(&key) {
                        return Some(TerrainTexUpload::Reused(Arc::clone(existing)));
                    }
                    let bytes = key.total_bytes;
                    let view = Arc::new(upload_bc(
                        device,
                        queue,
                        label,
                        compressed.format,
                        wgpu_fmt,
                        &levels,
                    ));
                    cache.insert(key, Arc::clone(&view));
                    return Some(TerrainTexUpload::Uploaded {
                        view,
                        bytes,
                        is_bc: true,
                    });
                }
            }
            let decoded = compressed.to_rgba().ok()?;
            upload_or_reuse_rgba_terrain(device, queue, cache, label, &decoded, max_dim, srgb)
        }
        _ => None,
    }
}

// ----------------------------------------------------------------------------------------- Terrain Lightmap Registry

/// Cooked `Engine.TerrainComponent` directional 2D lightmap (`FLightMap2D`) and optional
/// `ShadowMap2D` metadata extracted during `MaterialLibrary::prepare_terrain_textures`
/// (`UNVERIFIED` against live `Borderlands2.exe`; corroborated structurally against `Glacial_P.upk`).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLightmapInfo {
    pub lm0_path: String,
    pub lm1_path: String,
    pub shadow_path: Option<String>,
    /// `bIsShadowFactorTexture` from `ShadowMap2D` (`false` = SDF, `true` = direct linear factor).
    pub shadow_factor: bool,
    pub lm_scale_0: [f32; 3],
    pub lm_scale_1: [f32; 3],
    /// Maps terrain patch coordinates `(x, y)` to lightmap atlas UV: `uv * xy + zw`.
    pub lm_uv_scale_bias: [f32; 4],
    /// Maps terrain patch coordinates `(x, y)` to shadowmap atlas UV: `uv * xy + zw`.
    pub sh_uv_scale_bias: [f32; 4],
}

const TERRAIN_LM_REGISTRY_CAP: usize = 64;

fn terrain_lightmap_registry() -> &'static Mutex<BTreeMap<(String, usize), TerrainLightmapInfo>> {
    static REG: OnceLock<Mutex<BTreeMap<(String, usize), TerrainLightmapInfo>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Registers cooked [`TerrainLightmapInfo`] for `(mesh_name, vertex_count)` so
/// [`TerrainRenderer::from_meshes`] binds real `TerrainLightMap` textures into [`Sm3TerrainRuntime`].
pub fn register_terrain_lightmap(
    mesh_name: &str,
    vertex_count: usize,
    info: TerrainLightmapInfo,
) {
    if let Ok(mut reg) = terrain_lightmap_registry().lock() {
        if reg.len() >= TERRAIN_LM_REGISTRY_CAP
            && !reg.contains_key(&(mesh_name.to_string(), vertex_count))
            && let Some(first_key) = reg.keys().next().cloned()
        {
            reg.remove(&first_key);
        }
        reg.insert((mesh_name.to_string(), vertex_count), info);
    }
}

/// Looks up previously registered cooked [`TerrainLightmapInfo`] for `(mesh_name, vertex_count)`.
pub fn lookup_terrain_lightmap(mesh_name: &str, vertex_count: usize) -> Option<TerrainLightmapInfo> {
    terrain_lightmap_registry()
        .lock()
        .ok()
        .and_then(|reg| reg.get(&(mesh_name.to_string(), vertex_count)).cloned())
}

const TERRAIN_NRM_REGISTRY_CAP: usize = 2048;

fn terrain_layer_normal_registry() -> &'static Mutex<BTreeMap<(String, usize, usize), String>> {
    static REG: OnceLock<Mutex<BTreeMap<(String, usize, usize), String>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Registers a resolved cooked normal-map texture path for `(mesh_name, vertex_count, layer_slot)`
/// discovered from the layer's `TerrainMaterial` / `Material` graph so
/// [`TerrainRenderer::from_meshes`] binds real normal maps even when their filenames do not match
/// `<diffuse_stem>_Nrm` (e.g. `DirtySnow_Dif` paired with `WasteLandRock_Nrm`; **UNVERIFIED**).
pub fn register_terrain_layer_normal(
    mesh_name: &str,
    vertex_count: usize,
    layer_slot: usize,
    normal_path: String,
) {
    let trimmed = normal_path.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(mut reg) = terrain_layer_normal_registry().lock() {
        let key = (mesh_name.to_string(), vertex_count, layer_slot);
        if reg.len() >= TERRAIN_NRM_REGISTRY_CAP
            && !reg.contains_key(&key)
            && let Some(first_key) = reg.keys().next().cloned()
        {
            reg.remove(&first_key);
        }
        reg.insert(key, trimmed.to_string());
    }
}

/// Looks up a previously registered cooked normal-map texture path for
/// `(mesh_name, vertex_count, layer_slot)`.
pub fn lookup_terrain_layer_normal(
    mesh_name: &str,
    vertex_count: usize,
    layer_slot: usize,
) -> Option<String> {
    terrain_layer_normal_registry()
        .lock()
        .ok()
        .and_then(|reg| {
            reg.get(&(mesh_name.to_string(), vertex_count, layer_slot))
                .cloned()
        })
}

struct GpuTerrainLightmap {
    lm0_view: Arc<wgpu::TextureView>,
    lm1_view: Arc<wgpu::TextureView>,
    shadow_view: Option<Arc<wgpu::TextureView>>,
    shadow_factor: bool,
    lm_scale_0: [f32; 3],
    lm_scale_1: [f32; 3],
    lm_uv_scale_bias: [f32; 4],
    sh_uv_scale_bias: [f32; 4],
}

// ----------------------------------------------------------------------------------------- TerrainRenderer

struct GpuTerrainMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    bounds: TerrainAabb,
    chunks: Vec<TerrainChunkRange>,
    layer_group: wgpu::BindGroup,
    layer_params_buffer: wgpu::Buffer,
    normal_strengths: [f32; MAX_BLEND_LAYERS],
    layers: Vec<TerrainLayerInfo>,
    diffuse_views: [Arc<wgpu::TextureView>; MAX_BLEND_LAYERS],
    normal_views: [Arc<wgpu::TextureView>; MAX_BLEND_LAYERS],
    lightmap: Option<GpuTerrainLightmap>,
    cast_dynamic_shadow: bool,
}

#[derive(Debug, Default)]
struct TerrainCullState {
    frustum: Option<Frustum>,
    last_stats: TerrainCullStats,
}

/// Self-contained `wgpu 30.0.1` terrain renderer matching `crate::render`'s reverse-Z depth and
/// compiled D3D9 lighting pipeline, with optional live `FTerrainVertexFactory` SM3->WGSL shader
/// execution and atomic per-mesh fallback to Wave 8's `TERRAIN_SHADER`.
pub struct TerrainRenderer {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    depth_prepass_pipeline: wgpu::RenderPipeline,
    shadow_caster_pipeline: wgpu::RenderPipeline,
    dynamic_lights_pipeline: wgpu::RenderPipeline,
    frame_layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    shadow_buffer: wgpu::Buffer,
    shadow_caster_buffer: wgpu::Buffer,
    shadow_caster_group: wgpu::BindGroup,
    _fallback_shadow_tex: wgpu::Texture,
    fallback_shadow_view: wgpu::TextureView,
    fallback_shadow_sampler: wgpu::Sampler,
    frame_group: wgpu::BindGroup,
    directional_shadow_bound: bool,
    meshes: Vec<GpuTerrainMesh>,
    texture_cache: BTreeMap<TerrainTextureCacheKey, Arc<wgpu::TextureView>>,
    cull_state: Mutex<TerrainCullState>,
    stats: TerrainDrawStats,
    dynamic_light_count: usize,
    dynamic_light_spheres: Vec<([f32; 3], f32)>,
    twilight_weight: f32,
    sun_occluded: bool,
    skip_inline_fog: bool,
    raw_ue3_fog_units: bool,
    sm3_runtime: Option<Sm3TerrainRuntime>,
    sm3_shaders_enabled: bool,
    sm3_sun_active: bool,
}

impl TerrainRenderer {
    /// Uploads `meshes` and up to 4 diffuse + optional companion `*_Nrm` normal layer textures per
    /// terrain mesh for drawing into `format` colour targets with [`DEPTH_FORMAT`] reverse-Z depth.
    ///
    /// Missing or undecodable diffuse textures fall back cleanly to [`FALLBACK_LAYER_COLORS`];
    /// missing or undecodable normal textures fall back cleanly to [`FLAT_TERRAIN_NORMAL`].
    pub fn from_meshes(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
    ) -> Result<Self, TerrainDrawError> {
        Self::from_meshes_with_normals(device, queue, format, meshes, textures, &mut |_, _| None)
    }

    /// Like [`TerrainRenderer::from_meshes`], accepting GPU-native [`GpuTexture`] payloads so
    /// adapters with `TEXTURE_COMPRESSION_BC` upload compact BC1/BC3 blocks directly (4-8x less
    /// VRAM than RGBA8) while retaining clean CPU RGBA8 fallback when unsupported.
    pub fn from_meshes_with_gpu_textures(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
    ) -> Result<Self, TerrainDrawError> {
        Self::from_meshes_with_gpu_textures_and_normals(
            device,
            queue,
            format,
            meshes,
            textures,
            &mut |_, _| None,
        )
    }

    /// Like [`TerrainRenderer::from_meshes`], with an optional per-`(mesh_index, layer_slot)`
    /// explicit cooked normal-map path resolver checked before derived `*_Nrm` candidates.
    pub fn from_meshes_with_normals(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
        normal_paths: &mut dyn FnMut(usize, usize) -> Option<String>,
    ) -> Result<Self, TerrainDrawError> {
        let mut wrapped = |path: &str| textures(path).map(GpuTexture::Rgba);
        Self::from_meshes_with_gpu_textures_and_normals(
            device,
            queue,
            format,
            meshes,
            &mut wrapped,
            normal_paths,
        )
    }

    /// Full GPU-native terrain upload entry point supporting native BC1/BC3 compression,
    /// deterministic [`BTreeMap`] texture deduplication (by path and by content key), spatial
    /// chunking for frustum culling, and explicit per-layer normal-map path overrides.
    pub fn from_meshes_with_gpu_textures_and_normals(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        normal_paths: &mut dyn FnMut(usize, usize) -> Option<String>,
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
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                uniform_entry(4, wgpu::ShaderStages::FRAGMENT),
            ],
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
                tex_entry(6),
                tex_entry(7),
                tex_entry(8),
                tex_entry(9),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&layer_layout)],
            immediate_size: 0,
        });

        let depth_prepass_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("terrain depth prepass layout"),
                bind_group_layouts: &[Some(&frame_layout)],
                immediate_size: 0,
            });
        let depth_prepass_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("terrain depth prepass pipeline"),
                layout: Some(&depth_prepass_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_depth_prepass"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: TERRAIN_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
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
                fragment: None,
                multiview_mask: None,
                cache: None,
            });

        // Pass-0 directional sun shadow-caster pipeline matching `SceneRenderer`'s
        // `shadow_opaque_pipeline` (`Depth32Float`, `LessEqual`, `@group(0) @binding(0)` 64-byte
        // `light_view_proj`) with backface culling (`Face::Back`, matching terrain base pass so
        // undersides of open heightfields never occlude) and raised depth bias (`constant: 4`,
        // `slope_scale: 2.5`; UNVERIFIED) to suppress grazing-slope self-shadow acne.
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain directional shadow shader"),
            source: wgpu::ShaderSource::Wgsl(TERRAIN_SHADOW_SHADER.into()),
        });
        let shadow_caster_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("terrain shadow caster globals layout"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
            });
        let shadow_caster_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("terrain shadow caster pipeline layout"),
                bind_group_layouts: &[Some(&shadow_caster_layout)],
                immediate_size: 0,
            });
        let shadow_caster_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("terrain directional shadow caster pipeline"),
                layout: Some(&shadow_caster_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_terrain"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: TERRAIN_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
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
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 4,
                        slope_scale: 2.5,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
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
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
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

        let dynamic_lights_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("terrain sm3 additive dynamic lights pipeline"),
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
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_dynamic_lights"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::OVER,
                        }),
                        write_mask: wgpu::ColorWrites::COLOR,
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
        let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
        let lights_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain dynamic lights"),
            contents: &zero_lights,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let shadow_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain directional shadow uniforms"),
            contents: &[0u8; 80],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let shadow_caster_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain directional shadow caster globals"),
            contents: &[0u8; 64],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let shadow_caster_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain shadow caster globals bind group"),
            layout: &shadow_caster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_caster_buffer.as_entire_binding(),
            }],
        });
        let fallback_shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain fallback directional shadow depth"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let fallback_shadow_view = fallback_shadow_tex.create_view(&Default::default());
        let fallback_shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain fallback shadow sampler"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain frame bind group"),
            layout: &frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&fallback_shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&fallback_shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: shadow_buffer.as_entire_binding(),
                },
            ],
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

        // Pre-upload 1x1 neutral snow/rock fallback diffuse textures and 1x1 flat linear normal.
        let fallbacks: [Arc<wgpu::TextureView>; MAX_BLEND_LAYERS] = std::array::from_fn(|i| {
            Arc::new(upload_rgba(
                device,
                queue,
                "terrain fallback layer",
                &[(1, 1, &FALLBACK_LAYER_COLORS[i][..])],
                true,
            ))
        });
        let flat_normal = Arc::new(upload_rgba(
            device,
            queue,
            "terrain fallback flat normal",
            &[(1, 1, &FLAT_TERRAIN_NORMAL[..])],
            false,
        ));

        let max_dim = device.limits().max_texture_dimension_2d;
        let supports_bc = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let mut path_cache: BTreeMap<(String, bool), Option<Arc<wgpu::TextureView>>> =
            BTreeMap::new();
        let mut texture_cache: BTreeMap<TerrainTextureCacheKey, Arc<wgpu::TextureView>> =
            BTreeMap::new();
        let mut stats = TerrainDrawStats::default();
        let mut gpu_meshes = Vec::with_capacity(meshes.len());

        for (mesh_index, mesh) in meshes.iter().enumerate() {
            if mesh.indices.is_empty() || mesh.vertices.is_empty() {
                continue;
            }
            let vertex_bytes = pack_terrain_vertices_with_indices(&mesh.vertices, &mesh.indices)?;
            let packed_chunks = build_terrain_chunks(&mesh.vertices, &mesh.indices)?;
            check_buf("vertex", vertex_bytes.len() as u64)?;
            check_buf("index", packed_chunks.index_bytes.len() as u64)?;

            let mut slot_views: Vec<Arc<wgpu::TextureView>> = Vec::with_capacity(MAX_BLEND_LAYERS);
            let mut nrm_views: Vec<Arc<wgpu::TextureView>> = Vec::with_capacity(MAX_BLEND_LAYERS);
            let mut normal_strengths = [0.0f32; MAX_BLEND_LAYERS];

            for slot in 0..MAX_BLEND_LAYERS {
                let path = mesh
                    .layers
                    .get(slot)
                    .and_then(|l| l.diffuse_texture_path.as_deref());
                let resolved_view = match path {
                    Some(p) => {
                        let pkey = (p.to_string(), true);
                        if let Some(cached) = path_cache.get(&pkey) {
                            if let Some(v) = cached {
                                stats.textures_deduplicated += 1;
                                Some(Arc::clone(v))
                            } else {
                                None
                            }
                        } else {
                            let view = textures(p).ok().and_then(|gpu_tex| {
                                match upload_or_reuse_gpu_terrain(
                                    device,
                                    queue,
                                    &mut texture_cache,
                                    p,
                                    gpu_tex,
                                    max_dim,
                                    true,
                                    supports_bc,
                                ) {
                                    Some(TerrainTexUpload::Uploaded { view, bytes, is_bc }) => {
                                        stats.texture_bytes += bytes;
                                        stats.textures_uploaded += 1;
                                        if is_bc {
                                            stats.bc_textures_uploaded += 1;
                                        }
                                        Some(view)
                                    }
                                    Some(TerrainTexUpload::Reused(view)) => {
                                        stats.textures_deduplicated += 1;
                                        Some(view)
                                    }
                                    None => None,
                                }
                            });
                            path_cache.insert(pkey, view.clone());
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
                        slot_views.push(Arc::clone(&fallbacks[slot]));
                    }
                }

                // Resolve optional cooked normal map: explicit override first, then registered
                // cooked TerrainMaterial normal map, then derived *_Nrm candidates.
                let mut nrm_candidates: Vec<String> = Vec::new();
                if let Some(explicit) = normal_paths(mesh_index, slot)
                    && !explicit.trim().is_empty()
                {
                    nrm_candidates.push(explicit);
                }
                if let Some(registered) =
                    lookup_terrain_layer_normal(&mesh.name, mesh.vertices.len(), slot)
                    && !nrm_candidates.contains(&registered)
                {
                    nrm_candidates.push(registered);
                }
                if let Some(p) = path {
                    for cand in derive_terrain_normal_candidates(p) {
                        if !nrm_candidates.contains(&cand) {
                            nrm_candidates.push(cand);
                        }
                    }
                }
                let mut resolved_nrm: Option<Arc<wgpu::TextureView>> = None;
                for cand in &nrm_candidates {
                    let nkey = (cand.clone(), false);
                    if let Some(cached) = path_cache.get(&nkey) {
                        if let Some(v) = cached {
                            stats.textures_deduplicated += 1;
                            resolved_nrm = Some(Arc::clone(v));
                            break;
                        }
                        continue;
                    }
                    let view = textures(cand.as_str()).ok().and_then(|gpu_tex| {
                        match upload_or_reuse_gpu_terrain(
                            device,
                            queue,
                            &mut texture_cache,
                            cand.as_str(),
                            gpu_tex,
                            max_dim,
                            false,
                            supports_bc,
                        ) {
                            Some(TerrainTexUpload::Uploaded { view, bytes, is_bc }) => {
                                stats.texture_bytes += bytes;
                                stats.normal_maps_uploaded += 1;
                                if is_bc {
                                    stats.bc_textures_uploaded += 1;
                                }
                                Some(view)
                            }
                            Some(TerrainTexUpload::Reused(view)) => {
                                stats.textures_deduplicated += 1;
                                Some(view)
                            }
                            None => None,
                        }
                    });
                    path_cache.insert(nkey, view.clone());
                    if let Some(v) = view {
                        resolved_nrm = Some(v);
                        break;
                    }
                }
                match resolved_nrm {
                    Some(view) => {
                        nrm_views.push(view);
                        normal_strengths[slot] = 1.0;
                    }
                    None => {
                        nrm_views.push(Arc::clone(&flat_normal));
                    }
                }
            }

            let lightmap = lookup_terrain_lightmap(&mesh.name, mesh.vertices.len())
                .and_then(|raw| sanitize_terrain_lightmap_info(&raw))
                .and_then(|lm| {
                let mut upload_lm_tex = |path: &str, srgb: bool| -> Option<Arc<wgpu::TextureView>> {
                    let key = (path.to_string(), srgb);
                    if let Some(cached) = path_cache.get(&key) {
                        return cached.clone();
                    }
                    let view = textures(path).ok().and_then(|gpu_tex| {
                        match upload_or_reuse_gpu_terrain(
                            device,
                            queue,
                            &mut texture_cache,
                            path,
                            gpu_tex,
                            max_dim,
                            srgb,
                            supports_bc,
                        ) {
                            Some(TerrainTexUpload::Uploaded { view, bytes, .. }) => {
                                stats.texture_bytes += bytes;
                                stats.textures_uploaded += 1;
                                Some(view)
                            }
                            Some(TerrainTexUpload::Reused(view)) => {
                                stats.textures_deduplicated += 1;
                                Some(view)
                            }
                            None => None,
                        }
                    });
                    path_cache.insert(key, view.clone());
                    view
                };
                // Exact BL2 FLightMap2D decode: LightMapTexture2D (c0/c1) is sRGB-encoded (`srgb=true`),
                // while ShadowMapTexture2D SDF visibility is linear (`srgb=false`).
                let lm0_view = upload_lm_tex(&lm.lm0_path, true)?;
                let lm1_view = upload_lm_tex(&lm.lm1_path, true)?;
                let shadow_view = lm
                    .shadow_path
                    .as_deref()
                    .and_then(|p| upload_lm_tex(p, false));
                Some(GpuTerrainLightmap {
                    lm0_view,
                    lm1_view,
                    shadow_view,
                    shadow_factor: lm.shadow_factor,
                    lm_scale_0: lm.lm_scale_0,
                    lm_scale_1: lm.lm_scale_1,
                    lm_uv_scale_bias: lm.lm_uv_scale_bias,
                    sh_uv_scale_bias: lm.sh_uv_scale_bias,
                })
            });

            let layer_params_bytes = pack_layer_params_with_normals_and_lightmap(
                &mesh.layers,
                normal_strengths,
                lightmap.is_some(),
            )?;
            let layer_params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain layer params"),
                contents: &layer_params_bytes,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });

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
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&nrm_views[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&nrm_views[1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&nrm_views[2]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(&nrm_views[3]),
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
                contents: &packed_chunks.index_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });

            stats.meshes += 1;
            stats.chunks += packed_chunks.chunks.len();
            stats.vertices += mesh.vertices.len();
            stats.triangles += mesh.indices.len() / 3;
            stats.vertex_bytes += vertex_bytes.len() as u64;
            stats.index_bytes += packed_chunks.index_bytes.len() as u64;

            let diffuse_views: [Arc<wgpu::TextureView>; MAX_BLEND_LAYERS] =
                std::array::from_fn(|i| Arc::clone(&slot_views[i]));
            let normal_views: [Arc<wgpu::TextureView>; MAX_BLEND_LAYERS] =
                std::array::from_fn(|i| Arc::clone(&nrm_views[i]));

            gpu_meshes.push(GpuTerrainMesh {
                vertices,
                indices,
                bounds: packed_chunks.mesh_bounds,
                chunks: packed_chunks.chunks,
                layer_group,
                layer_params_buffer: layer_params_buf,
                normal_strengths,
                layers: mesh.layers.iter().take(MAX_BLEND_LAYERS).cloned().collect(),
                diffuse_views,
                normal_views,
                lightmap,
                cast_dynamic_shadow: mesh.cast_dynamic_shadow,
            });
        }

        let sm3_shaders_enabled = sm3_shaders_enabled_from_env();
        Ok(TerrainRenderer {
            format,
            pipeline,
            depth_prepass_pipeline,
            shadow_caster_pipeline,
            dynamic_lights_pipeline,
            frame_layout,
            frame_buffer,
            lights_buffer,
            shadow_buffer,
            shadow_caster_buffer,
            shadow_caster_group,
            _fallback_shadow_tex: fallback_shadow_tex,
            fallback_shadow_view,
            fallback_shadow_sampler,
            frame_group,
            directional_shadow_bound: false,
            meshes: gpu_meshes,
            texture_cache,
            cull_state: Mutex::new(TerrainCullState::default()),
            stats,
            dynamic_light_count: 0,
            dynamic_light_spheres: Vec::new(),
            twilight_weight: 0.0,
            sun_occluded: false,
            skip_inline_fog: format == SCENE_HDR_FORMAT,
            raw_ue3_fog_units: false,
            sm3_runtime: None,
            sm3_shaders_enabled,
            sm3_sun_active: true,
        })
    }

    /// Binds an external directional sun shadow depth map and comparison sampler (e.g. from
    /// [`crate::render::SceneRenderer`]) so terrain receives real-time dynamic sun shadows.
    pub fn set_directional_shadow_map(
        &mut self,
        device: &wgpu::Device,
        shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
    ) {
        self.frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain frame bind group (shadowed)"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.shadow_buffer.as_entire_binding(),
                },
            ],
        });
        self.directional_shadow_bound = true;
    }

    /// Unbinds any external directional sun shadow depth map, rebinding the 1x1 fallback depth
    /// texture and restoring graceful `1.0` sunlit fallback (**UNVERIFIED**).
    pub fn clear_directional_shadow_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain frame bind group"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.fallback_shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.fallback_shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.shadow_buffer.as_entire_binding(),
                },
            ],
        });
        self.directional_shadow_bound = false;
        let bytes = pack_terrain_directional_shadow_uniform(&Mat4::IDENTITY, [0.0; 4], false);
        queue.write_buffer(&self.shadow_buffer, 0, &bytes);
    }

    /// Whether an external directional sun shadow map is currently bound.
    pub fn has_directional_shadow_map(&self) -> bool {
        self.directional_shadow_bound
    }

    /// Writes the current frame's directional sun shadow-map projection matrix and parameters
    /// (`[shadow_strength, bias, inv_dim, active]`) into both the terrain shadow-receiver uniform
    /// buffer (sanitized & degrading safely to `1.0` sunlit fallback when unbound or non-finite)
    /// and the Pass-0 directional shadow-caster uniform buffer (when `shadow_view_proj` is finite).
    pub fn update_directional_shadow(
        &self,
        queue: &wgpu::Queue,
        shadow_view_proj: &Mat4,
        shadow_params: [f32; 4],
    ) {
        let bytes = pack_terrain_directional_shadow_uniform(
            shadow_view_proj,
            shadow_params,
            self.directional_shadow_bound,
        );
        queue.write_buffer(&self.shadow_buffer, 0, &bytes);
        if shadow_view_proj.is_finite() {
            let mut caster_bytes = [0u8; 64];
            let mut pos = 0usize;
            for col in &shadow_view_proj.cols {
                for &v in col {
                    caster_bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
                    pos += 4;
                }
            }
            queue.write_buffer(&self.shadow_caster_buffer, 0, &caster_bytes);
        }
    }

    /// Updates the light-space view-projection matrix used by [`Self::draw_shadow_pass`] for
    /// Pass-0 directional sun shadow casting (`UNVERIFIED`).
    pub fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        if !light_view_proj.is_finite() {
            return;
        }
        let mut bytes = [0u8; 64];
        let mut pos = 0usize;
        for col in &light_view_proj.cols {
            for &v in col {
                bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
                pos += 4;
            }
        }
        queue.write_buffer(&self.shadow_caster_buffer, 0, &bytes);
    }

    /// Returns whether uploaded terrain mesh `mesh_index` has a bound baked `FLightMap2D`.
    pub fn mesh_has_lightmap(&self, mesh_index: usize) -> bool {
        self.meshes
            .get(mesh_index)
            .is_some_and(|m| m.lightmap.is_some())
    }

    /// Returns whether uploaded terrain mesh `mesh_index` has a bound baked `ShadowMap2D`.
    pub fn mesh_has_baked_shadowmap(&self, mesh_index: usize) -> bool {
        self.meshes
            .get(mesh_index)
            .is_some_and(|m| m.lightmap.as_ref().is_some_and(|lm| lm.shadow_view.is_some()))
    }

    /// Returns whether uploaded terrain mesh `mesh_index` opts into Pass-0 dynamic shadow casting
    /// (cooked `bCastShadow && bCastDynamicShadow`).
    pub fn mesh_casts_dynamic_shadow(&self, mesh_index: usize) -> bool {
        self.meshes
            .get(mesh_index)
            .is_some_and(|m| m.cast_dynamic_shadow)
    }

    /// Number of uploaded terrain meshes with a bound baked `FLightMap2D`.
    pub fn lightmapped_mesh_count(&self) -> usize {
        self.meshes.iter().filter(|m| m.lightmap.is_some()).count()
    }

    /// Number of uploaded terrain meshes with a bound baked `ShadowMap2D`.
    pub fn baked_shadowmap_mesh_count(&self) -> usize {
        self.meshes
            .iter()
            .filter(|m| m.lightmap.as_ref().is_some_and(|lm| lm.shadow_view.is_some()))
            .count()
    }

    /// Upload statistics for the uploaded terrain meshes and layer textures.
    pub fn stats(&self) -> TerrainDrawStats {
        self.stats
    }

    /// Number of uploaded terrain meshes ready to draw.
    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    /// Number of uploaded terrain meshes opted into dynamic shadow casting
    /// (`cast_dynamic_shadow == true`).
    pub fn shadow_caster_mesh_count(&self) -> usize {
        self.meshes.iter().filter(|m| m.cast_dynamic_shadow).count()
    }

    /// Uploads up to [`crate::lighting::MAX_DYNAMIC_LIGHTS`] finite point/spot lights into the
    /// terrain renderer's GPU light buffer, returning the active light count packed.
    pub fn set_dynamic_lights(&mut self, queue: &wgpu::Queue, lights: &[DynamicLight]) -> usize {
        let (bytes, active) = pack_dynamic_lights(lights);
        queue.write_buffer(&self.lights_buffer, 0, &bytes);
        self.dynamic_light_count = active;
        extract_terrain_light_spheres(&bytes, active, &mut self.dynamic_light_spheres);
        active
    }

    /// Uploads up to `max_lights` finite point/spot lights into the terrain renderer's GPU light
    /// buffer, returning the active light count packed.
    pub fn set_dynamic_lights_capped(
        &mut self,
        queue: &wgpu::Queue,
        lights: &[DynamicLight],
        max_lights: usize,
    ) -> usize {
        let (bytes, active) = pack_dynamic_lights_capped(lights, max_lights);
        queue.write_buffer(&self.lights_buffer, 0, &bytes);
        self.dynamic_light_count = active;
        extract_terrain_light_spheres(&bytes, active, &mut self.dynamic_light_spheres);
        active
    }

    /// Writes an already-packed [`LIGHTS_BUFFER_BYTES`]-byte dynamic light buffer (e.g. from
    /// [`crate::render::SceneRenderer`]'s frustum-culled light pass) directly onto the GPU.
    pub fn write_dynamic_lights_packed(
        &mut self,
        queue: &wgpu::Queue,
        packed_bytes: &[u8],
        active_count: usize,
    ) {
        if packed_bytes.len() == LIGHTS_BUFFER_BYTES as usize {
            queue.write_buffer(&self.lights_buffer, 0, packed_bytes);
            self.dynamic_light_count = active_count;
            extract_terrain_light_spheres(
                packed_bytes,
                active_count,
                &mut self.dynamic_light_spheres,
            );
        }
    }

    /// Number of active dynamic point/spot lights currently uploaded to the terrain GPU buffer.
    pub fn dynamic_light_count(&self) -> usize {
        self.dynamic_light_count
    }

    /// Sets the twilight near-fog blue-excess guard weight (`0.0..=1.0`; `0.0` is bit-invariant).
    pub fn set_twilight_weight(&mut self, weight: f32) {
        self.twilight_weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Current twilight near-fog guard weight (`0.0..=1.0`).
    pub fn twilight_weight(&self) -> f32 {
        self.twilight_weight
    }

    /// Enables or disables the indoor/sun-occluded `SkyLight` bleed guard in fallback `fs_main`
    /// (`UNVERIFIED`, matching Wave 9B's `render/shaders.rs` and `bsp_draw.rs`).
    pub fn set_sun_occluded(&mut self, occluded: bool) {
        self.sun_occluded = occluded;
    }

    /// Whether the indoor/sun-occluded `SkyLight` bleed guard is enabled for fallback `fs_main`.
    pub fn sun_occluded(&self) -> bool {
        self.sun_occluded
    }

    /// Controls whether inline fragment-shader height fog is skipped during fallback `fs_main`
    /// shading. Defaults to `true` on [`SCENE_HDR_FORMAT`] (`Rgba16Float`) targets composed ahead
    /// of Pass 4 `fullscreen_height_fog` (preventing double-fogging in live `--play`), and `false`
    /// on standalone 8-bit SDR targets.
    pub fn set_skip_inline_fog(&mut self, skip: bool) {
        self.skip_inline_fog = skip;
    }

    /// Whether inline fragment-shader height fog is currently skipped for Pass 2 HDR radiance output.
    pub fn skip_inline_fog(&self) -> bool {
        self.skip_inline_fog
    }

    /// Controls whether exponential height fog uses raw UE3 `ExponentialHeightFogComponent` units
    /// (`density * 0.001`, `height_falloff * 0.001`, `exp2`) matching `render/shaders.rs`.
    pub fn set_raw_ue3_fog_units(&mut self, raw: bool) {
        self.raw_ue3_fog_units = raw;
    }

    /// Whether exponential height fog uses raw UE3 `ExponentialHeightFogComponent` `exp2` units.
    pub fn raw_ue3_fog_units(&self) -> bool {
        self.raw_ue3_fog_units
    }

    /// Writes `camera`, `lighting`, and this renderer's twilight weight into the GPU frame uniform
    /// buffer after validating all floats are finite.
    pub fn update_uniforms(
        &self,
        queue: &wgpu::Queue,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<(), TerrainDrawError> {
        self.update_uniforms_with_twilight(queue, camera, lighting, self.twilight_weight)
    }

    /// Writes `camera`, `lighting`, and an explicit `twilight_weight` (`0.0..=1.0`) into the GPU
    /// frame uniform buffer and extracts the camera's clip-space frustum planes so subsequent
    /// [`TerrainRenderer::draw_prepared`] calls automatically frustum-cull per terrain chunk.
    pub fn update_uniforms_with_twilight(
        &self,
        queue: &wgpu::Queue,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
        twilight_weight: f32,
    ) -> Result<(), TerrainDrawError> {
        let bytes = pack_frame_uniforms_with_options(
            camera,
            lighting,
            TerrainFrameFogOptions {
                twilight_weight,
                sun_occluded: self.sun_occluded,
                raw_ue3_units: self.raw_ue3_fog_units,
                skip_inline_fog: self.skip_inline_fog,
                camera_forward_override: None,
            },
        )?;
        queue.write_buffer(&self.frame_buffer, 0, &bytes);
        let frustum = extract_frustum(&camera.view_proj);
        if let Ok(mut state) = self.cull_state.lock() {
            state.frustum = Some(frustum);
        }
        Ok(())
    }

    /// Binds live BL2 `FTerrainVertexFactory` SM3->WGSL shaders to uploaded terrain meshes using
    /// `library` and optional per-`(mesh_index, layer_index)` [`Sm3MaterialData`] metadata.
    ///
    /// Atomic per-mesh fallback: any terrain mesh whose layers fail to resolve or validate stays
    /// on Wave 8's `TERRAIN_SHADER`.
    #[allow(clippy::too_many_arguments)]
    pub fn bind_sm3_shaders<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        library: &Sm3ShaderLibrary,
        layer_sm3_data: Option<&[Vec<Option<Sm3MaterialData>>]>,
        fallbacks: &Sm3FallbackViews<'_>,
        resolve_tex_view: F,
    ) -> Sm3TerrainBindStats
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let mut mesh_inputs: Vec<Vec<Sm3TerrainLayerInput<'_>>> =
            Vec::with_capacity(self.meshes.len());
        for (mi, mesh) in self.meshes.iter().enumerate() {
            let mut layers_in = Vec::with_capacity(mesh.layers.len().min(MAX_BLEND_LAYERS));
            for (slot_idx, layer) in mesh.layers.iter().take(MAX_BLEND_LAYERS).enumerate() {
                let sm3_data = layer_sm3_data
                    .and_then(|all| all.get(mi))
                    .and_then(|ml| ml.get(slot_idx))
                    .and_then(Option::as_ref);
                let (lm0_view, lm1_view, shadow_view, shadow_factor, lm_s0, lm_s1, lm_uv, sh_uv) =
                    match mesh.lightmap.as_ref() {
                        Some(lm) => (
                            Some(lm.lm0_view.as_ref()),
                            Some(lm.lm1_view.as_ref()),
                            lm.shadow_view.as_deref(),
                            lm.shadow_factor,
                            lm.lm_scale_0,
                            lm.lm_scale_1,
                            lm.lm_uv_scale_bias,
                            lm.sh_uv_scale_bias,
                        ),
                        None => (
                            None,
                            None,
                            None,
                            true,
                            [1.0, 1.0, 1.0],
                            [1.0, 1.0, 1.0],
                            [1.0, 1.0, 0.0, 0.0],
                            [1.0, 1.0, 0.0, 0.0],
                        ),
                    };
                layers_in.push(Sm3TerrainLayerInput {
                    slot: slot_idx as u32,
                    material_path: layer.material_path.as_deref(),
                    terrain_material_path: layer.terrain_material_path.as_deref(),
                    diffuse_path: layer.diffuse_texture_path.as_deref(),
                    sm3_data,
                    uv_scale: layer.uv.scale,
                    uv_pan: layer.uv.pan,
                    uv_rotation_deg: layer.uv.rotation_deg,
                    diffuse_view: &mesh.diffuse_views[slot_idx],
                    normal_view: &mesh.normal_views[slot_idx],
                    lm0_view,
                    lm1_view,
                    shadow_view,
                    shadow_factor,
                    lightmap_scale_0: lm_s0,
                    lightmap_scale_1: lm_s1,
                    lm_uv_scale_bias: lm_uv,
                    sh_uv_scale_bias: sh_uv,
                });
            }
            mesh_inputs.push(layers_in);
        }
        let runtime = Sm3TerrainRuntime::build(
            device,
            queue,
            library,
            self.format,
            DEPTH_FORMAT,
            FRONT_FACE,
            TERRAIN_VERTEX_BYTES as u64,
            &mesh_inputs,
            fallbacks,
            resolve_tex_view,
        );
        let stats = runtime.stats.clone();
        for (mi, mesh) in self.meshes.iter().enumerate() {
            if let Some(per_layer_lm) = runtime.mesh_layer_has_lightmap(mi)
                && let Ok(bytes) = pack_layer_params_with_normals_and_layer_lightmaps(
                    &mesh.layers,
                    mesh.normal_strengths,
                    per_layer_lm,
                )
            {
                queue.write_buffer(&mesh.layer_params_buffer, 0, &bytes);
            }
        }
        self.sm3_runtime = Some(runtime);
        stats
    }

    /// Enables or disables live `FTerrainVertexFactory` SM3->WGSL shader execution when bound.
    pub fn set_sm3_shaders_enabled(&mut self, enabled: bool) {
        self.sm3_shaders_enabled = enabled;
    }

    /// Whether live `FTerrainVertexFactory` SM3->WGSL shaders are actively executing on terrain.
    pub fn sm3_shaders_enabled(&self) -> bool {
        self.sm3_shaders_enabled
            && self
                .sm3_runtime
                .as_ref()
                .is_some_and(|r| r.stats.bound_meshes > 0)
    }

    /// Returns terrain SM3 binding statistics if [`TerrainRenderer::bind_sm3_shaders`] has run.
    pub fn sm3_runtime_stats(&self) -> Option<&Sm3TerrainBindStats> {
        self.sm3_runtime.as_ref().map(|r| &r.stats)
    }

    /// Updates per-frame SM3 terrain vertex-adapter globals and PS constant buffers.
    pub fn update_sm3_uniforms(&mut self, queue: &wgpu::Queue, frame: &Sm3FrameUniforms) {
        let sun_peak = frame
            .sun_color[0]
            .max(frame.sun_color[1])
            .max(frame.sun_color[2]);
        self.sm3_sun_active = sun_peak.is_finite() && sun_peak > 1e-4;
        if let Some(ref mut sm3) = self.sm3_runtime {
            sm3.update_uniforms(queue, frame);
        }
    }

    /// Rebinds `LightAttenuationTexture` across bound SM3 terrain AdditiveSun passes on resize.
    pub fn rebind_sm3_light_attenuation(
        &mut self,
        device: &wgpu::Device,
        light_attenuation_view: &wgpu::TextureView,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        match self.sm3_runtime.as_mut() {
            Some(sm3) => sm3.rebind_light_attenuation(
                device,
                light_attenuation_view,
                repeat_sampler,
                clamp_sampler,
            ),
            None => true,
        }
    }

    /// Draws all shadow-casting terrain meshes (`cast_dynamic_shadow == true`) into a
    /// caller-owned Pass-0 `Depth32Float` directional sun shadow render pass using the
    /// light-space projection last written by [`Self::set_shadow_caster_view_proj`] or
    /// [`Self::update_directional_shadow`] so opt-in snow hills and ridges cast shadows onto
    /// valleys, NPCs, enemies, and props (`UNVERIFIED`).
    ///
    /// Meshes with `cast_dynamic_shadow == false` (cooked `bCastDynamicShadow = False`) are
    /// skipped. Delegates to [`Self::draw_shadow_pass_with_frustum`] with `None` (no frustum cull).
    pub fn draw_shadow_pass<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        let _ = self.draw_shadow_pass_with_frustum(pass, None);
    }

    /// Like [`Self::draw_shadow_pass`], culling out-of-frustum shadow-caster terrain meshes and
    /// chunks against `shadow_frustum` (orthographic light-space frustum) and returning the number
    /// of chunks drawn (`UNVERIFIED` host hot-path optimization).
    pub fn draw_shadow_pass_with_frustum<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        shadow_frustum: Option<&Frustum>,
    ) -> usize {
        if self.shadow_caster_mesh_count() == 0 {
            return 0;
        }
        let mut pipe_bound = false;
        let mut drawn_chunks = 0usize;
        for mesh in &self.meshes {
            if !mesh.cast_dynamic_shadow {
                continue;
            }
            if let Some(f) = shadow_frustum
                && !mesh.bounds.intersects_frustum(f)
            {
                continue;
            }
            let mut mesh_bound = false;
            for ch in &mesh.chunks {
                if let Some(f) = shadow_frustum
                    && !ch.bounds.intersects_frustum(f)
                {
                    continue;
                }
                if !pipe_bound {
                    pass.set_pipeline(&self.shadow_caster_pipeline);
                    pass.set_bind_group(0, &self.shadow_caster_group, &[]);
                    pipe_bound = true;
                }
                if !mesh_bound {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    mesh_bound = true;
                }
                let end = ch.first_index.saturating_add(ch.index_count);
                pass.draw_indexed(ch.first_index..end, 0, 0..1);
                drawn_chunks += 1;
            }
        }
        drawn_chunks
    }

    /// Convenience helper that writes `light_view_proj`, opens a depth-only `Depth32Float`
    /// directional shadow render pass on `shadow_depth_view` (`Clear(1.0)` when `clear` is `true`,
    /// otherwise `Load`), and draws all frustum-visible shadow-casting terrain chunks via
    /// [`Self::draw_shadow_pass_with_frustum`] (`UNVERIFIED`).
    pub fn draw_shadow_pass_into(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        shadow_depth_view: &wgpu::TextureView,
        light_view_proj: &Mat4,
        clear: bool,
    ) {
        if self.meshes.is_empty()
            || (self.shadow_caster_mesh_count() == 0 && !clear)
            || !light_view_proj.is_finite()
        {
            return;
        }
        self.set_shadow_caster_view_proj(queue, light_view_proj);
        let shadow_frustum = extract_frustum(light_view_proj);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("terrain directional shadow pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: shadow_depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(1.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let _ = self.draw_shadow_pass_with_frustum(&mut pass, Some(&shadow_frustum));
    }

    /// Draws the additive dynamic point/spot light pass (`fs_dynamic_lights`) across all
    /// frustum-visible terrain chunks that intersect at least one active dynamic light sphere,
    /// using `CompareFunction::Equal` against the active depth buffer and skipping
    /// `is_static_baked` lights on lightmapped terrain meshes (`UNVERIFIED`).
    pub fn draw_dynamic_lights_pass<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        if self.meshes.is_empty()
            || self.dynamic_light_count == 0
            || self.dynamic_light_spheres.is_empty()
        {
            return;
        }
        let frustum = self.cull_state.lock().ok().and_then(|s| s.frustum);
        let mut pipe_bound = false;
        for mesh in &self.meshes {
            if let Some(f) = frustum.as_ref()
                && !mesh.bounds.intersects_frustum(f)
            {
                continue;
            }
            if !mesh.bounds.intersects_any_sphere(&self.dynamic_light_spheres) {
                continue;
            }
            let mut mesh_bound = false;
            for ch in &mesh.chunks {
                if let Some(f) = frustum.as_ref()
                    && !ch.bounds.intersects_frustum(f)
                {
                    continue;
                }
                if !ch.bounds.intersects_any_sphere(&self.dynamic_light_spheres) {
                    continue;
                }
                if !pipe_bound {
                    pass.set_pipeline(&self.dynamic_lights_pipeline);
                    pass.set_bind_group(0, &self.frame_group, &[]);
                    pipe_bound = true;
                }
                if !mesh_bound {
                    pass.set_bind_group(1, &mesh.layer_group, &[]);
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    mesh_bound = true;
                }
                let end = ch.first_index.saturating_add(ch.index_count);
                pass.draw_indexed(ch.first_index..end, 0, 0..1);
            }
        }
    }

    /// Draws all frustum-visible terrain chunks into a vertex-only reverse-Z depth pre-pass so
    /// screen-space `LightAttenuationTexture` CSM shadow resolution covers terrain pixels too.
    pub fn draw_depth_prepass<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        if self.meshes.is_empty() {
            return;
        }
        let frustum = self.cull_state.lock().ok().and_then(|s| s.frustum);
        let mut pipe_bound = false;
        for mesh in &self.meshes {
            if let Some(f) = frustum.as_ref()
                && !mesh.bounds.intersects_frustum(f)
            {
                continue;
            }
            let mut mesh_bound = false;
            for ch in &mesh.chunks {
                if let Some(f) = frustum.as_ref()
                    && !ch.bounds.intersects_frustum(f)
                {
                    continue;
                }
                if !pipe_bound {
                    pass.set_pipeline(&self.depth_prepass_pipeline);
                    pass.set_bind_group(0, &self.frame_group, &[]);
                    pipe_bound = true;
                }
                if !mesh_bound {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    mesh_bound = true;
                }
                let end = ch.first_index.saturating_add(ch.index_count);
                pass.draw_indexed(ch.first_index..end, 0, 0..1);
            }
        }
    }

    /// Draws all frustum-visible terrain chunks into `pass` using the uniforms and frustum last
    /// written by [`TerrainRenderer::update_uniforms`] or
    /// [`TerrainRenderer::update_uniforms_with_twilight`].
    pub fn draw_prepared<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        let frustum = self.cull_state.lock().ok().and_then(|s| s.frustum);
        let _ = self.draw_prepared_with_frustum(pass, frustum.as_ref());
    }

    /// Draws terrain chunks intersecting `frustum` (or all chunks when `frustum` is `None`),
    /// performing two-level hierarchical culling (mesh AABB -> per-chunk AABB) and recording
    /// [`TerrainCullStats`].
    pub fn draw_prepared_with_frustum<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        frustum: Option<&Frustum>,
    ) -> TerrainCullStats {
        let total_chunks: usize = self.meshes.iter().map(|m| m.chunks.len()).sum();
        let mut cull = TerrainCullStats {
            total_meshes: self.meshes.len(),
            total_chunks,
            ..TerrainCullStats::default()
        };
        if self.meshes.is_empty() {
            if let Ok(mut state) = self.cull_state.lock() {
                state.last_stats = cull;
            }
            return cull;
        }
        let sm3_active = if self.sm3_shaders_enabled {
            self.sm3_runtime.as_ref()
        } else {
            None
        };
        let mut wave8_pipeline_bound = false;
        let mut visible_masked: Vec<(std::ops::Range<u32>, u8)> = Vec::new();
        let mut visible_lit_ranges: Vec<std::ops::Range<u32>> = Vec::new();
        let has_dyn_lights =
            self.dynamic_light_count > 0 && !self.dynamic_light_spheres.is_empty();
        for (mesh_idx, mesh) in self.meshes.iter().enumerate() {
            if let Some(f) = frustum
                && !mesh.bounds.intersects_frustum(f)
            {
                cull.culled_meshes += 1;
                cull.culled_chunks += mesh.chunks.len();
                for ch in &mesh.chunks {
                    cull.culled_triangles += u64::from(ch.index_count / 3);
                }
                continue;
            }
            if let Some(sm3) = sm3_active
                && sm3.has_mesh(mesh_idx)
            {
                visible_masked.clear();
                visible_lit_ranges.clear();
                let mesh_hits_lights =
                    has_dyn_lights && mesh.bounds.intersects_any_sphere(&self.dynamic_light_spheres);
                for ch in &mesh.chunks {
                    let tris = u64::from(ch.index_count / 3);
                    if let Some(f) = frustum
                        && !ch.bounds.intersects_frustum(f)
                    {
                        cull.culled_chunks += 1;
                        cull.culled_triangles += tris;
                        continue;
                    }
                    let end = ch.first_index.saturating_add(ch.index_count);
                    let range = ch.first_index..end;
                    if mesh_hits_lights && ch.bounds.intersects_any_sphere(&self.dynamic_light_spheres)
                    {
                        visible_lit_ranges.push(range.clone());
                    }
                    visible_masked.push((range, ch.active_layer_mask));
                    cull.drawn_chunks += 1;
                    cull.drawn_triangles += tris;
                }
                if !visible_masked.is_empty() {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    let _ = sm3.draw_mesh_masked(
                        pass,
                        mesh_idx,
                        &visible_masked,
                        self.sm3_sun_active,
                    );
                    if !visible_lit_ranges.is_empty() {
                        pass.set_pipeline(&self.dynamic_lights_pipeline);
                        pass.set_bind_group(0, &self.frame_group, &[]);
                        pass.set_bind_group(1, &mesh.layer_group, &[]);
                        for range in &visible_lit_ranges {
                            pass.draw_indexed(range.clone(), 0, 0..1);
                        }
                    }
                    wave8_pipeline_bound = false;
                    cull.drawn_meshes += 1;
                } else {
                    cull.culled_meshes += 1;
                }
                continue;
            }

            let mut mesh_bound = false;
            for ch in &mesh.chunks {
                let tris = u64::from(ch.index_count / 3);
                if let Some(f) = frustum
                    && !ch.bounds.intersects_frustum(f)
                {
                    cull.culled_chunks += 1;
                    cull.culled_triangles += tris;
                    continue;
                }
                if !wave8_pipeline_bound {
                    pass.set_pipeline(&self.pipeline);
                    pass.set_bind_group(0, &self.frame_group, &[]);
                    wave8_pipeline_bound = true;
                }
                if !mesh_bound {
                    pass.set_bind_group(1, &mesh.layer_group, &[]);
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    mesh_bound = true;
                }
                let end = ch.first_index.saturating_add(ch.index_count);
                pass.draw_indexed(ch.first_index..end, 0, 0..1);
                cull.drawn_chunks += 1;
                cull.drawn_triangles += tris;
            }
            if mesh_bound {
                cull.drawn_meshes += 1;
            } else {
                cull.culled_meshes += 1;
            }
        }
        if let Ok(mut state) = self.cull_state.lock() {
            state.last_stats = cull;
        }
        cull
    }

    /// Updates frame uniforms and draws all frustum-visible terrain chunks into `pass`.
    pub fn draw<'pass>(
        &'pass self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'pass>,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<(), TerrainDrawError> {
        let _ = self.draw_frustum_culled(queue, pass, camera, lighting)?;
        Ok(())
    }

    /// Updates frame uniforms, draws all frustum-visible terrain chunks into `pass`, and returns
    /// the frame's [`TerrainCullStats`].
    pub fn draw_frustum_culled<'pass>(
        &'pass self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'pass>,
        camera: &TerrainCameraUniform,
        lighting: &TerrainLightingUniform,
    ) -> Result<TerrainCullStats, TerrainDrawError> {
        self.update_uniforms(queue, camera, lighting)?;
        let frustum = extract_frustum(&camera.view_proj);
        Ok(self.draw_prepared_with_frustum(pass, Some(&frustum)))
    }

    /// Evaluates hierarchical frustum culling against all uploaded terrain meshes and chunks
    /// without recording GPU draw calls (pure CPU telemetry/testing helper).
    pub fn cull_against_frustum(&self, frustum: &Frustum) -> TerrainCullStats {
        let total_chunks: usize = self.meshes.iter().map(|m| m.chunks.len()).sum();
        let mut cull = TerrainCullStats {
            total_meshes: self.meshes.len(),
            total_chunks,
            ..TerrainCullStats::default()
        };
        for mesh in &self.meshes {
            if !mesh.bounds.intersects_frustum(frustum) {
                cull.culled_meshes += 1;
                cull.culled_chunks += mesh.chunks.len();
                for ch in &mesh.chunks {
                    cull.culled_triangles += u64::from(ch.index_count / 3);
                }
                continue;
            }
            let mut any_visible = false;
            for ch in &mesh.chunks {
                let tris = u64::from(ch.index_count / 3);
                if ch.bounds.intersects_frustum(frustum) {
                    any_visible = true;
                    cull.drawn_chunks += 1;
                    cull.drawn_triangles += tris;
                } else {
                    cull.culled_chunks += 1;
                    cull.culled_triangles += tris;
                }
            }
            if any_visible {
                cull.drawn_meshes += 1;
            } else {
                cull.culled_meshes += 1;
            }
        }
        cull
    }

    /// Frustum-culling counts recorded on the most recent draw call.
    pub fn last_cull_stats(&self) -> TerrainCullStats {
        self.cull_state
            .lock()
            .map(|s| s.last_stats)
            .unwrap_or_default()
    }

    /// Total number of spatial terrain chunks across all uploaded terrain meshes.
    pub fn chunk_count(&self) -> usize {
        self.stats.chunks
    }

    /// Tight world-space AABBs for every uploaded terrain mesh.
    pub fn mesh_bounds(&self) -> Vec<TerrainAabb> {
        self.meshes.iter().map(|m| m.bounds).collect()
    }

    /// Tight world-space AABBs for every uploaded spatial terrain chunk.
    pub fn chunk_bounds(&self) -> Vec<TerrainAabb> {
        self.meshes
            .iter()
            .flat_map(|m| m.chunks.iter().map(|c| c.bounds))
            .collect()
    }

    /// Number of unique GPU texture views held in the renderer's deduplication cache.
    pub fn texture_cache_len(&self) -> usize {
        self.texture_cache.len()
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

#[cfg(test)]
mod compiled_shader_tests {
    use super::*;
    use crate::camera::FlyCamera;
    use crate::executor::block_on;
    use crate::lighting::DynamicLight;
    use ow_assets::terrain::{
        TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
        decode_terrain_mesh,
    };
    use ow_core::units::Rotator;
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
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
        let errors = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn solid_tex(name: &str, rgba: [u8; 4]) -> TextureAsset {
        let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_A8R8G8B8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[2]));
        for size in [2u32, 1] {
            let bytes = size * size * 4;
            payload.extend(words(&[0, bytes, bytes, 0]));
            for _ in 0..(size * size) {
                payload.extend_from_slice(&bgra);
            }
            payload.extend(words(&[size, size]));
        }
        b.add_export(class, name, payload);
        let package = Package::from_decoded(Default::default(), "tex".into(), b.build()).unwrap();
        ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
            .unwrap()
    }

    fn synthetic_quad_terrain(
        positions: [[f32; 3]; 4],
        normal: [f32; 3],
        diffuse_path: &str,
    ) -> TerrainMesh {
        // Construct a valid base TerrainMesh via the public decoder, then populate synthetic quad.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
        let tref = b.add_export(cls_terrain, "Terrain_SynthQuad", Vec::new());
        let mut p = vec![0u8; TERRAIN_PREFIX];
        p.extend(b.int_tag("NumPatchesX", 1));
        p.extend(b.int_tag("NumPatchesY", 1));
        p.extend(b.none());
        p.extend(4u32.to_le_bytes());
        for _ in 0..4 {
            p.extend(32768u16.to_le_bytes());
        }
        p.extend(4u32.to_le_bytes());
        p.extend_from_slice(&[0u8; 4]);
        b.set_payload(tref, p);
        let pkg = Package::from_decoded(Default::default(), "synth_quad".into(), b.build()).unwrap();
        let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();

        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let vertices = (0..4)
            .map(|i| TerrainVertex {
                position: positions[i],
                normal,
                uv: uvs[i],
                layer_weights: [1.0, 0.0, 0.0, 0.0],
                layer_indices: [0, 0, 0, 0],
            })
            .collect();
        let mut layer = TerrainLayerInfo::new(0, "SynthLayer", TerrainUvMapping::default());
        layer.diffuse_texture_path = Some(diffuse_path.to_string());
        mesh.vertices = vertices;
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        mesh.layers = vec![layer];
        mesh
    }

    fn dark_lighting() -> TerrainLightingUniform {
        TerrainLightingUniform {
            sun_direction: [0.0, 0.0, 1.0],
            sun_color: [0.0, 0.0, 0.0],
            sky_upper: [0.0, 0.0, 0.0],
            sky_lower: [0.0, 0.0, 0.0],
            exposure: 1.0,
            fog_color: [0.0, 0.0, 0.0],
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
            rim_color: None,
        }
    }

    #[test]
    fn terrain_wgsl_shader_compiled_d3d9_parity_and_layout() {
        // Compiled D3D9 quadratic SkyLight, indoor sun_occluded guard, dynamic lights with
        // is_static_baked skip on lightmapped terrain, disjoint-slab 1/ln(2) fog, Pass-0 shadow
        // caster, and *_Nrm bindings.
        assert!(TERRAIN_SHADER.contains("let n_up = 0.5 * unit_n.z + 0.5;"));
        assert!(TERRAIN_SHADER.contains("let w_up = n_up * n_up;"));
        assert!(TERRAIN_SHADER.contains("let w_down = n_down * n_down;"));
        assert!(TERRAIN_SHADER.contains("let sky_hemi_lm = w_up * frame.sky_upper_fog_max.rgb + w_down * frame.sky_lower.rgb;"));
        assert!(TERRAIN_SHADER.contains("let sun_occluded = frame.fog2_extra.w > 0.5;"));
        assert!(TERRAIN_SHADER.contains("struct GpuLight"));
        assert!(TERRAIN_SHADER.contains("struct LightBuffer"));
        assert!(TERRAIN_SHADER.contains("@group(0) @binding(1) var<uniform> dynamic_lights: LightBuffer;"));
        assert!(TERRAIN_SHADER.contains("sample_terrain_directional_shadow("));
        assert!(TERRAIN_SHADER.contains("let eff_shadow_strength = clamp(shadow_u.shadow_params.x, 0.0, 1.0) * static_weight;"));
        assert!(TERRAIN_SHADER.contains("let base_pass = clamp(safe_albedo * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
        assert!(TERRAIN_SHADER.contains("var lit = clamp(base_pass + safe_albedo * additive_light, vec3<f32>(0.0), vec3<f32>(16.0));"));
        assert!(TERRAIN_SHADER.contains("clamp(diffuse_add, vec3<f32>(0.0), vec3<f32>(16.0))"));
        assert!(TERRAIN_SHADER.contains("const INV_LN2: f32 = 1.44269504;"));
        assert!(TERRAIN_SHADER.contains("fn eval_classic_slab_transmittance("));
        assert!(TERRAIN_SHADER.contains("if (has_lm && is_static_baked)"));
        assert!(TERRAIN_SHADER.contains("@group(1) @binding(6) var layer_nrm_0: texture_2d<f32>;"));
        assert!(TERRAIN_SHADER.contains("fn perturb_terrain_normal("));
        assert!(TERRAIN_SHADOW_SHADER.contains("fn vs_shadow_terrain("));

        // Zero legacy Blinn-Phong ndoth, zero invented Fresnel matte snow/rock specular,
        // zero legacy SLAB_TAPER_RATE / HDR-blue fog guard, zero fake rim, zero harsh 3.2 bump.
        assert!(!TERRAIN_SHADER.contains("ndoth"));
        assert!(!TERRAIN_SHADER.contains("fresnel_schlick"));
        assert!(!TERRAIN_SHADER.contains("spec_total"));
        assert!(!TERRAIN_SHADER.contains("SLAB_TAPER_RATE"));
        assert!(!TERRAIN_SHADER.contains("hdr_blue_fog"));
        assert!(!TERRAIN_SHADER.contains("rim_term"));
        assert!(!TERRAIN_SHADER.contains("rim_base"));
        assert!(!TERRAIN_SHADER.contains("sun_rim_weight"));
        assert!(!TERRAIN_SHADER.contains("3.2 * bump_fade"));
    }

    #[test]
    fn terrain_normal_candidates_and_uniform_packing_with_twilight_and_normals() {
        assert_eq!(
            derive_terrain_normal_candidates("Pkg.Grp.SnowRock_Dif"),
            vec!["Pkg.Grp.SnowRock_Nrm", "Pkg.Grp.SnowRock_Norm"]
        );
        assert_eq!(
            derive_terrain_normal_candidates("Pkg.Grp.Dirt_Diff"),
            vec!["Pkg.Grp.Dirt_Nrm", "Pkg.Grp.Dirt_Norm"]
        );
        assert_eq!(
            derive_terrain_normal_candidates("Ground_D"),
            vec!["Ground_Nrm", "Ground_N"]
        );
        assert_eq!(
            derive_terrain_normal_candidates("PlainTile"),
            vec!["PlainTile_Nrm"]
        );
        assert!(derive_terrain_normal_candidates("   ").is_empty());

        let cam = TerrainCameraUniform {
            view_proj: Mat4::IDENTITY,
            camera_pos: [10.0, 20.0, 30.0],
        };
        let lighting = TerrainLightingUniform::viewer();
        let default_bytes = pack_frame_uniforms(&cam, &lighting).unwrap();
        assert_eq!(read_f32_le(&default_bytes, 232), 0.0);

        let tw_bytes = pack_frame_uniforms_with_twilight(&cam, &lighting, 0.75).unwrap();
        assert!((read_f32_le(&tw_bytes, 232) - 0.75).abs() < 1e-6);
        assert!(matches!(
            pack_frame_uniforms_with_twilight(&cam, &lighting, f32::NAN),
            Err(TerrainDrawError::NonFiniteData(_))
        ));

        let layers = [TerrainLayerInfo::new(0, "L0", TerrainUvMapping::default())];
        let no_nrm = pack_layer_params(&layers).unwrap();
        assert_eq!(read_f32_le(&no_nrm, 72), 0.0);
        let with_nrm = pack_layer_params_with_normals(&layers, [1.0, 0.5, 0.0, 0.0]).unwrap();
        assert_eq!(read_f32_le(&with_nrm, 72), 1.0);
        assert_eq!(read_f32_le(&with_nrm, 88), 0.5);
        assert!(matches!(
            pack_layer_params_with_normals(&layers, [-0.5, 0.0, 0.0, 0.0]),
            Err(TerrainDrawError::NonFiniteData(_))
        ));
    }

    #[test]
    fn terrain_gpu_compiled_d3d9_quadratic_skylight_zero_rim_phong_dynamic_lights_and_normals() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        // 1. Vertical terrain quad at X = 200 facing -X (normal = [-1, 0, 0], so N.z = 0.0).
        //    CCW winding facing -X camera at origin looking along +X.
        let wall_mesh = synthetic_quad_terrain(
            [
                [200.0, -150.0, -150.0],
                [200.0, 150.0, -150.0],
                [200.0, 150.0, 150.0],
                [200.0, -150.0, 150.0],
            ],
            [-1.0, 0.0, 0.0],
            "SynthWhite_Dif",
        );
        let mut white_tex = |path: &str| -> Result<TextureAsset, String> {
            match path {
                "SynthWhite_Dif" => Ok(solid_tex(path, [255, 255, 255, 255])),
                other => Err(format!("absent {other}")),
            }
        };
        let mut wall_renderer = TerrainRenderer::from_meshes(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            std::slice::from_ref(&wall_mesh),
            &mut white_tex,
        )
        .unwrap();
        assert_eq!(wall_renderer.stats().normal_maps_uploaded, 0);

        let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = cam.view_projection(32, 32).unwrap();
        let cam_u = TerrainCameraUniform {
            view_proj: vp,
            camera_pos: [0.0, 0.0, 0.0],
        };

        // (a) Quadratic SkyLight at N.z = 0: w_up = 0.25, w_down = 0.25 -> 0.5 * 0.6 = 0.30 linear
        //     (~149 sRGB), strictly lower than linear hemisphere 0.60 (~177 sRGB after shoulder).
        let mut sky_only = dark_lighting();
        sky_only.sky_upper = [0.6, 0.6, 0.6];
        sky_only.sky_lower = [0.6, 0.6, 0.6];
        let rgba_sky = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &sky_only)
            .unwrap();
        let px_sky = &rgba_sky[(16 * 32 + 16) * 4..][..4];
        assert!(
            (138..=160).contains(&px_sky[0])
                && (138..=160).contains(&px_sky[1])
                && (138..=160).contains(&px_sky[2]),
            "quadratic SkyLight at N.z=0 must produce ~0.30 linear (~149 sRGB), got {px_sky:?}"
        );

        // (b) Zero RimShader_Color fake rim: cyan rim_color produces bit-for-bit identical pixels.
        let sky_with_rim = sky_only.with_rim_color(Some([0.0, 1.0, 1.0]));
        let rgba_rim = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &sky_with_rim)
            .unwrap();
        assert_eq!(
            rgba_sky, rgba_rim,
            "compiled D3D9 terrain shader must emit zero RimShader_Color fake rim"
        );

        // (c) Dynamic point & spot lights illuminate dark terrain and respect spot cone cutoff.
        let black = dark_lighting();
        let rgba_dark = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &black)
            .unwrap();
        let px_dark = &rgba_dark[(16 * 32 + 16) * 4..][..4];
        assert_eq!(px_dark[0], 0);
        assert_eq!(px_dark[1], 0);
        assert_eq!(px_dark[2], 0);

        let warm_point = DynamicLight::point(
            "SynthLamp",
            [120.0, 0.0, 0.0],
            [1.0, 0.55, 0.15],
            2.2,
            400.0,
        );
        assert_eq!(wall_renderer.set_dynamic_lights(&queue, &[warm_point]), 1);
        assert_eq!(wall_renderer.dynamic_light_count(), 1);
        let rgba_pt = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &black)
            .unwrap();
        let px_pt = &rgba_pt[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_pt[0] > 120 && px_pt[0] > px_pt[2].saturating_add(40),
            "warm dynamic point light must illuminate terrain, got {px_pt:?}"
        );

        // Spot light aimed away from wall produces zero light; aimed at wall illuminates it.
        let spot_away = DynamicLight::spot(
            "SynthSpotAway",
            [120.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.2, 0.9, 0.3],
            3.0,
            500.0,
            15.0,
            30.0,
        );
        assert_eq!(wall_renderer.set_dynamic_lights(&queue, &[spot_away]), 1);
        let rgba_spot_away = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &black)
            .unwrap();
        assert_eq!(&rgba_spot_away[(16 * 32 + 16) * 4..][..3], &[0, 0, 0]);

        let spot_at = DynamicLight::spot(
            "SynthSpotAt",
            [120.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.2, 0.9, 0.3],
            3.0,
            500.0,
            15.0,
            30.0,
        );
        assert_eq!(wall_renderer.set_dynamic_lights(&queue, &[spot_at]), 1);
        let rgba_spot_at = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &black)
            .unwrap();
        let px_spot = &rgba_spot_at[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_spot[1] > 120 && px_spot[1] > px_spot[0].saturating_add(30),
            "spot light aimed at terrain must illuminate it green, got {px_spot:?}"
        );
        assert_eq!(wall_renderer.set_dynamic_lights(&queue, &[]), 0);

        // (d) Disjoint-slab 1/ln(2) standalone fog: FogParams::disabled() is bit-exact pass-through,
        //     and classic slab fog adds 1/ln(2) inscattering cleanly without legacy HDR-blue crush.
        let disabled_fog = sky_only.with_fog_params(&FogParams::disabled());
        let rgba_disabled = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &disabled_fog)
            .unwrap();
        assert_eq!(
            rgba_sky, rgba_disabled,
            "FogParams::disabled() must pass linear HDR radiance cleanly with zero fog alteration"
        );

        let mut slab_fog = sky_only;
        slab_fog.fog_color = [0.10, 0.30, 0.70];
        slab_fog.fog_start = 0.0;
        slab_fog.fog_end = 1000.0;
        slab_fog.fog_max_opacity = 1.0;
        slab_fog.fog_height = 500.0;
        slab_fog.fog_density = 0.002;
        slab_fog.fog_is_slab = true;
        slab_fog.fog_extinction_distance = 10_000.0;
        let rgba_slab = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &slab_fog)
            .unwrap();
        let px_slab = &rgba_slab[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_slab[2] > px_sky[2].saturating_add(15),
            "classic slab fog must shift blue inscattering above clear sky: clear={px_sky:?} slab={px_slab:?}"
        );

        // (e) Zero invented matte snow/rock Fresnel specular on black diffuse even with bright
        //     on-axis sun along the reflection vector (-1, 0, 0).
        let black_wall = synthetic_quad_terrain(
            [
                [200.0, -150.0, -150.0],
                [200.0, 150.0, -150.0],
                [200.0, 150.0, 150.0],
                [200.0, -150.0, 150.0],
            ],
            [-1.0, 0.0, 0.0],
            "SynthBlack_Dif",
        );
        let mut black_tex = |path: &str| -> Result<TextureAsset, String> {
            match path {
                "SynthBlack_Dif" => Ok(solid_tex(path, [0, 0, 0, 255])),
                other => Err(format!("absent {other}")),
            }
        };
        let spec_renderer = TerrainRenderer::from_meshes(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            std::slice::from_ref(&black_wall),
            &mut black_tex,
        )
        .unwrap();
        let mut spec_on_axis = dark_lighting();
        spec_on_axis.sun_direction = [-1.0, 0.0, 0.0];
        spec_on_axis.sun_color = [6.0, 6.0, 6.0];
        let rgba_spec_on = spec_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &spec_on_axis)
            .unwrap();
        let px_on = &rgba_spec_on[(16 * 32 + 16) * 4..][..4];
        assert_eq!(
            &px_on[..3],
            &[0, 0, 0],
            "matte terrain must emit zero invented Fresnel specular on black diffuse: got {px_on:?}"
        );

        // (f) Optional per-layer cooked *_Nrm texture perturbs normal and shifts shading cleanly.
        let mut nrm_tex = |path: &str| -> Result<TextureAsset, String> {
            match path {
                "SynthWhite_Dif" => Ok(solid_tex(path, [220, 220, 220, 255])),
                // Tilted tangent-space normal (+X/+Y tilt in tangent frame, valid Z > 0).
                "SynthWhite_Nrm" => Ok(solid_tex(path, [240, 128, 170, 255])),
                other => Err(format!("absent {other}")),
            }
        };
        let nrm_renderer = TerrainRenderer::from_meshes(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            std::slice::from_ref(&wall_mesh),
            &mut nrm_tex,
        )
        .unwrap();
        assert_eq!(nrm_renderer.stats().normal_maps_uploaded, 1);

        let mut grazing_sun = dark_lighting();
        grazing_sun.sun_direction = [-0.25, 0.968, 0.0];
        grazing_sun.sun_color = [0.8, 0.8, 0.8];
        let rgba_flat = wall_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &grazing_sun)
            .unwrap();
        let rgba_nrm = nrm_renderer
            .capture(&device, &queue, (32, 32), &cam_u, &grazing_sun)
            .unwrap();
        let px_flat = &rgba_flat[(16 * 32 + 16) * 4..][..4];
        let px_nrm = &rgba_nrm[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_nrm[0] > px_flat[0].saturating_add(20),
            "cooked *_Nrm tilted normal must measurably shift terrain shading: flat={px_flat:?} nrm={px_nrm:?}"
        );

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }
}
