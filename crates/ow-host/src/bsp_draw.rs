//! Owner: lane V3-BSP-RENDER (Track V: Sanctuary Visuals Polish; extended by Wave C Lane WC-3).
//! Self-contained `wgpu 30.0.1` renderer for decoded UE3 BSP surface batches
//! (`ow_assets::bsp::BspSurfaceBatch`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room WGSL and wgpu 30.0.1 implementation
//! matching [`crate::render`]'s reverse-Z depth (`Depth32Float`, `CompareFunction::Greater`),
//! unmirrored front-face winding (`FrontFace::Ccw`), linear-output sRGB target convention,
//! scene lighting model (`sun_direction`, `sun_color`, hemisphere `sky_upper` / `sky_lower`,
//! exposure), optional tangent-space normal mapping (via screen-space cotangent frame),
//! optional baked directional lightmaps (`EnvironmentLightmap` + `DominantBouncemap`) and
//! shadowmaps (direct shadow-factor or distance-field penumbra), bounded geometric corner/overhang
//! vertex ambient occlusion when no baked lightmap is bound, deduplicated native BC1/BC3 texture
//! uploads with CPU RGBA8 fallback, spatial cluster splitting + automatic reverse-Z frustum
//! culling, and UE3 multi-layer height / linear distance fog.
//!
//! **Status: UNVERIFIED.** Shading, baked lightmap/shadowmap decode, geometric vertex ambient
//! occlusion, normal-map tangent reconstruction & cavity weighting, linear/height distance fog,
//! fallback grey diffuse, and BSP texel scale are host approximations; Borderlands 2's in-game BSP
//! shaders, lightmaps, and fog curves are not read here (AGENTS.md rule 7).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ow_assets::bsp::{BspSurfaceBatch, BspVertex};
use ow_assets::texture::{CompressedFormat, CompressedTextureAsset, GpuTexture, TextureAsset};
use ow_core::num::sqrt_f64;
use wgpu::util::DeviceExt;

use crate::draw::pick_from;
use crate::frame::Mat4;
use crate::lighting::DynamicLight;
use crate::material::BspMaterialPaths;
use crate::render::{
    DEFAULT_RIM_COLOR_BLEND, DEPTH_FORMAT, DISTANCE_FIELD_HALF_WIDTH, FRONT_FACE, FogLayerParams,
    FogParams, Frustum, GREY, LIGHTS_BUFFER_BYTES, Lighting, SCENE_HDR_FORMAT, pack_dynamic_lights,
    pack_dynamic_lights_capped, sanitize_rim_color, supports_scene_target,
};

/// Bytes per GPU BSP vertex: `position: vec3<f32>` (12) + `normal: vec3<f32>` (12)
/// + `uv: vec2<f32>` (8) + `lm_uv: vec2<f32>` (8) + `vertex_ao: f32` (4) = 44 bytes.
pub const BSP_VERTEX_BYTES: usize = 44;
/// Bytes of the camera uniform buffer: `view_proj: mat4x4<f32>` (64) + `eye_pos: vec4<f32>` (16).
pub const CAMERA_UNIFORM_BYTES: usize = 80;
/// Bytes of the lighting + fog uniform buffer: eleven `vec4<f32>` registers (176 bytes).
pub const LIGHTING_UNIFORM_BYTES: usize = 176;
/// Bytes of the directional sun shadow uniform buffer: `shadow_view_proj: mat4x4<f32>` (64)
/// + `shadow_params: vec4<f32>` (16) = 80 bytes.
pub const SHADOW_UNIFORM_BYTES: usize = 80;
/// Bytes of the per-material uniform buffer: `tint_and_strength: vec4<f32>` + `flags: vec4<f32>` (32 bytes).
pub const MATERIAL_UNIFORM_BYTES: usize = 32;
/// Bytes of the per-batch baked lightmap / shadowmap uniform buffer (four `vec4<f32>` rows = 64 bytes).
pub const LIGHTMAP_UNIFORM_BYTES: usize = 64;
/// Flat tangent-space normal texel `(0, 0, 1)` encoded as RGBA8 linear bytes.
pub const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];
/// World-space AABB span threshold (uu) above which multi-polygon BSP batches split into spatial
/// frustum-culling clusters (**UNVERIFIED** host performance heuristic).
pub const BSP_CLUSTER_SPAN_THRESHOLD_UU: f32 = 4096.0;
/// Spatial grid cell size (uu) used when clustering oversized BSP batches (**UNVERIFIED**).
pub const BSP_CLUSTER_CELL_SIZE_UU: f32 = 2048.0;
/// Minimum polygon / triangle count before a large-span BSP batch is spatially clustered.
pub const BSP_CLUSTER_MIN_POLYGONS: usize = 8;
/// Lower bound for unlightmapped geometric corner/overhang vertex AO so indoor rooms retain
/// readable cel-shaded contrast without crushing to black (**UNVERIFIED** host approximation).
pub const MIN_VERTEX_AO: f32 = 0.45;
/// Default dielectric specular intensity scale on BSP surfaces when `MaterialUniform.flags.w == 0`
/// (preserves bit-identical legacy shading across `Glacial_P` `ref_01..03`; **UNVERIFIED**).
pub const DEFAULT_BSP_SPECULAR_SCALE: f32 = 0.12;
/// Upper clamp on explicit per-batch BSP specular scale so bright sunlit plazas never blow out
/// (**UNVERIFIED** host approximation).
pub const MAX_BSP_SPECULAR_SCALE: f32 = 0.50;
/// Default Blinn/Phong specular exponent on BSP surfaces (**UNVERIFIED** host approximation).
pub const DEFAULT_BSP_SPECULAR_POWER: f32 = 24.0;
/// Lower clamp on explicit per-batch BSP specular exponent (**UNVERIFIED** host approximation).
pub const MIN_BSP_SPECULAR_POWER: f32 = 4.0;
/// Upper clamp on explicit per-batch BSP specular exponent (**UNVERIFIED** host approximation).
pub const MAX_BSP_SPECULAR_POWER: f32 = 128.0;
/// Upper red-channel threshold (`0.0..=1.0`) below which a direct shadow-factor BSP shadowmap
/// (`shadow_factor = true`) is classified as fully sun-occluded (**UNVERIFIED** host heuristic).
pub const BSP_SHADOW_FACTOR_OCCLUDED_EPS: f32 = 0.02;
/// Linear luminance threshold below which a lightmapped BSP batch without a shadowmap and with
/// zero `DominantBouncemap` (`coeff_1 * scale_1`) contribution is classified as sun-occluded
/// (**UNVERIFIED** host heuristic).
pub const BSP_LIGHTMAP_ZERO_SUN_EPS: f32 = 1e-4;

const BLACK_LINEAR: [u8; 4] = [0, 0, 0, 255];
const WHITE_LINEAR: [u8; 4] = [255, 255, 255, 255];
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

const SHADER: &str = r#"
struct CameraUniform {
    view_proj: mat4x4<f32>,
    eye_pos: vec4<f32>,
};

struct LightingUniform {
    // xyz = direction toward sun, w = primary fog extinction_distance (uu)
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    sky_upper: vec4<f32>,
    sky_lower: vec4<f32>,
    // xyz linear fog color, w max fog opacity (0..1)
    fog_color_density: vec4<f32>,
    // x exposure, y fog_start (uu), z fog_end (uu), w fog_height (world Z uu)
    params: vec4<f32>,
    // x fog_height_falloff (1/uu), y fog_exp_density (1/uu; >0 enables UE3 height fog), z fog_inscatter_strength, w fog_is_slab (0/1)
    fog_height_params: vec4<f32>,
    // Reserved legacy slot (uniform layout parity; compiled BL2 D3D9 BasePass has zero RimShader_Color)
    rim_color: vec4<f32>,
    // xyz secondary stacked height-fog linear RGB colour, w secondary max opacity (0.0 disables)
    fog2_color_max: vec4<f32>,
    // x fog2_start, y fog2_density, z fog2_height, w fog2_height_falloff
    fog2_params: vec4<f32>,
    // x fog2_is_slab (0/1), y fog2_extinction_distance, z twilight_weight (0..1),
    // w skip_inline_fog (>0.5 disables inline height fog for Pass 2 HDR + Pass 3 fullscreen_height_fog)
    fog2_extra: vec4<f32>,
};

struct ShadowUniforms {
    shadow_view_proj: mat4x4<f32>,
    // x = shadow_strength (0..1), y = depth bias, z = 1.0 / shadow_map_size, w = shadow_active (0/1)
    shadow_params: vec4<f32>,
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

struct MaterialUniform {
    // xyz linear tint, w normal map strength (0 disables normal perturbation)
    tint_and_strength: vec4<f32>,
    // x = sun_occluded (1.0 occludes direct sunlight on indoor BSP batches, 0.0 normal),
    // y = ao_strength (0.0 disables vertex AO, 1.0 full bounded vertex AO on unlightmapped BSP),
    // z = explicit specular scale override in [0.0, 0.5] when w > 0.0,
    // w = explicit specular power override in [4.0, 128.0] (0.0 keeps default 0.12 / 24.0)
    flags: vec4<f32>,
};

struct BspLightmapUniform {
    // xy = lightmap atlas UV scale, zw = lightmap atlas UV bias
    lm_rect: vec4<f32>,
    // xy = shadowmap atlas UV scale, zw = shadowmap atlas UV bias
    sm_rect: vec4<f32>,
    // xyz = coefficient 0 scale, w = light_mode (0.0 none, 2.0 texture lightmap)
    scale0_mode: vec4<f32>,
    // xyz = coefficient 1 scale, w = shadow_mode (0.0 none, 1.0 shadow factor, 2.0 distance field)
    scale1_shadow: vec4<f32>,
};

// Matches render.rs DISTANCE_FIELD_HALF_WIDTH (UNVERIFIED penumbra scale).
const DISTANCE_FIELD_HALF_WIDTH: f32 = 0.05;

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> lighting: LightingUniform;
@group(0) @binding(2) var<uniform> dynamic_lights: LightBuffer;
@group(0) @binding(3) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(4) var dir_shadow_sampler: sampler_comparison;
@group(0) @binding(5) var<uniform> shadow_u: ShadowUniforms;

@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var tex_sampler: sampler;
@group(1) @binding(3) var<uniform> material: MaterialUniform;

@group(2) @binding(0) var lm_coeff_0: texture_2d<f32>;
@group(2) @binding(1) var lm_coeff_1: texture_2d<f32>;
@group(2) @binding(2) var shadow_map: texture_2d<f32>;
@group(2) @binding(3) var lm_sampler: sampler;
@group(2) @binding(4) var<uniform> bsp_lightmap: BspLightmapUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) lm_uv: vec2<f32>,
    @location(4) vertex_ao: f32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) lm_uv: vec2<f32>,
    @location(4) vertex_ao: f32,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = camera.view_proj * vec4<f32>(v.position, 1.0);
    out.world_pos = v.position;
    out.normal = v.normal;
    out.uv = v.uv;
    out.lm_uv = v.lm_uv;
    out.vertex_ao = v.vertex_ao;
    return out;
}

fn perturb_normal(
    unit_n: vec3<f32>,
    world_pos: vec3<f32>,
    uv: vec2<f32>,
    map_sample: vec3<f32>,
    strength: f32,
) -> vec3<f32> {
    let dp1 = dpdx(world_pos);
    let dp2 = dpdy(world_pos);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);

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

    let map_xy = (map_sample.xy * 2.0 - 1.0) * strength;
    let map_z = max(map_sample.z * 2.0 - 1.0, 0.001);
    let perturbed = t * map_xy.x + b * map_xy.y + unit_n * map_z;
    let p_len = length(perturbed);
    if (p_len <= 1e-6) {
        return unit_n;
    }
    return perturbed / p_len;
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
    let safe_fog = max(fog_color, vec3<f32>(0.0));
    let strength = clamp(inscatter_strength, 0.0, 1.0);
    if (strength <= 0.0) {
        return safe_fog;
    }
    let sun_len = length(sun_dir_raw);
    if (sun_len <= 1e-6) {
        return safe_fog;
    }
    let sun_dir = sun_dir_raw / sun_len;
    let cos_angle = clamp(dot(ray_dir, sun_dir), 0.0, 1.0);
    let cos2 = cos_angle * cos_angle;
    let scatter = (cos2 * cos2 * cos2) * strength;
    let safe_sun = max(sun_rgb, vec3<f32>(0.0));
    let safe_exp = max(exposure, 0.0);
    let sun_lit = clamp(safe_sun * safe_exp * vec3<f32>(1.15, 0.98, 0.78), vec3<f32>(0.0), vec3<f32>(1.2));
    let inscatter_target = clamp(max(safe_fog, sun_lit), vec3<f32>(0.0), vec3<f32>(4.0));
    return mix(safe_fog, inscatter_target, scatter);
}

