//! Owner: lane V3-BSP-RENDER (Track V: Sanctuary Visuals Polish). Self-contained `wgpu 30.0.1`
//! renderer for decoded UE3 BSP surface batches (`ow_assets::bsp::BspSurfaceBatch`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room WGSL and wgpu 30.0.1 implementation
//! matching [`crate::render`]'s reverse-Z depth (`Depth32Float`, `CompareFunction::Greater`),
//! unmirrored front-face winding (`FrontFace::Ccw`), linear-output sRGB target convention, and
//! scene lighting model (`sun_direction`, `sun_color`, hemisphere `sky_upper` / `sky_lower`,
//! exposure), plus optional tangent-space normal mapping (via screen-space cotangent frame) and
//! linear distance fog.
//!
//! **Status: UNVERIFIED.** Shading, normal-map tangent reconstruction, linear distance fog, fallback
//! grey diffuse, and BSP texel scale are host approximations; Borderlands 2's in-game BSP shaders,
//! lightmaps, and fog curves are not read here (AGENTS.md rule 7).

use std::fmt;

use ow_assets::bsp::{BspSurfaceBatch, BspVertex};
use ow_assets::texture::TextureAsset;
use wgpu::util::DeviceExt;

use crate::frame::Mat4;
use crate::lighting::DynamicLight;
use crate::render::{
    DEFAULT_RIM_COLOR_BLEND, DEPTH_FORMAT, FRONT_FACE, FogLayerParams, FogParams, GREY,
    LIGHTS_BUFFER_BYTES, Lighting, pack_dynamic_lights, pack_dynamic_lights_capped,
    sanitize_rim_color, supports_scene_target,
};

/// Bytes per GPU BSP vertex: `position: vec3<f32>`, `normal: vec3<f32>`, `uv: vec2<f32>`.
pub const BSP_VERTEX_BYTES: usize = 32;
/// Bytes of the camera uniform buffer: `view_proj: mat4x4<f32>` (64) + `eye_pos: vec4<f32>` (16).
pub const CAMERA_UNIFORM_BYTES: usize = 80;
/// Bytes of the lighting + fog uniform buffer: eleven `vec4<f32>` registers (176 bytes).
pub const LIGHTING_UNIFORM_BYTES: usize = 176;
/// Bytes of the per-material uniform buffer: `tint_and_strength: vec4<f32>` + `flags: vec4<f32>` (32 bytes).
pub const MATERIAL_UNIFORM_BYTES: usize = 32;
/// Flat tangent-space normal texel `(0, 0, 1)` encoded as RGBA8 linear bytes.
pub const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];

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
    // x fog2_is_slab (0/1), y fog2_extinction_distance, z twilight_weight (0..1), w unused
    fog2_extra: vec4<f32>,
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
    // x = sun_occluded (1.0 occludes direct sunlight on indoor BSP batches, 0.0 normal), y/z/w = reserved
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> lighting: LightingUniform;
@group(0) @binding(2) var<uniform> dynamic_lights: LightBuffer;