// 3x3 PCF directional sun shadow map lookup matching render/shaders.rs & terrain_draw.rs
// (uses textureSampleCompareLevel so calls remain legal under non-uniform branches; UNVERIFIED).
fn sample_bsp_directional_shadow(world_pos: vec3<f32>, geom_n: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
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
    // Sample all textures in uniform control flow.
    let diffuse = textureSample(diffuse_tex, tex_sampler, in.uv);
    let normal_sample = textureSample(normal_tex, tex_sampler, in.uv).xyz;
    let lm_uv_base = clamp(in.lm_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let lm_uv = clamp(lm_uv_base * bsp_lightmap.lm_rect.xy + bsp_lightmap.lm_rect.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let sm_uv = clamp(lm_uv_base * bsp_lightmap.sm_rect.xy + bsp_lightmap.sm_rect.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let lm_c0 = textureSample(lm_coeff_0, lm_sampler, lm_uv).rgb;
    let lm_c1 = textureSample(lm_coeff_1, lm_sampler, lm_uv).rgb;
    let shadow_texel = textureSample(shadow_map, lm_sampler, sm_uv).r;

    var geom_n = in.normal;
    if (!front) {
        geom_n = -geom_n;
    }
    let n_len = length(geom_n);
    var unit_n = vec3<f32>(0.0, 0.0, 1.0);
    if (n_len > 1e-6) {
        unit_n = geom_n / n_len;
    }

    var shaded_n = unit_n;
    var n_tangent_z = 1.0;
    let normal_strength = material.tint_and_strength.w;
    if (normal_strength > 0.0) {
        let map_xy = (normal_sample.xy * 2.0 - 1.0) * normal_strength;
        let map_z = max(normal_sample.z * 2.0 - 1.0, 0.001);
        let raw_ts = vec3<f32>(map_xy, map_z);
        let ts_len = length(raw_ts);
        let n_ts = select(vec3<f32>(0.0, 0.0, 1.0), raw_ts / max(ts_len, 1e-6), ts_len > 1e-6 && ts_len < 1e12);
        n_tangent_z = clamp(n_ts.z, 0.0, 1.0);
        shaded_n = perturb_normal(unit_n, in.world_pos, in.uv, normal_sample, normal_strength);
    }
    let lm_normal_weight = clamp(n_tangent_z * n_tangent_z, 0.0, 1.0);

    let view_raw = camera.eye_pos.xyz - in.world_pos;
    let view_len = length(view_raw);
    var view_dir = vec3<f32>(0.0, 0.0, 1.0);
    if (view_len > 1e-6) {
        view_dir = view_raw / view_len;
    }
    let ndotv = clamp(dot(shaded_n, view_dir), 0.0, 1.0);
    let one_minus_nv = 1.0 - ndotv;
    let one_minus_nv2 = one_minus_nv * one_minus_nv;
    let fresnel_schlick = 0.04 + 0.96 * (one_minus_nv2 * one_minus_nv2 * one_minus_nv);
    let reflect_dir = reflect(-view_dir, shaded_n);
    let has_spec_override = material.flags.w > 0.0;
    let spec_power = select(24.0, clamp(material.flags.w, 4.0, 128.0), has_spec_override);
    let spec_scale = select(0.12, clamp(material.flags.z, 0.0, 0.5), has_spec_override);
    let spec_norm = (spec_power + 8.0) / 25.1327412;

    let has_lm = bsp_lightmap.scale0_mode.w > 0.5;
    let has_sm = bsp_lightmap.scale1_shadow.w > 0.5;
    let sun_occluded = material.flags.x > 0.5;
    var sun_visible = 1.0;
    if (sun_occluded) {
        sun_visible = 0.0;
    } else if (bsp_lightmap.scale1_shadow.w > 1.5) {
        sun_visible = smoothstep(
            0.5 - DISTANCE_FIELD_HALF_WIDTH,
            0.5 + DISTANCE_FIELD_HALF_WIDTH,
            shadow_texel,
        );
    } else if (has_sm) {
        sun_visible = clamp(shadow_texel, 0.0, 1.0);
    }

    // Per-surface sun occlusion derived from batch flag OR cooked lightmap/shadowmap
    // (UNVERIFIED host approximation: catches indoor brushes sharing a material atlas with
    // outdoor brushes without breaking sunlit outdoor BSP geometry or Sanctuary_P lightmaps).
    let c0_lin = max(lm_c0 * bsp_lightmap.scale0_mode.xyz, vec3<f32>(0.0));
    let c1_lin = max(lm_c1 * bsp_lightmap.scale1_shadow.xyz, vec3<f32>(0.0));
    let c1_luma = dot(c1_lin, vec3<f32>(0.299, 0.587, 0.114));
    let surface_lm_zero_sun = has_lm && !has_sm && c1_luma <= 1e-4;
    let surface_sm_occluded = has_sm && sun_visible <= 1e-3;
    let surface_sun_occluded = sun_occluded || surface_sm_occluded || surface_lm_zero_sun;
    if (surface_sun_occluded) {
        sun_visible = 0.0;
    }

    // Exact compiled D3D9 quadratic SkyLight hemisphere (0.25 each at horizon N.z = 0).
    // Suppress outdoor SkyLight only on genuinely enclosed indoor batches (`sun_occluded`),
    // never on per-surface sun-shadowed outdoor plaza fragments (`surface_sm_occluded` is
    // sun-shadow, NOT sky-occlusion; matches render/shaders.rs `sky_hemi_lm` and BL2 `*SkyLight`;
    // UNVERIFIED vs live BL2).
    let n_up = 0.5 * shaded_n.z + 0.5;
    let n_down = 0.5 - 0.5 * shaded_n.z;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    let sky_term = max(
        w_up * lighting.sky_upper.rgb + w_down * lighting.sky_lower.rgb,
        vec3<f32>(0.0),
    );
    let indoor_sky_scale = select(1.0, 0.0, sun_occluded);
    let sky_hemi_lm = sky_term * indoor_sky_scale;

    var indirect = sky_term;
    if (has_lm) {
        // Directional lightmap decode matching render/shaders.rs (`indirect = l_diff_lm + sky_hemi_lm`)
        // and BL2 `TBasePassPixelShaderFDirectionalLightMapTexturePolicySkyLight` (UNVERIFIED host
        // approximation): c0 = EnvironmentLightmap * scale0, c1 = DominantBouncemap * scale1.
        let c1_twilight = clamp(lighting.fog2_extra.z, 0.0, 1.0);
        let c1_crush_w = select(0.0, smoothstep(0.0, 0.25, c1_twilight), surface_sun_occluded);
        let c1_eff = mix(c1_lin, vec3<f32>(c1_luma * 0.12), c1_crush_w);
        let l_diff_lm = (c0_lin + c1_eff) * lm_normal_weight;
        indirect = l_diff_lm + sky_hemi_lm;
        let map_hdr_blue_fog = smoothstep(
            0.60,
            1.40,
            lighting.fog_color_density.b - max(lighting.fog_color_density.r, lighting.fog_color_density.g),
        );
        if (surface_sun_occluded && map_hdr_blue_fog > 0.0) {
            let sky_hemi_luma = dot(sky_term, vec3<f32>(0.299, 0.587, 0.114));
            let sky_neutral = mix(sky_term, vec3<f32>(sky_hemi_luma), 0.60);
            let hemi_normal_mod = 0.55 + 0.45 * lm_normal_weight;
            let fill_floor = min(sky_neutral * 0.25, vec3<f32>(0.055)) * hemi_normal_mod * map_hdr_blue_fog;
            indirect = max(indirect, fill_floor);
        }
    } else {
        // Unlightmapped BSP fallback: bounded geometric corner/overhang AO + normal-map cavity,
        // zeroing outdoor SkyLight only when `sun_occluded` (genuinely enclosed indoor batches)
        // while keeping outdoor `surface_sm_occluded` shadowed BSP lit by SkyLight
        // (UNVERIFIED indoor sky occlusion fallback).
        let ao_strength = clamp(material.flags.y, 0.0, 1.0);
        let ao_factor = mix(1.0, clamp(in.vertex_ao, 0.40, 1.0), ao_strength);
        indirect = sky_term * (ao_factor * lm_normal_weight * indoor_sky_scale);
    }

    let sun_len = length(lighting.sun_dir.xyz);
    var sun_term = vec3<f32>(0.0, 0.0, 0.0);
    var sun_spec = vec3<f32>(0.0, 0.0, 0.0);
    if (!surface_sun_occluded && sun_len > 1e-6) {
        let sun_unit = lighting.sun_dir.xyz / sun_len;
        let sun_ndotl = max(dot(shaded_n, sun_unit), 0.0);
        if (sun_ndotl > 0.0 && shadow_u.shadow_params.w > 0.5 && shadow_u.shadow_params.x > 0.0) {
            let rt_shadow = sample_bsp_directional_shadow(in.world_pos, unit_n, sun_unit);
            let shadow_strength = clamp(shadow_u.shadow_params.x, 0.0, 1.0);
            // Linear directional shadow attenuation matching UE3 LightAttenuationTexture semantics
            // and terrain_draw.rs (avoids squaring PCF penumbras; UNVERIFIED).
            let rt_vis = mix(1.0, rt_shadow, shadow_strength);
            sun_visible = sun_visible * rt_vis;
        }
        let safe_sun_rgb = max(lighting.sun_color.rgb, vec3<f32>(0.0));
        sun_term = safe_sun_rgb * sun_ndotl;
        // Exact compiled D3D9 Phong sun specular gated by sun_visible matching render.rs (UNVERIFIED).
        if (sun_ndotl > 0.0 && sun_visible > 0.0) {
            let rdotl = max(dot(reflect_dir, sun_unit), 0.0);
            if (rdotl > 0.0) {
                let spec_lobe = pow(max(rdotl, 1e-6), spec_power);
                sun_spec = safe_sun_rgb * (spec_lobe * spec_norm * fresnel_schlick * sun_visible);
            }
        }
    }

    // Dynamic point and spot lights: exact compiled D3D9 quadratic radial falloff
    // `pow(1 - clamp(d^2 / r^2, 0, 1), falloff)`, squared linear spot cone, and Phong specular
    // matching render.rs (UNVERIFIED live calibration). Baked static lights skip lightmapped BSP.
    var dynamic_sum = vec3<f32>(0.0, 0.0, 0.0);
    var dynamic_spec = vec3<f32>(0.0, 0.0, 0.0);
    var static_sum = vec3<f32>(0.0, 0.0, 0.0);
    var static_spec = vec3<f32>(0.0, 0.0, 0.0);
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
                    let n_dot_to_light = dot(shaded_n, to_light);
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
                                let safe_dl_rgb = max(dl.color_kind.rgb, vec3<f32>(0.0));
                                let contrib = safe_dl_rgb * (ndotl * atten);
                                if (is_static_baked) {
                                    static_sum = static_sum + contrib;
                                } else {
                                    dynamic_sum = dynamic_sum + contrib;
                                }
                                if (atten > 0.02) {
                                    let rdotl = max(dot(reflect_dir, l_dir), 0.0);
                                    if (rdotl > 0.0) {
                                        let spec_lobe = pow(max(rdotl, 1e-6), spec_power);
                                        let spec_contrib = safe_dl_rgb * (spec_lobe * spec_norm * fresnel_schlick * atten);
                                        if (is_static_baked) {
                                            static_spec = static_spec + spec_contrib;
                                        } else {
                                            dynamic_spec = dynamic_spec + spec_contrib;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let exposure = max(lighting.params.x, 0.0);
    let albedo_rgb = max(diffuse.rgb, vec3<f32>(0.0)) * max(material.tint_and_strength.xyz, vec3<f32>(0.0));
    let dyn_exposed = max(dynamic_sum, vec3<f32>(0.0)) * exposure;
    let dyn_soft = dyn_exposed / (vec3<f32>(1.0) + dyn_exposed * 0.35);
    let static_exposed = max(static_sum, vec3<f32>(0.0)) * (exposure * 0.50);
    let static_soft = static_exposed / (vec3<f32>(1.0) + static_exposed * 0.75);

    let raw_spec = vec3<f32>(spec_scale) * max(sun_spec + dynamic_spec + static_spec * 0.25, vec3<f32>(0.0)) * exposure;
    let spec_out = raw_spec / (vec3<f32>(1.0) + raw_spec * 0.35);

    // Clamp ONLY BasePass (SkyLight / LightMap + baked static fill) to [0.0, 4.0]; let additive
    // DominantDirectionalLight + DynamicLights + Specular + HeightFog accumulate above 4.0 up to
    // a finite HDR safety ceiling of 16.0 (>= TonemapperRange = 14.0; UNVERIFIED safety ceiling)
    // so bright sunlit BSP surfaces reach Tonemapper_Customizable whitepoint cleanly.
    let base_pass_light = max(indirect, vec3<f32>(0.0)) * exposure + static_soft;
    let base_pass = clamp(albedo_rgb * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));
    let additive_light = max(sun_term * sun_visible, vec3<f32>(0.0)) * exposure + dyn_soft;
    let lit_rgb = clamp(base_pass + albedo_rgb * additive_light + spec_out, vec3<f32>(0.0), vec3<f32>(16.0));

    let skip_inline_fog = lighting.fog2_extra.w > 0.5;
    let fog_max = clamp(lighting.fog_color_density.w, 0.0, 1.0);
    let fog2_max = clamp(lighting.fog2_color_max.w, 0.0, 1.0);
    var final_rgb = lit_rgb;
    if (!skip_inline_fog && (fog_max > 0.0 || fog2_max > 0.0)) {
        let to_frag = in.world_pos - camera.eye_pos.xyz;
        let dist = length(to_frag);
        let f1 = eval_height_fog_factor(
            camera.eye_pos.z,
            in.world_pos.z,
            dist,
            lighting.params.y,
            lighting.params.z,
            fog_max,
            lighting.params.w,
            lighting.fog_height_params.x,
            lighting.fog_height_params.y,
            lighting.fog_height_params.w,
            lighting.sun_dir.w,
        );
        var f2 = 0.0;
        if (fog2_max > 0.0) {
            f2 = eval_height_fog_factor(
                camera.eye_pos.z,
                in.world_pos.z,
                dist,
                lighting.fog2_params.x,
                lighting.fog2_params.x + 25000.0,
                fog2_max,
                lighting.fog2_params.z,
                lighting.fog2_params.w,
                lighting.fog2_params.y,
                lighting.fog2_extra.x,
                lighting.fog2_extra.y,
            );
        }
        let combined_cap = select(
            fog_max,
            clamp(1.0 - (1.0 - fog_max) * (1.0 - fog2_max), 0.0, 0.98),
            fog2_max > 0.0,
        );
        let fog_t = clamp(1.0 - (1.0 - f1) * (1.0 - f2), 0.0, combined_cap);
        if (fog_t > 0.0) {
            var ray_dir = vec3<f32>(1.0, 0.0, 0.0);
            if (dist > 1e-4) {
                ray_dir = to_frag / dist;
            }
            let w_sum = max(f1 + f2, 1e-5);
            let base_fog_color = max(
                (lighting.fog_color_density.rgb * f1 + lighting.fog2_color_max.rgb * f2) / w_sum,
                vec3<f32>(0.0),
            );
            // Gate outdoor directional sun fog inscatter off indoor sun_occluded BSP rooms (UNVERIFIED).
            let eff_inscatter = select(lighting.fog_height_params.z, 0.0, surface_sun_occluded);
            var fog_rgb = eval_fog_inscatter_color(
                base_fog_color,
                ray_dir,
                lighting.sun_dir.xyz,
                lighting.sun_color.rgb,
                exposure,
                eff_inscatter,
            );
            // Near-range twilight HeightFog blue-excess guard matching render.rs:1109-1124
            // (bit-invariant when twilight == 0.0; attenuates near fog on indoor sun_occluded BSP; UNVERIFIED).
            var eff_fog_t = fog_t;
            let twilight = clamp(lighting.fog2_extra.z, 0.0, 1.0);
            if (twilight > 0.0) {
                let near_weight = twilight * (1.0 - smoothstep(0.14, 0.52, fog_t));
                let exposed_fog = fog_rgb * clamp(exposure, 0.22, 1.0);
                let blue_excess = max(exposed_fog.b - max(exposed_fog.r, exposed_fog.g), 0.0);
                let near_fog_rgb = exposed_fog + blue_excess * vec3<f32>(0.02, 0.04, -0.62);
                fog_rgb = mix(fog_rgb, near_fog_rgb, near_weight);
                if (surface_sun_occluded) {
                    eff_fog_t = fog_t * mix(1.0, 0.30, near_weight);
                }
            }
            final_rgb = mix(lit_rgb, max(fog_rgb, vec3<f32>(0.0)), eff_fog_t);
        }
    }
    // Finite HDR safety ceiling 16.0 (>= TonemapperRange = 14.0; UNVERIFIED safety ceiling).
    return vec4<f32>(clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(16.0)), 1.0);
}
"#;

/// Pass-0 depth-only directional sun shadow-caster shader for BSP surface batches matching
/// `crate::render`'s `shadow_globals_layout` (`@group(0) @binding(0)` 64-byte `mat4x4<f32>`)
/// and `TerrainRenderer`'s `TERRAIN_SHADOW_SHADER` contract (**UNVERIFIED**).
const BSP_SHADOW_SHADER: &str = r#"
struct BspShadowGlobals {
    light_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_globals: BspShadowGlobals;

@vertex
fn vs_shadow_bsp(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return shadow_globals.light_view_proj * vec4<f32>(position, 1.0);
}
"#;

/// Returns the BSP renderer WGSL shader source for validation and testing.
pub fn bsp_wgsl_source() -> &'static str {
    SHADER
}

/// Returns the BSP Pass-0 depth-only directional shadow-caster WGSL shader source for validation
/// and testing (**UNVERIFIED**).
pub fn bsp_shadow_wgsl_source() -> &'static str {
    BSP_SHADOW_SHADER
}

/// Pure-CPU inputs mirroring the `bsp_draw.rs` WGSL `fs_main` indirect lighting path
/// (compiled D3D9 quadratic `SkyLight` hemisphere + directional lightmap `c0`/`c1` + indoor
/// `sun_occluded` vs outdoor `surface_sm_occluded` handling; **UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspIndirectLightingInput {
    /// World-space shaded normal Z component in `[-1.0, 1.0]`.
    pub shaded_n_z: f32,
    /// Tangent-space normal cavity weight `clamp(n_tangent_z^2, 0.0, 1.0)`.
    pub lm_normal_weight: f32,
    /// Linear upper hemisphere `SkyLight` RGB.
    pub sky_upper: [f32; 3],
    /// Linear lower hemisphere `SkyLight` RGB.
    pub sky_lower: [f32; 3],
    /// Whether a baked directional lightmap is bound (`scale0_mode.w > 0.5`).
    pub has_lm: bool,
    /// Decoded linear `EnvironmentLightmap * scale0` RGB (`c0_lin`).
    pub c0_lin: [f32; 3],
    /// Decoded linear `DominantBouncemap * scale1` RGB (`c1_lin`).
    pub c1_lin: [f32; 3],
    /// Batch-level indoor enclosure flag (`material.flags.x > 0.5`).
    pub sun_occluded: bool,
    /// Per-fragment sun-shadow occlusion (`surface_sm_occluded` / `surface_lm_zero_sun`).
    pub surface_sm_occluded: bool,
    /// Unlightmapped geometric corner/overhang vertex AO in `[0.0, 1.0]`.
    pub vertex_ao: f32,
    /// Vertex AO blend strength (`material.flags.y`) in `[0.0, 1.0]`.
    pub ao_strength: f32,
    /// Twilight weight (`lighting.fog2_extra.z`) in `[0.0, 1.0]`.
    pub twilight_weight: f32,
    /// Linear primary fog RGB (`lighting.fog_color_density.rgb`) for `map_hdr_blue_fog`.
    pub fog_color: [f32; 3],
}

fn sanitize_finite_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn sanitize_finite_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() || edge1 <= edge0 {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Evaluates the exact compiled D3D9 quadratic `SkyLight` hemisphere term
/// `max(w_up * sky_upper + w_down * sky_lower, 0.0)` with NaN/Inf sanitization (**UNVERIFIED**).
pub fn eval_bsp_sky_hemisphere(
    shaded_n_z: f32,
    sky_upper: [f32; 3],
    sky_lower: [f32; 3],
) -> [f32; 3] {
    let nz = if shaded_n_z.is_finite() {
        shaded_n_z.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let n_up = 0.5 * nz + 0.5;
    let n_down = 0.5 - 0.5 * nz;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    [
        sanitize_finite_nonneg(
            w_up * sanitize_finite_nonneg(sky_upper[0])
                + w_down * sanitize_finite_nonneg(sky_lower[0]),
        ),
        sanitize_finite_nonneg(
            w_up * sanitize_finite_nonneg(sky_upper[1])
                + w_down * sanitize_finite_nonneg(sky_lower[1]),
        ),
        sanitize_finite_nonneg(
            w_up * sanitize_finite_nonneg(sky_upper[2])
                + w_down * sanitize_finite_nonneg(sky_lower[2]),
        ),
    ]
}

/// Pure-CPU reference evaluator matching `bsp_draw.rs` WGSL `fs_main` indirect radiance
/// (`l_diff_lm + sky_hemi_lm` for lightmapped BSP; `sky_term * ao * normal_weight * indoor_sky_scale`
/// for unlightmapped BSP) with NaN/Inf guards (**UNVERIFIED** host approximation).
pub fn eval_bsp_indirect_radiance(input: &BspIndirectLightingInput) -> [f32; 3] {
    let sky_term = eval_bsp_sky_hemisphere(input.shaded_n_z, input.sky_upper, input.sky_lower);
    let indoor_sky_scale = if input.sun_occluded { 0.0 } else { 1.0 };
    let sky_hemi_lm = [
        sky_term[0] * indoor_sky_scale,
        sky_term[1] * indoor_sky_scale,
        sky_term[2] * indoor_sky_scale,
    ];
    let lm_normal_weight = sanitize_finite_clamp(input.lm_normal_weight, 0.0, 1.0);
    let surface_sun_occluded = input.sun_occluded || input.surface_sm_occluded;

    if input.has_lm {
        let c0 = [
            sanitize_finite_nonneg(input.c0_lin[0]),
            sanitize_finite_nonneg(input.c0_lin[1]),
            sanitize_finite_nonneg(input.c0_lin[2]),
        ];
        let c1 = [
            sanitize_finite_nonneg(input.c1_lin[0]),
            sanitize_finite_nonneg(input.c1_lin[1]),
            sanitize_finite_nonneg(input.c1_lin[2]),
        ];
        let c1_luma = 0.299 * c1[0] + 0.587 * c1[1] + 0.114 * c1[2];
        let c1_twilight = sanitize_finite_clamp(input.twilight_weight, 0.0, 1.0);
        let c1_crush_w = if surface_sun_occluded {
            smoothstep_f32(0.0, 0.25, c1_twilight)
        } else {
            0.0
        };
        let c1_target = c1_luma * 0.12;
        let c1_eff = [
            c1[0] + (c1_target - c1[0]) * c1_crush_w,
            c1[1] + (c1_target - c1[1]) * c1_crush_w,
            c1[2] + (c1_target - c1[2]) * c1_crush_w,
        ];
        let mut indirect = [
            (c0[0] + c1_eff[0]) * lm_normal_weight + sky_hemi_lm[0],
            (c0[1] + c1_eff[1]) * lm_normal_weight + sky_hemi_lm[1],
            (c0[2] + c1_eff[2]) * lm_normal_weight + sky_hemi_lm[2],
        ];
        let fog_r = sanitize_finite_nonneg(input.fog_color[0]);
        let fog_g = sanitize_finite_nonneg(input.fog_color[1]);
        let fog_b = sanitize_finite_nonneg(input.fog_color[2]);
        let map_hdr_blue_fog = smoothstep_f32(0.60, 1.40, fog_b - fog_r.max(fog_g));
        if surface_sun_occluded && map_hdr_blue_fog > 0.0 {
            let sky_hemi_luma = 0.299 * sky_term[0] + 0.587 * sky_term[1] + 0.114 * sky_term[2];
            let hemi_normal_mod = 0.55 + 0.45 * lm_normal_weight;
            for ch in 0..3 {
                let sky_neutral = sky_term[ch] + (sky_hemi_luma - sky_term[ch]) * 0.60;
                let fill_floor =
                    (sky_neutral * 0.25).min(0.055) * hemi_normal_mod * map_hdr_blue_fog;
                indirect[ch] = indirect[ch].max(fill_floor);
            }
        }
        [
            sanitize_finite_nonneg(indirect[0]),
            sanitize_finite_nonneg(indirect[1]),
            sanitize_finite_nonneg(indirect[2]),
        ]
    } else {
        let ao_strength = sanitize_finite_clamp(input.ao_strength, 0.0, 1.0);
        let clamped_ao = if input.vertex_ao.is_finite() {
            input.vertex_ao.clamp(0.40, 1.0)
        } else {
            1.0
        };
        let ao_factor = 1.0 + (clamped_ao - 1.0) * ao_strength;
        let scale = ao_factor * lm_normal_weight * indoor_sky_scale;
        [
            sanitize_finite_nonneg(sky_term[0] * scale),
            sanitize_finite_nonneg(sky_term[1] * scale),
            sanitize_finite_nonneg(sky_term[2] * scale),
        ]
    }
}

/// Returns `false` for BSP material paths clearly flagged as sky, translucent/transparent,
/// glass, fogsheet, decal, portal, additive, or explicit no-shadow surfaces, and `true` for
/// opaque architectural BSP brushes and untextured fallback geometry (**UNVERIFIED** host
/// shadow-caster heuristic).
pub fn bsp_material_casts_shadow(material_path: Option<&str>) -> bool {
    let Some(path) = material_path else {
        return true;
    };
    let lower = path.to_ascii_lowercase();
    if lower.contains("no_shadow")
        || lower.contains("noshadow")
        || lower.contains("castnoshadow")
        || lower.contains("fogsheet")
        || lower.contains("skybox")
        || lower.contains("skydome")
        || lower.contains("translucent")
        || lower.contains("transparent")
        || lower.contains("lightcone")
        || lower.contains("light_cone")
    {
        return false;
    }
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(token, "sky" | "portal" | "decal" | "decals" | "glass" | "additive") {
            return false;
        }
    }
    true
}

/// Why BSP GPU upload or uniform packing failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BspDrawError {
    /// Target color format is not an 8-bit RGBA or BGRA format supported by `ow-host`.
    UnsupportedTargetFormat(String),
    /// A batch vertex contained a non-finite position, normal, or UV component.
    NonFiniteVertex { batch: usize, vertex: usize },
    /// A batch index count was not a multiple of 3.
    NonTriangleIndices { batch: usize, index_count: usize },
    /// A batch index exceeded the batch's vertex count.
    IndexOutOfRange {
        batch: usize,
        index: u32,
        vertex_count: usize,
    },
    /// A batch's vertex or index buffer exceeded the device's `max_buffer_size`.
    BufferTooLarge { what: &'static str, bytes: u64, limit: u64 },
    /// Camera uniform contained a non-finite matrix entry or eye coordinate.
    NonFiniteCamera,
    /// Lighting or fog uniform contained a non-finite or invalid parameter.
    InvalidLighting(&'static str),
    /// Material tint or normal strength was non-finite or negative.
    InvalidMaterial(&'static str),
    /// Baked lightmap or shadowmap parameters or per-vertex lightmap UVs were invalid.
    InvalidLightmap(&'static str),
}

impl fmt::Display for BspDrawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BspDrawError::UnsupportedTargetFormat(fmt_name) => {
                write!(
                    f,
                    "BSP renderer targets 8-bit RGBA or BGRA formats, not {fmt_name}"
                )
            }
            BspDrawError::NonFiniteVertex { batch, vertex } => {
                write!(f, "BSP batch {batch} vertex {vertex} has a non-finite value")
            }
            BspDrawError::NonTriangleIndices { batch, index_count } => {
                write!(
                    f,
                    "BSP batch {batch} index count {index_count} is not a multiple of 3"
                )
            }
            BspDrawError::IndexOutOfRange {
                batch,
                index,
                vertex_count,
            } => {
                write!(
                    f,
                    "BSP batch {batch} index {index} exceeds vertex count {vertex_count}"
                )
            }
            BspDrawError::BufferTooLarge { what, bytes, limit } => {
                write!(
                    f,
                    "BSP {what} buffer of {bytes} bytes exceeds device limit of {limit} bytes"
                )
            }
            BspDrawError::NonFiniteCamera => {
                f.write_str("BSP camera uniform contains a non-finite value")
            }
            BspDrawError::InvalidLighting(reason) => {
                write!(f, "invalid BSP lighting uniform: {reason}")
            }
            BspDrawError::InvalidMaterial(reason) => {
                write!(f, "invalid BSP material parameters: {reason}")
            }
            BspDrawError::InvalidLightmap(reason) => {
                write!(f, "invalid BSP lightmap parameters: {reason}")
            }
        }
    }
}

impl std::error::Error for BspDrawError {}

/// Camera parameters passed to [`BspRenderer::draw`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspCameraUniform {
    /// Column-major reverse-Z view-projection matrix (`crate::frame::perspective_reverse_z_infinite * view`).
    pub view_proj: Mat4,
    /// Camera world position in uu, used for distance fog.
    pub eye_position: [f32; 3],
}

impl BspCameraUniform {
    pub fn new(view_proj: Mat4, eye_position: [f32; 3]) -> Self {
        Self {
            view_proj,
            eye_position,
        }
    }
}

/// Linear / UE3 Exponential Height Fog parameters for BSP shading (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspFogParams {
    /// Linear RGB fog color.
    pub color: [f32; 3],
    /// Distance in uu where fog starts.
    pub start: f32,
    /// Distance in uu where legacy linear fog reaches `density` (must satisfy `end >= start`).
    pub end: f32,
    /// Maximum fog blend factor in `0.0..=1.0` (`0.0` disables fog).
    pub density: f32,
    /// Reference height-fog plane world Z in UE3 uu.
    pub height: f32,
    /// Exponential height-fog vertical falloff rate in `1/uu`.
    pub height_falloff: f32,
    /// Exponential fog density in `1/uu` (`0.0` selects linear `start..end`).
    pub exp_density: f32,
    /// Warm directional sun inscattering weight in `0.0..=1.0`.
    pub inscatter_strength: f32,
    /// `true` for classic UE3 `HeightFogComponent` uniform-below-ceiling slab evaluation.
    pub is_slab: bool,
    /// Maximum world distance (uu) over which primary height fog integrates.
    pub extinction_distance: f32,
    /// Optional secondary stacked height-fog layer.
    pub secondary: Option<FogLayerParams>,
    /// Twilight near-fog blue-excess guard weight in `0.0..=1.0` (`0.0` is bit-invariant; UNVERIFIED).
    pub sky_twilight_weight: f32,
}

impl BspFogParams {
    /// Fog disabled (`density = 0.0`).
    pub fn disabled() -> Self {
        Self {
            color: [0.45, 0.60, 0.80],
            start: 4_000.0,
            end: 20_000.0,
            density: 0.0,
            height: crate::render::DEFAULT_FOG_HEIGHT,
            height_falloff: 0.0,
            exp_density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000.0,
            secondary: None,
            sky_twilight_weight: 0.0,
        }
    }

    /// Linear distance fog from `start` to `end` uu.
    pub fn linear(color: [f32; 3], start: f32, end: f32, density: f32) -> Self {
        Self {
            color,
            start,
            end,
            density,
            height: crate::render::DEFAULT_FOG_HEIGHT,
            height_falloff: 0.0,
            exp_density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000.0_f32.max(start),
            secondary: None,
            sky_twilight_weight: 0.0,
        }
    }

    /// Converts shared [`FogParams`] verbatim so BSP fog matches static meshes and terrain (**UNVERIFIED**).
    pub fn from_fog_params(fog: &FogParams) -> Self {
        let fog = fog.sanitized();
        let mut out = Self::linear(fog.color, fog.start, fog.end, fog.max_opacity).with_height_fog(
            fog.height,
            fog.height_falloff,
            fog.density,
            fog.inscatter_strength,
        );
        out.is_slab = fog.is_slab;
        out.extinction_distance = fog.extinction_distance;
        out.secondary = fog.secondary;
        out.sky_twilight_weight = fog.sky_twilight_weight;
        out
    }

    /// Sets the twilight near-fog blue-excess guard weight (`0.0..=1.0`, bit-invariant at `0.0`).
    pub fn with_twilight_weight(mut self, weight: f32) -> Self {
        self.sky_twilight_weight = weight;
        self
    }

    /// Attaches UE3 Exponential Height Fog + directional sun inscattering parameters matching `render.rs`.
    pub fn with_height_fog(
        mut self,
        height: f32,
        height_falloff: f32,
        exp_density: f32,
        inscatter_strength: f32,
    ) -> Self {
        self.height = height;
        self.height_falloff = height_falloff;
        self.exp_density = exp_density;
        self.inscatter_strength = inscatter_strength;
        self
    }
}

impl Default for BspFogParams {
    fn default() -> Self {
        Self::disabled()
    }
}

/// Sun, ambient/sky hemisphere, exposure, and distance fog parameters for [`BspRenderer::draw`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspLightingUniform {
    /// Direction toward the sun (Z-up, normalised in the shader).
    pub sun_direction: [f32; 3],
    /// Linear sun RGB color times brightness.
    pub sun_color: [f32; 3],
    /// Linear upper-hemisphere sky/ambient RGB color times brightness.
    pub sky_upper: [f32; 3],
    /// Linear lower-hemisphere sky/ambient RGB color times brightness.
    pub sky_lower: [f32; 3],
    /// Exposure multiplier applied to `(sky + sun)`.
    pub exposure: f32,
    /// Distance fog parameters.
    pub fog: BspFogParams,
    /// Optional cooked `PostProcessSettings.RimShader_Color` linear RGB tint (**UNVERIFIED**).
    pub rim_color: Option<[f32; 3]>,
}

impl BspLightingUniform {
    /// Converts `crate::render::Lighting` plus fog parameters into a [`BspLightingUniform`].
    pub fn from_scene_lighting(lighting: &Lighting, fog: BspFogParams) -> Self {
        Self {
            sun_direction: lighting.sun_direction,
            sun_color: lighting.sun,
            sky_upper: lighting.sky_upper,
            sky_lower: lighting.sky_lower,
            exposure: lighting.exposure,
            fog,
            rim_color: lighting.rim_color(),
        }
    }

    /// Attaches an optional cooked `PostProcessSettings.RimShader_Color` tint (**UNVERIFIED**).
    pub fn with_rim_color(mut self, rim_color: Option<[f32; 3]>) -> Self {
        self.rim_color = rim_color;
        self
    }

    /// Default viewer lighting matching [`Lighting::viewer`] with fog disabled.
    pub fn viewer() -> Self {
        Self::from_scene_lighting(&Lighting::viewer(), BspFogParams::disabled())
    }
}

/// Distance-field shadow map penumbra half-width matching [`crate::render::DISTANCE_FIELD_HALF_WIDTH`]
/// (**UNVERIFIED** host calibration).
pub const BSP_DISTANCE_FIELD_HALF_WIDTH: f32 = DISTANCE_FIELD_HALF_WIDTH;

/// Tight world-space axis-aligned bounding box (UE3 uu, Z-up) for one BSP draw batch or cluster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspAabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl BspAabb {
    /// Builds a tight AABB enclosing every finite position in `positions`. Returns `None` if empty
    /// or if any position contains a non-finite float.
    pub fn from_positions<I>(positions: I) -> Option<Self>
    where
        I: IntoIterator<Item = [f32; 3]>,
    {
        let mut iter = positions.into_iter();
        let first = iter.next()?;
        if !is_finite_3(first) {
            return None;
        }
        let mut min = first;
        let mut max = first;
        for p in iter {
            if !is_finite_3(p) {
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

    /// Computes a tight world-space AABB enclosing all vertices of `batch`.
    pub fn from_batch(batch: &BspSurfaceBatch) -> Option<Self> {
        Self::from_positions(batch.vertices.iter().map(|v| v.position))
    }

    /// Extent along each world axis (`max - min`).
    pub fn extent(&self) -> [f32; 3] {
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }

    /// Largest single-axis span (`max(dx, dy, dz)`).
    pub fn max_extent(&self) -> f32 {
        let e = self.extent();
        e[0].max(e[1]).max(e[2])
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
        is_finite_3(self.min)
            && is_finite_3(self.max)
            && self.min[0] <= self.max[0]
            && self.min[1] <= self.max[1]
            && self.min[2] <= self.max[2]
    }

    /// Conservative frustum intersection test delegating to [`Frustum::intersects_aabb`].
    pub fn intersects_frustum(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.min, self.max)
    }
}

/// Extracts the six `wgpu` clip-space frustum planes from a column-major `view_proj` matrix
/// (supporting reverse-Z infinite, reverse-Z finite, and standard `[0, 1]` clip depth).
pub fn extract_frustum(view_proj: &Mat4) -> Frustum {
    Frustum::from_view_proj(view_proj)
}

/// Per-frame frustum-culling counters reported by [`BspRenderer::last_cull_stats`] and
/// [`BspRenderer::draw_bound_with_frustum`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BspCullStats {
    pub total_batches: usize,
    pub drawn_batches: usize,
    pub culled_batches: usize,
    pub drawn_triangles: u64,
    pub culled_triangles: u64,
}

/// Deterministic content-and-format key for deduplicating uploaded BSP GPU textures in a
/// [`BTreeMap`] cache (N7 compliant; zero `HashMap`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BspTextureCacheKey {
    /// `true` for sRGB diffuse textures, `false` for linear normals/lightmaps/shadowmaps.
    pub srgb: bool,
    /// `None` for RGBA8, `Some(1)` for BC1 (`PF_DXT1`), `Some(3)` for BC3 (`PF_DXT5`).
    pub compressed_format: Option<u8>,
    pub width: u32,
    pub height: u32,
    pub mip_count: usize,
    pub total_bytes: u64,
    pub content_hash: u64,
}

/// Baked UE3 directional lightmap textures and atlas transform for one BSP batch
/// (**UNVERIFIED** host approximation matching [`crate::render`]).
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct BspLightmapInput {
    /// Coefficient 0 (`EnvironmentLightmap*`, uploaded linear).
    pub coeff_0: Option<GpuTexture>,
    /// Coefficient 1 (`DominantBouncemap*`, uploaded linear).
    pub coeff_1: Option<GpuTexture>,
    /// Linear RGB scale multiplied with coefficient 0.
    pub scale_0: [f32; 3],
    /// Linear RGB scale multiplied with coefficient 1.
    pub scale_1: [f32; 3],
    /// Atlas UV scale (`lm_uv * uv_scale + uv_bias`).
    pub uv_scale: [f32; 2],
    /// Atlas UV bias.
    pub uv_bias: [f32; 2],
}

impl BspLightmapInput {
    /// Constructs a baked lightmap input from GPU-ready (`GpuTexture`) coefficient textures.
    pub fn from_gpu_textures(
        coeff_0: Option<GpuTexture>,
        coeff_1: Option<GpuTexture>,
        scale_0: [f32; 3],
        scale_1: [f32; 3],
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
    ) -> Self {
        Self {
            coeff_0,
            coeff_1,
            scale_0,
            scale_1,
            uv_scale,
            uv_bias,
        }
    }

    /// Constructs a baked lightmap input from CPU-decoded RGBA8 `TextureAsset`s.
    pub fn from_rgba(
        coeff_0: Option<TextureAsset>,
        coeff_1: Option<TextureAsset>,
        scale_0: [f32; 3],
        scale_1: [f32; 3],
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
    ) -> Self {
        Self::from_gpu_textures(
            coeff_0.map(GpuTexture::Rgba),
            coeff_1.map(GpuTexture::Rgba),
            scale_0,
            scale_1,
            uv_scale,
            uv_bias,
        )
    }

    /// Validates that all scales are finite non-negative and UV parameters are finite.
    pub fn validate(&self) -> Result<(), BspDrawError> {
        if !is_finite_3(self.scale_0)
            || !is_finite_3(self.scale_1)
            || self.scale_0.iter().any(|&v| v < 0.0)
            || self.scale_1.iter().any(|&v| v < 0.0)
        {
            return Err(BspDrawError::InvalidLightmap(
                "lightmap scales must be finite and non-negative",
            ));
        }
        if !is_finite_2(self.uv_scale) || !is_finite_2(self.uv_bias) {
            return Err(BspDrawError::InvalidLightmap(
                "lightmap UV scale and bias must be finite",
            ));
        }
        Ok(())
    }
}

/// Baked dominant directional light shadowmap texture and atlas transform for one BSP batch
/// (**UNVERIFIED** host approximation matching [`crate::render`]).
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct BspShadowmapInput {
    /// Dominant-light shadow texture (`ShadowMapTexture2D`, uploaded linear).
    pub texture: GpuTexture,
    /// Atlas UV scale (`lm_uv * uv_scale + uv_bias`).
    pub uv_scale: [f32; 2],
    /// Atlas UV bias.
    pub uv_bias: [f32; 2],
    /// `true` for direct shadow-factor textures (`shadow_mode = 1.0`), `false` for distance-field
    /// shadow maps (`shadow_mode = 2.0`, smoothstep penumbra around `0.5 ± 0.05`; **UNVERIFIED**).
    pub shadow_factor: bool,
}

impl BspShadowmapInput {
    /// Constructs a shadowmap input from a GPU-ready [`GpuTexture`].
    pub fn from_gpu_texture(
        texture: GpuTexture,
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
        shadow_factor: bool,
    ) -> Self {
        Self {
            texture,
            uv_scale,
            uv_bias,
            shadow_factor,
        }
    }

    /// Constructs a shadowmap input from a CPU-decoded RGBA8 [`TextureAsset`].
    pub fn from_rgba(
        texture: TextureAsset,
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
        shadow_factor: bool,
    ) -> Self {
        Self::from_gpu_texture(GpuTexture::Rgba(texture), uv_scale, uv_bias, shadow_factor)
    }

    /// Validates that UV scale and bias are finite.
    pub fn validate(&self) -> Result<(), BspDrawError> {
        if !is_finite_2(self.uv_scale) || !is_finite_2(self.uv_bias) {
            return Err(BspDrawError::InvalidLightmap(
                "shadowmap UV scale and bias must be finite",
            ));
        }
        Ok(())
    }
}

/// Resolved per-material textures and shading overrides supplied to [`BspRenderer::from_batches`].
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct BspMaterialInput {
    /// Decoded diffuse texture (uploaded sRGB). When `None` (and `diffuse_gpu` is `None`),
    /// the renderer binds a neutral grey texture.
    pub diffuse: Option<TextureAsset>,
    /// Optional decoded tangent-space normal map (uploaded linear). When `None` (and `normal_gpu`
    /// is `None`), a flat normal texture is bound.
    pub normal_map: Option<TextureAsset>,
    /// Optional GPU-native diffuse texture (BC1/BC3 or RGBA8). Takes precedence over [`Self::diffuse`].
    pub diffuse_gpu: Option<GpuTexture>,
    /// Optional GPU-native normal map (BC1/BC3 or RGBA8). Takes precedence over [`Self::normal_map`].
    pub normal_gpu: Option<GpuTexture>,
    /// Linear RGB tint multiplied with the diffuse texture (default `[1.0, 1.0, 1.0]`).
    pub tint: [f32; 3],
    /// Normal perturbation strength (`0.0` disables normal perturbation). Defaults to `1.0` when a
    /// normal map is present, or `0.0` when absent.
    pub normal_strength: f32,
    /// When `true`, direct sunlight (diffuse + specular) is occluded on this BSP batch for indoor
    /// surfaces (matching `render.rs` `ShadowMode::Occluded`; default `false`, **UNVERIFIED**).
    pub sun_occluded: bool,
    /// Optional baked directional lightmap (`EnvironmentLightmap` + `DominantBouncemap`; **UNVERIFIED**).
    pub lightmap: Option<BspLightmapInput>,
    /// Optional baked dominant directional light shadowmap (**UNVERIFIED**).
    pub shadowmap: Option<BspShadowmapInput>,
    /// Optional explicit per-vertex lightmap UVs matching `batch.vertices.len()`. When `None`,
    /// vertex `uv` coordinates are used as the base lightmap UV channel.
    pub lightmap_uvs: Option<Vec<[f32; 2]>>,
    /// Strength of bounded geometric corner/overhang vertex AO on unlightmapped batches in
    /// `0.0..=1.0` (default `1.0`; ignored when a baked lightmap is bound; **UNVERIFIED**).
    pub ambient_occlusion_strength: f32,
    /// Optional explicit `(specular_scale, specular_power)` override clamped to
    /// `([0.0, 0.5], [4.0, 128.0])` (`None` keeps bit-identical legacy `0.12 / 24.0`; **UNVERIFIED**).
    pub specular_override: Option<(f32, f32)>,
    /// Whether this BSP material batch casts real-time directional sun shadows into Pass 0
    /// (`true` by default; `false` skips the batch in [`BspRenderer::draw_shadow_pass`];
    /// **UNVERIFIED**).
    pub cast_shadow: bool,
}

impl Default for BspMaterialInput {
    fn default() -> Self {
        Self::fallback_neutral()
    }
}

impl BspMaterialInput {
    /// Fallback neutral grey material with no normal map and unity linear tint.
    pub fn fallback_neutral() -> Self {
        Self {
            diffuse: None,
            normal_map: None,
            diffuse_gpu: None,
            normal_gpu: None,
            tint: [1.0, 1.0, 1.0],
            normal_strength: 0.0,
            sun_occluded: false,
            lightmap: None,
            shadowmap: None,
            lightmap_uvs: None,
            ambient_occlusion_strength: 1.0,
            specular_override: None,
            cast_shadow: true,
        }
    }

    /// Material with a decoded diffuse texture, optional normal map, and linear RGB tint.
    pub fn new(
        diffuse: Option<TextureAsset>,
        normal_map: Option<TextureAsset>,
        tint: [f32; 3],
    ) -> Self {
        let normal_strength = if normal_map.is_some() { 1.0 } else { 0.0 };
        Self {
            diffuse,
            normal_map,
            diffuse_gpu: None,
            normal_gpu: None,
            tint,
            normal_strength,
            sun_occluded: false,
            lightmap: None,
            shadowmap: None,
            lightmap_uvs: None,
            ambient_occlusion_strength: 1.0,
            specular_override: None,
            cast_shadow: true,
        }
    }

    /// Material with GPU-native (`GpuTexture`) diffuse and optional normal map, keeping BC1/BC3
    /// compressed blocks on adapters with `TEXTURE_COMPRESSION_BC` and falling back to RGBA8 cleanly.
    pub fn from_gpu_textures(
        diffuse: Option<GpuTexture>,
        normal_map: Option<GpuTexture>,
        tint: [f32; 3],
    ) -> Self {
        let normal_strength = if normal_map.is_some() { 1.0 } else { 0.0 };
        Self {
            diffuse: None,
            normal_map: None,
            diffuse_gpu: diffuse,
            normal_gpu: normal_map,
            tint,
            normal_strength,
            sun_occluded: false,
            lightmap: None,
            shadowmap: None,
            lightmap_uvs: None,
            ambient_occlusion_strength: 1.0,
            specular_override: None,
            cast_shadow: true,
        }
    }

    /// Marks this BSP material batch as indoor `sun_occluded` (suppressing direct sun diffuse + specular).
    pub fn with_sun_occluded(mut self, sun_occluded: bool) -> Self {
        self.sun_occluded = sun_occluded;
        self
    }

    /// Controls whether this BSP material batch casts real-time directional shadows in Pass 0
    /// (`false` skips sky/translucent/no-shadow surfaces cleanly; **UNVERIFIED**).
    pub fn with_cast_shadow(mut self, cast_shadow: bool) -> Self {
        self.cast_shadow = cast_shadow;
        self
    }

    /// Attaches a baked directional lightmap (`EnvironmentLightmap` + `DominantBouncemap`; **UNVERIFIED**).
    pub fn with_lightmap(mut self, lightmap: BspLightmapInput) -> Self {
        self.lightmap = Some(lightmap);
        self
    }

    /// Attaches a baked dominant directional light shadowmap (**UNVERIFIED**).
    pub fn with_shadowmap(mut self, shadowmap: BspShadowmapInput) -> Self {
        self.shadowmap = Some(shadowmap);
        self
    }

    /// Supplies explicit per-vertex lightmap UVs (must match the batch's vertex count).
    pub fn with_lightmap_uvs(mut self, uvs: Vec<[f32; 2]>) -> Self {
        self.lightmap_uvs = Some(uvs);
        self
    }

    /// Sets unlightmapped geometric vertex AO blend strength in `0.0..=1.0` (`0.0` disables vertex AO).
    pub fn with_ambient_occlusion_strength(mut self, strength: f32) -> Self {
        self.ambient_occlusion_strength = strength;
        self
    }

    /// Sets explicit clamped `(specular_scale, specular_power)` override (**UNVERIFIED**).
    pub fn with_specular(mut self, specular_scale: f32, specular_power: f32) -> Self {
        self.specular_override = Some(sanitize_bsp_specular_params(specular_scale, specular_power));
        self
    }

    /// Derives and sets a clamped `(specular_scale, specular_power)` override from a surface
    /// roughness scalar in `[0.08, 1.0]` (matte asphalt/stone `>= 0.85` suppresses plaza specular
    /// blowout; **UNVERIFIED**).
    pub fn with_roughness(mut self, roughness: f32) -> Self {
        self.specular_override = Some(bsp_specular_from_roughness(roughness));
        self
    }

    /// Derives effective per-batch `sun_occluded` from explicit [`Self::sun_occluded`] OR cooked
    /// BSP lightmap/shadowmap data via [`derive_bsp_batch_sun_occluded`] (**UNVERIFIED**).
    pub fn effective_sun_occluded(&self, batch: Option<&BspSurfaceBatch>) -> bool {
        derive_bsp_batch_sun_occluded(self, batch)
    }
}

fn bsp_uv_rect_for_batch(
    lightmap_uvs: Option<&[[f32; 2]]>,
    batch: Option<&BspSurfaceBatch>,
    uv_scale: [f32; 2],
    uv_bias: [f32; 2],
) -> Option<([f32; 2], [f32; 2])> {
    if !is_finite_2(uv_scale) || !is_finite_2(uv_bias) {
        return None;
    }
    let transform = |uv: [f32; 2]| -> Option<[f32; 2]> {
        if !is_finite_2(uv) {
            return None;
        }
        let bx = uv[0].clamp(0.0, 1.0);
        let by = uv[1].clamp(0.0, 1.0);
        let u = (bx * uv_scale[0] + uv_bias[0]).clamp(0.0, 1.0);
        let v = (by * uv_scale[1] + uv_bias[1]).clamp(0.0, 1.0);
        if u.is_finite() && v.is_finite() {
            Some([u, v])
        } else {
            None
        }
    };

    let mut min_uv = [1.0f32, 1.0f32];
    let mut max_uv = [0.0f32, 0.0f32];
    let mut any = false;
    if let Some(uvs) = lightmap_uvs {
        for &uv in uvs {
            let t = transform(uv)?;
            min_uv[0] = min_uv[0].min(t[0]);
            min_uv[1] = min_uv[1].min(t[1]);
            max_uv[0] = max_uv[0].max(t[0]);
            max_uv[1] = max_uv[1].max(t[1]);
            any = true;
        }
    } else if let Some(b) = batch {
        for v in &b.vertices {
            let t = transform(v.uv)?;
            min_uv[0] = min_uv[0].min(t[0]);
            min_uv[1] = min_uv[1].min(t[1]);
            max_uv[0] = max_uv[0].max(t[0]);
            max_uv[1] = max_uv[1].max(t[1]);
            any = true;
        }
    }
    if !any {
        let a = transform([0.0, 0.0])?;
        let b = transform([1.0, 1.0])?;
        min_uv = [a[0].min(b[0]), a[1].min(b[1])];
        max_uv = [a[0].max(b[0]), a[1].max(b[1])];
    }
    Some((min_uv, max_uv))
}