@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var tex_sampler: sampler;
@group(1) @binding(3) var<uniform> material: MaterialUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = camera.view_proj * vec4<f32>(v.position, 1.0);
    out.world_pos = v.position;
    out.normal = v.normal;
    out.uv = v.uv;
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
    let inv_max = inverseSqrt(max_sq);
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
    // Sample both textures in uniform control flow.
    let diffuse = textureSample(diffuse_tex, tex_sampler, in.uv);
    let normal_sample = textureSample(normal_tex, tex_sampler, in.uv).xyz;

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
    let normal_strength = material.tint_and_strength.w;
    if (normal_strength > 0.0) {
        shaded_n = perturb_normal(unit_n, in.world_pos, in.uv, normal_sample, normal_strength);
    }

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
    let spec_power = 24.0;
    let spec_norm = (spec_power + 8.0) / 25.1327412;

    let sun_occluded = material.flags.x > 0.5;
    let sun_visible = select(1.0, 0.0, sun_occluded);

    // Exact compiled D3D9 quadratic SkyLight hemisphere (0.25 each at horizon N.z = 0).
    let n_up = 0.5 * shaded_n.z + 0.5;
    let n_down = 0.5 - 0.5 * shaded_n.z;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    let sky_term = w_up * lighting.sky_upper.rgb + w_down * lighting.sky_lower.rgb;

    let sun_len = length(lighting.sun_dir.xyz);
    var sun_term = vec3<f32>(0.0, 0.0, 0.0);
    var sun_spec = vec3<f32>(0.0, 0.0, 0.0);
    if (sun_len > 1e-6) {
        let sun_unit = lighting.sun_dir.xyz / sun_len;
        let sun_ndotl = max(dot(shaded_n, sun_unit), 0.0);
        sun_term = lighting.sun_color.rgb * sun_ndotl;
        // Exact compiled D3D9 Phong sun specular gated by sun_visible matching render.rs (UNVERIFIED).
        if (sun_ndotl > 0.0 && sun_visible > 0.0) {
            let rdotl = max(dot(reflect_dir, sun_unit), 0.0);
            if (rdotl > 0.0) {
                let spec_lobe = pow(rdotl, spec_power);
                sun_spec = lighting.sun_color.rgb * (spec_lobe * spec_norm * fresnel_schlick * sun_visible);
            }
        }
    }

    // Dynamic point and spot lights: exact compiled D3D9 quadratic radial falloff
    // `pow(1 - clamp(d^2 / r^2, 0, 1), falloff)`, squared linear spot cone, and Phong specular
    // matching render.rs (UNVERIFIED live calibration).
    var dynamic_sum = vec3<f32>(0.0, 0.0, 0.0);
    var dynamic_spec = vec3<f32>(0.0, 0.0, 0.0);
    var static_sum = vec3<f32>(0.0, 0.0, 0.0);
    var static_spec = vec3<f32>(0.0, 0.0, 0.0);
    let light_count = min(dynamic_lights.count.x, 128u);
    if (light_count > 0u) {
        for (var i = 0u; i < light_count; i = i + 1u) {
            let dl = dynamic_lights.lights[i];
            let is_static_baked = dl.cone_params.z > 0.5;
            let to_light = dl.pos_inv_radius.xyz - in.world_pos;
            let dist_sq = dot(to_light, to_light);
            let inv_r = dl.pos_inv_radius.w;
            if (inv_r > 0.0 && dist_sq > 1e-8) {
                let norm_d_sq = dist_sq * (inv_r * inv_r);
                if (norm_d_sq < 1.0) {
                    let n_dot_to_light = dot(shaded_n, to_light);
                    if (n_dot_to_light > 0.0) {
                        let dist = sqrt(dist_sq);
                        let inv_dist = 1.0 / dist;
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
                                atten = pow(base_atten, falloff) * spot_atten;
                            }
                            if (atten > 0.0) {
                                let contrib = dl.color_kind.rgb * (ndotl * atten);
                                if (is_static_baked) {
                                    static_sum = static_sum + contrib;
                                } else {
                                    dynamic_sum = dynamic_sum + contrib;
                                }
                                if (atten > 0.02) {
                                    let rdotl = max(dot(reflect_dir, l_dir), 0.0);
                                    if (rdotl > 0.0) {
                                        let spec_lobe = pow(rdotl, spec_power);
                                        let spec_contrib = dl.color_kind.rgb * (spec_lobe * spec_norm * fresnel_schlick * atten);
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

    let exposure = lighting.params.x;
    let dyn_exposed = dynamic_sum * exposure;
    let dyn_soft = dyn_exposed / (vec3<f32>(1.0) + dyn_exposed * 0.35);
    let static_exposed = static_sum * (exposure * 0.50);
    let static_soft = static_exposed / (vec3<f32>(1.0) + static_exposed * 0.75);
    let light = (sky_term + sun_term * sun_visible) * exposure + dyn_soft + static_soft;

    let raw_spec = vec3<f32>(0.12) * (sun_spec + dynamic_spec + static_spec * 0.25) * exposure;
    let spec_out = raw_spec / (vec3<f32>(1.0) + raw_spec * 0.35);

    var diffuse_lit = diffuse.rgb * material.tint_and_strength.xyz * light;
    // Chroma-preserving soft highlight shoulder on lit diffuse radiance above linear luma 0.36
    // (asymptote 0.48) matching render.rs (UNVERIFIED).
    let diff_luma = dot(diffuse_lit, vec3<f32>(0.299, 0.587, 0.114));
    if (diff_luma > 0.36) {
        let excess = diff_luma - 0.36;
        let shoulder = 0.36 + excess / (1.0 + excess / 0.12);
        diffuse_lit = diffuse_lit * (shoulder / diff_luma);
    }
    let lit_rgb = diffuse_lit + spec_out;

    let fog_max = clamp(lighting.fog_color_density.w, 0.0, 1.0);
    let fog2_max = clamp(lighting.fog2_color_max.w, 0.0, 1.0);
    var final_rgb = lit_rgb;
    if (fog_max > 0.0 || fog2_max > 0.0) {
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
            let base_fog_color = (lighting.fog_color_density.rgb * f1 + lighting.fog2_color_max.rgb * f2) / w_sum;
            var fog_rgb = eval_fog_inscatter_color(
                base_fog_color,
                ray_dir,
                lighting.sun_dir.xyz,
                lighting.sun_color.rgb,
                exposure,
                lighting.fog_height_params.z,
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
                if (sun_occluded) {
                    eff_fog_t = fog_t * mix(1.0, 0.30, near_weight);
                }
            }
            final_rgb = mix(lit_rgb, fog_rgb, eff_fog_t);
        }
    }
    return vec4<f32>(final_rgb, 1.0);
}
"#;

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

/// Resolved per-material textures and shading overrides supplied to [`BspRenderer::from_batches`].
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct BspMaterialInput {
    /// Decoded diffuse texture (uploaded sRGB). When `None`, the renderer binds a neutral grey texture.
    pub diffuse: Option<TextureAsset>,
    /// Optional decoded tangent-space normal map (uploaded linear). When `None`, a flat normal texture is bound.
    pub normal_map: Option<TextureAsset>,
    /// Linear RGB tint multiplied with the diffuse texture (default `[1.0, 1.0, 1.0]`).
    pub tint: [f32; 3],
    /// Normal perturbation strength (`0.0` disables normal perturbation). Defaults to `1.0` when `normal_map` is `Some`,
    /// or `0.0` when `None`.
    pub normal_strength: f32,
    /// When `true`, direct sunlight (diffuse + specular) is occluded on this BSP batch for indoor
    /// surfaces (matching `render.rs` `ShadowMode::Occluded`; default `false`, UNVERIFIED).
    pub sun_occluded: bool,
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
            tint: [1.0, 1.0, 1.0],
            normal_strength: 0.0,
            sun_occluded: false,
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
            tint,
            normal_strength,
            sun_occluded: false,
        }
    }

    /// Marks this BSP material batch as indoor `sun_occluded` (suppressing direct sun diffuse + specular).
    pub fn with_sun_occluded(mut self, sun_occluded: bool) -> Self {
        self.sun_occluded = sun_occluded;
        self
    }
}

/// CPU-validated vertex and index byte buffers for one [`BspSurfaceBatch`].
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

/// Validates and packs one [`BspSurfaceBatch`] into little-endian vertex and `u32` index byte buffers.
pub fn pack_batch_buffers(
    batch_index: usize,
    batch: &BspSurfaceBatch,
) -> Result<PackedBspBatch, BspDrawError> {
    if batch.indices.len() % 3 != 0 {
        return Err(BspDrawError::NonTriangleIndices {
            batch: batch_index,
            index_count: batch.indices.len(),
        });
    }
    let vertex_count = batch.vertices.len();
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
    for v in &batch.vertices {
        pack_vertex(v, &mut vertex_bytes);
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

fn pack_vertex(v: &BspVertex, out: &mut Vec<u8>) {
    push_f32s(out, &v.position);
    push_f32s(out, &v.normal);
    push_f32s(out, &v.uv);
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

/// Validates and packs [`BspLightingUniform`] into its 128-byte GPU layout.
pub fn pack_lighting_uniform(
    lighting: &BspLightingUniform,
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
                    0.0,
                ],
            );
        }
        _ => {
            push_f32s(&mut out, &[0.0; 10]);
            push_f32s(&mut out, &[twilight, 0.0]);
        }
    }

    let mut fixed = [0u8; LIGHTING_UNIFORM_BYTES];
    fixed.copy_from_slice(&out);
    Ok(fixed)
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
/// its 32-byte GPU layout.
pub fn pack_material_uniform_with_flags(
    tint: [f32; 3],
    normal_strength: f32,
    sun_occluded: bool,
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
    let mut out = [0u8; MATERIAL_UNIFORM_BYTES];
    out[0..4].copy_from_slice(&tint[0].to_le_bytes());
    out[4..8].copy_from_slice(&tint[1].to_le_bytes());
    out[8..12].copy_from_slice(&tint[2].to_le_bytes());
    out[12..16].copy_from_slice(&normal_strength.to_le_bytes());
    let occ = if sun_occluded { 1.0f32 } else { 0.0f32 };
    out[16..20].copy_from_slice(&occ.to_le_bytes());
    Ok(out)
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
}

struct GpuBspBatch {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    two_sided: bool,
    material_group: wgpu::BindGroup,
    material_buffer: wgpu::Buffer,
    tint: [f32; 3],
    effective_normal_strength: f32,
    sun_occluded: bool,
}

/// Self-contained `wgpu 30.0.1` renderer for UE3 BSP brush surface batches.
pub struct BspRenderer {
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    pipeline_one_sided: wgpu::RenderPipeline,
    pipeline_two_sided: wgpu::RenderPipeline,
    camera_buffer: wgpu::Buffer,
    lighting_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    batches: Vec<GpuBspBatch>,
    stats: BspUploadStats,
    dynamic_light_count: usize,
}

impl BspRenderer {
    /// Uploads decoded [`BspSurfaceBatch`]es and their resolved material textures onto `device`.
    ///
    /// Pipelines target `format` (8-bit RGBA or BGRA) and `Depth32Float` with reverse-Z
    /// `CompareFunction::Greater` and `FrontFace::Ccw`, matching [`crate::render::SceneRenderer`].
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

        // Pre-validate every batch and material before creating GPU resources.
        let mut prepared = Vec::with_capacity(batches.len());
        let mut stats = BspUploadStats::default();
        for (i, batch) in batches.iter().enumerate() {
            if batch.indices.is_empty() || batch.vertices.is_empty() {
                stats.empty_batches_skipped += 1;
                continue;
            }
            let packed = pack_batch_buffers(i, batch)?;
            if packed.vertex_bytes.len() as u64 > max_buffer {
                return Err(BspDrawError::BufferTooLarge {
                    what: "vertex",
                    bytes: packed.vertex_bytes.len() as u64,
                    limit: max_buffer,
                });
            }
            if packed.index_bytes.len() as u64 > max_buffer {
                return Err(BspDrawError::BufferTooLarge {
                    what: "index",
                    bytes: packed.index_bytes.len() as u64,
                    limit: max_buffer,
                });
            }
            let mat = resolve_material(batch.material_path.as_deref());
            // Validate tint/strength upfront (actual normal_strength may be zeroed if no usable normal mip).
            let _ = pack_material_uniform(mat.tint, mat.normal_strength)?;
            prepared.push((batch.two_sided, packed, mat));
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

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bsp globals"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bsp material"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bsp pipeline layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&material_layout)],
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
                            2 => Float32x2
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
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bsp globals"),
            layout: &globals_layout,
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
            ],
        });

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

        let fallback_grey = upload_rgba(device, queue, "bsp fallback grey", &[(1, 1, &GREY[..])], true)
            .create_view(&Default::default());
        let fallback_normal = upload_rgba(
            device,
            queue,
            "bsp fallback normal",
            &[(1, 1, &FLAT_NORMAL[..])],
            false,
        )
        .create_view(&Default::default());

        let mut gpu_batches = Vec::with_capacity(prepared.len());
        for (two_sided, packed, mat) in prepared {
            let diffuse_view = match &mat.diffuse {
                Some(tex) => {
                    let chain = usable_mip_chain(tex, max_dim);
                    if chain.is_empty() {
                        stats.fallback_diffuse_batches += 1;
                        fallback_grey.clone()
                    } else {
                        let levels: Vec<(u32, u32, &[u8])> = chain
                            .iter()
                            .map(|&idx| {
                                let m = &tex.mips[idx];
                                (m.width, m.height, m.rgba.as_slice())
                            })
                            .collect();
                        stats.texture_bytes +=
                            levels.iter().map(|l| l.2.len() as u64).sum::<u64>();
                        stats.diffuse_textures += 1;
                        upload_rgba(device, queue, "bsp diffuse", &levels, true)
                            .create_view(&Default::default())
                    }
                }
                None => {
                    stats.fallback_diffuse_batches += 1;
                    fallback_grey.clone()
                }
            };

            let (normal_view, effective_normal_strength) = match &mat.normal_map {
                Some(tex) => {
                    let chain = usable_mip_chain(tex, max_dim);
                    if chain.is_empty() {
                        (fallback_normal.clone(), 0.0)
                    } else {
                        let levels: Vec<(u32, u32, &[u8])> = chain
                            .iter()
                            .map(|&idx| {
                                let m = &tex.mips[idx];
                                (m.width, m.height, m.rgba.as_slice())
                            })
                            .collect();
                        stats.texture_bytes +=
                            levels.iter().map(|l| l.2.len() as u64).sum::<u64>();
                        stats.normal_maps += 1;
                        let view = upload_rgba(device, queue, "bsp normal", &levels, false)
                            .create_view(&Default::default());
                        (view, mat.normal_strength)
                    }
                }
                None => (fallback_normal.clone(), 0.0),
            };

            let mat_bytes = pack_material_uniform_with_flags(
                mat.tint,
                effective_normal_strength,
                mat.sun_occluded,
            )?;
            let mat_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bsp material uniform"),
                contents: &mat_bytes,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let material_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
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
            });

            let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bsp vertices"),
                contents: &packed.vertex_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bsp indices"),
                contents: &packed.index_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });

            stats.batches_uploaded += 1;
            stats.vertices += u64::from(packed.vertex_count);
            stats.triangles += u64::from(packed.index_count / 3);
            stats.vertex_bytes += packed.vertex_bytes.len() as u64;
            stats.index_bytes += packed.index_bytes.len() as u64;

            gpu_batches.push(GpuBspBatch {
                vertex_buffer,
                index_buffer,
                index_count: packed.index_count,
                two_sided,
                material_group,
                material_buffer: mat_buffer,
                tint: mat.tint,
                effective_normal_strength,
                sun_occluded: mat.sun_occluded,
            });
        }

        Ok(Self {
            queue: queue.clone(),
            format,
            pipeline_one_sided,
            pipeline_two_sided,
            camera_buffer,
            lighting_buffer,
            lights_buffer,
            globals_group,
            batches: gpu_batches,
            stats,
            dynamic_light_count: 0,
        })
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

    /// Updates `sun_occluded` on uploaded batch `batch_index` (occluding direct sun diffuse +
    /// specular on indoor BSP floors/walls). Returns `true` if `batch_index` is in bounds.
    pub fn set_batch_sun_occluded(&mut self, batch_index: usize, sun_occluded: bool) -> bool {
        let Some(batch) = self.batches.get_mut(batch_index) else {
            return false;
        };
        if batch.sun_occluded == sun_occluded {
            return true;
        }
        batch.sun_occluded = sun_occluded;
        if let Ok(bytes) = pack_material_uniform_with_flags(
            batch.tint,
            batch.effective_normal_strength,
            batch.sun_occluded,
        ) {
            self.queue.write_buffer(&batch.material_buffer, 0, &bytes);
        }
        true
    }

    /// Bulk-updates `sun_occluded` across uploaded BSP batches (`false` for indices beyond `occluded`).
    pub fn set_batches_sun_occluded(&mut self, occluded: &[bool]) {
        for i in 0..self.batches.len() {
            let flag = occluded.get(i).copied().unwrap_or(false);
            let _ = self.set_batch_sun_occluded(i, flag);
        }
    }

    /// Returns whether uploaded batch `batch_index` currently occludes direct sunlight.
    pub fn batch_sun_occluded(&self, batch_index: usize) -> Option<bool> {
        self.batches.get(batch_index).map(|b| b.sun_occluded)
    }

    /// Writes `camera` and `lighting` uniforms to the GPU without recording draw calls.
    /// Useful when calling [`BspRenderer::draw_bound`] inside a render pass.
    pub fn write_uniforms(
        &self,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
    ) -> Result<(), BspDrawError> {
        let cam_bytes = pack_camera_uniform(camera)?;
        let light_bytes = pack_lighting_uniform(lighting)?;
        self.queue.write_buffer(&self.camera_buffer, 0, &cam_bytes);
        self.queue
            .write_buffer(&self.lighting_buffer, 0, &light_bytes);
        Ok(())
    }

    /// Validates and uploads `camera` and `lighting` uniforms, then draws every BSP batch into `pass`.
    ///
    /// Designed to be called inside [`crate::render::SceneRenderer::encode_with`]'s `world` callback
    /// on the scene pass (`Depth32Float`, reverse-Z `CompareFunction::Greater`).
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &BspCameraUniform,
        lighting: &BspLightingUniform,
    ) -> Result<(), BspDrawError> {
        self.write_uniforms(camera, lighting)?;
        self.draw_bound(pass);
        Ok(())
    }

    /// Records draw calls for all uploaded BSP batches using the uniforms last written by
    /// [`BspRenderer::write_uniforms`] or [`BspRenderer::draw`].
    pub fn draw_bound(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.batches.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.globals_group, &[]);
        let mut bound_two_sided: Option<bool> = None;
        for batch in &self.batches {
            if bound_two_sided != Some(batch.two_sided) {
                let pipeline = if batch.two_sided {
                    &self.pipeline_two_sided
                } else {
                    &self.pipeline_one_sided
                };
                pass.set_pipeline(pipeline);
                bound_two_sided = Some(batch.two_sided);
            }
            pass.set_bind_group(1, &batch.material_group, &[]);
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_index_buffer(batch.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batch.index_count, 0, 0..1);
        }
    }

    /// Number of non-empty GPU batches uploaded.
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
        assert!(SHADER.contains("if (diff_luma > 0.36)"));
        assert!(SHADER.contains("smoothstep(0.14, 0.52, fog_t)"));
        assert!(SHADER.contains("vec3<f32>(0.02, 0.04, -0.62)"));
        assert!(SHADER.contains("mix(1.0, 0.30, near_weight)"));

        // Zero legacy Blinn-Phong ndoth and zero fake RimShader_Color rim.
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
}