fn scan_rgba_uv_rect_peak(
    width: u32,
    height: u32,
    rgba: &[u8],
    min_uv: [f32; 2],
    max_uv: [f32; 2],
    mut metric: impl FnMut(u8, u8, u8) -> f32,
) -> Option<f32> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))?;
    if rgba.len() != expected {
        return None;
    }
    let w_max = width - 1;
    let h_max = height - 1;
    let x0 = ((min_uv[0].clamp(0.0, 1.0) * (w_max as f32)).floor() as i64 - 1)
        .clamp(0, i64::from(w_max)) as u32;
    let x1 = ((max_uv[0].clamp(0.0, 1.0) * (w_max as f32)).ceil() as i64 + 1)
        .clamp(0, i64::from(w_max)) as u32;
    let y0 = ((min_uv[1].clamp(0.0, 1.0) * (h_max as f32)).floor() as i64 - 1)
        .clamp(0, i64::from(h_max)) as u32;
    let y1 = ((max_uv[1].clamp(0.0, 1.0) * (h_max as f32)).ceil() as i64 + 1)
        .clamp(0, i64::from(h_max)) as u32;
    let span_x = x1.saturating_sub(x0) + 1;
    let span_y = y1.saturating_sub(y0) + 1;
    let step_x = span_x.div_ceil(64).max(1);
    let step_y = span_y.div_ceil(64).max(1);

    let mut peak = 0.0f32;
    let mut eval_px = |x: u32, y: u32| {
        let off = ((y as usize) * (width as usize) + (x as usize)) * 4;
        let val = metric(rgba[off], rgba[off + 1], rgba[off + 2]);
        if val.is_finite() && val > peak {
            peak = val;
        }
    };
    let mut y = y0;
    loop {
        let mut x = x0;
        loop {
            eval_px(x, y);
            if x >= x1 {
                break;
            }
            x = x.saturating_add(step_x).min(x1);
        }
        if y >= y1 {
            break;
        }
        y = y.saturating_add(step_y).min(y1);
    }
    Some(peak)
}

fn gpu_texture_uv_rect_peak(
    tex: &GpuTexture,
    min_uv: [f32; 2],
    max_uv: [f32; 2],
    metric: impl FnMut(u8, u8, u8) -> f32,
) -> Option<f32> {
    match tex {
        GpuTexture::Rgba(rgba_tex) => {
            let mip = rgba_tex.mips.iter().find(|m| {
                m.width > 0
                    && m.height > 0
                    && (m.width as usize)
                        .checked_mul(m.height as usize)
                        .and_then(|px| px.checked_mul(4))
                        == Some(m.rgba.len())
            })?;
            scan_rgba_uv_rect_peak(mip.width, mip.height, &mip.rgba, min_uv, max_uv, metric)
        }
        GpuTexture::Compressed(comp) => {
            let u_span = (max_uv[0] - min_uv[0]).abs().max(1e-4);
            let v_span = (max_uv[1] - min_uv[1]).abs().max(1e-4);
            let mut chosen = None;
            for mip in &comp.mips {
                if mip.width == 0
                    || mip.height == 0
                    || comp.format.expected_bytes(mip.width, mip.height) != Ok(mip.data.len())
                {
                    continue;
                }
                chosen = Some(mip);
                let covers_rect = (mip.width as f32 * u_span) >= 4.0
                    && (mip.height as f32 * v_span) >= 4.0;
                if mip.width <= 64 && mip.height <= 64 && covers_rect {
                    break;
                }
            }
            let mip = chosen?;
            let decoded = comp.format.decode_rgba(&mip.data, mip.width, mip.height).ok()?;
            scan_rgba_uv_rect_peak(mip.width, mip.height, &decoded, min_uv, max_uv, metric)
        }
        _ => None,
    }
}

/// Derives per-batch indoor `sun_occluded` from explicit [`BspMaterialInput::sun_occluded`] OR
/// cooked BSP surface shadowmaps / directional lightmaps (**UNVERIFIED** host approximation):
///
/// 1. Explicit `mat.sun_occluded == true` is always preserved.
/// 2. If a cooked [`BspShadowmapInput`] is attached, samples the batch's padded shadowmap UV
///    region (`[lm_uv * uv_scale + uv_bias]`):
///    - For direct shadow-factor textures (`shadow_factor == true`), returns `true` iff every
///      sampled texel has red channel `<= BSP_SHADOW_FACTOR_OCCLUDED_EPS` (`0.02`).
///    - For distance-field shadowmaps (`shadow_factor == false`), returns `true` iff every
///      sampled texel has red channel `<= 0.5 - BSP_DISTANCE_FIELD_HALF_WIDTH` (`0.45`, exact
///      zero of `smoothstep(0.45, 0.55, texel)`).
///    - If any sampled texel is sunlit above threshold, returns `false` (never overrides a sunlit
///      shadowmap).
/// 3. Else if a cooked [`BspLightmapInput`] with at least one bound coefficient texture is
///    attached (and no shadowmap), returns `true` iff the directional bounce (`DominantBouncemap`,
///    `coeff_1 * scale_1`) has zero linear luminance (`<= BSP_LIGHTMAP_ZERO_SUN_EPS`) across the
///    batch's lightmap UV region.
/// 4. Unlightmapped batches without shadowmaps default to `false` so outdoor BSP geometry stays
///    sunlit unless explicitly marked occluded.
pub fn derive_bsp_batch_sun_occluded(
    mat: &BspMaterialInput,
    batch: Option<&BspSurfaceBatch>,
) -> bool {
    if mat.sun_occluded {
        return true;
    }
    if let Some(sm) = &mat.shadowmap {
        let Some((min_uv, max_uv)) = bsp_uv_rect_for_batch(
            mat.lightmap_uvs.as_deref(),
            batch,
            sm.uv_scale,
            sm.uv_bias,
        ) else {
            return false;
        };
        let Some(max_r) =
            gpu_texture_uv_rect_peak(&sm.texture, min_uv, max_uv, |r, _, _| f32::from(r) / 255.0)
        else {
            return false;
        };
        let threshold = if sm.shadow_factor {
            BSP_SHADOW_FACTOR_OCCLUDED_EPS
        } else {
            0.5 - BSP_DISTANCE_FIELD_HALF_WIDTH
        };
        return max_r <= threshold;
    }
    if let Some(lm) = &mat.lightmap {
        if lm.coeff_0.is_none() && lm.coeff_1.is_none() {
            return false;
        }
        if !is_finite_3(lm.scale_1) || lm.scale_1.iter().any(|&v| v < 0.0) {
            return false;
        }
        let max_scale1 = lm.scale_1[0].max(lm.scale_1[1]).max(lm.scale_1[2]);
        let Some(c1_tex) = &lm.coeff_1 else {
            return true;
        };
        if max_scale1 <= BSP_LIGHTMAP_ZERO_SUN_EPS {
            return true;
        }
        let Some((min_uv, max_uv)) = bsp_uv_rect_for_batch(
            mat.lightmap_uvs.as_deref(),
            batch,
            lm.uv_scale,
            lm.uv_bias,
        ) else {
            return false;
        };
        let s1 = lm.scale_1;
        let Some(max_c1_luma) = gpu_texture_uv_rect_peak(c1_tex, min_uv, max_uv, |r, g, b| {
            let lin_r = (f32::from(r) / 255.0) * s1[0];
            let lin_g = (f32::from(g) / 255.0) * s1[1];
            let lin_b = (f32::from(b) / 255.0) * s1[2];
            0.299 * lin_r + 0.587 * lin_g + 0.114 * lin_b
        }) else {
            return false;
        };
        return max_c1_luma <= BSP_LIGHTMAP_ZERO_SUN_EPS;
    }
    false
}

/// Resolves one BSP batch's diffuse texture, optional normal map, and linear tint through a
/// GPU-native [`GpuTexture`] decoder (preserving native BC1/BC3 blocks when supported; **UNVERIFIED**).
pub fn resolve_bsp_material_input_gpu(
    paths: Option<&BspMaterialPaths>,
    textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
) -> BspMaterialInput {
    let Some(paths) = paths else {
        return BspMaterialInput::fallback_neutral();
    };
    let mut pick_decoded = |candidates: &[crate::draw::DiffuseCandidate]| -> Option<GpuTexture> {
        let mut failed: Vec<String> = Vec::new();
        loop {
            let pick = pick_from(candidates, &|p| !failed.iter().any(|f| f == p))?;
            let path = pick.path.clone();
            match textures(&path) {
                Ok(tex) => return Some(tex),
                Err(_) => failed.push(path),
            }
        }
    };
    let diffuse = pick_decoded(&paths.diffuse);
    let normal_map = pick_decoded(&paths.normal);
    let tint = if is_finite_3(paths.tint) {
        [
            paths.tint[0].max(0.0),
            paths.tint[1].max(0.0),
            paths.tint[2].max(0.0),
        ]
    } else {
        [1.0, 1.0, 1.0]
    };
    let mut out = BspMaterialInput::from_gpu_textures(diffuse, normal_map, tint);
    if let Some((spec_scale, spec_power)) = paths.specular_override {
        out = out.with_specular(spec_scale, spec_power);
    }
    out
}

/// CPU-validated vertex and index byte buffers for one [`BspSurfaceBatch`] (or spatial cluster).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedBspBatch {
    pub vertex_bytes: Vec<u8>,
    pub index_bytes: Vec<u8>,
    pub vertex_count: u32,
    pub index_count: u32,
}

fn is_finite_3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn is_finite_2(v: [f32; 2]) -> bool {
    v[0].is_finite() && v[1].is_finite()
}

fn push_f32s(out: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Validates and packs one [`BspSurfaceBatch`] into little-endian vertex and `u32` index byte
/// buffers using vertex `uv` as default lightmap UVs and unity vertex AO (`1.0`).
pub fn pack_batch_buffers(
    batch_index: usize,
    batch: &BspSurfaceBatch,
) -> Result<PackedBspBatch, BspDrawError> {
    pack_batch_buffers_with_lighting(batch_index, batch, None, None)
}

/// Validates and packs one [`BspSurfaceBatch`] with optional per-vertex lightmap UVs and geometric
/// vertex ambient occlusion values into [`BSP_VERTEX_BYTES`]-stride GPU vertex bytes.
pub fn pack_batch_buffers_with_lighting(
    batch_index: usize,
    batch: &BspSurfaceBatch,
    lightmap_uvs: Option<&[[f32; 2]]>,
    vertex_ao: Option<&[f32]>,
) -> Result<PackedBspBatch, BspDrawError> {
    if batch.indices.len() % 3 != 0 {
        return Err(BspDrawError::NonTriangleIndices {
            batch: batch_index,
            index_count: batch.indices.len(),
        });
    }
    let vertex_count = batch.vertices.len();
    if let Some(uvs) = lightmap_uvs {
        if uvs.len() != vertex_count {
            return Err(BspDrawError::InvalidLightmap(
                "lightmap_uvs length must match batch vertex count",
            ));
        }
        for &uv in uvs {
            if !is_finite_2(uv) {
                return Err(BspDrawError::InvalidLightmap(
                    "lightmap_uvs contains a non-finite coordinate",
                ));
            }
        }
    }
    if let Some(ao) = vertex_ao
        && ao.len() != vertex_count
    {
        return Err(BspDrawError::InvalidLightmap(
            "vertex_ao length must match batch vertex count",
        ));
    }
    for (vi, v) in batch.vertices.iter().enumerate() {
        if !is_finite_3(v.position) || !is_finite_3(v.normal) || !is_finite_2(v.uv) {
            return Err(BspDrawError::NonFiniteVertex {
                batch: batch_index,
                vertex: vi,
            });
        }
    }
    for &idx in &batch.indices {
        if (idx as usize) >= vertex_count {
            return Err(BspDrawError::IndexOutOfRange {
                batch: batch_index,
                index: idx,
                vertex_count,
            });
        }
    }

    let mut vertex_bytes = Vec::with_capacity(vertex_count * BSP_VERTEX_BYTES);
    for (vi, v) in batch.vertices.iter().enumerate() {
        let lm_uv = lightmap_uvs.map_or(v.uv, |uvs| uvs[vi]);
        let ao = vertex_ao
            .map_or(1.0, |slice| {
                let raw = slice[vi];
                if raw.is_finite() {
                    raw.clamp(MIN_VERTEX_AO, 1.0)
                } else {
                    1.0
                }
            });
        pack_vertex_full(v, lm_uv, ao, &mut vertex_bytes);
    }
    let mut index_bytes = Vec::with_capacity(batch.indices.len() * 4);
    for &idx in &batch.indices {
        index_bytes.extend_from_slice(&idx.to_le_bytes());
    }
    Ok(PackedBspBatch {
        vertex_bytes,
        index_bytes,
        vertex_count: u32::try_from(vertex_count).unwrap_or(u32::MAX),
        index_count: u32::try_from(batch.indices.len()).unwrap_or(u32::MAX),
    })
}

/// Normalizes a BSP vertex normal in `f64` precision so degenerate zero-length normals fall back
/// cleanly to Z-up `[0.0, 0.0, 1.0]` and huge-magnitude normals never overflow `length()` in WGSL,
/// while preserving already unit-length normals verbatim.
pub fn sanitize_bsp_normal(normal: [f32; 3]) -> [f32; 3] {
    if !is_finite_3(normal) {
        return [0.0, 0.0, 1.0];
    }
    let nx = f64::from(normal[0]);
    let ny = f64::from(normal[1]);
    let nz = f64::from(normal[2]);
    let len_sq = nx * nx + ny * ny + nz * nz;
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return [0.0, 0.0, 1.0];
    }
    let len = sqrt_f64(len_sq);
    if !len.is_finite() || len <= 1e-6 {
        return [0.0, 0.0, 1.0];
    }
    if (len - 1.0).abs() <= 1e-4 {
        return normal;
    }
    let inv = 1.0 / len;
    let out = [(nx * inv) as f32, (ny * inv) as f32, (nz * inv) as f32];
    if is_finite_3(out) {
        out
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn pack_vertex_full(v: &BspVertex, lm_uv: [f32; 2], vertex_ao: f32, out: &mut Vec<u8>) {
    let normal = sanitize_bsp_normal(v.normal);
    push_f32s(out, &v.position);
    push_f32s(out, &normal);
    push_f32s(out, &v.uv);
    push_f32s(out, &lm_uv);
    push_f32s(out, &[vertex_ao]);
}

/// Validates and packs [`BspCameraUniform`] into its 80-byte GPU layout.
pub fn pack_camera_uniform(
    camera: &BspCameraUniform,
) -> Result<[u8; CAMERA_UNIFORM_BYTES], BspDrawError> {
    if !camera.view_proj.is_finite() || !is_finite_3(camera.eye_position) {
        return Err(BspDrawError::NonFiniteCamera);
    }
    let mut out = Vec::with_capacity(CAMERA_UNIFORM_BYTES);
    for col in &camera.view_proj.cols {
        push_f32s(&mut out, col);
    }
    push_f32s(&mut out, &camera.eye_position);
    push_f32s(&mut out, &[0.0]);
    let mut fixed = [0u8; CAMERA_UNIFORM_BYTES];
    fixed.copy_from_slice(&out);
    Ok(fixed)
}

/// Validates and packs [`BspLightingUniform`] into its 176-byte GPU layout with inline fog enabled.
pub fn pack_lighting_uniform(
    lighting: &BspLightingUniform,
) -> Result<[u8; LIGHTING_UNIFORM_BYTES], BspDrawError> {
    pack_lighting_uniform_with_fog_mode(lighting, false)
}

/// Validates and packs [`BspLightingUniform`] into its 176-byte GPU layout, optionally setting
/// `fog2_extra.w = 1.0` (`skip_inline_fog`) so Pass 2 HDR BSP draws output unfogged radiance ahead
/// of Pass 3 `fullscreen_height_fog` while keeping standalone inline fog functional (**UNVERIFIED**).
pub fn pack_lighting_uniform_with_fog_mode(
    lighting: &BspLightingUniform,
    skip_inline_fog: bool,
) -> Result<[u8; LIGHTING_UNIFORM_BYTES], BspDrawError> {
    if !is_finite_3(lighting.sun_direction)
        || !is_finite_3(lighting.sun_color)
        || !is_finite_3(lighting.sky_upper)
        || !is_finite_3(lighting.sky_lower)
        || lighting.rim_color.is_some_and(|c| !is_finite_3(c))
    {
        return Err(BspDrawError::InvalidLighting("non-finite light vector"));
    }
    if !lighting.exposure.is_finite() || lighting.exposure < 0.0 {
        return Err(BspDrawError::InvalidLighting(
            "exposure must be finite and non-negative",
        ));
    }
    let fog = &lighting.fog;
    if !is_finite_3(fog.color)
        || !fog.start.is_finite()
        || !fog.end.is_finite()
        || !fog.density.is_finite()
        || !fog.height.is_finite()
        || !fog.height_falloff.is_finite()
        || !fog.exp_density.is_finite()
        || !fog.inscatter_strength.is_finite()
        || !fog.extinction_distance.is_finite()
        || !fog.sky_twilight_weight.is_finite()
        || fog.secondary.is_some_and(|l2| {
            !is_finite_3(l2.color)
                || !l2.start.is_finite()
                || !l2.max_opacity.is_finite()
                || !l2.height.is_finite()
                || !l2.height_falloff.is_finite()
                || !l2.density.is_finite()
                || !l2.extinction_distance.is_finite()
        })
    {
        return Err(BspDrawError::InvalidLighting("non-finite fog parameter"));
    }
    if !(0.0..=1.0).contains(&fog.density) {
        return Err(BspDrawError::InvalidLighting(
            "fog density must lie in 0.0..=1.0",
        ));
    }
    if fog.end < fog.start {
        return Err(BspDrawError::InvalidLighting("fog end must be >= fog start"));
    }

    let twilight = fog.sky_twilight_weight.clamp(0.0, 1.0);
    let skip_fog_flag = if skip_inline_fog { 1.0f32 } else { 0.0f32 };
    let mut out = Vec::with_capacity(LIGHTING_UNIFORM_BYTES);
    push_f32s(&mut out, &lighting.sun_direction);
    push_f32s(&mut out, &[fog.extinction_distance.max(fog.start)]);
    push_f32s(&mut out, &lighting.sun_color);
    push_f32s(&mut out, &[0.0]);
    push_f32s(&mut out, &lighting.sky_upper);
    push_f32s(&mut out, &[0.0]);
    push_f32s(&mut out, &lighting.sky_lower);
    push_f32s(&mut out, &[0.0]);
    push_f32s(&mut out, &fog.color);
    push_f32s(&mut out, &[fog.density]);
    push_f32s(&mut out, &[lighting.exposure, fog.start, fog.end, fog.height]);
    push_f32s(
        &mut out,
        &[
            fog.height_falloff.max(0.0),
            fog.exp_density.max(0.0),
            fog.inscatter_strength.clamp(0.0, 1.0),
            if fog.is_slab { 1.0 } else { 0.0 },
        ],
    );
    let rim_row = match lighting.rim_color.and_then(sanitize_rim_color) {
        Some(c) => [c[0], c[1], c[2], DEFAULT_RIM_COLOR_BLEND],
        None => [0.0; 4],
    };
    push_f32s(&mut out, &rim_row);
    match fog.secondary.map(FogLayerParams::sanitized) {
        Some(l2) if l2.max_opacity > 0.0 => {
            push_f32s(&mut out, &[l2.color[0], l2.color[1], l2.color[2], l2.max_opacity]);
            push_f32s(&mut out, &[l2.start, l2.density, l2.height, l2.height_falloff]);
            push_f32s(
                &mut out,
                &[
                    if l2.is_slab { 1.0 } else { 0.0 },
                    l2.extinction_distance,
                    twilight,
                    skip_fog_flag,
                ],
            );
        }
        _ => {
            push_f32s(&mut out, &[0.0; 10]);
            push_f32s(&mut out, &[twilight, skip_fog_flag]);
        }
    }

    let mut fixed = [0u8; LIGHTING_UNIFORM_BYTES];
    fixed.copy_from_slice(&out);
    Ok(fixed)
}

/// Sanitizes directional shadow parameters `[shadow_strength, depth_bias, inv_dim, active]` and
/// returns the effective GPU vector (`[0.0; 4]` sunlit fallback when unbound or non-finite;
/// **UNVERIFIED**).
pub fn sanitize_directional_shadow_params(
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
/// into the 80-byte WGSL `ShadowUniforms` layout (`@group(0) @binding(5)`). Degrades gracefully to
/// inactive (`[0.0; 4]`, `1.0` sunlit fallback) whenever unbound or given non-finite values
/// (**UNVERIFIED**).
pub fn pack_directional_shadow_uniform(
    shadow_view_proj: &Mat4,
    shadow_params: [f32; 4],
    shadow_map_bound: bool,
) -> [u8; SHADOW_UNIFORM_BYTES] {
    let (vp, params) =
        sanitize_directional_shadow_params(shadow_view_proj, shadow_params, shadow_map_bound);
    let mut bytes = [0u8; SHADOW_UNIFORM_BYTES];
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
    bytes
}

/// Validates and packs per-material linear tint and normal-map strength into its 32-byte GPU layout
/// with `sun_occluded = false`.
pub fn pack_material_uniform(
    tint: [f32; 3],
    normal_strength: f32,
) -> Result<[u8; MATERIAL_UNIFORM_BYTES], BspDrawError> {
    pack_material_uniform_with_flags(tint, normal_strength, false)
}

/// Validates and packs per-material linear tint, normal-map strength, and `sun_occluded` flag into
/// its 32-byte GPU layout (with default geometric vertex AO strength `1.0`).
pub fn pack_material_uniform_with_flags(
    tint: [f32; 3],
    normal_strength: f32,
    sun_occluded: bool,
) -> Result<[u8; MATERIAL_UNIFORM_BYTES], BspDrawError> {
    pack_material_uniform_full(tint, normal_strength, sun_occluded, 1.0)
}

/// Sanitizes explicit per-batch BSP specular parameters into finite GPU-safe bounds
/// `(specular_scale in [0.0, MAX_BSP_SPECULAR_SCALE], specular_power in [MIN_BSP_SPECULAR_POWER, MAX_BSP_SPECULAR_POWER])`
/// (**UNVERIFIED** host approximation).
pub fn sanitize_bsp_specular_params(specular_scale: f32, specular_power: f32) -> (f32, f32) {
    let scale = if specular_scale.is_finite() {
        specular_scale.clamp(0.0, MAX_BSP_SPECULAR_SCALE)
    } else {
        DEFAULT_BSP_SPECULAR_SCALE
    };
    let power = if specular_power.is_finite() {
        specular_power.clamp(MIN_BSP_SPECULAR_POWER, MAX_BSP_SPECULAR_POWER)
    } else {
        DEFAULT_BSP_SPECULAR_POWER
    };
    (scale, power)
}

/// Converts a surface roughness hint in `[0.08, 1.0]` into clamped BSP `(specular_scale, specular_power)`
/// (**UNVERIFIED** host approximation: rough matte stone/asphalt `>= 0.85` attenuates specular to
/// prevent bright plaza blowout while smoother surfaces clamp within `[4.0, 128.0]`).
pub fn bsp_specular_from_roughness(roughness: f32) -> (f32, f32) {
    let r = if roughness.is_finite() {
        roughness.clamp(0.08, 1.0)
    } else {
        0.55
    };
    let gloss = 1.0 - r;
    let scale = if r >= 0.85 {
        // Steep matte rolloff for rough stone/asphalt/concrete (0.0 at roughness >= 0.95).
        let t = ((0.95 - r) / 0.10).clamp(0.0, 1.0);
        0.025 * t * t
    } else {
        (DEFAULT_BSP_SPECULAR_SCALE * (0.25 + 1.50 * gloss * gloss)).clamp(0.0, MAX_BSP_SPECULAR_SCALE)
    };
    let power = (MIN_BSP_SPECULAR_POWER + (MAX_BSP_SPECULAR_POWER - MIN_BSP_SPECULAR_POWER) * gloss * gloss)
        .clamp(MIN_BSP_SPECULAR_POWER, MAX_BSP_SPECULAR_POWER);
    (scale, power)
}

/// Validates and packs per-material linear tint, normal-map strength, `sun_occluded` flag, and
/// geometric vertex AO strength (`0.0..=1.0`) into its 32-byte GPU layout (leaving `flags.zw = 0.0`
/// for legacy default specular `0.12 / 24.0`).
pub fn pack_material_uniform_full(
    tint: [f32; 3],
    normal_strength: f32,
    sun_occluded: bool,
    ao_strength: f32,
) -> Result<[u8; MATERIAL_UNIFORM_BYTES], BspDrawError> {
    pack_material_uniform_with_specular(tint, normal_strength, sun_occluded, ao_strength, None)
}

/// Validates and packs per-material linear tint, normal-map strength, `sun_occluded` flag,
/// geometric vertex AO strength (`0.0..=1.0`), and optional clamped `(specular_scale, specular_power)`
/// override into its 32-byte GPU layout (`None` writes `flags.zw = 0.0` for bit-identical legacy
/// `0.12 / 24.0` specular; **UNVERIFIED**).
pub fn pack_material_uniform_with_specular(
    tint: [f32; 3],
    normal_strength: f32,
    sun_occluded: bool,
    ao_strength: f32,
    specular_override: Option<(f32, f32)>,
) -> Result<[u8; MATERIAL_UNIFORM_BYTES], BspDrawError> {
    if !is_finite_3(tint) || tint.iter().any(|&c| c < 0.0) {
        return Err(BspDrawError::InvalidMaterial(
            "tint must be finite and non-negative",
        ));
    }
    if !normal_strength.is_finite() || normal_strength < 0.0 {
        return Err(BspDrawError::InvalidMaterial(
            "normal_strength must be finite and non-negative",
        ));
    }
    if !ao_strength.is_finite() || !(0.0..=1.0).contains(&ao_strength) {
        return Err(BspDrawError::InvalidMaterial(
            "ambient_occlusion_strength must be finite and in 0.0..=1.0",
        ));
    }
    let (spec_scale, spec_power) = match specular_override {
        Some((scale, power)) => {
            if !scale.is_finite() || scale < 0.0 || !power.is_finite() || power <= 0.0 {
                return Err(BspDrawError::InvalidMaterial(
                    "specular_override must be finite with scale >= 0 and power > 0",
                ));
            }
            sanitize_bsp_specular_params(scale, power)
        }
        None => (0.0f32, 0.0f32),
    };
    let mut out = [0u8; MATERIAL_UNIFORM_BYTES];
    out[0..4].copy_from_slice(&tint[0].to_le_bytes());
    out[4..8].copy_from_slice(&tint[1].to_le_bytes());
    out[8..12].copy_from_slice(&tint[2].to_le_bytes());
    out[12..16].copy_from_slice(&normal_strength.to_le_bytes());
    let occ = if sun_occluded { 1.0f32 } else { 0.0f32 };
    out[16..20].copy_from_slice(&occ.to_le_bytes());
    out[20..24].copy_from_slice(&ao_strength.to_le_bytes());
    out[24..28].copy_from_slice(&spec_scale.to_le_bytes());
    out[28..32].copy_from_slice(&spec_power.to_le_bytes());
    Ok(out)
}

/// Validates and packs optional baked lightmap and shadowmap parameters into the 64-byte WGSL
/// `BspLightmapUniform` layout (`@group(2) @binding(4)`).
pub fn pack_lightmap_uniform(
    lightmap: Option<&BspLightmapInput>,
    shadowmap: Option<&BspShadowmapInput>,
    has_lightmap_texture: bool,
    has_shadowmap_texture: bool,
) -> Result<[u8; LIGHTMAP_UNIFORM_BYTES], BspDrawError> {
    let (lm_scale, lm_bias, scale_0, scale_1, light_mode) = match lightmap {
        Some(lm) => {
            lm.validate()?;
            let mode = if has_lightmap_texture { 2.0f32 } else { 0.0f32 };
            (lm.uv_scale, lm.uv_bias, lm.scale_0, lm.scale_1, mode)
        }
        None => ([1.0, 1.0], [0.0, 0.0], [0.0; 3], [0.0; 3], 0.0f32),
    };
    let (sm_scale, sm_bias, shadow_mode) = match shadowmap {
        Some(sm) => {
            sm.validate()?;
            let mode = if !has_shadowmap_texture {
                0.0f32
            } else if sm.shadow_factor {
                1.0f32
            } else {
                2.0f32
            };
            (sm.uv_scale, sm.uv_bias, mode)
        }
        None => ([1.0, 1.0], [0.0, 0.0], 0.0f32),
    };
    let mut out = Vec::with_capacity(LIGHTMAP_UNIFORM_BYTES);
    push_f32s(&mut out, &[lm_scale[0], lm_scale[1], lm_bias[0], lm_bias[1]]);
    push_f32s(&mut out, &[sm_scale[0], sm_scale[1], sm_bias[0], sm_bias[1]]);
    push_f32s(&mut out, &[scale_0[0], scale_0[1], scale_0[2], light_mode]);
    push_f32s(&mut out, &[scale_1[0], scale_1[1], scale_1[2], shadow_mode]);
    let mut fixed = [0u8; LIGHTMAP_UNIFORM_BYTES];
    fixed.copy_from_slice(&out);
    Ok(fixed)
}

/// Returns the valid 4x4 block-aligned halving BC1/BC3 mip chain of `texture` fitting within
/// `max_dimension` (matching [`crate::render`]'s `bc_mip_chain`). Returns empty when the largest
/// fitting mip is not 4x4-aligned or has a mismatched block byte count, triggering CPU RGBA8 fallback.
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
) -> BspTextureCacheKey {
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
    BspTextureCacheKey {
        srgb,
        compressed_format: fmt_tag,
        width,
        height,
        mip_count: levels.len(),
        total_bytes,
        content_hash: hash,
    }
}

/// Computes the deterministic [`BspTextureCacheKey`] that a [`TextureAsset`] will use when uploaded
/// under `(max_dimension, srgb)`, or `None` if it has no usable mip chain.
pub fn rgba_texture_cache_key(
    texture: &TextureAsset,
    max_dimension: u32,
    srgb: bool,
) -> Option<BspTextureCacheKey> {
    let chain = usable_mip_chain(texture, max_dimension);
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

/// Computes the deterministic [`BspTextureCacheKey`] that a [`CompressedTextureAsset`] will use
/// when uploaded directly as BC1/BC3 under `(max_dimension, srgb)`, or `None` if it falls back.
pub fn bc_texture_cache_key(
    texture: &CompressedTextureAsset,
    max_dimension: u32,
    srgb: bool,
) -> Option<BspTextureCacheKey> {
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

/// Returns the valid halving mip chain of `texture` fitting within `max_dimension`, checking each
/// mip's RGBA byte count so upload never panics on malformed texture payloads.
pub fn usable_mip_chain(texture: &TextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        if mip.width == 0 || mip.height == 0 {
            continue;
        }
        let expected_bytes = (mip.width as usize)
            .checked_mul(mip.height as usize)
            .and_then(|px| px.checked_mul(4));
        if expected_bytes != Some(mip.rgba.len()) {
            break;
        }
        let size = (mip.width, mip.height);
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
) -> wgpu::Texture {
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
    for (level, &(w, h, rgba)) in levels.iter().enumerate() {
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
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}

fn upload_bc(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: CompressedFormat,
    wgpu_format: wgpu::TextureFormat,
    levels: &[(u32, u32, &[u8])],
) -> wgpu::Texture {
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
    texture
}

enum TextureUploadOutcome {
    Uploaded {
        view: Arc<wgpu::TextureView>,
        bytes: u64,
        is_bc: bool,
    },
    Reused(Arc<wgpu::TextureView>),
}

fn upload_or_reuse_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut BTreeMap<BspTextureCacheKey, Arc<wgpu::TextureView>>,
    label: &str,
    tex: &TextureAsset,
    max_dim: u32,
    srgb: bool,
) -> Option<TextureUploadOutcome> {
    let chain = usable_mip_chain(tex, max_dim);
    if chain.is_empty() {
        return None;
    }
    let levels: Vec<(u32, u32, &[u8])> = chain
        .iter()
        .map(|&idx| {
            let m = &tex.mips[idx];
            (m.width, m.height, m.rgba.as_slice())
        })
        .collect();
    let key = texture_cache_key(srgb, None, &levels);
    if let Some(existing) = cache.get(&key) {
        return Some(TextureUploadOutcome::Reused(Arc::clone(existing)));
    }
    let bytes = key.total_bytes;
    let view = Arc::new(
        upload_rgba(device, queue, label, &levels, srgb).create_view(&Default::default()),
    );
    cache.insert(key, Arc::clone(&view));
    Some(TextureUploadOutcome::Uploaded {
        view,
        bytes,
        is_bc: false,
    })
}

fn upload_or_reuse_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut BTreeMap<BspTextureCacheKey, Arc<wgpu::TextureView>>,
    label: &str,
    tex: &GpuTexture,
    max_dim: u32,
    srgb: bool,
    supports_bc: bool,
) -> Option<TextureUploadOutcome> {
    match tex {
        GpuTexture::Rgba(rgba) => {
            upload_or_reuse_rgba(device, queue, cache, label, rgba, max_dim, srgb)
        }
        GpuTexture::Compressed(compressed) => {
            if supports_bc
                && let Some(wgpu_fmt) = wgpu_bc_format(compressed.format, srgb)
            {
                let chain = usable_bc_mip_chain(compressed, max_dim);
                if !chain.is_empty() {
                    let levels: Vec<(u32, u32, &[u8])> = chain
                        .iter()
                        .map(|&idx| {
                            let m = &compressed.mips[idx];
                            (m.width, m.height, m.data.as_slice())
                        })
                        .collect();
                    let key = texture_cache_key(srgb, Some(compressed.format), &levels);
                    if let Some(existing) = cache.get(&key) {
                        return Some(TextureUploadOutcome::Reused(Arc::clone(existing)));
                    }
                    let bytes = key.total_bytes;
                    let view = Arc::new(
                        upload_bc(device, queue, label, compressed.format, wgpu_fmt, &levels)
                            .create_view(&Default::default()),
                    );
                    cache.insert(key, Arc::clone(&view));
                    return Some(TextureUploadOutcome::Uploaded {
                        view,
                        bytes,
                        is_bc: true,
                    });
                }
            }
            let decoded = compressed.clone().to_rgba().ok()?;
            upload_or_reuse_rgba(device, queue, cache, label, &decoded, max_dim, srgb)
        }
        _ => None,
    }
}

/// Computes deterministic bounded geometric vertex ambient occlusion (`[MIN_VERTEX_AO, 1.0]`) across
/// all non-empty BSP batches for unlightmapped indoor corners, wall-floor creases, and ceilings/overhangs
/// (**UNVERIFIED** host approximation; returns `1.0` on isolated flat quads and convex exterior edges).
pub fn compute_bsp_vertex_ao(batches: &[&BspSurfaceBatch]) -> Vec<Vec<f32>> {
    struct AoTri {
        verts: [[f32; 3]; 3],
        normal: [f64; 3],
        centroid: [f64; 3],
        min: [f32; 3],
        max: [f32; 3],
    }

    const CREASE_CELL_UU: f64 = 64.0;
    const CREASE_RADIUS_UU: f64 = 32.0;
    const CREASE_RADIUS_SQ: f64 = CREASE_RADIUS_UU * CREASE_RADIUS_UU;
    const PLANE_PROXIMITY_UU: f64 = 24.0;
    const ROOF_MIN_DZ_UU: f64 = 16.0;
    const ROOF_MAX_DZ_UU: f64 = 768.0;

    let mut tris: Vec<AoTri> = Vec::new();
    let mut grid: BTreeMap<(i32, i32, i32), Vec<usize>> = BTreeMap::new();
    let mut roof_tris: Vec<usize> = Vec::new();

    for batch in batches {
        if batch.indices.len() % 3 != 0 || batch.vertices.is_empty() {
            continue;
        }
        for tri in batch.indices.chunks_exact(3) {
            let (Some(v0), Some(v1), Some(v2)) = (
                batch.vertices.get(tri[0] as usize),
                batch.vertices.get(tri[1] as usize),
                batch.vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            if !is_finite_3(v0.position) || !is_finite_3(v1.position) || !is_finite_3(v2.position) {
                continue;
            }
            let avg_n = [
                f64::from(v0.normal[0]) + f64::from(v1.normal[0]) + f64::from(v2.normal[0]),
                f64::from(v0.normal[1]) + f64::from(v1.normal[1]) + f64::from(v2.normal[1]),
                f64::from(v0.normal[2]) + f64::from(v1.normal[2]) + f64::from(v2.normal[2]),
            ];
            let n_len = sqrt_f64(avg_n[0] * avg_n[0] + avg_n[1] * avg_n[1] + avg_n[2] * avg_n[2]);
            if !n_len.is_finite() || n_len <= 1e-6 {
                continue;
            }
            let normal = [avg_n[0] / n_len, avg_n[1] / n_len, avg_n[2] / n_len];
            let p0 = v0.position;
            let p1 = v1.position;
            let p2 = v2.position;
            let centroid = [
                (f64::from(p0[0]) + f64::from(p1[0]) + f64::from(p2[0])) / 3.0,
                (f64::from(p0[1]) + f64::from(p1[1]) + f64::from(p2[1])) / 3.0,
                (f64::from(p0[2]) + f64::from(p1[2]) + f64::from(p2[2])) / 3.0,
            ];
            let min = [
                p0[0].min(p1[0]).min(p2[0]),
                p0[1].min(p1[1]).min(p2[1]),
                p0[2].min(p1[2]).min(p2[2]),
            ];
            let max = [
                p0[0].max(p1[0]).max(p2[0]),
                p0[1].max(p1[1]).max(p2[1]),
                p0[2].max(p1[2]).max(p2[2]),
            ];
            let tri_idx = tris.len();
            tris.push(AoTri {
                verts: [p0, p1, p2],
                normal,
                centroid,
                min,
                max,
            });
            if normal[2] < -0.5 {
                roof_tris.push(tri_idx);
            }
            let mut inserted_cells: [(i32, i32, i32); 3] = [(0, 0, 0); 3];
            let mut inserted_len = 0usize;
            for p in [p0, p1, p2] {
                let cell = (
                    (f64::from(p[0]) / CREASE_CELL_UU).floor() as i32,
                    (f64::from(p[1]) / CREASE_CELL_UU).floor() as i32,
                    (f64::from(p[2]) / CREASE_CELL_UU).floor() as i32,
                );
                if !inserted_cells[..inserted_len].contains(&cell) {
                    inserted_cells[inserted_len] = cell;
                    inserted_len += 1;
                    grid.entry(cell).or_default().push(tri_idx);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(batches.len());
    let mut occluders: Vec<([f64; 3], f64)> = Vec::new();
    for batch in batches {
        let mut ao_vals = Vec::with_capacity(batch.vertices.len());
        for v in &batch.vertices {
            if !is_finite_3(v.position) || !is_finite_3(v.normal) {
                ao_vals.push(1.0);
                continue;
            }
            let n_raw = [
                f64::from(v.normal[0]),
                f64::from(v.normal[1]),
                f64::from(v.normal[2]),
            ];
            let n_len = sqrt_f64(n_raw[0] * n_raw[0] + n_raw[1] * n_raw[1] + n_raw[2] * n_raw[2]);
            if !n_len.is_finite() || n_len <= 1e-6 {
                ao_vals.push(1.0);
                continue;
            }
            let nv = [n_raw[0] / n_len, n_raw[1] / n_len, n_raw[2] / n_len];
            let px = f64::from(v.position[0]);
            let py = f64::from(v.position[1]);
            let pz = f64::from(v.position[2]);

            let cx = (px / CREASE_CELL_UU).floor() as i32;
            let cy = (py / CREASE_CELL_UU).floor() as i32;
            let cz = (pz / CREASE_CELL_UU).floor() as i32;

            occluders.clear();
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(bucket) = grid.get(&(cx + dx, cy + dy, cz + dz)) else {
                            continue;
                        };
                        for &tri_idx in bucket {
                            let q = &tris[tri_idx];
                            let n_dot =
                                nv[0] * q.normal[0] + nv[1] * q.normal[1] + nv[2] * q.normal[2];
                            if n_dot >= 0.85 {
                                continue;
                            }
                            let near_vert = q.verts.iter().any(|qp| {
                                let d0 = f64::from(qp[0]) - px;
                                let d1 = f64::from(qp[1]) - py;
                                let d2 = f64::from(qp[2]) - pz;
                                d0 * d0 + d1 * d1 + d2 * d2 <= CREASE_RADIUS_SQ
                            });
                            let near_plane = if near_vert {
                                true
                            } else {
                                let pad = PLANE_PROXIMITY_UU as f32;
                                let in_box = v.position[0] >= q.min[0] - pad
                                    && v.position[0] <= q.max[0] + pad
                                    && v.position[1] >= q.min[1] - pad
                                    && v.position[1] <= q.max[1] + pad
                                    && v.position[2] >= q.min[2] - pad
                                    && v.position[2] <= q.max[2] + pad;
                                if in_box {
                                    let plane_d = (px - q.centroid[0]) * q.normal[0]
                                        + (py - q.centroid[1]) * q.normal[1]
                                        + (pz - q.centroid[2]) * q.normal[2];
                                    plane_d.abs() <= PLANE_PROXIMITY_UU
                                } else {
                                    false
                                }
                            };
                            if !near_plane {
                                continue;
                            }
                            let to_c = [
                                q.centroid[0] - px,
                                q.centroid[1] - py,
                                q.centroid[2] - pz,
                            ];
                            let to_len = sqrt_f64(
                                to_c[0] * to_c[0] + to_c[1] * to_c[1] + to_c[2] * to_c[2],
                            );
                            if !to_len.is_finite() || to_len <= 1e-3 {
                                continue;
                            }
                            let front_proj =
                                (to_c[0] * nv[0] + to_c[1] * nv[1] + to_c[2] * nv[2]) / to_len;
                            if front_proj <= 0.08 {
                                continue;
                            }
                            let angle_w = ((1.0 - n_dot.clamp(-1.0, 1.0)) * 0.5).clamp(0.0, 1.0);
                            let occ = (angle_w * front_proj.clamp(0.0, 1.0) * 0.65).clamp(0.0, 0.35);
                            if let Some(slot) = occluders.iter_mut().find(|(dir, _)| {
                                dir[0] * q.normal[0] + dir[1] * q.normal[1] + dir[2] * q.normal[2]
                                    > 0.90
                            }) {
                                if occ > slot.1 {
                                    slot.1 = occ;
                                }
                            } else {
                                occluders.push((q.normal, occ));
                            }
                        }
                    }
                }
            }
            let crease_occ: f64 = occluders.iter().map(|(_, o)| *o).sum::<f64>().min(0.48);

            let mut roof_occ = 0.0f64;
            if nv[2] > -0.25 && !roof_tris.is_empty() {
                let mut best_dz = f64::INFINITY;
                for &tri_idx in &roof_tris {
                    let r = &tris[tri_idx];
                    if v.position[0] < r.min[0]
                        || v.position[0] > r.max[0]
                        || v.position[1] < r.min[1]
                        || v.position[1] > r.max[1]
                    {
                        continue;
                    }
                    let dz = r.centroid[2] - pz;
                    if (ROOF_MIN_DZ_UU..=ROOF_MAX_DZ_UU).contains(&dz) && dz < best_dz {
                        best_dz = dz;
                    }
                }
                if best_dz.is_finite() {
                    let t = 1.0
                        - ((best_dz - ROOF_MIN_DZ_UU) / (ROOF_MAX_DZ_UU - ROOF_MIN_DZ_UU))
                            .clamp(0.0, 1.0);
                    roof_occ = 0.14 + 0.18 * t;
                }
            }

            let total_occ = (crease_occ + roof_occ).min(1.0 - f64::from(MIN_VERTEX_AO));
            let ao = ((1.0 - total_occ) as f32).clamp(MIN_VERTEX_AO, 1.0);
            ao_vals.push(ao);
        }
        out.push(ao_vals);
    }
    out
}

/// One packed spatial draw cluster produced from a [`BspSurfaceBatch`].
#[derive(Debug, Clone, PartialEq)]
pub struct PackedBspCluster {
    pub packed: PackedBspBatch,
    pub bounds: BspAabb,
}

/// Validates and packs a [`BspSurfaceBatch`] into one or more spatial frustum-culling clusters.
///
/// Batches whose world-space AABB exceeds [`BSP_CLUSTER_SPAN_THRESHOLD_UU`] (`4096 uu`) across more
/// than [`BSP_CLUSTER_MIN_POLYGONS`] (`8`) polygons/triangles are partitioned deterministically by
/// triangle centroid into [`BSP_CLUSTER_CELL_SIZE_UU`] spatial grid cells with tight per-cluster
/// [`BspAabb`]s and zero triangle loss.
pub fn build_spatial_clusters(
    batch_index: usize,
    batch: &BspSurfaceBatch,
    lightmap_uvs: Option<&[[f32; 2]]>,
    vertex_ao: Option<&[f32]>,
) -> Result<Vec<PackedBspCluster>, BspDrawError> {
    // Validate the whole batch up front so error reporting matches `pack_batch_buffers`.
    let full = pack_batch_buffers_with_lighting(batch_index, batch, lightmap_uvs, vertex_ao)?;
    let Some(full_bounds) = BspAabb::from_batch(batch) else {
        return Err(BspDrawError::NonFiniteVertex {
            batch: batch_index,
            vertex: 0,
        });
    };
    let tri_count = batch.indices.len() / 3;
    let poly_count = batch.node_indices.len().max(tri_count);
    if full_bounds.max_extent() <= BSP_CLUSTER_SPAN_THRESHOLD_UU
        || poly_count <= BSP_CLUSTER_MIN_POLYGONS
        || tri_count <= 1
    {
        return Ok(vec![PackedBspCluster {
            packed: full,
            bounds: full_bounds,
        }]);
    }

    let cell_size = f64::from(BSP_CLUSTER_CELL_SIZE_UU);
    let mut cells: BTreeMap<(i32, i32, i32), Vec<[u32; 3]>> = BTreeMap::new();
    for tri in batch.indices.chunks_exact(3) {
        let p0 = batch.vertices[tri[0] as usize].position;
        let p1 = batch.vertices[tri[1] as usize].position;
        let p2 = batch.vertices[tri[2] as usize].position;
        let cx = (f64::from(p0[0]) + f64::from(p1[0]) + f64::from(p2[0])) / 3.0;
        let cy = (f64::from(p0[1]) + f64::from(p1[1]) + f64::from(p2[1])) / 3.0;
        let cz = (f64::from(p0[2]) + f64::from(p1[2]) + f64::from(p2[2])) / 3.0;
        let cell = (
            ((cx - f64::from(full_bounds.min[0])) / cell_size).floor() as i32,
            ((cy - f64::from(full_bounds.min[1])) / cell_size).floor() as i32,
            ((cz - f64::from(full_bounds.min[2])) / cell_size).floor() as i32,
        );
        cells.entry(cell).or_default().push([tri[0], tri[1], tri[2]]);
    }

    if cells.len() <= 1 {
        return Ok(vec![PackedBspCluster {
            packed: full,
            bounds: full_bounds,
        }]);
    }

    let mut clusters = Vec::with_capacity(cells.len());
    for tris in cells.into_values() {
        let mut remap: BTreeMap<u32, u32> = BTreeMap::new();
        let mut vertex_bytes = Vec::new();
        let mut index_bytes = Vec::with_capacity(tris.len() * 12);
        let mut positions = Vec::new();
        for tri in tris {
            for old_idx in tri {
                let new_idx = if let Some(&mapped) = remap.get(&old_idx) {
                    mapped
                } else {
                    let mapped = remap.len() as u32;
                    remap.insert(old_idx, mapped);
                    let v = &batch.vertices[old_idx as usize];
                    let lm_uv = lightmap_uvs.map_or(v.uv, |uvs| uvs[old_idx as usize]);
                    let ao = vertex_ao.map_or(1.0, |slice| {
                        let raw = slice[old_idx as usize];
                        if raw.is_finite() {
                            raw.clamp(MIN_VERTEX_AO, 1.0)
                        } else {
                            1.0
                        }
                    });
                    pack_vertex_full(v, lm_uv, ao, &mut vertex_bytes);
                    positions.push(v.position);
                    mapped
                };
                index_bytes.extend_from_slice(&new_idx.to_le_bytes());
            }
        }
        let bounds = BspAabb::from_positions(positions).unwrap_or(full_bounds);
        clusters.push(PackedBspCluster {
            packed: PackedBspBatch {
                vertex_count: u32::try_from(remap.len()).unwrap_or(u32::MAX),
                index_count: u32::try_from(index_bytes.len() / 4).unwrap_or(u32::MAX),
                vertex_bytes,
                index_bytes,
            },
            bounds,
        });
    }
    Ok(clusters)
}

/// Summary statistics recorded by [`BspRenderer::from_batches`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BspUploadStats {
    pub batches_uploaded: usize,
    pub empty_batches_skipped: usize,
    pub vertices: u64,
    pub triangles: u64,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub diffuse_textures: usize,
    pub fallback_diffuse_batches: usize,
    pub normal_maps: usize,
    pub texture_bytes: u64,
    /// Number of texture uploads avoided by reusing an identical cached [`wgpu::TextureView`].
    pub textures_deduplicated: usize,
    /// Number of native compressed BC1/BC3 (`PF_DXT1` / `PF_DXT5`) textures uploaded directly.
    pub bc_textures_uploaded: usize,
    /// Number of unique baked lightmap coefficient textures uploaded.
    pub lightmap_textures: usize,
    /// Number of unique baked shadowmap textures uploaded.
    pub shadowmap_textures: usize,
    /// Total GPU draw clusters uploaded (greater than source batches when oversized batches split).
    pub spatial_clusters: usize,
    /// Number of uploaded source batches marked `sun_occluded` (explicit or derived from cooked
    /// BSP lightmaps/shadowmaps).
    pub sun_occluded_batches: usize,
    /// Number of uploaded source batches opted into Pass-0 directional shadow casting.
    pub shadow_caster_batches: usize,
}

struct GpuBspMaterialSlot {
    material_buffer: Arc<wgpu::Buffer>,
    tint: [f32; 3],
    effective_normal_strength: f32,
    sun_occluded: bool,
    cast_shadow: bool,
    ao_strength: f32,
    specular_override: Option<(f32, f32)>,
}

struct GpuBspBatch {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    two_sided: bool,
    cast_shadow: bool,
    source_batch_index: usize,
    material_group: Arc<wgpu::BindGroup>,
    lighting_group: Arc<wgpu::BindGroup>,
    lighting_id: u32,
    bounds: BspAabb,
}

#[derive(Debug, Default)]
struct BspCullState {
    frustum: Option<Frustum>,
    last_stats: BspCullStats,
}

/// Self-contained `wgpu 30.0.1` renderer for UE3 BSP brush surface batches.
pub struct BspRenderer {
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    pipeline_one_sided: wgpu::RenderPipeline,
    pipeline_two_sided: wgpu::RenderPipeline,
    shadow_caster_pipeline: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    camera_buffer: wgpu::Buffer,
    lighting_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    shadow_buffer: wgpu::Buffer,
    shadow_caster_buffer: wgpu::Buffer,
    shadow_caster_group: wgpu::BindGroup,
    last_shadow_caster_vp_bytes: Mutex<Option<[u8; 64]>>,
    last_shadow_pass_drawn: AtomicBool,
    _fallback_shadow_tex: wgpu::Texture,
    fallback_shadow_view: wgpu::TextureView,
    fallback_shadow_sampler: wgpu::Sampler,
    globals_group: wgpu::BindGroup,
    directional_shadow_bound: bool,
    directional_shadow: (Mat4, [f32; 4]),
    skip_inline_fog: bool,
    materials: Vec<GpuBspMaterialSlot>,
    batches: Vec<GpuBspBatch>,
    texture_cache: BTreeMap<BspTextureCacheKey, Arc<wgpu::TextureView>>,
    cull_state: Mutex<BspCullState>,
    stats: BspUploadStats,
    dynamic_light_count: usize,
}

fn create_globals_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    camera_buffer: &wgpu::Buffer,
    lighting_buffer: &wgpu::Buffer,
    lights_buffer: &wgpu::Buffer,
    shadow_view: &wgpu::TextureView,
    shadow_sampler: &wgpu::Sampler,
    shadow_buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: lighting_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: lights_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(shadow_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(shadow_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: shadow_buffer.as_entire_binding(),
            },
        ],
    })
}

impl BspRenderer {
    /// Uploads decoded [`BspSurfaceBatch`]es and their resolved material textures onto `device`.
    ///
    /// Pipelines target `format` (8-bit RGBA or BGRA) and `Depth32Float` with reverse-Z
    /// `CompareFunction::Greater` and `FrontFace::Ccw`, matching [`crate::render::SceneRenderer`].
    /// Identical diffuse/normal/lightmap/shadowmap textures are deduplicated in a deterministic
    /// [`BTreeMap`] cache (uploading native BC1/BC3 blocks whenever `TEXTURE_COMPRESSION_BC` is
    /// enabled on `device`, with clean CPU RGBA8 fallback otherwise), oversized batches spanning
    /// `> 4096 uu` across `> 8` polygons split into tight spatial clusters, and [`Self::draw`] /
    /// [`Self::draw_bound`] automatically frustum-cull against the camera's `view_proj` matrix.
    pub fn from_batches<F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        batches: &[BspSurfaceBatch],
        mut resolve_material: F,
    ) -> Result<Self, BspDrawError>
    where
        F: FnMut(Option<&str>) -> BspMaterialInput,
    {
        if !supports_scene_target(format) {
            return Err(BspDrawError::UnsupportedTargetFormat(format!("{format:?}")));
        }

        let max_buffer = device.limits().max_buffer_size;
        let max_dim = device.limits().max_texture_dimension_2d;
        let supports_bc = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);

        // Collect non-empty batches for global geometric vertex AO calculation.
        let mut stats = BspUploadStats::default();
        let mut non_empty: Vec<(usize, &BspSurfaceBatch)> = Vec::with_capacity(batches.len());
        for (i, batch) in batches.iter().enumerate() {
            if batch.indices.is_empty() || batch.vertices.is_empty() {
                stats.empty_batches_skipped += 1;
                continue;
            }
            non_empty.push((i, batch));
        }
        let batch_refs: Vec<&BspSurfaceBatch> = non_empty.iter().map(|&(_, b)| b).collect();
        let vertex_aos = compute_bsp_vertex_ao(&batch_refs);

        // Pre-validate every batch, spatial cluster, material, and lightmap before creating GPU objects.
        let mut prepared = Vec::with_capacity(non_empty.len());
        for ((orig_i, batch), ao) in non_empty.into_iter().zip(vertex_aos.iter()) {
            let mut mat = resolve_material(batch.material_path.as_deref());
            // Validate material and optional lightmap/shadowmap parameters upfront.
            let _ = pack_material_uniform_with_specular(
                mat.tint,
                mat.normal_strength,
                mat.sun_occluded,
                mat.ambient_occlusion_strength,
                mat.specular_override,
            )?;
            if let Some(lm) = &mat.lightmap {
                lm.validate()?;
            }
            if let Some(sm) = &mat.shadowmap {
                sm.validate()?;
            }
            mat.sun_occluded = derive_bsp_batch_sun_occluded(&mat, Some(batch));
            let cast_shadow =
                mat.cast_shadow && bsp_material_casts_shadow(batch.material_path.as_deref());
            let clusters = build_spatial_clusters(
                orig_i,
                batch,
                mat.lightmap_uvs.as_deref(),
                Some(ao.as_slice()),
            )?;
            for cluster in &clusters {
                if cluster.packed.vertex_bytes.len() as u64 > max_buffer {
                    return Err(BspDrawError::BufferTooLarge {
                        what: "vertex",
                        bytes: cluster.packed.vertex_bytes.len() as u64,
                        limit: max_buffer,
                    });
                }
                if cluster.packed.index_bytes.len() as u64 > max_buffer {
                    return Err(BspDrawError::BufferTooLarge {
                        what: "index",
                        bytes: cluster.packed.index_bytes.len() as u64,
                        limit: max_buffer,
                    });
                }
            }
            prepared.push((batch.two_sided, cast_shadow, clusters, mat));
        }

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bsp shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let uniform_entry = |binding: u32, visibility: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bsp globals"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                uniform_entry(5, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bsp material"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                sampler_entry(2),
                uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let lightmap_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bsp lightmap"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                texture_entry(2),
                sampler_entry(3),
                uniform_entry(4, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bsp pipeline layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&material_layout),
                Some(&lightmap_layout),
            ],
            immediate_size: 0,
        });

        let make_pipeline = |two_sided: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if two_sided {
                    "bsp two-sided"
                } else {
                    "bsp one-sided"
                }),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: BSP_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x3,
                            2 => Float32x2,
                            3 => Float32x2,
                            4 => Float32
                        ],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: (!two_sided).then_some(wgpu::Face::Back),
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
            })
        };

        let pipeline_one_sided = make_pipeline(false);
        let pipeline_two_sided = make_pipeline(true);

        // Pass-0 directional sun shadow-caster pipeline matching `SceneRenderer`'s
        // `shadow_opaque_pipeline` (`Depth32Float`, `LessEqual`, `cull_mode: None` so single-sided
        // BSP walls, arches, roofs, and overhangs never leak sunlight from behind) and
        // `TerrainRenderer`'s `@group(0) @binding(0)` 64-byte `light_view_proj` uniform + slope
        // bias contract (`constant: 4`, `slope_scale: 2.5`; UNVERIFIED host shadow-bias tuning).
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bsp directional shadow shader"),
            source: wgpu::ShaderSource::Wgsl(BSP_SHADOW_SHADER.into()),
        });
        let shadow_caster_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("bsp shadow caster globals layout"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
            });
        let shadow_caster_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("bsp shadow caster pipeline layout"),
                bind_group_layouts: &[Some(&shadow_caster_layout)],
                immediate_size: 0,
            });
        let shadow_caster_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("bsp directional shadow caster pipeline"),
                layout: Some(&shadow_caster_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_bsp"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: BSP_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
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
        let mut initial_shadow_caster_bytes = [0u8; 64];
        let mut sc_pos = 0usize;
        for col in &Mat4::IDENTITY.cols {
            for &v in col {
                initial_shadow_caster_bytes[sc_pos..sc_pos + 4].copy_from_slice(&v.to_le_bytes());
                sc_pos += 4;
            }
        }
        let shadow_caster_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bsp directional shadow caster vp"),
            contents: &initial_shadow_caster_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let shadow_caster_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bsp directional shadow caster group"),
            layout: &shadow_caster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_caster_buffer.as_entire_binding(),
            }],
        });

        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bsp camera"),
            size: CAMERA_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lighting_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bsp lighting"),
            size: LIGHTING_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
        let lights_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bsp dynamic lights"),
            contents: &zero_lights,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let initial_shadow_bytes =
            pack_directional_shadow_uniform(&Mat4::IDENTITY, [0.0; 4], false);
        let shadow_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bsp directional shadow uniforms"),
            contents: &initial_shadow_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let fallback_shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bsp fallback directional shadow depth"),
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
            label: Some("bsp fallback shadow sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals_group = create_globals_bind_group(
            device,
            &globals_layout,
            "bsp globals",
            &camera_buffer,
            &lighting_buffer,
            &lights_buffer,
            &fallback_shadow_view,
            &fallback_shadow_sampler,
            &shadow_buffer,
        );

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bsp sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let lm_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bsp lightmap sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 1,
            ..Default::default()
        });

        let fallback_grey = Arc::new(
            upload_rgba(device, queue, "bsp fallback grey", &[(1, 1, &GREY[..])], true)
                .create_view(&Default::default()),
        );
        let fallback_normal = Arc::new(
            upload_rgba(
                device,
                queue,
                "bsp fallback normal",
                &[(1, 1, &FLAT_NORMAL[..])],
                false,
            )
            .create_view(&Default::default()),
        );
        let fallback_black = Arc::new(
            upload_rgba(
                device,
                queue,
                "bsp fallback black lightmap",
                &[(1, 1, &BLACK_LINEAR[..])],
                false,
            )
            .create_view(&Default::default()),
        );
        let fallback_white = Arc::new(
            upload_rgba(
                device,
                queue,
                "bsp fallback white shadowmap",
                &[(1, 1, &WHITE_LINEAR[..])],
                false,
            )
            .create_view(&Default::default()),
        );

        let default_lm_bytes = pack_lightmap_uniform(None, None, false, false)?;
        let default_lm_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bsp default lightmap uniform"),
            contents: &default_lm_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let default_lighting_group = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bsp default lightmap group"),
            layout: &lightmap_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&fallback_black),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&fallback_black),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&fallback_white),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&lm_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: default_lm_buffer.as_entire_binding(),
                },
            ],
        }));

        let mut texture_cache: BTreeMap<BspTextureCacheKey, Arc<wgpu::TextureView>> = BTreeMap::new();
        let mut material_slots = Vec::with_capacity(prepared.len());
        let mut gpu_batches = Vec::with_capacity(prepared.len());
        let mut next_lighting_id = 1u32;

        for (source_batch_index, (two_sided, cast_shadow, clusters, mat)) in
            prepared.into_iter().enumerate()
        {
            let diffuse_outcome = if let Some(gpu_tex) = &mat.diffuse_gpu {
                upload_or_reuse_gpu(
                    device,
                    queue,
                    &mut texture_cache,
                    "bsp diffuse",
                    gpu_tex,
                    max_dim,
                    true,
                    supports_bc,
                )
            } else if let Some(tex) = &mat.diffuse {
                upload_or_reuse_rgba(
                    device,
                    queue,
                    &mut texture_cache,
                    "bsp diffuse",
                    tex,
                    max_dim,
                    true,
                )
            } else {
                None
            };
            let diffuse_view = match diffuse_outcome {
                Some(TextureUploadOutcome::Uploaded { view, bytes, is_bc }) => {
                    stats.texture_bytes += bytes;
                    stats.diffuse_textures += 1;
                    if is_bc {
                        stats.bc_textures_uploaded += 1;
                    }
                    view
                }
                Some(TextureUploadOutcome::Reused(view)) => {
                    stats.textures_deduplicated += 1;
                    view
                }
                None => {
                    stats.fallback_diffuse_batches += 1;
                    Arc::clone(&fallback_grey)
                }
            };

            let normal_outcome = if let Some(gpu_tex) = &mat.normal_gpu {
                upload_or_reuse_gpu(
                    device,
                    queue,
                    &mut texture_cache,
                    "bsp normal",
                    gpu_tex,
                    max_dim,
                    false,
                    supports_bc,
                )
            } else if let Some(tex) = &mat.normal_map {
                upload_or_reuse_rgba(
                    device,
                    queue,
                    &mut texture_cache,
                    "bsp normal",
                    tex,
                    max_dim,
                    false,
                )
            } else {
                None
            };
            let (normal_view, effective_normal_strength) = match normal_outcome {
                Some(TextureUploadOutcome::Uploaded { view, bytes, is_bc }) => {
                    stats.texture_bytes += bytes;
                    stats.normal_maps += 1;
                    if is_bc {
                        stats.bc_textures_uploaded += 1;
                    }
                    (view, mat.normal_strength)
                }
                Some(TextureUploadOutcome::Reused(view)) => {
                    stats.textures_deduplicated += 1;
                    (view, mat.normal_strength)
                }
                None => (Arc::clone(&fallback_normal), 0.0),
            };

            let mat_bytes = pack_material_uniform_with_specular(
                mat.tint,
                effective_normal_strength,
                mat.sun_occluded,
                mat.ambient_occlusion_strength,
                mat.specular_override,
            )?;
            let mat_buffer = Arc::new(device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some("bsp material uniform"),
                    contents: &mat_bytes,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                },
            ));
            let material_group = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bsp material"),
                layout: &material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&diffuse_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&normal_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: mat_buffer.as_entire_binding(),
                    },
                ],
            }));

            let (lighting_group, lighting_id) =
                if mat.lightmap.is_some() || mat.shadowmap.is_some() {
                    let mut upload_lm_tex =
                        |tex_opt: Option<&GpuTexture>, label: &str, is_shadow: bool| {
                            let Some(tex) = tex_opt else {
                                return None;
                            };
                            match upload_or_reuse_gpu(
                                device,
                                queue,
                                &mut texture_cache,
                                label,
                                tex,
                                max_dim,
                                false,
                                supports_bc,
                            ) {
                                Some(TextureUploadOutcome::Uploaded { view, bytes, is_bc }) => {
                                    stats.texture_bytes += bytes;
                                    if is_shadow {
                                        stats.shadowmap_textures += 1;
                                    } else {
                                        stats.lightmap_textures += 1;
                                    }
                                    if is_bc {
                                        stats.bc_textures_uploaded += 1;
                                    }
                                    Some(view)
                                }
                                Some(TextureUploadOutcome::Reused(view)) => {
                                    stats.textures_deduplicated += 1;
                                    Some(view)
                                }
                                None => None,
                            }
                        };
                    let c0 = upload_lm_tex(
                        mat.lightmap.as_ref().and_then(|lm| lm.coeff_0.as_ref()),
                        "bsp lightmap c0",
                        false,
                    );
                    let c1 = upload_lm_tex(
                        mat.lightmap.as_ref().and_then(|lm| lm.coeff_1.as_ref()),
                        "bsp lightmap c1",
                        false,
                    );
                    let sm = upload_lm_tex(
                        mat.shadowmap.as_ref().map(|s| &s.texture),
                        "bsp shadowmap",
                        true,
                    );
                    let has_lm_tex = c0.is_some() || c1.is_some();
                    let has_sm_tex = sm.is_some();
                    if has_lm_tex || has_sm_tex {
                        let lm_bytes = pack_lightmap_uniform(
                            mat.lightmap.as_ref(),
                            mat.shadowmap.as_ref(),
                            has_lm_tex,
                            has_sm_tex,
                        )?;
                        let lm_buf =
                            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("bsp lightmap uniform"),
                                contents: &lm_bytes,
                                usage: wgpu::BufferUsages::UNIFORM,
                            });
                        let c0_view = c0.unwrap_or_else(|| Arc::clone(&fallback_black));
                        let c1_view = c1.unwrap_or_else(|| Arc::clone(&fallback_black));
                        let sm_view = sm.unwrap_or_else(|| Arc::clone(&fallback_white));
                        let grp = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("bsp lightmap group"),
                            layout: &lightmap_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(&c0_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(&c1_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::TextureView(&sm_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: wgpu::BindingResource::Sampler(&lm_sampler),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: lm_buf.as_entire_binding(),
                                },
                            ],
                        }));
                        let id = next_lighting_id;
                        next_lighting_id = next_lighting_id.saturating_add(1);
                        (grp, id)
                    } else {
                        (Arc::clone(&default_lighting_group), 0)
                    }
                } else {
                    (Arc::clone(&default_lighting_group), 0)
                };

            if mat.sun_occluded {
                stats.sun_occluded_batches += 1;
            }
            if cast_shadow {
                stats.shadow_caster_batches += 1;
            }
            material_slots.push(GpuBspMaterialSlot {
                material_buffer: mat_buffer,
                tint: mat.tint,
                effective_normal_strength,
                sun_occluded: mat.sun_occluded,
                cast_shadow,
                ao_strength: mat.ambient_occlusion_strength,
                specular_override: mat.specular_override,
            });

            stats.batches_uploaded += 1;
            for cluster in clusters {
                let vertex_buffer =
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("bsp vertices"),
                        contents: &cluster.packed.vertex_bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("bsp indices"),
                    contents: &cluster.packed.index_bytes,
                    usage: wgpu::BufferUsages::INDEX,
                });

                stats.spatial_clusters += 1;
                stats.vertices += u64::from(cluster.packed.vertex_count);
                stats.triangles += u64::from(cluster.packed.index_count / 3);
                stats.vertex_bytes += cluster.packed.vertex_bytes.len() as u64;
                stats.index_bytes += cluster.packed.index_bytes.len() as u64;

                gpu_batches.push(GpuBspBatch {
                    vertex_buffer,
                    index_buffer,
                    index_count: cluster.packed.index_count,
                    two_sided,
                    cast_shadow,
                    source_batch_index,
                    material_group: Arc::clone(&material_group),
                    lighting_group: Arc::clone(&lighting_group),
                    lighting_id,
                    bounds: cluster.bounds,
                });
            }
        }

        Ok(Self {
            queue: queue.clone(),
            format,
            pipeline_one_sided,
            pipeline_two_sided,
            shadow_caster_pipeline,
            globals_layout,
            camera_buffer,
            lighting_buffer,
            lights_buffer,
            shadow_buffer,
            shadow_caster_buffer,
            shadow_caster_group,
            last_shadow_caster_vp_bytes: Mutex::new(Some(initial_shadow_caster_bytes)),
            last_shadow_pass_drawn: AtomicBool::new(false),
            _fallback_shadow_tex: fallback_shadow_tex,
            fallback_shadow_view,
            fallback_shadow_sampler,
            globals_group,
            directional_shadow_bound: false,
            directional_shadow: (Mat4::IDENTITY, [0.0; 4]),
            // HDR SCENE_HDR_FORMAT targets compose ahead of Pass 3 `fullscreen_height_fog`, so
            // skip inline fog by default to prevent double-fogging in live `--play`, while
            // standalone 8-bit SDR targets keep inline fog active by default (UNVERIFIED).
            skip_inline_fog: format == SCENE_HDR_FORMAT,
            materials: material_slots,
            batches: gpu_batches,
            texture_cache,
            cull_state: Mutex::new(BspCullState::default()),
            stats,
            dynamic_light_count: 0,
        })
    }

    /// Controls whether inline fragment-shader fog is skipped during BSP shading.
    ///
    /// Defaults to `true` for HDR [`SCENE_HDR_FORMAT`] targets composited in Pass 2 ahead of
    /// Pass 3 `fullscreen_height_fog` (preventing double-fogging in live `--play`), and `false`
    /// for standalone 8-bit SDR targets outside `SceneRenderer` (**UNVERIFIED**).
    pub fn set_skip_inline_fog(&mut self, skip: bool) {
        self.skip_inline_fog = skip;
    }

    /// Whether inline fragment-shader fog is currently skipped for Pass 2 HDR radiance output.
    pub fn skip_inline_fog(&self) -> bool {
        self.skip_inline_fog
    }

    /// Binds an external directional sun shadow depth map and comparison sampler (e.g. from
    /// [`crate::render::SceneRenderer`]) so BSP floors & walls receive real-time linear 3x3 PCF
    /// sun shadows from static meshes and skinned characters (**UNVERIFIED**).
    pub fn set_directional_shadow_map(
        &mut self,
        device: &wgpu::Device,
        shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
    ) {
        self.globals_group = create_globals_bind_group(
            device,
            &self.globals_layout,
            "bsp globals (shadowed)",
            &self.camera_buffer,
            &self.lighting_buffer,
            &self.lights_buffer,
            shadow_view,
            shadow_sampler,
            &self.shadow_buffer,
        );
        self.directional_shadow_bound = true;
        let bytes = pack_directional_shadow_uniform(
            &self.directional_shadow.0,
            self.directional_shadow.1,
            true,
        );
        self.queue.write_buffer(&self.shadow_buffer, 0, &bytes);
    }

    /// Unbinds any external directional sun shadow depth map, rebinding the 1x1 fallback depth
    /// texture and restoring graceful `1.0` sunlit fallback (**UNVERIFIED**).
    pub fn clear_directional_shadow_map(&mut self, device: &wgpu::Device) {
        self.globals_group = create_globals_bind_group(
            device,
            &self.globals_layout,
            "bsp globals",
            &self.camera_buffer,
            &self.lighting_buffer,
            &self.lights_buffer,
            &self.fallback_shadow_view,
            &self.fallback_shadow_sampler,
            &self.shadow_buffer,
        );
        self.directional_shadow_bound = false;
        let bytes = pack_directional_shadow_uniform(&Mat4::IDENTITY, [0.0; 4], false);
        self.queue.write_buffer(&self.shadow_buffer, 0, &bytes);
    }

    /// Updates the directional sun shadow matrix and parameters
    /// `[shadow_strength, depth_bias, inv_dim, active]`, and keeps the Pass-0 shadow-caster
    /// light-space projection synchronized when `shadow_view_proj` is finite. Degrades safely to
    /// `1.0` sunlit fallback whenever no shadow map is bound via [`Self::set_directional_shadow_map`]
    /// or when inputs contain non-finite values (**UNVERIFIED**).
    pub fn set_directional_shadow(&mut self, shadow_view_proj: Mat4, shadow_params: [f32; 4]) {
        self.directional_shadow = (shadow_view_proj, shadow_params);
        let bytes = pack_directional_shadow_uniform(
            &shadow_view_proj,
            shadow_params,
            self.directional_shadow_bound,
        );
        self.queue.write_buffer(&self.shadow_buffer, 0, &bytes);
        if shadow_view_proj.is_finite() {
            self.write_shadow_caster_vp_bytes(&self.queue, &shadow_view_proj);
        }
    }

    /// Writes directional sun shadow uniforms on an explicit `queue` using `&self` (mirrors
    /// [`crate::terrain_draw::TerrainRenderer::update_directional_shadow`]; degrades safely to
    /// `1.0` sunlit fallback whenever no shadow map is bound or inputs are non-finite, and keeps
    /// the Pass-0 shadow-caster `light_view_proj` synchronized when finite; **UNVERIFIED**).
    pub fn update_directional_shadow(
        &self,
        queue: &wgpu::Queue,
        shadow_view_proj: &Mat4,
        shadow_params: [f32; 4],
    ) {
        let bytes = pack_directional_shadow_uniform(
            shadow_view_proj,
            shadow_params,
            self.directional_shadow_bound,
        );
        queue.write_buffer(&self.shadow_buffer, 0, &bytes);
        if shadow_view_proj.is_finite() {
            self.write_shadow_caster_vp_bytes(queue, shadow_view_proj);
        }
    }

    fn write_shadow_caster_vp_bytes(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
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
        let mut guard = self
            .last_shadow_caster_vp_bytes
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.as_ref() != Some(&bytes) {
            queue.write_buffer(&self.shadow_caster_buffer, 0, &bytes);
            *guard = Some(bytes);
        }
    }

    /// Updates the light-space view-projection matrix used by [`Self::draw_shadow_pass`] for
    /// Pass-0 directional sun shadow casting (**UNVERIFIED**).
    pub fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        self.write_shadow_caster_vp_bytes(queue, light_view_proj);
    }

    /// Number of uploaded GPU BSP clusters opted into Pass-0 directional shadow casting.
    pub fn shadow_caster_batch_count(&self) -> usize {
        self.batches.iter().filter(|b| b.cast_shadow).count()
    }

    /// Returns whether uploaded source batch `batch_index` casts Pass-0 directional shadows.
    pub fn batch_cast_shadow(&self, batch_index: usize) -> Option<bool> {
        self.materials.get(batch_index).map(|m| m.cast_shadow)
    }

    /// Updates whether uploaded source batch `batch_index` (and all its spatial clusters) casts
    /// Pass-0 directional shadows. Returns `true` if `batch_index` is in bounds.
    pub fn set_batch_cast_shadow(&mut self, batch_index: usize, cast_shadow: bool) -> bool {
        let Some(slot) = self.materials.get_mut(batch_index) else {
            return false;
        };
        slot.cast_shadow = cast_shadow;
        for batch in &mut self.batches {
            if batch.source_batch_index == batch_index {
                batch.cast_shadow = cast_shadow;
            }
        }
        true
    }

    /// Draws all shadow-casting BSP clusters (`cast_shadow == true`) into a caller-owned Pass-0
    /// `Depth32Float` directional sun shadow render pass using the light-space projection last
    /// written by [`Self::set_shadow_caster_view_proj`] or [`Self::update_directional_shadow`]
    /// (**UNVERIFIED**).
    ///
    /// Clean no-op when no shadow-casting BSP batches are uploaded. Draws all active shadow-caster
    /// clusters unconditionally (not camera-frustum culled) so off-screen walls, arches, roofs,
    /// and overhangs cast shadows into the camera view.
    pub fn draw_shadow_pass<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        let _ = self.draw_shadow_pass_with_frustum(pass, None);
    }

    /// Draws shadow-casting BSP clusters (`cast_shadow == true`) intersecting `shadow_frustum`
    /// (or all active casters when `None`) into a caller-owned Pass-0 `Depth32Float` directional
    /// sun shadow render pass, returning the number of clusters drawn (**UNVERIFIED**).
    pub fn draw_shadow_pass_with_frustum<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        shadow_frustum: Option<&Frustum>,
    ) -> usize {
        if self.batches.is_empty() {
            return 0;
        }
        let mut bound = false;
        let mut drawn = 0usize;
        for batch in &self.batches {
            if !batch.cast_shadow || batch.index_count == 0 {
                continue;
            }
            if let Some(f) = shadow_frustum
                && !batch.bounds.intersects_frustum(f)
            {
                continue;
            }
            if !bound {
                pass.set_pipeline(&self.shadow_caster_pipeline);
                pass.set_bind_group(0, &self.shadow_caster_group, &[]);
                bound = true;
            }
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_index_buffer(batch.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batch.index_count, 0, 0..1);
            drawn += 1;
        }
        if drawn > 0 {
            self.last_shadow_pass_drawn.store(true, Ordering::Relaxed);
        }
        drawn
    }

    /// Convenience helper that writes `light_view_proj`, opens a depth-only `Depth32Float`
    /// directional shadow render pass on `shadow_depth_view` (`Clear(1.0)` when `clear` is `true`,
    /// otherwise `Load`), and draws all shadow-casting BSP clusters via [`Self::draw_shadow_pass`]
    /// (**UNVERIFIED**).
    pub fn draw_shadow_pass_into(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        shadow_depth_view: &wgpu::TextureView,
        light_view_proj: &Mat4,
        clear: bool,
    ) {
        if self.batches.is_empty()
            || (self.shadow_caster_batch_count() == 0 && !clear)
            || !light_view_proj.is_finite()
        {
            return;
        }
        self.set_shadow_caster_view_proj(queue, light_view_proj);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bsp directional shadow pass"),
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
        self.draw_shadow_pass(&mut pass);
    }

    /// Whether Pass 0 recorded at least one BSP shadow-caster draw on the most recent frame.
    pub fn last_shadow_pass_drawn(&self) -> bool {
        self.last_shadow_pass_drawn.load(Ordering::Relaxed)
    }

    pub(crate) fn set_last_shadow_pass_drawn(&self, drawn: bool) {
        self.last_shadow_pass_drawn.store(drawn, Ordering::Relaxed);
    }

    /// Clears active directional sun shadow parameters back to `1.0` sunlit fallback while
    /// keeping any bound shadow depth map attached.
    pub fn clear_directional_shadow(&mut self) {
        self.directional_shadow = (Mat4::IDENTITY, [0.0; 4]);
        let bytes = pack_directional_shadow_uniform(&Mat4::IDENTITY, [0.0; 4], false);
        self.queue.write_buffer(&self.shadow_buffer, 0, &bytes);
    }

    /// Whether an external directional sun shadow map is currently bound.
    pub fn has_directional_shadow_map(&self) -> bool {
        self.directional_shadow_bound
    }

    /// Effective sanitized directional shadow parameters `[strength, bias, inv_dim, active]`
    /// currently pushed to the GPU (`[0.0; 4]` when unbound, cleared, or non-finite).
    pub fn directional_shadow_params(&self) -> [f32; 4] {
        sanitize_directional_shadow_params(
            &self.directional_shadow.0,
            self.directional_shadow.1,
            self.directional_shadow_bound,
        )
        .1
    }

    /// Uploads up to [`crate::lighting::MAX_DYNAMIC_LIGHTS`] finite point/spot lights into the BSP
    /// renderer's GPU light buffer, returning the active light count packed.
    pub fn set_dynamic_lights(&mut self, queue: &wgpu::Queue, lights: &[DynamicLight]) -> usize {
        let (bytes, active) = pack_dynamic_lights(lights);
        queue.write_buffer(&self.lights_buffer, 0, &bytes);
        self.dynamic_light_count = active;
        active
    }

    /// Uploads up to `max_lights` finite point/spot lights into the BSP renderer's GPU light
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
        }
    }

    /// Number of active dynamic point/spot lights currently uploaded to the BSP GPU buffer.
    pub fn dynamic_light_count(&self) -> usize {
        self.dynamic_light_count
    }

    /// Updates `sun_occluded` on uploaded source batch `batch_index` (occluding direct sun diffuse +
    /// specular on all spatial clusters belonging to that batch). Returns `true` if `batch_index` is in bounds.
    pub fn set_batch_sun_occluded(&mut self, batch_index: usize, sun_occluded: bool) -> bool {
        let Some(slot) = self.materials.get_mut(batch_index) else {
            return false;
        };
        if slot.sun_occluded == sun_occluded {
            return true;
        }
        slot.sun_occluded = sun_occluded;
        if let Ok(bytes) = pack_material_uniform_with_specular(
            slot.tint,
            slot.effective_normal_strength,
            slot.sun_occluded,
            slot.ao_strength,
            slot.specular_override,
        ) {
            self.queue.write_buffer(&slot.material_buffer, 0, &bytes);
        }
        true
    }

    /// Bulk-updates `sun_occluded` across uploaded BSP batches (`false` for indices beyond `occluded`).
    pub fn set_batches_sun_occluded(&mut self, occluded: &[bool]) {
        for i in 0..self.materials.len() {
            let flag = occluded.get(i).copied().unwrap_or(false);
            let _ = self.set_batch_sun_occluded(i, flag);
        }
    }

    /// Returns whether uploaded source batch `batch_index` currently occludes direct sunlight.
    pub fn batch_sun_occluded(&self, batch_index: usize) -> Option<bool> {
        self.materials.get(batch_index).map(|m| m.sun_occluded)
    }

    /// Number of uploaded source batches currently marked `sun_occluded`.
    pub fn sun_occluded_batch_count(&self) -> usize {
        self.materials.iter().filter(|m| m.sun_occluded).count()
    }

    /// Writes `camera` and `lighting` uniforms to the GPU (respecting [`Self::skip_inline_fog`])
    /// and extracts the camera's clip-space frustum planes so subsequent [`BspRenderer::draw_bound`]
    /// calls automatically frustum-cull.
    pub fn write_uniforms(
        &self,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
    ) -> Result<(), BspDrawError> {
        self.write_uniforms_with_fog_mode(camera, lighting, self.skip_inline_fog)
    }

    /// Writes `camera` and `lighting` uniforms to the GPU with an explicit `skip_inline_fog`
    /// override and extracts the camera's clip-space frustum planes (**UNVERIFIED**).
    pub fn write_uniforms_with_fog_mode(
        &self,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
        skip_inline_fog: bool,
    ) -> Result<(), BspDrawError> {
        let cam_bytes = pack_camera_uniform(camera)?;
        let light_bytes = pack_lighting_uniform_with_fog_mode(lighting, skip_inline_fog)?;
        self.queue.write_buffer(&self.camera_buffer, 0, &cam_bytes);
        self.queue
            .write_buffer(&self.lighting_buffer, 0, &light_bytes);
        let frustum = extract_frustum(&camera.view_proj);
        if let Ok(mut state) = self.cull_state.lock() {
            state.frustum = Some(frustum);
        }
        Ok(())
    }

    /// Validates and uploads `camera` and `lighting` uniforms, then draws every frustum-visible
    /// BSP batch/cluster into `pass`.
    ///
    /// Designed to be called inside [`crate::render::SceneRenderer::encode_with`]'s `world` callback
    /// on the scene pass (`Depth32Float`, reverse-Z `CompareFunction::Greater`).
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
    ) -> Result<(), BspDrawError> {
        let _ = self.draw_frustum_culled(pass, camera, lighting)?;
        Ok(())
    }

    /// Validates and uploads `camera` and `lighting` uniforms, draws every frustum-visible BSP
    /// batch/cluster into `pass`, and returns the frame's [`BspCullStats`].
    pub fn draw_frustum_culled(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
    ) -> Result<BspCullStats, BspDrawError> {
        self.write_uniforms(camera, lighting)?;
        let frustum = extract_frustum(&camera.view_proj);
        Ok(self.draw_bound_with_frustum(pass, Some(&frustum)))
    }

    /// Records draw calls for all frustum-visible BSP batches using the uniforms and frustum last
    /// written by [`BspRenderer::write_uniforms`] or [`BspRenderer::draw`].
    pub fn draw_bound(&self, pass: &mut wgpu::RenderPass<'_>) {
        let frustum = self.cull_state.lock().ok().and_then(|s| s.frustum);
        let _ = self.draw_bound_with_frustum(pass, frustum.as_ref());
    }

    /// Records draw calls for BSP batches intersecting `frustum` (or all batches when `frustum` is
    /// `None`), updating and returning [`BspCullStats`].
    pub fn draw_bound_with_frustum(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frustum: Option<&Frustum>,
    ) -> BspCullStats {
        let mut cull = BspCullStats {
            total_batches: self.batches.len(),
            ..BspCullStats::default()
        };
        if self.batches.is_empty() {
            if let Ok(mut state) = self.cull_state.lock() {
                state.last_stats = cull;
            }
            return cull;
        }
        let mut globals_bound = false;
        let mut bound_two_sided: Option<bool> = None;
        let mut bound_material: Option<usize> = None;
        let mut bound_lighting: Option<u32> = None;

        for batch in &self.batches {
            let tris = u64::from(batch.index_count / 3);
            if let Some(f) = frustum
                && !batch.bounds.intersects_frustum(f)
            {
                cull.culled_batches += 1;
                cull.culled_triangles += tris;
                continue;
            }
            if !globals_bound {
                pass.set_bind_group(0, &self.globals_group, &[]);
                globals_bound = true;
            }
            if bound_two_sided != Some(batch.two_sided) {
                let pipeline = if batch.two_sided {
                    &self.pipeline_two_sided
                } else {
                    &self.pipeline_one_sided
                };
                pass.set_pipeline(pipeline);
                bound_two_sided = Some(batch.two_sided);
            }
            if bound_material != Some(batch.source_batch_index) {
                pass.set_bind_group(1, batch.material_group.as_ref(), &[]);
                bound_material = Some(batch.source_batch_index);
            }
            if bound_lighting != Some(batch.lighting_id) {
                pass.set_bind_group(2, batch.lighting_group.as_ref(), &[]);
                bound_lighting = Some(batch.lighting_id);
            }
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_index_buffer(batch.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batch.index_count, 0, 0..1);
            cull.drawn_batches += 1;
            cull.drawn_triangles += tris;
        }

        if let Ok(mut state) = self.cull_state.lock() {
            state.last_stats = cull;
        }
        cull
    }

    /// Evaluates frustum culling against all uploaded BSP draw clusters without recording GPU draw
    /// calls (pure CPU telemetry/testing helper).
    pub fn cull_against_frustum(&self, frustum: &Frustum) -> BspCullStats {
        let mut cull = BspCullStats {
            total_batches: self.batches.len(),
            ..BspCullStats::default()
        };
        for batch in &self.batches {
            let tris = u64::from(batch.index_count / 3);
            if batch.bounds.intersects_frustum(frustum) {
                cull.drawn_batches += 1;
                cull.drawn_triangles += tris;
            } else {
                cull.culled_batches += 1;
                cull.culled_triangles += tris;
            }
        }
        cull
    }

    /// Frustum-culling counts recorded on the most recent draw call.
    pub fn last_cull_stats(&self) -> BspCullStats {
        self.cull_state
            .lock()
            .map(|s| s.last_stats)
            .unwrap_or_default()
    }

    /// Tight world-space AABBs for every uploaded BSP draw cluster.
    pub fn batch_bounds(&self) -> Vec<BspAabb> {
        self.batches.iter().map(|b| b.bounds).collect()
    }

    /// Number of unique GPU texture views held in the renderer's deduplication cache.
    pub fn texture_cache_len(&self) -> usize {
        self.texture_cache.len()
    }

    /// Number of non-empty source material batches uploaded before spatial clustering.
    pub fn source_batch_count(&self) -> usize {
        self.materials.len()
    }

    /// Number of GPU draw batches/clusters uploaded.
    pub fn batch_count(&self) -> usize {
        self.batches.len()
    }

    /// Total number of triangles across all uploaded batches.
    pub fn triangle_count(&self) -> u64 {
        self.stats.triangles
    }

    /// Upload counters recorded by [`BspRenderer::from_batches`].
    pub fn stats(&self) -> &BspUploadStats {
        &self.stats
    }

    /// Target color format the renderer's pipelines were created for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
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
    use ow_assets::bsp::{
        BspBatchOptions, ModelPrefixPolicy, build_surface_batches, decode_model_native,
    };
    use ow_core::units::Rotator;
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};
    use std::sync::{Arc, Mutex};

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

    fn solid_tex(rgba: [u8; 4]) -> TextureAsset {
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
        let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
        for size in [2u32, 1] {
            let bytes = size * size * 4;
            payload.extend(words(&[0, bytes, bytes, 0]));
            for _ in 0..(size * size) {
                payload.extend_from_slice(&bgra);
            }
            payload.extend(words(&[size, size]));
        }
        b.add_export(class, "SynthBspTex", payload);
        let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
        ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
            .unwrap()
    }

    fn synthetic_wall_batches() -> Vec<BspSurfaceBatch> {
        let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let i32s = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let u32s = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let bulk = |stride: u32, rows: &[Vec<u8>]| -> Vec<u8> {
            let mut out = u32s(&[stride, rows.len() as u32]);
            for r in rows {
                out.extend_from_slice(r);
            }
            out
        };
        let points = [
            [200.0f32, -150.0, -150.0],
            [200.0, -150.0, 150.0],
            [200.0, 150.0, 150.0],
            [200.0, 150.0, -150.0],
        ];
        let plane = [-1.0f32, 0.0, 0.0, -200.0];
        let mut raw = vec![0u8; 28];
        raw.extend_from_slice(&bulk(
            12,
            &[
                f32s(&[-1.0, 0.0, 0.0]),
                f32s(&[0.0, 1.0, 0.0]),
                f32s(&[0.0, 0.0, -1.0]),
            ],
        ));
        let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
        raw.extend_from_slice(&bulk(12, &pt_rows));
        let mut node = f32s(&plane);
        node.extend_from_slice(&i32s(&[
            0,
            0,
            0,
            0,
            0,
            -1,
            -1,
            -1,
            -1,
            (4u32 << 16) as i32,
            -1,
            -1,
        ]));
        raw.extend_from_slice(&bulk(64, &[node]));
        raw.extend_from_slice(&i32s(&[2]));
        let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
        surf.extend_from_slice(&f32s(&plane));
        surf.extend_from_slice(&i32s(&[0, 0, 0]));
        raw.extend_from_slice(&u32s(&[1]));
        raw.extend_from_slice(&surf);
        let verts: Vec<Vec<u8>> = (0..4)
            .map(|i| {
                let mut v = i32s(&[i, -1]);
                v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
                v
            })
            .collect();
        raw.extend_from_slice(&bulk(24, &verts));
        let model = decode_model_native(
            &raw,
            2,
            "Model_CompiledTest".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(Some("Mat.SynthWall".into())),
        )
        .unwrap();
        build_surface_batches(&model, &BspBatchOptions::default()).unwrap()
    }

    fn render_bsp_frame(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &BspRenderer,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
        size: (u32, u32),
    ) -> Vec<u8> {
        let (width, height) = size;
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bsp test color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: renderer.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bsp test depth"),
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
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());

        let row = u64::from(width) * 4;
        let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let padded = row.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bsp test readback"),
            size: padded * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bsp test"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bsp test pass"),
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
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass, camera, lighting).unwrap();
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(u32::try_from(padded).unwrap()),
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
        let done = Arc::new(Mutex::new(None));
        let done_cb = Arc::clone(&done);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done_cb.lock() {
                *slot = Some(r);
            }
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        done.lock().unwrap().take().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
        for y in 0..u64::from(height) {
            let start = (y * padded) as usize;
            out.extend_from_slice(&data[start..start + row as usize]);
        }
        drop(data);
        readback.unmap();
        out
    }

    fn dark_bsp_lighting() -> BspLightingUniform {
        BspLightingUniform {
            sun_direction: [-1.0, 0.0, 0.0],
            sun_color: [0.0, 0.0, 0.0],
            sky_upper: [0.0, 0.0, 0.0],
            sky_lower: [0.0, 0.0, 0.0],
            exposure: 1.0,
            fog: BspFogParams::disabled(),
            rim_color: None,
        }
    }

    #[test]
    fn bsp_wgsl_shader_compiled_d3d9_parity_and_layout() {
        assert!(SHADER.contains("let n_up = 0.5 * shaded_n.z + 0.5;"));
        assert!(SHADER.contains("let w_up = n_up * n_up;"));
        assert!(SHADER.contains("let w_down = n_down * n_down;"));
        assert!(SHADER.contains("let reflect_dir = reflect(-view_dir, shaded_n);"));
        assert!(SHADER.contains("dot(reflect_dir, sun_unit)"));
        assert!(SHADER.contains("let sun_occluded = material.flags.x > 0.5;"));
        assert!(SHADER.contains("struct GpuLight"));
        assert!(SHADER.contains("struct LightBuffer"));
        assert!(SHADER.contains("@group(0) @binding(2) var<uniform> dynamic_lights: LightBuffer;"));
        assert!(SHADER.contains("@group(0) @binding(3) var dir_shadow_map: texture_depth_2d;"));
        assert!(SHADER.contains("@group(0) @binding(4) var dir_shadow_sampler: sampler_comparison;"));
        assert!(SHADER.contains("@group(0) @binding(5) var<uniform> shadow_u: ShadowUniforms;"));
        assert!(SHADER.contains("fn sample_bsp_directional_shadow("));
        assert!(SHADER.contains("let rt_vis = mix(1.0, rt_shadow, shadow_strength);"));
        assert!(SHADER.contains("let indoor_sky_scale = select(1.0, 0.0, sun_occluded);"));
        assert!(SHADER.contains("let sky_hemi_lm = sky_term * indoor_sky_scale;"));
        assert!(SHADER.contains("let l_diff_lm = (c0_lin + c1_eff) * lm_normal_weight;"));
        assert!(SHADER.contains("indirect = l_diff_lm + sky_hemi_lm;"));
        assert!(SHADER.contains("let surface_sun_occluded = sun_occluded || surface_sm_occluded || surface_lm_zero_sun;"));
        assert!(SHADER.contains("let base_pass = clamp(albedo_rgb * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
        assert!(SHADER.contains("let lit_rgb = clamp(base_pass + albedo_rgb * additive_light + spec_out, vec3<f32>(0.0), vec3<f32>(16.0));"));
        assert!(SHADER.contains("clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(16.0))"));
        assert!(SHADER.contains("let skip_inline_fog = lighting.fog2_extra.w > 0.5;"));
        assert!(SHADER.contains("smoothstep(0.14, 0.52, fog_t)"));
        assert!(SHADER.contains("vec3<f32>(0.02, 0.04, -0.62)"));
        assert!(SHADER.contains("mix(1.0, 0.30, near_weight)"));

        // Zero legacy 0.36 diffuse luma highlight crush, zero squared rt_shadow, zero 0.78 indoor
        // SkyLight bleed, zero legacy Blinn-Phong ndoth, and zero fake RimShader_Color rim.
        assert!(!SHADER.contains("if (diff_luma > 0.36)"));
        assert!(!SHADER.contains("rt_shadow * rt_shadow"));
        assert!(!SHADER.contains("select(1.0, 0.78, sun_occluded)"));
        assert!(!SHADER.contains("ndoth"));
        assert!(!SHADER.contains("rim_term"));
        assert!(!SHADER.contains("rim_base"));
        assert!(!SHADER.contains("sun_rim_weight"));
    }

    #[test]
    fn bsp_material_sun_occluded_and_twilight_uniform_packing() {
        assert_eq!(MATERIAL_UNIFORM_BYTES, 32);
        let default_mat = BspMaterialInput::fallback_neutral();
        assert!(!default_mat.sun_occluded);
        let occ_mat = BspMaterialInput::new(None, None, [1.0, 1.0, 1.0]).with_sun_occluded(true);
        assert!(occ_mat.sun_occluded);

        let unocc_bytes = pack_material_uniform([1.0, 0.8, 0.6], 0.5).unwrap();
        assert_eq!(read_f32_le(&unocc_bytes, 16), 0.0);
        let occ_bytes = pack_material_uniform_with_flags([1.0, 0.8, 0.6], 0.5, true).unwrap();
        assert_eq!(read_f32_le(&occ_bytes, 16), 1.0);

        let mut fog = FogParams::default();
        fog.sky_twilight_weight = 0.82;
        let bsp_fog = BspFogParams::from_fog_params(&fog);
        assert!((bsp_fog.sky_twilight_weight - 0.82).abs() < 1e-6);

        let light_tw = BspLightingUniform::from_scene_lighting(&Lighting::viewer(), bsp_fog);
        let tw_bytes = pack_lighting_uniform(&light_tw).unwrap();
        assert!((read_f32_le(&tw_bytes, 168) - 0.82).abs() < 1e-6);

        let light_t0 = BspLightingUniform::viewer();
        let t0_bytes = pack_lighting_uniform(&light_t0).unwrap();
        assert_eq!(read_f32_le(&t0_bytes, 168), 0.0);

        let mut bad = light_t0;
        bad.fog.sky_twilight_weight = f32::NAN;
        assert!(matches!(
            pack_lighting_uniform(&bad),
            Err(BspDrawError::InvalidLighting(_))
        ));
    }

    #[test]
    fn bsp_gpu_compiled_d3d9_quadratic_skylight_zero_rim_phong_dynamic_lights_and_sun_occluded() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        let batches = synthetic_wall_batches();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = cam.view_projection(32, 32).unwrap();
        let cam_u = BspCameraUniform::new(vp, cam.position);

        let mut renderer = BspRenderer::from_batches(&device, &queue, format, &batches, |_| {
            BspMaterialInput::new(Some(solid_tex([255, 255, 255, 255])), None, [1.0, 1.0, 1.0])
        })
        .unwrap();
        assert_eq!(renderer.batch_sun_occluded(0), Some(false));
        assert_eq!(renderer.batch_sun_occluded(9), None);

        // (a) Quadratic SkyLight on vertical wall (N.z = 0): 0.25*0.6 + 0.25*0.6 = 0.30 linear
        //     (~149 sRGB), NOT linear hemisphere 0.60 (~177 sRGB after shoulder).
        let mut sky_only = dark_bsp_lighting();
        sky_only.sky_upper = [0.6, 0.6, 0.6];
        sky_only.sky_lower = [0.6, 0.6, 0.6];
        let rgba_sky = render_bsp_frame(&device, &queue, &renderer, &cam_u, &sky_only, (32, 32));
        let px_sky = &rgba_sky[(16 * 32 + 16) * 4..][..4];
        assert!(
            (138..=160).contains(&px_sky[0])
                && (138..=160).contains(&px_sky[1])
                && (138..=160).contains(&px_sky[2]),
            "BSP quadratic SkyLight at N.z=0 must produce ~0.30 linear (~149 sRGB), got {px_sky:?}"
        );

        // (b) Zero RimShader_Color fake rim: cyan rim_color produces bit-for-bit identical pixels.
        let sky_with_rim = sky_only.with_rim_color(Some([0.0, 1.0, 1.0]));
        let rgba_rim =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &sky_with_rim, (32, 32));
        assert_eq!(
            rgba_sky, rgba_rim,
            "compiled D3D9 BSP shader must emit zero RimShader_Color fake rim"
        );

        // (c) Per-batch sun_occluded suppresses direct sunlight diffuse + specular on indoor BSP,
        //     while dynamic point/spot lights still illuminate it!
        let mut sun_only = dark_bsp_lighting();
        sun_only.sun_direction = [-1.0, 0.0, 0.0];
        sun_only.sun_color = [1.4, 1.1, 0.8];
        let rgba_sun_open =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &sun_only, (32, 32));
        let px_open = &rgba_sun_open[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_open[0] > 150,
            "outdoor BSP (sun_occluded=false) must receive direct sun, got {px_open:?}"
        );

        assert!(renderer.set_batch_sun_occluded(0, true));
        assert_eq!(renderer.batch_sun_occluded(0), Some(true));
        let rgba_sun_occ =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &sun_only, (32, 32));
        let px_occ = &rgba_sun_occ[(16 * 32 + 16) * 4..][..4];
        assert_eq!(
            &px_occ[..3],
            &[0, 0, 0],
            "indoor BSP (sun_occluded=true) must block 100% direct sun diffuse + specular, got {px_occ:?}"
        );

        // Dynamic warm point light illuminates the sun_occluded indoor BSP floor/wall cleanly.
        let indoor_lamp = DynamicLight::point(
            "SynthIndoorLamp",
            [120.0, 0.0, 0.0],
            [1.0, 0.55, 0.15],
            2.2,
            400.0,
        );
        assert_eq!(renderer.set_dynamic_lights(&queue, &[indoor_lamp]), 1);
        assert_eq!(renderer.dynamic_light_count(), 1);
        let rgba_lamp =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &sun_only, (32, 32));
        let px_lamp = &rgba_lamp[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_lamp[0] > 120 && px_lamp[0] > px_lamp[2].saturating_add(40),
            "dynamic point light must illuminate sun_occluded indoor BSP, got {px_lamp:?}"
        );

        // Spot light cone cutoff check on BSP.
        let spot_away = DynamicLight::spot(
            "SynthBspSpotAway",
            [120.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.2, 0.9, 0.3],
            3.0,
            500.0,
            15.0,
            30.0,
        );
        assert_eq!(renderer.set_dynamic_lights(&queue, &[spot_away]), 1);
        let rgba_spot_away =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &sun_only, (32, 32));
        assert_eq!(&rgba_spot_away[(16 * 32 + 16) * 4..][..3], &[0, 0, 0]);
        assert_eq!(renderer.set_dynamic_lights(&queue, &[]), 0);

        // Also verify initial upload with BspMaterialInput::with_sun_occluded(true).
        let occ_init_renderer = BspRenderer::from_batches(&device, &queue, format, &batches, |_| {
            BspMaterialInput::new(Some(solid_tex([255, 255, 255, 255])), None, [1.0, 1.0, 1.0])
                .with_sun_occluded(true)
        })
        .unwrap();
        assert_eq!(occ_init_renderer.batch_sun_occluded(0), Some(true));
        let rgba_init_occ =
            render_bsp_frame(&device, &queue, &occ_init_renderer, &cam_u, &sun_only, (32, 32));
        assert_eq!(&rgba_init_occ[(16 * 32 + 16) * 4..][..3], &[0, 0, 0]);

        // (d) Twilight near-fog blue-excess guard & indoor sun_occluded near-fog attenuation.
        let mut near_fog_t0 = sky_only;
        near_fog_t0.fog = BspFogParams::linear([0.12, 0.36, 2.40], 100.0, 500.0, 0.90);
        let mut near_fog_tw = near_fog_t0;
        near_fog_tw.fog = near_fog_t0.fog.with_twilight_weight(0.95);
        assert!(renderer.set_batch_sun_occluded(0, false));
        let rgba_t0 = render_bsp_frame(&device, &queue, &renderer, &cam_u, &near_fog_t0, (32, 32));
        let rgba_tw_open =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &near_fog_tw, (32, 32));
        assert!(renderer.set_batch_sun_occluded(0, true));
        let rgba_tw_indoor =
            render_bsp_frame(&device, &queue, &renderer, &cam_u, &near_fog_tw, (32, 32));
        let px_t0 = &rgba_t0[(16 * 32 + 16) * 4..][..4];
        let px_tw_open = &rgba_tw_open[(16 * 32 + 16) * 4..][..4];
        let px_tw_in = &rgba_tw_indoor[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_tw_open[2] + 15 < px_t0[2],
            "BSP twilight near-fog guard must temper excess blue: t0={px_t0:?} tw={px_tw_open:?}"
        );
        assert!(
            px_tw_in[2] <= px_tw_open[2],
            "indoor sun_occluded BSP must attenuate short-range twilight fog: open={px_tw_open:?} indoor={px_tw_in:?}"
        );

        // (e) Phong specular (reflect_dir) on black diffuse: peaks on reflection axis, zero off-axis.
        let black_renderer = BspRenderer::from_batches(&device, &queue, format, &batches, |_| {
            BspMaterialInput::new(Some(solid_tex([0, 0, 0, 255])), None, [1.0, 1.0, 1.0])
        })
        .unwrap();
        let mut spec_on = dark_bsp_lighting();
        spec_on.sun_direction = [-1.0, 0.0, 0.0];
        spec_on.sun_color = [6.0, 6.0, 6.0];
        let mut spec_off = spec_on;
        spec_off.sun_direction = [-0.2, 0.98, 0.0];
        let rgba_on =
            render_bsp_frame(&device, &queue, &black_renderer, &cam_u, &spec_on, (32, 32));
        let rgba_off =
            render_bsp_frame(&device, &queue, &black_renderer, &cam_u, &spec_off, (32, 32));
        let px_on = &rgba_on[(16 * 32 + 16) * 4..][..4];
        let px_off = &rgba_off[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_on[0] > 40 && px_off[0] < 10,
            "BSP compiled Phong specular must peak along reflect_dir and drop off-axis: on={px_on:?} off={px_off:?}"
        );

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }

    #[test]
    fn bsp_gpu_lightmapped_skylight_hemisphere_and_outdoor_shadow_preservation() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        let batches = synthetic_wall_batches();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = cam.view_projection(32, 32).unwrap();
        let cam_u = BspCameraUniform::new(vp, cam.position);

        // Sanctuary-like non-blue fog (map_hdr_blue_fog == 0.0) with realistic outdoor SkyLight
        // and zero direct sun, testing a dark-shadowed outdoor lightmapped BSP wall.
        let mut sanctuary_sky = dark_bsp_lighting();
        sanctuary_sky.sky_upper = [0.40, 0.48, 0.60];
        sanctuary_sky.sky_lower = [0.24, 0.22, 0.20];
        sanctuary_sky.fog = BspFogParams::linear([0.22, 0.24, 0.28], 1000.0, 10000.0, 0.0);

        // 1. Outdoor lightmapped BSP (sun_occluded = false) with dim c0 and sunlit c1:
        //    MUST include sky_hemi_lm (+[0.16, 0.175, 0.20] at N.z = 0) on top of l_diff_lm.
        let lm_outdoor = BspRenderer::from_batches(&device, &queue, format, &batches, |_| {
            BspMaterialInput::new(Some(solid_tex([255, 255, 255, 255])), None, [1.0, 1.0, 1.0])
                .with_lightmap(BspLightmapInput::from_rgba(
                    Some(solid_tex([8, 8, 8, 255])),
                    Some(solid_tex([10, 10, 10, 255])),
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0],
                    [0.0, 0.0],
                ))
                .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
        })
        .unwrap();
        assert_eq!(lm_outdoor.batch_sun_occluded(0), Some(false));
        let rgba_out = render_bsp_frame(&device, &queue, &lm_outdoor, &cam_u, &sanctuary_sky, (32, 32));
        let px_out = &rgba_out[(16 * 32 + 16) * 4..][..4];
        // Without sky_hemi_lm, linear ~0.07 -> ~75 sRGB; WITH sky_hemi_lm (+~0.175), linear ~0.245 -> ~135 sRGB!
        assert!(
            px_out[0] > 110 && px_out[1] > 115 && px_out[2] > 120,
            "outdoor lightmapped BSP must include SkyLight hemisphere on Sanctuary (map_hdr_blue_fog==0): got {px_out:?}"
        );

        // 2. Indoor sun_occluded = true lightmapped BSP with identical dark c0/c1 MUST suppress
        //    sky_hemi_lm so enclosed interiors do not bleed outdoor SkyLight.
        let lm_indoor = BspRenderer::from_batches(&device, &queue, format, &batches, |_| {
            BspMaterialInput::new(Some(solid_tex([255, 255, 255, 255])), None, [1.0, 1.0, 1.0])
                .with_sun_occluded(true)
                .with_lightmap(BspLightmapInput::from_rgba(
                    Some(solid_tex([8, 8, 8, 255])),
                    Some(solid_tex([10, 10, 10, 255])),
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0],
                    [0.0, 0.0],
                ))
                .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
        })
        .unwrap();
        assert_eq!(lm_indoor.batch_sun_occluded(0), Some(true));
        let rgba_in = render_bsp_frame(&device, &queue, &lm_indoor, &cam_u, &sanctuary_sky, (32, 32));
        let px_in = &rgba_in[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_out[2] > px_in[2] + 35,
            "outdoor lightmapped BSP must be measurably brighter than indoor sun_occluded BSP under SkyLight: out={px_out:?} in={px_in:?}"
        );

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }
}
