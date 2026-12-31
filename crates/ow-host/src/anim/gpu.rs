//! Owner: lane H6-SKIN (H6 stage 2, extended by G2-TEXTURED-SKINNED-GPU). GPU skinning: our own WGSL, a bone
//! palette, per-section textured/normal-mapped/emissive materials, and a draw of the skinned mesh.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Written from the wgpu 30.0.1 API. Decisions:
//! `docs/decisions/2026-11/2026-11-16-64-*`, `docs/decisions/2026-12/2026-12-07-17-play-textured-skinned-gpu-and-vfx.md`.
//!
//! **Two steps, one buffer.** A compute pass skins every vertex into a buffer (`cs_main`: each vertex's position
//! and normal through its up to four bones' palette matrices, weighted as stored, the same linear blend as the CPU
//! reference `crate::anim::skin`). The draw then reads that very buffer as vertex buffer 0 (and static UVs as vertex
//! buffer 1). So the readback the tests compare with the CPU reference ([`SkinnedMesh::read_back`]) is the data that
//! is drawn, not a second path.
//!
//! **The palette** is one 4 x 4 matrix per bone, column-major, as `crate::frame::Affine::to_engine` gives it (the
//! one conversion point, H3): each bone's skin matrix, in the mesh's own (model) space. The skinned vertex is then
//! placed in the world by one more matrix, the placement, after the weighted sum. Skinning in model space keeps a
//! weight sum a little off 1 (`ow_assets::skeletal` allows 1e-3) from scaling the world position: off by 0.001 at
//! 170 uu from the mesh's origin is 0.17 uu, where at 3,600 uu out in the world it would be 3.6 uu. The weights are
//! used as stored, as in the CPU reference; nothing is renormalised. The shader multiplies column vectors (`m * p`),
//! as the scene shader does.
//!
//! **Normals.** An ActorX mesh has none, so [`bind_normals`] builds them at the bind pose: the area-weighted face
//! normals summed per welded point, with the face orientation of UE3's index order (`crate::render`: the order runs
//! against the outward normal). Skinned with the palette's 3 x 3 part, which is a rotation here (no scale).
//!
//! **Look.** Lit by the scene's own [`Lighting`] (H8) with the scene shader's rule: the sun along its direction plus
//! the sky's two hemispheres by the normal's height, times the exposure. Both faces are drawn (the back face lit with
//! the flipped normal). [`SkinnedMesh::new`] / [`SkinnedMesh::new_with_color`] draw a single flat colour;
//! [`SkinnedMesh::new_textured`] and [`SkinnedMesh::set_section_materials`] bind per-section sRGB diffuse textures,
//! optional linear tangent-space normal maps (via a guarded screen-space cotangent frame), optional sRGB emissive
//! textures with soft high-intensity roll-off, linear diffuse tinting, and optional diffuse-alpha masking. All visual
//! shading approximations remain **UNVERIFIED** in the running game.
//!
//! **Depth.** [`SkinnedMesh::draw`] clears its own reverse-Z depth buffer (and stores it so a follow-up viewmodel
//! such as a held 3D weapon can occlude against Maya's hands via [`SkinnedMesh::depth_texture_view`] and
//! [`SkinnedMesh::draw_into_depth`]). The game's first-person depth handling is not read; drawing viewmodels in a
//! dedicated cleared reverse-Z depth layer is a host choice, **UNVERIFIED**.

use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ow_assets::skeletal::SkeletalMesh;
use ow_assets::texture::{CompressedFormat, CompressedTextureAsset, GpuTexture, TextureAsset};
use wgpu::util::DeviceExt;

use crate::anim::pose::{Pose, Skeleton};
use crate::bsp_draw::{FLAT_NORMAL, usable_mip_chain};
use crate::frame::{Affine, Mat4, Placement};
use crate::lighting::{DynamicLight, DynamicLightKind, MAX_DYNAMIC_LIGHTS};
pub use crate::material::{MasterGunGpuParams, TexAddressMode};
use crate::render::{DEPTH_FORMAT, GPU_LIGHT_BYTES, LIGHTS_BUFFER_BYTES, Lighting};
pub use crate::sanctuary_pillar::Aabb;

/// Most bones the palette holds (the installed arms have 47, the body 27).
pub const MAX_BONES: usize = 256;
/// Compute workgroup size (vertices per group).
pub const WORKGROUP: u32 = 64;
/// The arms' flat colour, linear RGB (a host choice: a neutral skin tone).
pub const SKIN_COLOR: [f32; 3] = [0.55, 0.42, 0.36];
/// Bytes of one skinned vertex in the output buffer: position (vec4), normal (vec4), tangent+handedness (vec4).
pub const OUT_VERTEX_BYTES: u64 = 48;
/// Bytes of one static UV entry in vertex buffer 1: `uv0: vec2<f32>` + `uv1: vec2<f32>`.
const UV_VERTEX_BYTES: u64 = 16;
/// Bytes of the compute uniform: the placement (mat4) and the vertex count (vec4<u32>).
const PARAMS_BYTES: u64 = 80;
/// Bytes of the draw uniform: view-projection (64) + 13 vec4 rows (208) + shadow mat4 (64) + shadow params (16)
/// + per-actor elemental status tint (16) + per-actor Fresnel shield-hit shell (16)
/// + per-actor elemental death dissolve (16) + per-actor transient hit-flash (16) = 416 bytes.
const GLOBALS_BYTES: u64 = 416;
/// Public byte size of the `SkinnedMesh` `Globals` uniform buffer (16-byte aligned WGSL layout).
pub const SKINNED_GLOBALS_BYTES: u64 = GLOBALS_BYTES;
/// Bytes of the depth-only skinned shadow-caster uniform (`light_view_proj: mat4x4<f32>` = 64 bytes).
const SHADOW_CASTER_BYTES: u64 = 64;
/// Default neutral cool sky rim colour `[r, g, b, blend_weight]` retained for public API compatibility.
/// `RE-Shader-1` confirmed zero compiled BL2 `FGPUSkinVertexFactory` shaders bind `PostProcessSettings.RimShader_Color`,
/// so the skinned fragment shader no longer reads `RimShader_Color`.
pub const DEFAULT_SKINNED_RIM_COLOR: [f32; 4] = [0.55, 0.72, 0.96, 1.0];
/// Minimum camera eye distance (uu) before skinned meshes receive world height fog so first-person
/// viewmodels (arms and held weapons) stay crisp and fog-free while world actors and loot containers
/// blend into scene fog (`UNVERIFIED` host heuristic).
pub const SKINNED_HEIGHT_FOG_MIN_DIST_UU: f32 = 140.0;
/// Exact BL2 classic `HeightFogComponent` inscattering scale `1.0 / ln(2.0)` matching
/// `crate::render::HEIGHT_FOG_INV_LN2` (`basepass_fog_sky_spec.md` §4.1).
pub const SKINNED_HEIGHT_FOG_INV_LN2: f32 = 1.442_695_04;
/// Bottom Z bound (uu) for classic UE3 horizontal `HeightFogComponent` slabs matching
/// `crate::render::shaders::HEIGHT_FOG_SHADER`.
pub const SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z: f32 = -262_144.0;
/// BasePass (`SkyLight + baked ambient`) linear HDR safety cap on skinned meshes (`UNVERIFIED` host ceiling).
pub const SKINNED_BASEPASS_HDR_CAP: f32 = 4.0;
/// Additive linear HDR headroom safety ceiling on skinned meshes (`>= TonemapperRange = 14.0`, `UNVERIFIED`
/// host ceiling matching scene/VFX HDR parity so sun speculars, dynamic point/spot lights, and emissives preserve
/// crisp linear HDR headroom without NaN/Inf/negative blowups).
pub const SKINNED_HDR_CEILING: f32 = 16.0;
/// Bytes of the per-section material uniform (27 `vec4<f32>` rows = 432 bytes).
const MATERIAL_BYTES: u64 = 432;
/// Default grazing-angle comic ink contour strength on skinned meshes (`UNVERIFIED` host stylized shading).
pub const DEFAULT_SKINNED_INK_STRENGTH: f32 = 0.55;
/// Lighter grazing-angle comic ink contour strength on `Master_Gun` weapons so thin curved parts keep crisp outlines
/// without turning into solid black silhouettes (`UNVERIFIED` host stylized shading).
pub const DEFAULT_WEAPON_INK_STRENGTH: f32 = 0.35;
/// Default soft-satin Phong (`R.L`) specular intensity for character skin, gloves, and cloth (`UNVERIFIED`).
pub const DEFAULT_SKINNED_SPECULAR_INTENSITY: f32 = 0.14;
/// Default Phong (`R.L`) specular power for character skin, gloves, and cloth (`UNVERIFIED`).
pub const DEFAULT_SKINNED_SPECULAR_POWER: f32 = 18.0;
/// Default rim strength for character/NPC meshes (`0.0`: `RE-Shader-1` confirmed compiled BL2 `FGPUSkinVertexFactory`
/// shaders bind no `RimShader_Color` Fresnel rim term).
pub const DEFAULT_SKINNED_RIM_STRENGTH: f32 = 0.0;
/// Default Phong (`R.L`) metallic specular intensity for `Master_Gun` weapons (`UNVERIFIED`).
pub const DEFAULT_WEAPON_SPECULAR_INTENSITY: f32 = 0.48;
/// Default rim strength for first-person weapons (`0.0`: `RE-Shader-1` confirmed compiled BL2 `FGPUSkinVertexFactory`
/// shaders bind no `RimShader_Color` Fresnel rim term).
pub const DEFAULT_WEAPON_RIM_STRENGTH: f32 = 0.0;
/// Maximum anisotropic filtering ratio for skinned mesh texture samplers (`UNVERIFIED` host choice;
/// WebGPU/wgpu clamps this internally to the adapter's supported limit and requires `Linear` mag/min/mipmap filters).
pub const SKINNED_SAMPLER_ANISOTROPY_CLAMP: u16 = 16;
/// Generous bounding-sphere expansion multiplier applied during skinned-mesh frustum culling so
/// bone animations (outstretched arms, flapping wings, opening chest lids) never false-cull at
/// viewport edges (**UNVERIFIED** host culling heuristic).
pub const SKINNED_FRUSTUM_ANIM_MARGIN: f32 = 1.35;
/// Camera distance threshold (uu) below which world skinned actors update every frame
/// (`interval = 1`; **UNVERIFIED** host skinning-LOD heuristic).
pub const SKIN_LOD_NEAR_DIST_UU: f32 = 1_800.0;
/// Camera distance threshold (uu) above which world skinned actors update every 4th frame
/// (`interval = 4`); distances in `SKIN_LOD_NEAR_DIST_UU..=SKIN_LOD_MID_DIST_UU` update every 2nd
/// frame (`interval = 2`; **UNVERIFIED** host skinning-LOD heuristic).
pub const SKIN_LOD_MID_DIST_UU: f32 = 4_000.0;

const SHADOW_CASTER_SHADER: &str = r#"
struct ShadowCasterUniform {
    light_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_caster: ShadowCasterUniform;

// Depth-only skinned shadow caster reading the already-computed `dst` skinned vertex buffer
// (`OUT_VERTEX_BYTES` stride, world-space position in `@location(0)`). Clean-room host shadow
// casting matching `SceneRenderer`'s `Depth32Float` directional shadow map (`UNVERIFIED`).
@vertex
fn vs_shadow_skinned(@location(0) position: vec4<f32>) -> @builtin(position) vec4<f32> {
    return shadow_caster.light_view_proj * vec4<f32>(position.xyz, 1.0);
}
"#;

const SHADER: &str = r#"
struct Params {
    place: mat4x4<f32>,
    count: vec4<u32>,
};

@group(0) @binding(0) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> bones: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> palette: array<mat4x4<f32>>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(4) var<uniform> params: Params;

// Each source vertex is four vec4s: (position, 1), (normal, 0), (tangent.xyz, handedness), (weights).
// Its four bone indices are one vec4<u32>.
@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= params.count.x) {
        return;
    }
    let p = vec4<f32>(src[4u * i].xyz, 1.0);
    let n = vec4<f32>(src[4u * i + 1u].xyz, 0.0);
    let t_src = src[4u * i + 2u];
    let t = vec4<f32>(t_src.xyz, 0.0);
    let w = src[4u * i + 3u];
    let b = bones[i];
    var sp = vec4<f32>(0.0);
    var sn = vec4<f32>(0.0);
    var st = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (w[k] != 0.0) {
            let m = palette[b[k]];
            sp = sp + w[k] * (m * p);
            sn = sn + w[k] * (m * n);
            st = st + w[k] * (m * t);
        }
    }
    // Skinned in model space; then placed (module notes).
    dst[3u * i] = params.place * vec4<f32>(sp.xyz, 1.0);
    dst[3u * i + 1u] = params.place * vec4<f32>(sn.xyz, 0.0);
    let placed_t = (params.place * vec4<f32>(st.xyz, 0.0)).xyz;
    dst[3u * i + 2u] = vec4<f32>(placed_t, t_src.w);
}

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz = direction toward sun (Z-up), w = fog_start (uu)
    sun_dir: vec4<f32>,
    // xyz = sun linear colour * brightness, w = fog_end (uu; legacy linear fallback when fog_density == 0)
    sun: vec4<f32>,
    // xyz = sky upper hemisphere linear colour * brightness, w = fog_max_opacity (0..1)
    sky_upper: vec4<f32>,
    // xyz = sky lower hemisphere linear colour * brightness, w = fog_height (world Z uu)
    sky_lower: vec4<f32>,
    // x = exposure, y = fog_density (1/uu), z = fog_height_falloff (1/uu), w = fog_inscatter_strength
    params: vec4<f32>,
    // xyz = flat fallback colour, w = emissive_scale (>= 0.0, default 1.0)
    color: vec4<f32>,
    // xyz = camera world eye position, w > 0.5 when valid
    camera_pos: vec4<f32>,
    // xyz = primary linear height-fog colour, w = primary fog extinction_distance (uu)
    fog_color: vec4<f32>,
    // x = primary fog is_slab (0/1), y = foot_ground_z (uu), z = foot_ground_enabled (0/1), w = story twilight weight
    fog_flags: vec4<f32>,
    // xyz = secondary stacked height-fog linear RGB colour, w = secondary fog_max_opacity (0.0 disables)
    fog2_color_max: vec4<f32>,
    // x = fog2_start (uu), y = fog2_density (1/uu), z = fog2_height (world Z uu), w = fog2_height_falloff (1/uu)
    fog2_params: vec4<f32>,
    // x = fog2_is_slab (0/1), y = fog2_extinction_distance (uu), z = is_story_actor (0/1), w = skip_inline_fog (0/1)
    fog2_extra: vec4<f32>,
    // x = raw_ue3_exp (1.0 when cooked BL2 scene fog uses raw UE3 exponential units, 0.0 otherwise),
    // y = rerez_digistruct_cutoff_z (uu), z = rerez_digistruct_band_uu (> 0 enables bottom-to-top
    // New-U digistruct clip + glowing cyan scanline; 0 = disabled / bit-identical), w = reserved.
    // (Reuses the former RimShader_Color slot; RE-Shader-1 confirmed zero compiled BL2 shaders bind RimShader_Color.)
    fog_parity_extra: vec4<f32>,
    // World -> directional shadow clip matrix (identity when unbound; UNVERIFIED).
    shadow_view_proj: mat4x4<f32>,
    // x = shadow_strength (0..1), y = depth bias, z = 1.0 / shadow_map_size, w = shadow_active (0/1; UNVERIFIED).
    shadow_params: vec4<f32>,
    // xyz = per-actor elemental status glaze linear RGB, w = coat strength (0..1; 0 = neutral; UNVERIFIED).
    actor_status_tint: vec4<f32>,
    // xyz = per-actor Fresnel shield-hit shell linear RGB, w = pulse strength (0..1; 0 = neutral; UNVERIFIED).
    actor_fresnel_rim: vec4<f32>,
    // xyz = per-actor elemental death-dissolve rim linear RGB, w = dissolve_progress (0..1; 0 = neutral; UNVERIFIED).
    actor_death_dissolve: vec4<f32>,
    // xyz = per-actor transient hit-flash / crit-flash tint linear RGB, w = flash alpha (0..1; 0 = neutral; UNVERIFIED).
    actor_hit_flash: vec4<f32>,
};

struct GpuLight {
    // xyz = world position (uu), w = 1.0 / radius
    pos_inv_radius: vec4<f32>,
    // xyz = linear colour * brightness, w = kind (0.0 = point, 1.0 = spot)
    color_kind: vec4<f32>,
    // xyz = unit shine direction (spot), w = cos(outer_cone)
    dir_cos_outer: vec4<f32>,
    // x = cos(inner_cone), y = falloff_exponent, z = is_static_baked (1.0 = baked static light, 0.0 = true dynamic), w = unused
    cone_params: vec4<f32>,
};

struct LightBuffer {
    // x = active dynamic light count (0..=128)
    count: vec4<u32>,
    lights: array<GpuLight, 128>,
};

struct SkinMaterial {
    // 0: xyz = linear diffuse tint (or fallback * tint when untextured), w = Master_Gun detail channel (0/1/2/3)
    diffuse_color: vec4<f32>,
    // 1: xyz = linear emissive colour/multiplier, w = alpha clip threshold (< 0 disables)
    emissive_and_clip: vec4<f32>,
    // 2: x = use_diffuse_tex, y = use_normal_tex, z = use_emissive_tex, w = use_global_color
    flags: vec4<f32>,
    // 3: x = master_gun_enabled, y = use_masks_tex, z = use_pattern_tex, w = diffuse_scale
    mg_flags: vec4<f32>,
    // 4: x = use_decal_tex, y = use_reflect_tex, z = specular_intensity, w = specular_power (non-Master_Gun)
    mg_flags2: vec4<f32>,
    // 5: xyz = p_DColor, w = p_HighlightsIntensity
    mg_dcolor_hi: vec4<f32>,
    // 6-8: Zone A midtone (w = masks_horizontal_split: 0 = Master_Gun vertical v*0.5, 1 = Master_Creature horizontal u*0.5),
    // hilight, shadow (w = p_ShadowsIntensity)
    mg_mid_a: vec4<f32>,
    mg_hi_a: vec4<f32>,
    mg_sh_a: vec4<f32>,
    // 9-11: Zone B midtone, hilight, shadow (w = p_Wear)
    mg_mid_b: vec4<f32>,
    mg_hi_b: vec4<f32>,
    mg_sh_b: vec4<f32>,
    // 12-14: Zone C midtone, hilight, shadow (w = p_SpecPower)
    mg_mid_c: vec4<f32>,
    mg_hi_c: vec4<f32>,
    mg_sh_c: vec4<f32>,
    // 15: xyz = p_PatternColor, w = p_ReplacePattern
    mg_pattern_color: vec4<f32>,
    // 16: xyz = p_PatternChannelScale, w = p_ReflectColorScale
    mg_pattern_ch_scale: vec4<f32>,
    // 17: xy = pattern UV scale, zw = pattern UV offset
    mg_pattern_uv: vec4<f32>,
    // 18: xyz = p_PatternChannel static component mask (0/1 RGB), w = metallic (0..1)
    mg_pattern_mask: vec4<f32>,
    // 19: xyz = p_DecalColor, w = p_DecalRotate
    mg_decal_color: vec4<f32>,
    // 20: xyz = p_DecalChannel vector weights, w = p_ReplaceDecal
    mg_decal_ch_scale: vec4<f32>,
    // 21: xy = decal UV scale, zw = decal UV offset
    mg_decal_uv: vec4<f32>,
    // 22: xyz = p_DecalChannel static component mask (0/1 RGB), w = p_UseFullColorDecal
    mg_decal_mask: vec4<f32>,
    // 23: xyz = p_ReflectColor, w = ink_strength (0..1)
    mg_reflect_color: vec4<f32>,
    // 24: xyz = p_ReflectionChannelScale, w = rim_strength (0..1)
    mg_reflect_ch_scale: vec4<f32>,
    // 25: xyz = per-material elemental status glaze linear RGB, w = coat strength (0..1; 0 = neutral; UNVERIFIED)
    status_tint: vec4<f32>,
    // 26: xyz = per-material Fresnel shield-hit shell linear RGB, w = pulse strength (0..1; 0 = neutral; UNVERIFIED)
    fresnel_rim: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<uniform> dynamic_lights: LightBuffer;
@group(0) @binding(2) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(3) var dir_shadow_sampler: sampler_comparison;
@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var emissive_tex: texture_2d<f32>;
@group(1) @binding(3) var masks_tex: texture_2d<f32>;
@group(1) @binding(4) var pattern_tex: texture_2d<f32>;
@group(1) @binding(5) var decal_tex: texture_2d<f32>;
@group(1) @binding(6) var reflect_tex: texture_2d<f32>;
@group(1) @binding(7) var mat_sampler: sampler;
@group(1) @binding(8) var pattern_sampler: sampler;
@group(1) @binding(9) var decal_sampler: sampler;
@group(1) @binding(10) var<uniform> material: SkinMaterial;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) tangent: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world_pos: vec3<f32>,
    @location(4) uv1: vec2<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) uv1: vec2<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.clip = globals.view_proj * vec4<f32>(position.xyz, 1.0);
    out.normal = normal.xyz;
    out.tangent = tangent;
    out.uv = uv;
    out.world_pos = position.xyz;
    out.uv1 = uv1;
    return out;
}

struct TangentFrame {
    t: vec3<f32>,
    b: vec3<f32>,
    valid: bool,
};

fn build_tangent_frame(
    unit_n: vec3<f32>,
    vert_tangent: vec4<f32>,
    front: bool,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
) -> TangentFrame {
    let t_ortho = vert_tangent.xyz - unit_n * dot(vert_tangent.xyz, unit_n);
    let t_len = length(t_ortho);
    if (t_len > 1e-5) {
        let t = t_ortho / t_len;
        let handedness = select(-vert_tangent.w, vert_tangent.w, front);
        let b = cross(unit_n, t) * handedness;
        return TangentFrame(t, b, true);
    }

    let dp2_perp = cross(dp2, unit_n);
    let dp1_perp = cross(unit_n, dp1);
    let tangent = dp2_perp * duv1.x + dp1_perp * duv2.x;
    let bitangent = dp2_perp * duv1.y + dp1_perp * duv2.y;
    let max_sq = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if (max_sq <= 1e-8) {
        return TangentFrame(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), false);
    }
    let inv_max = inverseSqrt(max_sq);
    return TangentFrame(tangent * inv_max, bitangent * inv_max, true);
}

// Clean-room tangent-space normal perturbation using per-vertex UV tangents (with cotangent-frame fallback)
// and reconstructed tangent-space Z matching crate::render's normal-map convention (UNVERIFIED).
fn perturb_with_frame(
    unit_n: vec3<f32>,
    frame: TangentFrame,
    map_sample: vec3<f32>,
    z_scale: f32,
) -> vec3<f32> {
    if (!frame.valid) {
        return unit_n;
    }
    let map_xy = map_sample.xy * 2.0 - 1.0;
    let map_z = sqrt(max(1.0 - dot(map_xy, map_xy), 0.001)) * z_scale;
    let perturbed = frame.t * map_xy.x + frame.b * map_xy.y + unit_n * map_z;
    let p_len = length(perturbed);
    if (p_len <= 1e-6) {
        return unit_n;
    }
    return perturbed / p_len;
}

// Static component mask (`tools/weapon_paint_model.py:select`): single channel broadcasts (c,c,c); multiple keep slots.
fn select_channels(texel: vec3<f32>, mask: vec3<f32>) -> vec3<f32> {
    let count = mask.r + mask.g + mask.b;
    if (count > 0.5 && count < 1.5) {
        let v = dot(texel, mask);
        return vec3<f32>(v, v, v);
    }
    return texel * mask;
}

// Squared length of (mask * scale), clamped to 0..1 (`tools/weapon_paint_model.py:squared_weight`).
fn squared_weight(mask: vec3<f32>, scale: vec3<f32>) -> f32 {
    let ms = mask * scale;
    return clamp(dot(ms, ms), 0.0, 1.0);
}

// Pattern/decal multiply-or-replace blend (`tools/weapon_paint_model.py:layer`).
fn layer_blend(colour: vec3<f32>, tint: vec3<f32>, amount: vec3<f32>, replace: f32) -> vec3<f32> {
    let mul_c = colour * (vec3<f32>(1.0) + (tint - vec3<f32>(1.0)) * amount);
    let rep_c = colour + (tint - colour) * amount;
    return mix(mul_c, rep_c, clamp(replace, 0.0, 1.0));
}

// Decal UV transform on UV1 (`tools/weapon_paint_model.py:decal_uv`).
fn compute_decal_uv(uv1: vec2<f32>, sp: vec4<f32>, rot: f32) -> vec2<f32> {
    let angle = rot * 3.14159265;
    let s = sin(angle);
    let c = cos(angle);
    let p = uv1 + sp.zw - vec2<f32>(0.5, 0.5);
    let r = vec2<f32>(c * p.x - s * p.y + 0.5, s * p.x + c * p.y + 0.5);
    return r * sp.xy + (vec2<f32>(1.0, 1.0) - sp.xy) * 0.5;
}

// Clean-room HDR headroom constants and finite NaN/Inf/negative sanitization (`UNVERIFIED` host parity).
const SKINNED_BASEPASS_HDR_CAP: f32 = 4.0;
const SKINNED_HDR_CEILING: f32 = 16.0;

fn sanitize_nonneg_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, c.r, (c.r >= 0.0) && (c.r <= 1e30));
    let g = select(0.0, c.g, (c.g >= 0.0) && (c.g <= 1e30));
    let b = select(0.0, c.b, (c.b >= 0.0) && (c.b <= 1e30));
    return vec3<f32>(r, g, b);
}

fn clamp_hdr_rgb(c: vec3<f32>, ceiling: f32) -> vec3<f32> {
    let clean = sanitize_nonneg_rgb(c);
    let peak = max(clean.r, max(clean.g, clean.b));
    if (peak > ceiling) {
        return clean * (ceiling / peak);
    }
    return clean;
}

// Exact BL2 HeightFogComponent (disjoint horizontal slabs, sharp ceiling at Height,
// ExtinctionDistance forcing T = 0.0, and 1/ln(2) inscattering) + ExponentialHeightFogComponent
// (`raw_ue3_units` `density * 0.001`, `height_falloff * 0.001`, `exp2`) + directional sun
// inscattering phase matching `crate::render::shaders::HEIGHT_FOG_SHADER` (`basepass_fog_sky_spec.md` §4.1-4.2).
const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;

fn safe_fog_normalize3(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    let ok = len > 1e-6 && len <= 3.0e38;
    return select(fallback, v / max(len, 1e-6), ok);
}

fn sanitize_fog_hdr_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, min(c.r, SKINNED_HDR_CEILING), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, SKINNED_HDR_CEILING), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, SKINNED_HDR_CEILING), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
}

// Clean-room directional sun inscattering phase matching `render/shaders.rs::apply_fog_sun_inscatter`:
// blends warm sunlit horizon haze in the sunward hemisphere when `length(sun_info.xyz) > 0.001`
// and `sun_info.w > 0.0`, and stays an exact zero-op when disabled (`UNVERIFIED` live).
fn apply_fog_sun_inscatter(
    inscatter: vec3<f32>,
    t_total: f32,
    view_dir: vec3<f32>,
    sun_info: vec4<f32>,
) -> vec3<f32> {
    let base_insc = sanitize_fog_hdr_rgb(inscatter);
    let sun_strength_raw = sun_info.w;
    let sun_len = length(sun_info.xyz);
    if (!(sun_strength_raw > 0.0 && sun_strength_raw <= 3.0e38)
        || !(sun_len > 0.001 && sun_len <= 3.0e38))
    {
        return base_insc;
    }
    let sun_dir = sun_info.xyz / max(sun_len, 1e-6);
    let unit_view = safe_fog_normalize3(view_dir, vec3<f32>(1.0, 0.0, 0.0));
    let cos_theta = clamp(dot(unit_view, sun_dir), -1.0, 1.0);
    let fwd = max(cos_theta, 0.0);
    if (fwd <= 1e-6) {
        return base_insc;
    }
    // Exact fwd^2.5 and fwd^10.0 without pow() (zero pow-zero hazard, matches render/shaders.rs).
    let fwd2 = fwd * fwd;
    let broad = fwd2 * sqrt(fwd);
    let fwd4 = fwd2 * fwd2;
    let tight = fwd4 * fwd4 * fwd2;
    let phase = clamp(broad * 0.65 + tight * 0.85, 0.0, 1.5);
    let horizon_bias = 0.55 + 0.45 * (1.0 - clamp(abs(unit_view.z), 0.0, 1.0));
    let fog_opacity = clamp(1.0 - clamp(t_total, 0.0, 1.0), 0.0, 1.0);
    let strength = clamp(sun_strength_raw, 0.0, 2.0);
    let base_luma = dot(base_insc, vec3<f32>(0.2126, 0.7152, 0.0722));
    let warm_tint = vec3<f32>(1.18, 0.96, 0.72);
    let scatter_amp = max(base_luma, fog_opacity * 0.12) * strength * phase * horizon_bias;
    return sanitize_fog_hdr_rgb(base_insc + warm_tint * scatter_amp);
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
    let x_safe = select(x, 1.0, abs(x) < 1e-4);
    let i_line = select((1.0 - exp(-x_safe)) / x_safe, 1.0, abs(x) < 1e-4);
    let tau = d_eff * d_cam * i_line;
    return max(clamp(exp(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
}

struct CombinedFog {
    transmittance: f32,
    inscatter: vec3<f32>,
};

fn eval_combined_height_fog(eye_z: f32, frag_z: f32, dist: f32, ray_dir: vec3<f32>) -> CombinedFog {
    if (globals.fog2_extra.w > 0.5) {
        return CombinedFog(1.0, vec3<f32>(0.0));
    }
    let fog_start = globals.sun_dir.w;
    let fog_end = globals.sun.w;
    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let fog_height = globals.sky_lower.w;
    let fog_density = globals.params.y;
    let fog_falloff = globals.params.z;
    let fog_inscatter = globals.params.w;
    let fog_is_slab = globals.fog_flags.x > 0.5;
    let fog_extinction = globals.fog_color.w;
    let sun_info = vec4<f32>(globals.sun_dir.xyz, fog_inscatter);

    let fog2_max = clamp(globals.fog2_color_max.w, 0.0, 1.0);
    let fog2_active = fog2_max > 0.0 && globals.fog2_params.y > 0.0;
    if (fog_max <= 0.0 && !fog2_active) {
        return CombinedFog(1.0, vec3<f32>(0.0));
    }

    let dz = frag_z - eye_z;
    if (fog_density <= 0.0 && !fog2_active) {
        if (fog_end <= fog_start || dist <= fog_start) {
            return CombinedFog(1.0, vec3<f32>(0.0));
        }
        let f = clamp((dist - fog_start) / (fog_end - fog_start), 0.0, 1.0) * fog_max;
        if (f <= 1e-5) {
            return CombinedFog(1.0, vec3<f32>(0.0));
        }
        let lin_insc = apply_fog_sun_inscatter(globals.fog_color.rgb * f, 1.0 - f, ray_dir, sun_info);
        return CombinedFog(1.0 - f, lin_insc);
    }

    let fog2_is_slab = fog2_active && globals.fog2_extra.x > 0.5;
    if (fog_is_slab && fog2_is_slab) {
        // Exact BL2 disjoint horizontal slabs: top = [H_low, H_high], bottom = [-262144, H_low].
        let swap_order = globals.fog2_params.z > fog_height;
        let h_top = select(fog_height, globals.fog2_params.z, swap_order);
        let h_bot = select(globals.fog2_params.z, fog_height, swap_order);
        let top_start = select(fog_start, globals.fog2_params.x, swap_order);
        let top_dens  = select(fog_density, globals.fog2_params.y, swap_order);
        let top_ext   = select(fog_extinction, globals.fog2_extra.y, swap_order);
        let top_col   = select(globals.fog_color.rgb, globals.fog2_color_max.rgb, swap_order);
        let bot_start = select(globals.fog2_params.x, fog_start, swap_order);
        let bot_dens  = select(globals.fog2_params.y, fog_density, swap_order);
        let bot_ext   = select(globals.fog2_extra.y, fog_extinction, swap_order);
        let bot_col   = select(globals.fog2_color_max.rgb, globals.fog_color.rgb, swap_order);

        let t_top = eval_classic_slab_transmittance(eye_z, dz, dist, h_bot, h_top, top_start, top_dens, top_ext);
        let t_bot = eval_classic_slab_transmittance(eye_z, dz, dist, SLAB_BOTTOM_Z, h_bot, bot_start, bot_dens, bot_ext);
        let t_total = t_top * t_bot;
        var insc = vec3<f32>(0.0);
        if (eye_z >= h_bot) {
            insc = INV_LN2 * ((1.0 - t_top) * top_col + t_top * (1.0 - t_bot) * bot_col);
        } else {
            insc = INV_LN2 * ((1.0 - t_bot) * bot_col + t_bot * (1.0 - t_top) * top_col);
        }
        let out_insc = apply_fog_sun_inscatter(insc, t_total, ray_dir, sun_info);
        return CombinedFog(t_total, out_insc);
    }

    let raw_ue3_exp = globals.fog_parity_extra.x > 0.5;
    var t_total = 1.0;
    var inscatter = vec3<f32>(0.0);
    if (fog_max > 0.0 && fog_density > 0.0) {
        if (fog_is_slab) {
            let t0 = eval_classic_slab_transmittance(
                eye_z, dz, dist, SLAB_BOTTOM_Z, fog_height, fog_start, fog_density, fog_extinction,
            );
            t_total = t0;
            inscatter = INV_LN2 * (1.0 - t0) * globals.fog_color.rgb;
        } else {
            let t0 = eval_exp_fog_transmittance(
                eye_z, dz, dist, fog_start, fog_density, fog_height, fog_falloff, fog_max, raw_ue3_exp,
            );
            t_total = t0;
            inscatter = (1.0 - t0) * globals.fog_color.rgb;
        }
    }
    if (fog2_active) {
        var t1 = 1.0;
        var insc1 = vec3<f32>(0.0);
        if (fog2_is_slab) {
            t1 = eval_classic_slab_transmittance(
                eye_z,
                dz,
                dist,
                SLAB_BOTTOM_Z,
                globals.fog2_params.z,
                globals.fog2_params.x,
                globals.fog2_params.y,
                globals.fog2_extra.y,
            );
            insc1 = INV_LN2 * (1.0 - t1) * globals.fog2_color_max.rgb;
        } else {
            t1 = eval_exp_fog_transmittance(
                eye_z,
                dz,
                dist,
                globals.fog2_params.x,
                globals.fog2_params.y,
                globals.fog2_params.z,
                globals.fog2_params.w,
                fog2_max,
                raw_ue3_exp,
            );
            insc1 = (1.0 - t1) * globals.fog2_color_max.rgb;
        }
        inscatter = inscatter + t_total * insc1;
        t_total = t_total * t1;
    }
    let out_insc = apply_fog_sun_inscatter(inscatter, t_total, ray_dir, sun_info);
    return CombinedFog(t_total, out_insc);
}

// 3x3 PCF directional sun shadow map lookup matching `crate::render::sample_directional_shadow`
// so world loot containers and pickups receive real-time shadows under arches/cliffs (UNVERIFIED).
fn sample_directional_shadow(world_pos: vec3<f32>, geom_n: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    if (globals.shadow_params.w < 0.5 || globals.shadow_params.x <= 0.0) {
        return 1.0;
    }
    let n_dot_l = clamp(dot(geom_n, sun_dir), 0.0, 1.0);
    let normal_offset = geom_n * (3.5 + 9.0 * (1.0 - n_dot_l));
    let sc = globals.shadow_view_proj * vec4<f32>(world_pos + normal_offset, 1.0);
    let uv = vec2<f32>(sc.x * 0.5 + 0.5, 0.5 - sc.y * 0.5);
    if (uv.x <= 0.002 || uv.x >= 0.998 || uv.y <= 0.002 || uv.y >= 0.998 || sc.z <= 0.0005 || sc.z >= 0.9995) {
        return 1.0;
    }
    let depth_bias = globals.shadow_params.y * (1.0 + 2.0 * (1.0 - n_dot_l));
    let cmp_z = clamp(sc.z - depth_bias, 0.0, 1.0);
    let texel = globals.shadow_params.z;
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

// Deterministic 3D lattice hash -> [0, 1) for procedural elemental death dissolve (UNVERIFIED host shader curve).
fn dissolve_hash3(p: vec3<f32>) -> f32 {
    let q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    let d = dot(q, q.yxz + vec3<f32>(33.33));
    return fract((q.x + q.y) * q.z + d);
}

// Smooth trilinear 3D value noise in [0, 1] for organic death-dissolve cracks (UNVERIFIED host shader curve).
fn dissolve_noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let n000 = dissolve_hash3(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = dissolve_hash3(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = dissolve_hash3(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = dissolve_hash3(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = dissolve_hash3(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = dissolve_hash3(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = dissolve_hash3(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = dissolve_hash3(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);
    let nxy0 = mix(nx00, nx10, u.y);
    let nxy1 = mix(nx01, nx11, u.y);
    return mix(nxy0, nxy1, u.z);
}

// Two-octave 3D+UV procedural dissolve field in [0, 1] (UNVERIFIED host shader curve).
fn eval_dissolve_noise(world_pos: vec3<f32>, uv: vec2<f32>) -> f32 {
    let p0 = world_pos * 0.08 + vec3<f32>(uv * 3.5, 0.0);
    let n0 = dissolve_noise3(p0);
    let n1 = dissolve_noise3(p0 * 2.15 + vec3<f32>(17.3, 9.1, 4.7));
    return clamp(n0 * 0.68 + n1 * 0.32, 0.0, 1.0);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Sample every texture and screen-space derivative in uniform control flow before branching or discarding.
    let diff_sample = textureSample(diffuse_tex, mat_sampler, in.uv);
    let norm_sample = textureSample(normal_tex, mat_sampler, in.uv).xyz;
    let emis_sample = textureSample(emissive_tex, mat_sampler, in.uv).rgb;
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    let raw_n_len = max(length(in.normal), 1e-6);
    let raw_n_u = in.normal / raw_n_len;
    let dn_x = dpdx(raw_n_u);
    let dn_y = dpdy(raw_n_u);
    let norm_bevel_grad = length(dn_x) + length(dn_y);
    let masks_horiz = material.mg_mid_a.w > 0.5;
    let mask_u = fract(in.uv.x);
    let mask_v = fract(in.uv.y);
    let mask_dim = max(vec2<f32>(textureDimensions(masks_tex)), vec2<f32>(2.0, 2.0));
    let mask_pad_u = min(0.5 / mask_dim.x, 0.24);
    let mask_pad_v = min(0.5 / mask_dim.y, 0.24);
    let light_uv_v = vec2<f32>(in.uv.x, clamp(mask_v * 0.5, mask_pad_v, 0.5 - mask_pad_v));
    let zone_uv_v = vec2<f32>(in.uv.x, clamp(mask_v * 0.5 + 0.5, 0.5 + mask_pad_v, 1.0 - mask_pad_v));
    let light_uv_h = vec2<f32>(clamp(mask_u * 0.5, mask_pad_u, 0.5 - mask_pad_u), in.uv.y);
    let zone_uv_h = vec2<f32>(clamp(mask_u * 0.5 + 0.5, 0.5 + mask_pad_u, 1.0 - mask_pad_u), in.uv.y);
    let mask_scale = select(vec2<f32>(1.0, 0.5), vec2<f32>(0.5, 1.0), masks_horiz);
    let mask_duv1 = duv1 * mask_scale;
    let mask_duv2 = duv2 * mask_scale;
    let light_mask = textureSampleGrad(
        masks_tex,
        mat_sampler,
        select(light_uv_v, light_uv_h, masks_horiz),
        mask_duv1,
        mask_duv2,
    ).rgb;
    let zone_mask = textureSampleGrad(
        masks_tex,
        mat_sampler,
        select(zone_uv_v, zone_uv_h, masks_horiz),
        mask_duv1,
        mask_duv2,
    ).rgb;
    let pat_uv = in.uv1 * material.mg_pattern_uv.xy + material.mg_pattern_uv.zw;
    let pat_sample = textureSample(pattern_tex, pattern_sampler, pat_uv).rgb;
    let dec_uv = compute_decal_uv(in.uv1, material.mg_decal_uv, material.mg_decal_color.w);
    let dec_sample = textureSample(decal_tex, decal_sampler, dec_uv);

    // Compute geometric normal, tangent frame, perturbed normal, and view-space reflection UV in uniform flow
    // so P_SimpleReflect sampling is always in uniform control flow (`docs/verification/WEAPON_VISUALS.md`).
    var n = in.normal;
    if (!front) {
        n = -n;
    }
    let len = length(n);
    var unit = vec3<f32>(0.0, 0.0, 1.0);
    if (len > 1e-6) {
        unit = n / len;
    }
    let frame = build_tangent_frame(unit, in.tangent, front, dp1, dp2, duv1, duv2);
    var shaded_n = unit;
    if (material.flags.y > 0.5 && len > 1e-6) {
        let z_scale = select(0.85, 0.72, material.mg_flags.x > 0.5);
        shaded_n = perturb_with_frame(unit, frame, norm_sample, z_scale);
    }
    var has_eye = false;
    var eye_dist = 0.0;
    var v_dir = unit;
    if (globals.camera_pos.w > 0.5 && len > 1e-6) {
        let to_eye = globals.camera_pos.xyz - in.world_pos;
        eye_dist = length(to_eye);
        if (eye_dist > 1e-4) {
            v_dir = to_eye / eye_dist;
            has_eye = true;
        }
    }
    let r_world = reflect(-v_dir, shaded_n);
    let cam_right_raw = vec3<f32>(globals.view_proj[0].x, globals.view_proj[1].x, globals.view_proj[2].x);
    let cam_up_raw = vec3<f32>(globals.view_proj[0].y, globals.view_proj[1].y, globals.view_proj[2].y);
    let cam_right_len = length(cam_right_raw);
    let cam_up_len = length(cam_up_raw);
    var r_vx = r_world.x;
    var r_vy = r_world.y;
    if (cam_right_len > 1e-6 && cam_up_len > 1e-6) {
        let cam_right = cam_right_raw / cam_right_len;
        let cam_up = cam_up_raw / cam_up_len;
        r_vx = dot(r_world, cam_right);
        r_vy = -dot(r_world, cam_up);
    }
    let refl_uv = vec2<f32>(r_vx, r_vy) * 0.5 + vec2<f32>(0.5, 0.5);
    let refl_sample = textureSample(reflect_tex, mat_sampler, refl_uv).rgb;

    var base_rgb = material.diffuse_color.rgb;
    var base_a = 1.0;

    if (material.flags.w > 0.5) {
        base_rgb = globals.color.rgb;
    } else if (material.mg_flags.x > 0.5) {
        // Clean-room live GPU Master_Gun paint model (`tools/weapon_paint_model.py`, UNVERIFIED).
        let use_masks = material.mg_flags.y > 0.5;
        let use_pattern = material.mg_flags.z > 0.5;
        let use_decal = material.mg_flags2.x > 0.5;
        let use_reflect = material.mg_flags2.y > 0.5;

        let high = clamp(light_mask.r * material.mg_dcolor_hi.w, 0.0, 1.0);
        let low = clamp(light_mask.g * material.mg_sh_a.w, 0.0, 1.0);

        var paint = material.mg_mid_a.rgb;
        if (use_masks) {
            let za = mix(mix(material.mg_mid_a.rgb, material.mg_hi_a.rgb, high), material.mg_sh_a.rgb, low);
            let zb = mix(mix(material.mg_mid_b.rgb, material.mg_hi_b.rgb, high), material.mg_sh_b.rgb, low);
            let zc = mix(mix(material.mg_mid_c.rgb, material.mg_hi_c.rgb, high), material.mg_sh_c.rgb, low);
            paint = mix(material.mg_dcolor_hi.rgb, za, zone_mask.r);
            paint = mix(paint, zb, zone_mask.g);
            paint = mix(paint, zc, zone_mask.b);
        }

        if (use_pattern) {
            let pat_sel = select_channels(pat_sample, material.mg_pattern_mask.rgb);
            let pat_tint = pat_sel * material.mg_pattern_color.rgb;
            let pat_w = select(
                squared_weight(vec3<f32>(0.57735), material.mg_pattern_ch_scale.rgb),
                squared_weight(zone_mask, material.mg_pattern_ch_scale.rgb),
                use_masks,
            );
            paint = layer_blend(paint, pat_tint, vec3<f32>(pat_w), material.mg_pattern_color.w);
        }

        if (use_decal) {
            let dec_rgb = select_channels(dec_sample.rgb, material.mg_decal_mask.rgb);
            let full_col = clamp(material.mg_decal_mask.w, 0.0, 1.0);
            let dec_tint = mix(material.mg_decal_color.rgb, material.mg_decal_color.rgb * dec_rgb, full_col);
            let dec_w = select(
                squared_weight(vec3<f32>(0.57735), material.mg_decal_ch_scale.rgb),
                squared_weight(zone_mask, material.mg_decal_ch_scale.rgb),
                use_masks,
            );
            let dec_amt = mix(dec_rgb * dec_w, vec3<f32>(dec_w * dec_sample.a), full_col);
            paint = layer_blend(paint, dec_tint, dec_amt, material.mg_decal_ch_scale.w);
        }

        if (material.flags.x > 0.5) {
            if (masks_horiz) {
                // Master_Creature multiplies the 3-zone paint directly by RGB p_Diffuse
                // (`docs/verification/PHASELOCK_STOCK_DATA.md`, "Why the skin reads yellow").
                paint = paint * diff_sample.rgb;
            } else {
                let ch = material.diffuse_color.w;
                var detail = dot(diff_sample.rgb, vec3<f32>(0.299, 0.587, 0.114));
                if (ch < 0.5) {
                    detail = diff_sample.r;
                } else if (ch < 1.5) {
                    detail = diff_sample.g;
                } else if (ch < 2.5) {
                    detail = diff_sample.b;
                }
                paint = paint * detail;
            }
            base_a = diff_sample.a;
        }

        if (use_reflect) {
            let refl_w = select(
                squared_weight(vec3<f32>(0.57735), material.mg_reflect_ch_scale.rgb),
                squared_weight(zone_mask, material.mg_reflect_ch_scale.rgb),
                use_masks,
            );
            let refl = refl_sample * material.mg_reflect_color.rgb * refl_w;
            let rcs = clamp(material.mg_pattern_ch_scale.w, 0.0, 1.0);
            paint = paint + refl + (refl * paint - refl) * rcs;
        }

        paint = paint * material.mg_flags.w;
        // Gentle hue-preserving highlight shoulder above 1.0 so HDR metallic/decal highlights retain tint without clipping.
        let peak = max(paint.r, max(paint.g, paint.b));
        if (peak > 1.0) {
            paint = paint * (1.0 / (1.0 + (peak - 1.0) * 0.55));
        }
        base_rgb = paint * material.diffuse_color.rgb;
    } else if (material.flags.x > 0.5) {
        base_rgb = diff_sample.rgb * material.diffuse_color.rgb;
        base_a = diff_sample.a;
    }

    if (material.emissive_and_clip.w >= 0.0 && base_a < material.emissive_and_clip.w) {
        discard;
    }

    // Per-instance procedural elemental death dissolve (UNVERIFIED host shader curve & 0.11 edge band).
    // Strictly skipped when dissolve_progress <= 0.001 so live/neutral actors are 100% bit-identical.
    let dissolve_progress = clamp(globals.actor_death_dissolve.w, 0.0, 1.0);
    var dissolve_edge_glow = 0.0;
    if (dissolve_progress > 0.001) {
        if (dissolve_progress >= 0.999) {
            discard;
        }
        let dissolve_n = eval_dissolve_noise(in.world_pos, in.uv);
        if (dissolve_n < dissolve_progress) {
            discard;
        }
        let dist_to_edge = dissolve_n - dissolve_progress;
        let dissolve_edge_width = 0.11;
        let rim_t = 1.0 - smoothstep(0.0, dissolve_edge_width, dist_to_edge);
        dissolve_edge_glow = rim_t * rim_t;
    }

    let is_story_actor_lit = globals.fog2_extra.z > 0.5;
    let twilight = globals.fog_flags.w;
    var sun_rgb = globals.sun.rgb;
    if (twilight > 0.0) {
        // Gentle warm-preserving balance on heavily blue twilight direct sunlight for world story
        // actors so yellow/amber albedos (Claptrap paint, Knuckle Dragger Zone B) receive balanced
        // R/G direct light and speculars while preserving total sun luminance (UNVERIFIED).
        let sun_b = max(sun_rgb.b, 1e-4);
        let sun_bal = vec3<f32>(max(sun_rgb.r, 0.80 * sun_b), max(sun_rgb.g, 0.85 * sun_b), sun_rgb.b);
        let sun_e0 = dot(sun_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let sun_e1 = max(dot(sun_bal, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-5);
        sun_rgb = mix(sun_rgb, sun_bal * (sun_e0 / sun_e1), twilight);
    }
    var sun_u = vec3<f32>(0.0, 0.0, 1.0);
    var has_sun = false;
    var sun = vec3<f32>(0.0, 0.0, 0.0);
    var sun_shadow_vis = 1.0;
    let sun_len = length(globals.sun_dir.xyz);
    if (len > 1e-6 && sun_len > 1e-6) {
        sun_u = globals.sun_dir.xyz / sun_len;
        has_sun = true;
        let shadow_strength = clamp(globals.shadow_params.x, 0.0, 1.0);
        if (shadow_strength > 0.0 && globals.shadow_params.w > 0.5) {
            let rt_shadow = sample_directional_shadow(in.world_pos, unit, sun_u);
            // Linear shadow penumbra matching UE3 `LightAttenuationTexture` & Wave 8B terrain/CSM fix (UNVERIFIED).
            sun_shadow_vis = mix(1.0, rt_shadow, shadow_strength);
        }
        sun = sun_rgb * (max(dot(shaded_n, sun_u), 0.0) * sun_shadow_vis);
    }
    // Exact compiled BL2 `FGPUSkinVertexFactory` quadratic SkyLight hemisphere (`RE-Shader-1`):
    // horizon normals (N.z = 0) receive 0.25 * sky_upper + 0.25 * sky_lower instead of 0.50 linear mix,
    // naturally halving twilight blue sky wash on upright characters.
    let sky_up_t = 0.5 * shaded_n.z + 0.5;
    let sky_down_t = 0.5 - 0.5 * shaded_n.z;
    let w_up = sky_up_t * sky_up_t;
    let w_down = sky_down_t * sky_down_t;
    let sky = w_up * globals.sky_upper.rgb + w_down * globals.sky_lower.rgb;
    // Floor red/green relative to blue on heavily saturated twilight sky lights ONLY for story
    // actors (`is_story_actor_lit`) so Claptrap/creatures keep natural colour balance without
    // turning world loot containers/pickups pale lavender-grey under deep arctic skies (UNVERIFIED).
    let sky_b = max(sky.b, 1e-4);
    let sky_bal_story = vec3<f32>(max(sky.r, 0.42 * sky_b), max(sky.g, 0.62 * sky_b), sky.b);
    let sky_bal = select(sky, sky_bal_story, is_story_actor_lit);
    let light = (sky_bal + sun) * globals.params.x;
    // Under strongly blue twilight (`twilight > 0`), lift twilight ambient fill for world story
    // actors after quadratic SkyLight weighting so dark fur and faces read crisply while keeping
    // neutral daylight and shared viewmodels (`twilight == 0`) 100% invariant (UNVERIFIED).
    let eff_light_raw = mix(
        light,
        (sky_bal * vec3<f32>(0.92, 0.98, 1.12) + sun) * globals.params.x,
        twilight,
    );
    // Preserve deep hide creases on 3-zone Master_Creature meshes (`masks_horiz`) by tempering
    // ambient sky fill in dark mask recesses without dimming direct sunlight (`UNVERIFIED`).
    let creature_low_mask = clamp(light_mask.g * material.mg_sh_a.w, 0.0, 1.0);
    let is_creature_masks = material.mg_flags.x > 0.5 && material.mg_flags.y > 0.5 && masks_horiz;
    let crevice_ambient = select(1.0, mix(1.0, 0.78, creature_low_mask), is_creature_masks);
    let sun_exposed = sun * globals.params.x;
    let ambient_base = clamp_hdr_rgb(
        max(eff_light_raw - sun_exposed, vec3<f32>(0.0)) * crevice_ambient,
        SKINNED_BASEPASS_HDR_CAP,
    );
    let eff_light = ambient_base + clamp_hdr_rgb(sun_exposed, SKINNED_HDR_CEILING);

    // Compiled BL2 `FGPUSkinVertexFactory` Phong specular (`R.L`) + bevel/silhouette ink contours (UNVERIFIED).
    // `RimShader_Color` Fresnel rim lighting is removed on skinned actors (zero compiled BL2 shaders bind it).
    var spec_rgb = vec3<f32>(0.0, 0.0, 0.0);
    var rim_rgb = vec3<f32>(0.0, 0.0, 0.0);
    var ink_alpha = 0.0;
    var dyn_spec_pow = 18.0;
    var dyn_spec_scale = 0.0;
    var dyn_spec_tint = vec3<f32>(1.0, 1.0, 1.0);
    if (has_eye) {
        let is_mg = material.mg_flags.x > 0.5;
        let use_masks = is_mg && (material.mg_flags.y > 0.5);
        let use_reflect = is_mg && (material.mg_flags2.y > 0.5);
        let ndotv_shaded = clamp(dot(shaded_n, v_dir), 0.0, 1.0);
        let ndotv_geom = clamp(dot(unit, v_dir), 0.0, 1.0);
        let spec_intensity = clamp(material.mg_flags2.z, 0.0, 2.0);
        let rim_strength = clamp(material.mg_reflect_ch_scale.w, 0.0, 1.0);
        let low_mask = clamp(light_mask.g * material.mg_sh_a.w, 0.0, 1.0);
        let ao_spec = select(1.0, clamp(1.0 - low_mask * 0.65, 0.25, 1.0), use_masks);

        var sun_vis = 0.0;
        var rdotl = 0.0;
        if (has_sun && material.flags.w <= 0.5) {
            let sun_ndotl = max(dot(shaded_n, sun_u), 0.0);
            sun_vis = smoothstep(0.0, 0.12, sun_ndotl) * sun_shadow_vis;
            let r_spec = reflect(-v_dir, shaded_n);
            rdotl = max(dot(r_spec, sun_u), 0.0);
        }

        if (material.flags.w <= 0.5) {
            if (is_mg) {
                let refl_w = select(
                    0.55,
                    squared_weight(zone_mask, material.mg_reflect_ch_scale.rgb),
                    use_masks,
                );
                let metal_param = clamp(material.mg_pattern_mask.w, 0.0, 1.0);
                let metal_w = select(
                    clamp(metal_param, 0.25, 1.0),
                    clamp(refl_w * 0.68 + light_mask.r * 0.34, 0.18, 1.0),
                    use_masks,
                );
                let rcs_m = clamp(material.mg_pattern_ch_scale.w, 0.0, 1.0);
                let f0 = mix(0.04, 0.68, metal_w * mix(0.45, 1.0, rcs_m));
                let omv = max(1.0 - ndotv_shaded, 0.0);
                let omv2 = omv * omv;
                let fresnel = f0 + (1.0 - f0) * (omv2 * omv2);
                let refl_tint = clamp(material.mg_reflect_color.rgb, vec3<f32>(0.35), vec3<f32>(1.5));
                let metal_tint = clamp(base_rgb * 1.25 + vec3<f32>(0.16), vec3<f32>(0.25), vec3<f32>(1.6)) * refl_tint;
                let spec_tint = mix(vec3<f32>(1.0), metal_tint, metal_w * rcs_m * 0.65);

                let base_pow = clamp(material.mg_sh_c.w, 4.0, 96.0);
                let spec_pow = select(base_pow, clamp(base_pow * (0.85 + 0.85 * light_mask.r), 6.0, 112.0), use_masks);
                let refl_balance = select(0.90, 0.55, use_reflect);
                let highlight_pop = select(1.0, mix(0.82, 1.25, light_mask.r), use_masks && masks_horiz);
                let mg_spec_factor = spec_intensity * refl_balance * mix(0.65, 1.20, fresnel) * ao_spec * highlight_pop;
                var sun_spec = 0.0;
                if (rdotl > 1e-6 && sun_vis > 0.0) {
                    sun_spec = pow(max(rdotl, 1e-6), spec_pow) * sun_vis * mg_spec_factor;
                }
                let sky_refl_up = smoothstep(-0.05, 0.85, r_world.z);
                let sky_sheen_scale = select(0.16, 0.09, use_reflect) * sky_refl_up * fresnel * metal_w * ao_spec;
                let raw_mg_spec = max(
                    (sun_rgb * sun_spec + globals.sky_upper.rgb * sky_sheen_scale)
                        * globals.params.x
                        * spec_tint,
                    vec3<f32>(0.0),
                );
                // Hue-preserving linear HDR specular headroom up to `SKINNED_HDR_CEILING` (16.0; `UNVERIFIED`).
                spec_rgb = clamp_hdr_rgb(raw_mg_spec, SKINNED_HDR_CEILING);
                dyn_spec_pow = spec_pow;
                dyn_spec_scale = mg_spec_factor;
                dyn_spec_tint = spec_tint;
            } else if (material.flags.x > 0.5 || material.flags.y > 0.5) {
                // Calibrated satin dielectric for Maya's arms/gloves & NPCs, or metallic steel for scopes/optics.
                let metallic = clamp(material.mg_pattern_mask.w, 0.0, 1.0);
                let f0 = mix(0.04, 0.60, metallic);
                let omv = max(1.0 - ndotv_shaded, 0.0);
                let omv2 = omv * omv;
                let fresnel = f0 + (1.0 - f0) * (omv2 * omv2);
                let spec_pow = clamp(material.mg_flags2.w, 4.0, 96.0);
                let spec_tint = mix(vec3<f32>(1.0), clamp(base_rgb * 1.15 + vec3<f32>(0.12), vec3<f32>(0.2), vec3<f32>(1.5)), metallic * 0.75);
                let std_spec_factor = spec_intensity * mix(0.55, 1.25, fresnel);
                var sun_spec = 0.0;
                if (rdotl > 1e-6 && sun_vis > 0.0) {
                    sun_spec = pow(max(rdotl, 1e-6), spec_pow) * sun_vis * std_spec_factor;
                }
                let sky_refl_up = smoothstep(0.0, 0.90, r_world.z);
                let sky_sheen = sky_refl_up * fresnel * metallic * 0.14;
                let raw_std_spec = max(
                    (sun_rgb * sun_spec + globals.sky_upper.rgb * sky_sheen)
                        * globals.params.x
                        * spec_tint,
                    vec3<f32>(0.0),
                );
                spec_rgb = clamp_hdr_rgb(raw_std_spec, SKINNED_HDR_CEILING);
                dyn_spec_pow = spec_pow;
                dyn_spec_scale = std_spec_factor;
                dyn_spec_tint = spec_tint;
            }

            // No `RimShader_Color` Fresnel rim on normal skinned actors, story actors, or weapons (`RE-Shader-1`).
            // Explicit non-actor hologram materials (e.g. New-U Re-Rez hologram, `rim_strength > 0.80`) still
            // receive sky/sun Fresnel without binding `RimShader_Color` (`UNVERIFIED`).
            if (globals.fog2_extra.z <= 0.5 && rim_strength > 0.80) {
                let rim_omv = max(1.0 - ndotv_shaded, 0.0);
                let rim_fresnel = rim_omv * rim_omv * rim_omv;
                let up_bias = clamp(shaded_n.z * 0.45 + 0.65, 0.25, 1.0);
                let sun_bias = select(0.65, 0.55 + 0.45 * max(dot(shaded_n, sun_u), 0.0), has_sun);
                let rim_base = globals.sky_upper.rgb * 0.85 + globals.sun.rgb * 0.30;
                rim_rgb = rim_base * globals.params.x * (rim_fresnel * up_bias * sun_bias * rim_strength * ao_spec);
            }
        }

        // Clean viewmodel & NPC comic ink contours: viewmodels keep grazing + bevel ink, while
        // world story actors (`is_story_actor`) yield outer silhouettes to the single screen-space
        // `compute_bl2_ink_alpha` pass and keep only subtle interior `bevel_ink` creases (`UNVERIFIED`).
        let ink_strength = clamp(material.mg_reflect_color.w, 0.0, 1.0);
        if (ink_strength > 0.0) {
            let is_story_actor = globals.fog2_extra.z > 0.5;
            let contour_n = mix(ndotv_geom, ndotv_shaded, 0.30);
            let edge_lo = select(0.05, 0.03, is_mg);
            let edge_hi = select(0.24, 0.17, is_mg);
            let grazing = 1.0 - smoothstep(edge_lo, edge_hi, contour_n);
            let bevel_fade = 1.0 - smoothstep(180.0, 1200.0, eye_dist);
            let bevel_weight = select(0.35, 0.62, is_mg);
            let bevel_ink = smoothstep(0.42, 0.92, norm_bevel_grad) * bevel_weight * bevel_fade;
            let dist_fade = 1.0 - smoothstep(1400.0, 2400.0, eye_dist);
            // Suppress grazing silhouette thickening on story actors while keeping subtle interior
            // `bevel_ink` on mechanical/anatomical creases away from outer silhouette edges.
            let interior_mask = smoothstep(edge_lo, edge_hi, contour_n);
            let story_bevel = bevel_ink * interior_mask * clamp(ink_strength * 3.5, 0.0, 0.22);
            let raw_ink = select(
                max(grazing, bevel_ink) * ink_strength,
                story_bevel,
                is_story_actor,
            );
            ink_alpha = clamp(raw_ink * dist_fade, 0.0, 0.68);
        }
    }

    // Dynamic point and spot lights (muzzle flashes, Phaselock orb, streetlamps, furnaces):
    // exact compiled D3D9 quadratic radial falloff `pow(1 - clamp(d^2 / r^2, 0, 1), falloff)`,
    // squared linear spot cone, diffuse NdotL, and Phong (`R.L`) specular matching `crate::render`
    // (UNVERIFIED live skinned calibration).
    var dyn_light_rgb = vec3<f32>(0.0, 0.0, 0.0);
    var dyn_spec_rgb = vec3<f32>(0.0, 0.0, 0.0);
    let light_count = min(dynamic_lights.count.x, 128u);
    if (light_count > 0u && len > 1e-6) {
        var dynamic_sum = vec3<f32>(0.0, 0.0, 0.0);
        var dynamic_spec_sum = vec3<f32>(0.0, 0.0, 0.0);
        var static_sum = vec3<f32>(0.0, 0.0, 0.0);
        var static_spec_sum = vec3<f32>(0.0, 0.0, 0.0);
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
                                    let cos_inner = clamp(
                                        max(dl.cone_params.x, cos_outer + 1e-4),
                                        cos_outer + 1e-4,
                                        1.0,
                                    );
                                    let s = clamp(
                                        (cos_theta - cos_outer) / max(cos_inner - cos_outer, 1e-4),
                                        0.0,
                                        1.0,
                                    );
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
                            if (base_atten > 1e-6) {
                                atten = pow(max(base_atten, 1e-6), falloff) * spot_atten;
                            }
                            if (atten > 0.0) {
                                let dl_rgb = max(dl.color_kind.rgb, vec3<f32>(0.0));
                                let contrib = dl_rgb * (ndotl * atten);
                                if (is_static_baked) {
                                    static_sum = static_sum + contrib;
                                } else {
                                    dynamic_sum = dynamic_sum + contrib;
                                }
                                if (has_eye && dyn_spec_scale > 0.0 && atten > 0.02) {
                                    let dl_vis = smoothstep(0.0, 0.12, ndotl);
                                    let dl_rdotl = max(dot(r_world, l_dir), 0.0);
                                    if (dl_rdotl > 1e-6 && dl_vis > 0.0) {
                                        let spec_contrib = dl_rgb * (pow(max(dl_rdotl, 1e-6), dyn_spec_pow) * dl_vis * atten);
                                        if (is_static_baked) {
                                            static_spec_sum = static_spec_sum + spec_contrib;
                                        } else {
                                            dynamic_spec_sum = dynamic_spec_sum + spec_contrib;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let exposure = max(globals.params.x, 0.0);
        // Preserve full linear HDR headroom up to `SKINNED_HDR_CEILING` (16.0) for true dynamic
        // lights (lanterns, muzzle flashes, flames) while keeping baked static fill bounded by
        // `SKINNED_BASEPASS_HDR_CAP` (4.0; `UNVERIFIED`).
        let dyn_exposed = clamp_hdr_rgb(dynamic_sum * exposure, SKINNED_HDR_CEILING);
        let static_exposed = clamp_hdr_rgb(static_sum * (exposure * 0.24), SKINNED_BASEPASS_HDR_CAP);
        dyn_light_rgb = clamp_hdr_rgb(dyn_exposed + static_exposed, SKINNED_HDR_CEILING);
        if (has_eye && dyn_spec_scale > 0.0) {
            let raw_dyn_spec = (dynamic_spec_sum + static_spec_sum * 0.25)
                * (exposure * dyn_spec_scale)
                * dyn_spec_tint;
            dyn_spec_rgb = clamp_hdr_rgb(raw_dyn_spec, SKINNED_HDR_CEILING);
        }
    }

    // Emissive glow: hue-preserving linear HDR headroom up to `SKINNED_HDR_CEILING` (16.0; `UNVERIFIED`).
    // On Master_Gun without a separate emissive texture, p_NormalScopesEmissive.b masks p_EmissiveColor.
    let emis_scale = max(globals.color.w, 0.0);
    var emis_rgb = vec3<f32>(0.0, 0.0, 0.0);
    if (material.flags.w <= 0.5 && emis_scale > 0.0) {
        if (material.mg_flags.x > 0.5 && material.flags.z <= 0.5) {
            if (masks_horiz) {
                // Master_Creature emissive: soften low-res UV/BC1 mask bleed on `light_mask.b` with
                // a wider quadratic soft-knee ramp before multiplying `p_EmissiveColor`, preserving
                // linear HDR headroom up to `SKINNED_HDR_CEILING` (16.0) while suppressing seam bleed
                // (`UNVERIFIED`).
                let mask_b = smoothstep(0.22, 0.72, light_mask.b);
                let emis_w = mask_b * mask_b;
                let emis_diff = select(vec3<f32>(1.0), diff_sample.rgb, material.flags.x > 0.5);
                let raw_mg_emis = max(
                    material.emissive_and_clip.rgb * emis_diff * emis_w * emis_scale,
                    vec3<f32>(0.0),
                );
                emis_rgb = clamp_hdr_rgb(raw_mg_emis, SKINNED_HDR_CEILING);
            } else if (material.flags.y > 0.5) {
                let raw_mg_emis = max(material.emissive_and_clip.rgb * norm_sample.b * emis_scale, vec3<f32>(0.0));
                emis_rgb = clamp_hdr_rgb(raw_mg_emis * 1.25, SKINNED_HDR_CEILING);
            }
        } else {
            let emis_tex = select(vec3<f32>(1.0, 1.0, 1.0), emis_sample, material.flags.z > 0.5);
            let raw_emis = max(emis_tex * material.emissive_and_clip.rgb * emis_scale, vec3<f32>(0.0));
            emis_rgb = clamp_hdr_rgb(raw_emis * 1.15, SKINNED_HDR_CEILING);
        }
    }

    // Subtle grounded ambient-occlusion darkening near feet for world story actors (UNVERIFIED).
    var ground_ao = 1.0;
    if (globals.fog_flags.z > 0.5) {
        let h_above = max(in.world_pos.z - globals.fog_flags.y, 0.0);
        let foot_t = smoothstep(0.0, 28.0, h_above);
        ground_ao = mix(0.80, 1.0, foot_t);
    }

    // UNVERIFIED foreground adaptation for twilight story actors. Preserve actor albedo chroma
    // and full 1.0x luminance without monochrome blue overwrite: only clamp excess blue
    // above `max(r, g) * 1.20` (preventing neon cobalt/violet on cool hides without touching
    // warm yellow/amber channels like Claptrap paint or Knuckle Dragger Zone B).
    var reflected = (base_rgb * eff_light + spec_rgb) * ground_ao + rim_rgb;
    if (twilight > 0.0) {
        var adapted = reflected;
        let rg_max = max(adapted.r, adapted.g);
        let b_excess = max(adapted.b - rg_max * 1.20, 0.0);
        if (b_excess > 0.0) {
            adapted.b = adapted.b - b_excess;
            adapted.g = adapted.g + b_excess * 0.34;
        }
        reflected = mix(reflected, adapted, twilight);
    }
    if (light_count > 0u) {
        reflected = reflected + (base_rgb * dyn_light_rgb + dyn_spec_rgb) * ground_ao;
    }
    var out_rgb = reflected + emis_rgb;

    // Per-actor / per-material elemental status coating (Slag purple, Burn fire, Shock cyan,
    // Corrosive acid-green; UNVERIFIED host-tuned glaze mix & quadratic grazing sheen weights).
    // Strictly skipped when both strengths are 0.0 so neutral actors are bit-identical.
    let mat_status_s = clamp(material.status_tint.w, 0.0, 1.0);
    let inst_status_s = clamp(globals.actor_status_tint.w, 0.0, 1.0);
    let status_strength = max(mat_status_s, inst_status_s);
    if (status_strength > 0.0) {
        let status_rgb = select(
            max(material.status_tint.rgb, vec3<f32>(0.0)),
            max(globals.actor_status_tint.rgb, vec3<f32>(0.0)),
            inst_status_s > 0.0,
        );
        let glaze_mix = clamp(status_strength * 0.55, 0.0, 0.72);
        var status_edge = 0.35;
        if (has_eye) {
            let omv_s = clamp(1.0 - clamp(dot(shaded_n, v_dir), 0.0, 1.0), 0.0, 1.0);
            status_edge = omv_s * omv_s;
        }
        let body_luma = max(dot(out_rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.08);
        let glazed = mix(out_rgb, status_rgb * (body_luma * 1.15 + 0.12), glaze_mix);
        let sheen = status_rgb * (status_strength * (0.28 + 0.65 * status_edge));
        out_rgb = glazed + sheen;
    }

    if (ink_alpha > 0.0) {
        let ink_color = vec3<f32>(0.025, 0.025, 0.032);
        out_rgb = mix(out_rgb, ink_color, ink_alpha);
    }

    // Per-actor / per-material Fresnel shield-hit shell (energy shield flash wrapping character
    // silhouette; UNVERIFIED host-tuned cubic Fresnel shell omv^3 & pulse gain).
    // Strictly skipped when both strengths are 0.0 so neutral actors are bit-identical.
    let mat_fresnel_s = clamp(material.fresnel_rim.w, 0.0, 1.0);
    let inst_fresnel_s = clamp(globals.actor_fresnel_rim.w, 0.0, 1.0);
    let fresnel_strength = max(mat_fresnel_s, inst_fresnel_s);
    if (fresnel_strength > 0.0) {
        let fresnel_rgb = select(
            max(material.fresnel_rim.rgb, vec3<f32>(0.0)),
            max(globals.actor_fresnel_rim.rgb, vec3<f32>(0.0)),
            inst_fresnel_s > 0.0,
        );
        let ndotv_f = select(0.5, clamp(dot(shaded_n, v_dir), 0.0, 1.0), has_eye);
        let omv_f = clamp(1.0 - ndotv_f, 0.0, 1.0);
        let fresnel_shell = omv_f * omv_f * omv_f;
        let shell_energy = (0.14 + 1.35 * fresnel_shell) * fresnel_strength;
        out_rgb = out_rgb + fresnel_rgb * shell_energy;
    }

    // Per-instance transient hit-flash / crit-flash specular-emissive impulse on enemy impacts
    // (UNVERIFIED host-tuned flash blend & grazing boost; strictly skipped at 0.0 for bit-identity).
    let hit_flash_alpha = clamp(globals.actor_hit_flash.w, 0.0, 1.0);
    if (hit_flash_alpha > 0.0) {
        let flash_rgb = max(globals.actor_hit_flash.rgb, vec3<f32>(0.0));
        let ndotv_h = select(0.5, clamp(dot(shaded_n, v_dir), 0.0, 1.0), has_eye);
        let omv_h = clamp(1.0 - ndotv_h, 0.0, 1.0);
        let flash_spec = 0.45 + 0.55 * (omv_h * omv_h);
        let flash_mix = clamp(hit_flash_alpha * 0.55, 0.0, 0.75);
        out_rgb = mix(out_rgb, flash_rgb, flash_mix) + flash_rgb * (hit_flash_alpha * 0.85 * flash_spec);
    }

    // Glowing elemental frontier rim along the active death-dissolve cut edge (orange ash, cyan electric,
    // neon acid green, violet slag; UNVERIFIED host-tuned char & hot-core rim curve).
    // Strictly skipped when dissolve_edge_glow == 0.0 (including all dissolve_progress <= 0.001).
    if (dissolve_edge_glow > 0.0) {
        let edge_rgb = max(globals.actor_death_dissolve.rgb, vec3<f32>(0.0));
        let hot_core = dissolve_edge_glow * dissolve_edge_glow;
        out_rgb = mix(out_rgb, out_rgb * 0.25, dissolve_edge_glow * 0.65);
        out_rgb = out_rgb + edge_rgb * (dissolve_edge_glow * 2.2) + vec3<f32>(0.65) * hot_core;
    }

    // Bottom-to-top New-U `Player_ReRez` digistruct materialization sweep (`14_real_rerez_at_station.png`,
    // `14b_real_rerez_late.png`; strictly skipped when `fog_parity_extra.z <= 0.0` for bit-identity; UNVERIFIED).
    let digi_band = globals.fog_parity_extra.z;
    if (digi_band > 0.0) {
        // Jagged vertical digital materialization edge matching BL2 `14_real_rerez_at_station.png`
        // (solid dark textured character below the build front, crisp electric-blue voxel edge right
        // at the cutoff).
        let col_x = floor((in.world_pos.x + in.world_pos.y) * 0.22);
        let col_jitter = (fract(sin(col_x * 12.9898) * 43758.5453) - 0.5) * digi_band * 0.85;
        let digi_cut_z = globals.fog_parity_extra.y + col_jitter;
        if (in.world_pos.z > digi_cut_z) {
            discard;
        }
        let dist_below = max(digi_cut_z - in.world_pos.z, 0.0);
        let rim_t = 1.0 - smoothstep(0.0, digi_band, dist_below);
        let scan = 0.55 + 0.45 * sin(in.world_pos.z * 2.1);
        let digi_blue = vec3<f32>(0.14, 0.50, 2.55);
        out_rgb = mix(out_rgb, digi_blue * (1.05 + 0.65 * scan), rim_t * 0.78)
            + digi_blue * (rim_t * rim_t * 1.45);
    }

    // World height fog gated on `eye_dist > 140.0` so first-person arms/weapons NEVER fog while
    // world actors and loot containers blend with exact BL2 HeightFog & directional sun scattering
    // matching `render/shaders.rs` (`basepass_fog_sky_spec.md` §4.1-4.2; UNVERIFIED live).
    // Skipped cleanly when `globals.fog2_extra.w > 0.5` (`skip_inline_fog`, active when fullscreen
    // `HeightFog` pass handles world fog) to prevent double-fogging on skinned characters.
    let skip_inline_fog = globals.fog2_extra.w > 0.5;
    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let fog2_max = clamp(globals.fog2_color_max.w, 0.0, 1.0);
    if (!skip_inline_fog && has_eye && (fog_max > 0.0 || fog2_max > 0.0) && eye_dist > 140.0) {
        let fog = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, eye_dist, -v_dir);
        out_rgb = out_rgb * fog.transmittance + fog.inscatter;
    }
    out_rgb = clamp_hdr_rgb(out_rgb, SKINNED_HDR_CEILING);
    return vec4<f32>(out_rgb, 1.0);
}
"#;

/// Result of evaluating BL2 skinned-mesh height fog + directional sun inscattering on CPU
/// (mirrors WGSL `CombinedFog` + `apply_fog_sun_inscatter` in `anim/gpu.rs` and `render/shaders.rs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinnedHeightFogEval {
    /// Combined transmittance `T_total` in `0.0..=1.0` (`1.0` = no fog attenuation).
    pub transmittance: f32,
    /// Linear HDR inscattered fog radiance (sanitized and capped at [`SKINNED_HDR_CEILING`]).
    pub inscatter: [f32; 3],
}

impl SkinnedHeightFogEval {
    /// Identity fog evaluation (no attenuation, zero inscattering).
    pub const IDENTITY: Self = Self {
        transmittance: 1.0,
        inscatter: [0.0; 3],
    };
}

fn sanitize_skinned_fog_hdr_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        if c[0].is_finite() && c[0] >= 0.0 {
            c[0].min(SKINNED_HDR_CEILING)
        } else {
            0.0
        },
        if c[1].is_finite() && c[1] >= 0.0 {
            c[1].min(SKINNED_HDR_CEILING)
        } else {
            0.0
        },
        if c[2].is_finite() && c[2] >= 0.0 {
            c[2].min(SKINNED_HDR_CEILING)
        } else {
            0.0
        },
    ]
}

fn safe_skinned_fog_normalize3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let len_sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let len = ow_core::num::sqrt_f64(len_sq);
    if len.is_finite() && len > 1e-6 && len <= 3.0e38 {
        [(f64::from(v[0]) / len) as f32, (f64::from(v[1]) / len) as f32, (f64::from(v[2]) / len) as f32]
    } else {
        fallback
    }
}

/// Evaluates exact BL2 classic `HeightFogComponent` sharp-ceiling slab transmittance on CPU
/// (`basepass_fog_sky_spec.md` §4.1; mirrors WGSL `eval_classic_slab_transmittance`).
#[allow(clippy::too_many_arguments)]
pub fn eval_skinned_classic_slab_transmittance(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    h_min: f32,
    h_max: f32,
    start_dist: f32,
    density: f32,
    extinction_dist: f32,
) -> f32 {
    if !eye_z.is_finite()
        || !frag_z.is_finite()
        || !dist.is_finite()
        || !h_min.is_finite()
        || !h_max.is_finite()
        || !start_dist.is_finite()
        || !density.is_finite()
        || dist <= start_dist
        || density <= 0.0
        || h_max <= h_min
    {
        return 1.0;
    }
    let dz = f64::from(frag_z) - f64::from(eye_z);
    let inv_dz = if dz.abs() < 0.001 { 1000.0 } else { 1.0 / dz };
    let t_min = ((f64::from(h_min) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let t_max = ((f64::from(h_max) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let path = (t_max - t_min).abs() * (f64::from(dist) - f64::from(start_dist)).max(0.0);
    if path <= 0.0 {
        return 1.0;
    }
    if extinction_dist.is_finite()
        && extinction_dist > 0.0
        && path >= f64::from(extinction_dist)
    {
        return 0.0;
    }
    let base = (1.0 - f64::from(density).min(0.999_999)).max(1e-6);
    let log_t = (path * ow_core::num::ln_f64(base)).max(-60.0 * std::f64::consts::LN_2);
    let t = ow_core::num::exp_f64(log_t);
    if t.is_finite() { (t as f32).clamp(0.0, 1.0) } else { 0.0 }
}

/// Evaluates exact BL2 `ExponentialHeightFogComponent` transmittance on CPU
/// (`basepass_fog_sky_spec.md` §4.2; mirrors WGSL `eval_exp_fog_transmittance`).
#[allow(clippy::too_many_arguments)]
pub fn eval_skinned_exp_fog_transmittance(
    eye_z: f32,
    frag_z: f32,
    euclid_dist: f32,
    start_dist: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    max_opacity: f32,
    raw_ue3_units: bool,
) -> f32 {
    if !eye_z.is_finite()
        || !frag_z.is_finite()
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
    if raw_ue3_units {
        let d0 = f64::from(density) * 0.001;
        let hf = f64::from(height_falloff.max(0.0)) * 0.001;
        let ln2 = std::f64::consts::LN_2;
        let d_cam = d0 * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0) * ln2);
        let dz = f64::from(frag_z) - f64::from(eye_z);
        let vz_safe = if dz.abs() < 0.01 { 0.01 } else { dz };
        let x = (vz_safe * hf).clamp(-20.0, 20.0);
        let i_line = if x.abs() < 1e-4 {
            ln2
        } else {
            (1.0 - ow_core::num::exp_f64(-x * ln2)) / x
        };
        let tau = (f64::from(euclid_dist) - f64::from(start_dist)).max(0.0) * d_cam * i_line;
        let t = ow_core::num::exp_f64(-tau.clamp(0.0, 40.0) * ln2).clamp(0.0, 1.0);
        return (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0);
    }
    let d_eff = (f64::from(euclid_dist) - f64::from(start_dist)).max(0.0);
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density) * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = ((f64::from(frag_z) - f64::from(eye_z)) * hf).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 {
        1.0
    } else {
        (1.0 - ow_core::num::exp_f64(-x)) / x
    };
    let tau = d_eff * d_cam * i_line;
    let t = ow_core::num::exp_f64(-tau.clamp(0.0, 40.0)).clamp(0.0, 1.0);
    (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0)
}

/// Clean-room directional sun inscattering phase matching `render/shaders.rs::apply_fog_sun_inscatter`
/// and WGSL `apply_fog_sun_inscatter` (`UNVERIFIED` live).
pub fn apply_skinned_fog_sun_inscatter(
    inscatter: [f32; 3],
    t_total: f32,
    view_dir: [f32; 3],
    sun_dir: [f32; 3],
    sun_inscatter_strength: f32,
) -> [f32; 3] {
    let base_insc = sanitize_skinned_fog_hdr_rgb(inscatter);
    if !sun_inscatter_strength.is_finite() || !(sun_inscatter_strength > 0.0 && sun_inscatter_strength <= 3.0e38) {
        return base_insc;
    }
    if !sun_dir.iter().all(|c| c.is_finite()) {
        return base_insc;
    }
    let sun_len_sq = f64::from(sun_dir[0]) * f64::from(sun_dir[0])
        + f64::from(sun_dir[1]) * f64::from(sun_dir[1])
        + f64::from(sun_dir[2]) * f64::from(sun_dir[2]);
    let sun_len = ow_core::num::sqrt_f64(sun_len_sq);
    if !sun_len.is_finite() || !(sun_len > 0.001 && sun_len <= 3.0e38) {
        return base_insc;
    }
    let unit_sun = [
        (f64::from(sun_dir[0]) / sun_len) as f32,
        (f64::from(sun_dir[1]) / sun_len) as f32,
        (f64::from(sun_dir[2]) / sun_len) as f32,
    ];
    let unit_view = safe_skinned_fog_normalize3(view_dir, [1.0, 0.0, 0.0]);
    let cos_theta = (unit_view[0] * unit_sun[0] + unit_view[1] * unit_sun[1] + unit_view[2] * unit_sun[2]).clamp(-1.0, 1.0);
    let fwd = cos_theta.max(0.0);
    if fwd <= 1e-6 {
        return base_insc;
    }
    let fwd_d = f64::from(fwd);
    let fwd2 = fwd_d * fwd_d;
    let broad = fwd2 * ow_core::num::sqrt_f64(fwd_d);
    let fwd4 = fwd2 * fwd2;
    let tight = fwd4 * fwd4 * fwd2;
    let phase = (broad * 0.65 + tight * 0.85).clamp(0.0, 1.5) as f32;
    let horizon_bias = 0.55 + 0.45 * (1.0 - unit_view[2].abs().clamp(0.0, 1.0));
    let safe_t = if t_total.is_finite() { t_total.clamp(0.0, 1.0) } else { 1.0 };
    let fog_opacity = (1.0 - safe_t).clamp(0.0, 1.0);
    let strength = sun_inscatter_strength.clamp(0.0, 2.0);
    let base_luma = base_insc[0] * 0.2126 + base_insc[1] * 0.7152 + base_insc[2] * 0.0722;
    let warm_tint = [1.18_f32, 0.96_f32, 0.72_f32];
    let scatter_amp = base_luma.max(fog_opacity * 0.12) * strength * phase * horizon_bias;
    sanitize_skinned_fog_hdr_rgb([
        base_insc[0] + warm_tint[0] * scatter_amp,
        base_insc[1] + warm_tint[1] * scatter_amp,
        base_insc[2] + warm_tint[2] * scatter_amp,
    ])
}

/// Unpacked per-draw height-fog uniform channels uploaded into `Globals` by
/// [`SkinnedMesh::write_view`] (`SKINNED_GLOBALS_BYTES == 416`; **UNVERIFIED** host uniform
/// packing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinnedPackedFogChannels {
    pub primary_color: [f32; 3],
    pub primary_start: f32,
    pub primary_end: f32,
    pub primary_max_opacity: f32,
    pub primary_density: f32,
    pub primary_height: f32,
    pub primary_falloff: f32,
    pub primary_extinction: f32,
    pub primary_is_slab: bool,
    pub inscatter_strength: f32,
    pub secondary: Option<crate::render::FogLayerParams>,
    pub raw_ue3_exp: f32,
    pub skip_inline_fog: f32,
}

impl SkinnedPackedFogChannels {
    /// Returns `true` iff `fs_main` in `SHADER` will execute inline height-fog attenuation and
    /// inscattering for world fragments beyond [`SKINNED_HEIGHT_FOG_MIN_DIST_UU`] (`140.0 uu`).
    ///
    /// Strictly `false` when `skip_inline_fog` is set OR when [`crate::render::FogParams::disabled`]
    /// was supplied (preventing Pass-2 + Pass-3 double-fogging; **UNVERIFIED** host pass coupling).
    pub fn will_apply_inline_fog(&self) -> bool {
        let fog_max = if self.primary_max_opacity.is_finite() {
            self.primary_max_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fog2_max = self.secondary.map_or(0.0, |l| {
            if l.max_opacity.is_finite() {
                l.max_opacity.clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        self.skip_inline_fog <= 0.5 && (fog_max > 0.0 || fog2_max > 0.0)
    }
}

/// Resolves the exact GPU `Globals` height-fog channels for `fog` and `skip_inline_fog`
/// (shared verbatim by [`SkinnedMesh::write_view`] so passing [`crate::render::FogParams::disabled`]
/// guarantees zero inline fog attenuation/inscattering in Pass 2 while preserving exact standalone
/// `#1530` HeightFog when Pass 3 does not run; **UNVERIFIED** host pass coupling).
pub fn pack_skinned_fog_channels(
    fog: &crate::render::FogParams,
    skip_inline_fog: bool,
) -> SkinnedPackedFogChannels {
    let fog = fog.sanitized();
    let raw_ue3_exp = if fog.has_scene_fog { 1.0_f32 } else { 0.0_f32 };
    let (
        primary_color,
        primary_start,
        primary_end,
        primary_max_opacity,
        primary_density,
        primary_height,
        primary_falloff,
        primary_extinction,
        primary_is_slab,
        secondary,
    ) = if fog.has_scene_fog {
        match fog.bl2_active_fog {
            Some(l1) => (
                l1.color,
                l1.start,
                l1.start + 25_000.0,
                l1.max_opacity,
                l1.density,
                l1.height,
                l1.height_falloff,
                l1.extinction_distance,
                l1.is_slab,
                fog.bl2_active_fog2
                    .map(crate::render::FogLayerParams::sanitized),
            ),
            None => ([0.0; 3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100_000_000.0, false, None),
        }
    } else {
        (
            fog.color,
            fog.start,
            fog.end,
            fog.max_opacity,
            fog.density,
            fog.height,
            fog.height_falloff,
            fog.extinction_distance,
            fog.is_slab,
            fog.secondary
                .map(crate::render::FogLayerParams::sanitized),
        )
    };
    SkinnedPackedFogChannels {
        primary_color,
        primary_start,
        primary_end,
        primary_max_opacity,
        primary_density,
        primary_height,
        primary_falloff,
        primary_extinction,
        primary_is_slab,
        inscatter_strength: fog.inscatter_strength,
        secondary,
        raw_ue3_exp,
        skip_inline_fog: if skip_inline_fog { 1.0 } else { 0.0 },
    }
}

/// Evaluates the full skinned-character BL2 height fog + directional sun inscattering on CPU,
/// enforcing `skip_inline_fog` and the `SKINNED_HEIGHT_FOG_MIN_DIST_UU` (`140.0 uu`) viewmodel guard.
pub fn eval_skinned_height_fog(
    fog: &crate::render::FogParams,
    eye_pos: [f32; 3],
    frag_pos: [f32; 3],
    sun_dir: [f32; 3],
    skip_inline_fog: bool,
) -> SkinnedHeightFogEval {
    if skip_inline_fog
        || !eye_pos.iter().all(|c| c.is_finite())
        || !frag_pos.iter().all(|c| c.is_finite())
    {
        return SkinnedHeightFogEval::IDENTITY;
    }
    let dx = f64::from(frag_pos[0]) - f64::from(eye_pos[0]);
    let dy = f64::from(frag_pos[1]) - f64::from(eye_pos[1]);
    let dz = f64::from(frag_pos[2]) - f64::from(eye_pos[2]);
    let dist_f64 = ow_core::num::sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !dist_f64.is_finite() || dist_f64 <= f64::from(SKINNED_HEIGHT_FOG_MIN_DIST_UU) {
        return SkinnedHeightFogEval::IDENTITY;
    }
    let dist = dist_f64 as f32;
    let ray_dir = [(dx / dist_f64) as f32, (dy / dist_f64) as f32, (dz / dist_f64) as f32];
    let clean_fog = fog.sanitized();
    let raw_ue3_exp = clean_fog.has_scene_fog;
    let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
        if clean_fog.has_scene_fog {
            match clean_fog.bl2_active_fog {
                Some(l1) => (
                    l1.color,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    clean_fog.bl2_active_fog2.map(crate::render::FogLayerParams::sanitized),
                ),
                None => return SkinnedHeightFogEval::IDENTITY,
            }
        } else {
            (
                clean_fog.color,
                clean_fog.start,
                clean_fog.end,
                clean_fog.max_opacity,
                clean_fog.density,
                clean_fog.height,
                clean_fog.height_falloff,
                clean_fog.extinction_distance,
                clean_fog.is_slab,
                clean_fog.secondary.map(crate::render::FogLayerParams::sanitized),
            )
        };

    let f2_active = sec_layer.is_some_and(|l2| l2.max_opacity > 0.0 && l2.density > 0.0);
    if p_max <= 0.0 && !f2_active {
        return SkinnedHeightFogEval::IDENTITY;
    }

    let eye_z = eye_pos[2];
    let frag_z = frag_pos[2];
    if p_dens <= 0.0 && !f2_active {
        if p_end <= p_start || dist <= p_start {
            return SkinnedHeightFogEval::IDENTITY;
        }
        let f = (((dist - p_start) / (p_end - p_start)).clamp(0.0, 1.0) * p_max).clamp(0.0, 1.0);
        if f <= 1e-5 {
            return SkinnedHeightFogEval::IDENTITY;
        }
        let t = (1.0 - f).clamp(0.0, 1.0);
        let insc = apply_skinned_fog_sun_inscatter(
            [p_col[0] * f, p_col[1] * f, p_col[2] * f],
            t,
            ray_dir,
            sun_dir,
            clean_fog.inscatter_strength,
        );
        return SkinnedHeightFogEval {
            transmittance: t,
            inscatter: insc,
        };
    }

    if let Some(l2) = sec_layer
        && f2_active
        && p_slab
        && l2.is_slab
    {
        let p_layer = crate::render::FogLayerParams {
            color: p_col,
            start: p_start,
            max_opacity: p_max,
            height: p_height,
            height_falloff: p_falloff,
            density: p_dens,
            extinction_distance: p_ext,
            is_slab: true,
        };
        let (top, bot) = if l2.height > p_height { (l2, p_layer) } else { (p_layer, l2) };
        let t_top = eval_skinned_classic_slab_transmittance(
            eye_z, frag_z, dist, bot.height, top.height, top.start, top.density, top.extinction_distance,
        );
        let t_bot = eval_skinned_classic_slab_transmittance(
            eye_z,
            frag_z,
            dist,
            SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z,
            bot.height,
            bot.start,
            bot.density,
            bot.extinction_distance,
        );
        let t_total = (t_top * t_bot).clamp(0.0, 1.0);
        let insc = if eye_z >= bot.height {
            [0, 1, 2].map(|k| {
                SKINNED_HEIGHT_FOG_INV_LN2 * ((1.0 - t_top) * top.color[k] + t_top * (1.0 - t_bot) * bot.color[k])
            })
        } else {
            [0, 1, 2].map(|k| {
                SKINNED_HEIGHT_FOG_INV_LN2 * ((1.0 - t_bot) * bot.color[k] + t_bot * (1.0 - t_top) * top.color[k])
            })
        };
        let out_insc = apply_skinned_fog_sun_inscatter(
            insc,
            t_total,
            ray_dir,
            sun_dir,
            clean_fog.inscatter_strength,
        );
        return SkinnedHeightFogEval {
            transmittance: t_total,
            inscatter: out_insc,
        };
    }

    let mut t_total = 1.0_f32;
    let mut inscatter = [0.0_f32; 3];
    if p_max > 0.0 && p_dens > 0.0 {
        if p_slab {
            let t0 = eval_skinned_classic_slab_transmittance(
                eye_z,
                frag_z,
                dist,
                SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z,
                p_height,
                p_start,
                p_dens,
                p_ext,
            );
            t_total = t0;
            inscatter = [0, 1, 2].map(|k| SKINNED_HEIGHT_FOG_INV_LN2 * (1.0 - t0) * p_col[k]);
        } else {
            let t0 = eval_skinned_exp_fog_transmittance(
                eye_z, frag_z, dist, p_start, p_dens, p_height, p_falloff, p_max, raw_ue3_exp,
            );
            t_total = t0;
            inscatter = [0, 1, 2].map(|k| (1.0 - t0) * p_col[k]);
        }
    }
    if let Some(l2) = sec_layer
        && f2_active
    {
        let (t1, scale1) = if l2.is_slab {
            (
                eval_skinned_classic_slab_transmittance(
                    eye_z,
                    frag_z,
                    dist,
                    SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z,
                    l2.height,
                    l2.start,
                    l2.density,
                    l2.extinction_distance,
                ),
                SKINNED_HEIGHT_FOG_INV_LN2,
            )
        } else {
            (
                eval_skinned_exp_fog_transmittance(
                    eye_z,
                    frag_z,
                    dist,
                    l2.start,
                    l2.density,
                    l2.height,
                    l2.height_falloff,
                    l2.max_opacity,
                    raw_ue3_exp,
                ),
                1.0,
            )
        };
        for k in 0..3 {
            inscatter[k] += t_total * scale1 * (1.0 - t1) * l2.color[k];
        }
        t_total = (t_total * t1).clamp(0.0, 1.0);
    }
    let out_insc = apply_skinned_fog_sun_inscatter(
        inscatter,
        t_total,
        ray_dir,
        sun_dir,
        clean_fog.inscatter_strength,
    );
    SkinnedHeightFogEval {
        transmittance: t_total,
        inscatter: out_insc,
    }
}

/// Composites linear HDR skinned fragment colour with [`SkinnedHeightFogEval`] and enforces
/// hue-preserving [`SKINNED_HDR_CEILING`] (`16.0`), mirroring `fs_main`.
pub fn apply_skinned_height_fog_hdr(scene_rgb: [f32; 3], fog_eval: SkinnedHeightFogEval) -> [f32; 3] {
    let t = if fog_eval.transmittance.is_finite() {
        fog_eval.transmittance.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let clean_scene = [
        if scene_rgb[0].is_finite() && scene_rgb[0] >= 0.0 { scene_rgb[0] } else { 0.0 },
        if scene_rgb[1].is_finite() && scene_rgb[1] >= 0.0 { scene_rgb[1] } else { 0.0 },
        if scene_rgb[2].is_finite() && scene_rgb[2] >= 0.0 { scene_rgb[2] } else { 0.0 },
    ];
    let clean_insc = sanitize_skinned_fog_hdr_rgb(fog_eval.inscatter);
    let raw = [
        clean_scene[0] * t + clean_insc[0],
        clean_scene[1] * t + clean_insc[1],
        clean_scene[2] * t + clean_insc[2],
    ];
    let peak = raw[0].max(raw[1]).max(raw[2]);
    if peak > SKINNED_HDR_CEILING {
        let s = SKINNED_HDR_CEILING / peak;
        [raw[0] * s, raw[1] * s, raw[2] * s]
    } else {
        raw
    }
}

/// Per-section material inputs for textured, normal-mapped, emissive [`SkinnedMesh`] draws.
///
/// **Status: UNVERIFIED** clean-room host shading inputs; BL2's first-person / character material graphs are not read
/// here (AGENTS.md rule 7).
#[derive(Debug, Clone)]
pub struct SkinnedMaterialInput {
    /// Optional sRGB diffuse texture (`Rgba8UnormSrgb`). Falls back to [`Self::color_fallback`] when absent or when
    /// no valid mip fits the device.
    pub diffuse: Option<TextureAsset>,
    /// Optional linear tangent-space normal map (`Rgba8Unorm`). Normal perturbation is disabled when absent or invalid.
    pub normal: Option<TextureAsset>,
    /// Optional sRGB emissive texture (`Rgba8UnormSrgb`), multiplied by [`Self::emissive_color`].
    pub emissive: Option<TextureAsset>,
    /// Linear RGB diffuse tint multiplier (default `[1.0, 1.0, 1.0]`).
    pub diffuse_tint: [f32; 3],
    /// Linear RGB emissive colour / multiplier (default `[0.0, 0.0, 0.0]`).
    pub emissive_color: [f32; 3],
    /// Linear RGB fallback colour used when `diffuse` is `None` or fails mip validation (default [`SKIN_COLOR`]).
    pub color_fallback: [f32; 3],
    /// Optional diffuse alpha-clip threshold in `0.0..=1.0` (`None` disables alpha clipping).
    pub alpha_clip: Option<f32>,
}

impl Default for SkinnedMaterialInput {
    fn default() -> Self {
        Self::flat(SKIN_COLOR)
    }
}

impl SkinnedMaterialInput {
    /// Untextured flat linear RGB material with no normal map, no emissive glow, and no alpha clipping.
    pub fn flat(color: [f32; 3]) -> Self {
        Self {
            diffuse: None,
            normal: None,
            emissive: None,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            color_fallback: color,
            alpha_clip: None,
        }
    }

    pub fn with_diffuse(mut self, diffuse: Option<TextureAsset>) -> Self {
        self.diffuse = diffuse;
        self
    }

    pub fn with_normal(mut self, normal: Option<TextureAsset>) -> Self {
        self.normal = normal;
        self
    }

    pub fn with_emissive(mut self, emissive: Option<TextureAsset>) -> Self {
        self.emissive = emissive;
        self
    }

    pub fn with_diffuse_tint(mut self, diffuse_tint: [f32; 3]) -> Self {
        self.diffuse_tint = diffuse_tint;
        self
    }

    pub fn with_emissive_color(mut self, emissive_color: [f32; 3]) -> Self {
        self.emissive_color = emissive_color;
        self
    }

    pub fn with_color_fallback(mut self, color_fallback: [f32; 3]) -> Self {
        self.color_fallback = color_fallback;
        self
    }

    pub fn with_alpha_clip(mut self, alpha_clip: Option<f32>) -> Self {
        self.alpha_clip = alpha_clip;
        self
    }

    /// Converts this base input into a [`SkinnedMaterialSpec`] that can carry optional `Master_Gun` GPU textures
    /// (`masks`, `pattern`), [`MasterGunGpuParams`], and skinned-mesh comic ink contour strength.
    pub fn into_spec(self) -> SkinnedMaterialSpec {
        SkinnedMaterialSpec::from(self)
    }

    /// Attaches a `Master_Gun` stacked `p_Masks` texture, returning a [`SkinnedMaterialSpec`].
    pub fn with_masks(self, masks: Option<TextureAsset>) -> SkinnedMaterialSpec {
        self.into_spec().with_masks(masks)
    }

    /// Attaches a `Master_Gun` `p_Pattern` / `p_Camo` texture, returning a [`SkinnedMaterialSpec`].
    pub fn with_pattern(self, pattern: Option<TextureAsset>) -> SkinnedMaterialSpec {
        self.into_spec().with_pattern(pattern)
    }

    /// Attaches live GPU [`MasterGunGpuParams`], returning a [`SkinnedMaterialSpec`].
    pub fn with_master_gun(self, master_gun: Option<MasterGunGpuParams>) -> SkinnedMaterialSpec {
        self.into_spec().with_master_gun(master_gun)
    }
}

/// Extended per-section material specification supporting live GPU `Master_Gun` multi-region paint shading
/// (`p_Masks`, `p_Pattern`, `p_Decal`, `P_SimpleReflect`, [`MasterGunGpuParams`]) and skinned-mesh comic ink
/// contours while keeping [`SkinnedMaterialInput`] struct literals 100% backward-compatible (**UNVERIFIED**).
#[derive(Debug, Clone)]
pub struct SkinnedMaterialSpec {
    pub base: SkinnedMaterialInput,
    /// Optional linear `p_Masks` stacked light/zone mask texture (`Rgba8Unorm`). Falls back to 1x1 zero mask.
    pub masks: Option<TextureAsset>,
    /// Optional sRGB `p_Pattern` / `p_Camo` texture (`Rgba8UnormSrgb`). Falls back to 1x1 white identity pattern.
    pub pattern: Option<TextureAsset>,
    /// Optional sRGB `p_Decal` logo/engraving texture (`Rgba8UnormSrgb`). Falls back to 1x1 transparent texel.
    pub decal: Option<TextureAsset>,
    /// Optional sRGB `P_SimpleReflect` environment reflection texture (`Rgba8UnormSrgb`).
    pub reflect: Option<TextureAsset>,
    /// Optional native GPU-ready (`GpuTexture`: BC1/BC3 compressed or RGBA8) diffuse texture; takes precedence over
    /// `base.diffuse` when present.
    pub gpu_diffuse: Option<GpuTexture>,
    /// Optional native GPU-ready linear tangent-space normal map; takes precedence over `base.normal` when present.
    pub gpu_normal: Option<GpuTexture>,
    /// Optional native GPU-ready sRGB emissive texture; takes precedence over `base.emissive` when present.
    pub gpu_emissive: Option<GpuTexture>,
    /// Optional native GPU-ready linear `p_Masks` texture; takes precedence over `masks` when present.
    pub gpu_masks: Option<GpuTexture>,
    /// Optional native GPU-ready sRGB `p_Pattern`/`p_Camo` texture; takes precedence over `pattern` when present.
    pub gpu_pattern: Option<GpuTexture>,
    /// Optional native GPU-ready sRGB `p_Decal` texture; takes precedence over `decal` when present.
    pub gpu_decal: Option<GpuTexture>,
    /// Optional native GPU-ready sRGB `P_SimpleReflect` texture; takes precedence over `reflect` when present.
    pub gpu_reflect: Option<GpuTexture>,
    /// Installed `[AddressX, AddressY]` for `p_Pattern` (`Wrap` default).
    pub pattern_address: [TexAddressMode; 2],
    /// Installed `[AddressX, AddressY]` for `p_Decal` (`Wrap` default; logos use `Clamp`).
    pub decal_address: [TexAddressMode; 2],
    /// Optional live GPU `Master_Gun` paint/decal/reflection parameters (`UNVERIFIED`).
    pub master_gun: Option<MasterGunGpuParams>,
    /// Whether `p_Masks` splits light/dark (left half, `u * 0.5`) and RGB zone mask (right half,
    /// `u * 0.5 + 0.5`) horizontally (`Master_Creature`, e.g. `PrimalBeast_Comp`) instead of
    /// vertically (`v * 0.5` / `v * 0.5 + 0.5`, `Master_Gun`). Defaults to `false`.
    pub masks_horizontal_split: bool,
    /// Whether `p_Masks` is uploaded as sRGB (`Rgba8UnormSrgb` / BC sRGB) so sampling decodes
    /// it to linear (`Master_Creature` sets UE3 `SRGB = true`, `PHASELOCK_STOCK_DATA.md` &
    /// `tools/creature_zone.py`). Defaults to `false` (linear `Master_Gun` upload).
    pub masks_srgb: bool,
    /// Grazing-angle comic ink contour strength in `0.0..=1.0` (default [`DEFAULT_SKINNED_INK_STRENGTH`]).
    pub ink_strength: f32,
    /// Blinn-Phong specular intensity multiplier in `0.0..=2.0` (default [`DEFAULT_SKINNED_SPECULAR_INTENSITY`]).
    pub specular_intensity: f32,
    /// Blinn-Phong specular exponent for non-`Master_Gun` sections in `2.0..=128.0` (default [`DEFAULT_SKINNED_SPECULAR_POWER`]).
    pub specular_power: f32,
    /// Metallic Fresnel weight in `0.0..=1.0` (`0.0` soft dielectric skin/cloth, higher for metallic gun receivers/scopes).
    pub metallic: f32,
    /// Sky-tinted Borderlands 2 comic silhouette rim strength in `0.0..=1.0` (default [`DEFAULT_SKINNED_RIM_STRENGTH`]).
    pub rim_strength: f32,
    /// Optional per-material elemental status glaze `[r, g, b, strength]` (`strength` in `0.0..=1.0`,
    /// defaulting strictly to `[0.0; 4]` so neutral actors are bit-identical; **UNVERIFIED**).
    pub status_tint: [f32; 4],
    /// Optional per-material Fresnel shield-hit shell `[r, g, b, strength]` (`strength` in `0.0..=1.0`,
    /// defaulting strictly to `[0.0; 4]` so neutral actors are bit-identical; **UNVERIFIED**).
    pub fresnel_rim: [f32; 4],
}

impl Default for SkinnedMaterialSpec {
    fn default() -> Self {
        Self::from(SkinnedMaterialInput::default())
    }
}

impl From<SkinnedMaterialInput> for SkinnedMaterialSpec {
    fn from(base: SkinnedMaterialInput) -> Self {
        Self {
            base,
            masks: None,
            pattern: None,
            decal: None,
            reflect: None,
            gpu_diffuse: None,
            gpu_normal: None,
            gpu_emissive: None,
            gpu_masks: None,
            gpu_pattern: None,
            gpu_decal: None,
            gpu_reflect: None,
            pattern_address: [TexAddressMode::Wrap; 2],
            decal_address: [TexAddressMode::Wrap; 2],
            master_gun: None,
            masks_horizontal_split: false,
            masks_srgb: false,
            ink_strength: DEFAULT_SKINNED_INK_STRENGTH,
            specular_intensity: DEFAULT_SKINNED_SPECULAR_INTENSITY,
            specular_power: DEFAULT_SKINNED_SPECULAR_POWER,
            metallic: 0.0,
            rim_strength: DEFAULT_SKINNED_RIM_STRENGTH,
            status_tint: [0.0; 4],
            fresnel_rim: [0.0; 4],
        }
    }
}

impl SkinnedMaterialSpec {
    pub fn flat(color: [f32; 3]) -> Self {
        Self::from(SkinnedMaterialInput::flat(color))
    }

    pub fn with_diffuse(mut self, diffuse: Option<TextureAsset>) -> Self {
        self.base.diffuse = diffuse;
        self.gpu_diffuse = None;
        self
    }

    pub fn with_normal(mut self, normal: Option<TextureAsset>) -> Self {
        self.base.normal = normal;
        self.gpu_normal = None;
        self
    }

    pub fn with_emissive(mut self, emissive: Option<TextureAsset>) -> Self {
        self.base.emissive = emissive;
        self.gpu_emissive = None;
        self
    }

    pub fn with_diffuse_tint(mut self, diffuse_tint: [f32; 3]) -> Self {
        self.base.diffuse_tint = diffuse_tint;
        self
    }

    pub fn with_emissive_color(mut self, emissive_color: [f32; 3]) -> Self {
        self.base.emissive_color = emissive_color;
        self
    }

    pub fn with_color_fallback(mut self, color_fallback: [f32; 3]) -> Self {
        self.base.color_fallback = color_fallback;
        self
    }

    pub fn with_alpha_clip(mut self, alpha_clip: Option<f32>) -> Self {
        self.base.alpha_clip = alpha_clip;
        self
    }

    pub fn with_masks(mut self, masks: Option<TextureAsset>) -> Self {
        self.masks = masks;
        self.gpu_masks = None;
        self
    }

    pub fn with_pattern(mut self, pattern: Option<TextureAsset>) -> Self {
        self.pattern = pattern;
        self.gpu_pattern = None;
        self
    }

    pub fn with_decal(mut self, decal: Option<TextureAsset>) -> Self {
        self.decal = decal;
        self.gpu_decal = None;
        self
    }

    pub fn with_reflect(mut self, reflect: Option<TextureAsset>) -> Self {
        self.reflect = reflect;
        self.gpu_reflect = None;
        self
    }

    pub fn with_gpu_diffuse(mut self, diffuse: Option<GpuTexture>) -> Self {
        self.gpu_diffuse = diffuse;
        self.base.diffuse = None;
        self
    }

    pub fn with_gpu_normal(mut self, normal: Option<GpuTexture>) -> Self {
        self.gpu_normal = normal;
        self.base.normal = None;
        self
    }

    pub fn with_gpu_emissive(mut self, emissive: Option<GpuTexture>) -> Self {
        self.gpu_emissive = emissive;
        self.base.emissive = None;
        self
    }

    pub fn with_gpu_masks(mut self, masks: Option<GpuTexture>) -> Self {
        self.gpu_masks = masks;
        self.masks = None;
        self
    }

    pub fn with_gpu_pattern(mut self, pattern: Option<GpuTexture>) -> Self {
        self.gpu_pattern = pattern;
        self.pattern = None;
        self
    }

    pub fn with_gpu_decal(mut self, decal: Option<GpuTexture>) -> Self {
        self.gpu_decal = decal;
        self.decal = None;
        self
    }

    pub fn with_gpu_reflect(mut self, reflect: Option<GpuTexture>) -> Self {
        self.gpu_reflect = reflect;
        self.reflect = None;
        self
    }

    pub fn with_compressed_diffuse(self, diffuse: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_diffuse(diffuse.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_normal(self, normal: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_normal(normal.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_emissive(self, emissive: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_emissive(emissive.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_masks(self, masks: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_masks(masks.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_pattern(self, pattern: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_pattern(pattern.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_decal(self, decal: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_decal(decal.map(GpuTexture::Compressed))
    }

    pub fn with_compressed_reflect(self, reflect: Option<CompressedTextureAsset>) -> Self {
        self.with_gpu_reflect(reflect.map(GpuTexture::Compressed))
    }

    pub fn with_pattern_address(mut self, address: [TexAddressMode; 2]) -> Self {
        self.pattern_address = address;
        self
    }

    pub fn with_decal_address(mut self, address: [TexAddressMode; 2]) -> Self {
        self.decal_address = address;
        self
    }

    pub fn with_master_gun(mut self, master_gun: Option<MasterGunGpuParams>) -> Self {
        self.master_gun = master_gun;
        self
    }

    pub fn with_masks_horizontal_split(mut self, horizontal: bool) -> Self {
        self.masks_horizontal_split = horizontal;
        self
    }

    pub fn with_masks_srgb(mut self, srgb: bool) -> Self {
        self.masks_srgb = srgb;
        self
    }

    pub fn with_ink_strength(mut self, ink_strength: f32) -> Self {
        self.ink_strength = ink_strength;
        self
    }

    pub fn with_specular_intensity(mut self, specular_intensity: f32) -> Self {
        self.specular_intensity = specular_intensity;
        self
    }

    pub fn with_specular_power(mut self, specular_power: f32) -> Self {
        self.specular_power = specular_power;
        if let Some(mg) = self.master_gun.as_mut() {
            mg.spec_power = specular_power;
        }
        self
    }

    pub fn with_metallic(mut self, metallic: f32) -> Self {
        self.metallic = metallic;
        self
    }

    pub fn with_rim_strength(mut self, rim_strength: f32) -> Self {
        self.rim_strength = rim_strength;
        self
    }

    /// Sets per-material elemental status glaze `[r, g, b, strength]` (`strength` in `0.0..=1.0`;
    /// **UNVERIFIED**).
    pub fn with_status_tint(mut self, status_tint: [f32; 4]) -> Self {
        self.status_tint = status_tint;
        self
    }

    /// Sets per-material Fresnel shield-hit shell `[r, g, b, strength]` (`strength` in `0.0..=1.0`;
    /// **UNVERIFIED**).
    pub fn with_fresnel_rim(mut self, fresnel_rim: [f32; 4]) -> Self {
        self.fresnel_rim = fresnel_rim;
        self
    }
}

/// Computes the world-space [`Affine`] of `bone_name` given `skeleton`, its evaluated `pose`, and the mesh's world
/// `placement` (`bone_model.then(placement)`).
///
/// Matches `bone_name` exactly first, then ASCII case-insensitively. Returns `None` if the bone is absent, `pose`
/// does not match `skeleton`, or the composed world transform is not finite.
///
/// **Status: UNVERIFIED** host attachment composition for first-person weapons and sockets.
pub fn bone_world_affine(
    skeleton: &Skeleton,
    pose: &Pose,
    placement: &Affine,
    bone_name: &str,
) -> Option<Affine> {
    if pose.model.len() != skeleton.bone_count() || !placement.is_finite() {
        return None;
    }
    let idx = skeleton
        .names
        .iter()
        .position(|n| n == bone_name)
        .or_else(|| {
            skeleton
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(bone_name))
        })?;
    let bone_model = pose.model.get(idx)?;
    if !bone_model.is_finite() {
        return None;
    }
    let world = bone_model.then(placement);
    world.is_finite().then_some(world)
}

/// Computes the world-space [`Affine`] of a socket attached to `bone_name` with local offset `relative`
/// (`relative_affine.then(&bone_world)`).
///
/// Returns `None` if `bone_name` is absent, `relative` does not yield a finite transform, or the composed world
/// transform is not finite.
///
/// **Status: UNVERIFIED** host socket attachment composition (matches `frame::component_to_world` order).
pub fn socket_world_affine(
    skeleton: &Skeleton,
    pose: &Pose,
    placement: &Affine,
    bone_name: &str,
    relative: &Placement,
) -> Option<Affine> {
    let local = relative.affine()?;
    let bone_world = bone_world_affine(skeleton, pose, placement, bone_name)?;
    let world = local.then(&bone_world);
    world.is_finite().then_some(world)
}

/// Bind-pose normals per vertex (see the module notes). A vertex whose faces cancel gets a zero normal (lit by the
/// ambient term only).
pub fn bind_normals(mesh: &SkeletalMesh) -> Vec<[f32; 3]> {
    let mut by_point = vec![[0.0f64; 3]; mesh.point_count.max(1)];
    for tri in mesh.indices.chunks_exact(3) {
        let v = |k: usize| mesh.vertices.get(tri[k] as usize);
        let (Some(a), Some(b), Some(c)) = (v(0), v(1), v(2)) else {
            continue;
        };
        let p = |x: &ow_assets::skeletal::SkinVertex| x.position.map(f64::from);
        let (pa, pb, pc) = (p(a), p(b), p(c));
        let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        // UE3's index order runs against the outward normal: the outward normal is the negated cross product.
        let n = [
            -(e1[1] * e2[2] - e1[2] * e2[1]),
            -(e1[2] * e2[0] - e1[0] * e2[2]),
            -(e1[0] * e2[1] - e1[1] * e2[0]),
        ];
        for x in [a, b, c] {
            if let Some(acc) = by_point.get_mut(x.point) {
                for k in 0..3 {
                    acc[k] += n[k];
                }
            }
        }
    }
    mesh.vertices
        .iter()
        .map(|v| {
            let n = by_point.get(v.point).copied().unwrap_or([0.0; 3]);
            let len = ow_core::num::sqrt_f64(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
            if len > 0.0 && len.is_finite() {
                // Unit vectors fit f32; float-to-float `as` rounds.
                n.map(|c| (c / len) as f32)
            } else {
                [0.0; 3]
            }
        })
        .collect()
}

/// Computes smooth UV-derivative tangent vectors (`[tx, ty, tz, handedness]`) per vertex at bind pose, with a safe
/// orthonormal fallback whenever UVs or triangles are degenerate (`UNVERIFIED` clean-room tangent basis).
pub fn bind_tangents(mesh: &SkeletalMesh, normals: &[[f32; 3]]) -> Vec<[f32; 4]> {
    let count = mesh.vertices.len();
    let mut tan_acc = vec![[0.0f64; 3]; count];
    let mut bitan_acc = vec![[0.0f64; 3]; count];

    for tri in mesh.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (Some(v0), Some(v1), Some(v2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        let e1 = [
            f64::from(v1.position[0]) - f64::from(v0.position[0]),
            f64::from(v1.position[1]) - f64::from(v0.position[1]),
            f64::from(v1.position[2]) - f64::from(v0.position[2]),
        ];
        let e2 = [
            f64::from(v2.position[0]) - f64::from(v0.position[0]),
            f64::from(v2.position[1]) - f64::from(v0.position[1]),
            f64::from(v2.position[2]) - f64::from(v0.position[2]),
        ];
        let du1 = f64::from(v1.uv[0]) - f64::from(v0.uv[0]);
        let dv1 = f64::from(v1.uv[1]) - f64::from(v0.uv[1]);
        let du2 = f64::from(v2.uv[0]) - f64::from(v0.uv[0]);
        let dv2 = f64::from(v2.uv[1]) - f64::from(v0.uv[1]);
        let det = du1 * dv2 - du2 * dv1;
        if !det.is_finite() || det.abs() <= 1e-10 {
            continue;
        }
        let r = 1.0 / det;
        let t = [
            (e1[0] * dv2 - e2[0] * dv1) * r,
            (e1[1] * dv2 - e2[1] * dv1) * r,
            (e1[2] * dv2 - e2[2] * dv1) * r,
        ];
        let b = [
            (e2[0] * du1 - e1[0] * du2) * r,
            (e2[1] * du1 - e1[1] * du2) * r,
            (e2[2] * du1 - e1[2] * du2) * r,
        ];
        if !t.iter().all(|c| c.is_finite()) || !b.iter().all(|c| c.is_finite()) {
            continue;
        }
        for idx in [i0, i1, i2] {
            for k in 0..3 {
                tan_acc[idx][k] += t[k];
                bitan_acc[idx][k] += b[k];
            }
        }
    }

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let n_raw = normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]).map(f64::from);
        let n_len = ow_core::num::sqrt_f64(n_raw[0] * n_raw[0] + n_raw[1] * n_raw[1] + n_raw[2] * n_raw[2]);
        if !(n_len.is_finite() && n_len > 1e-8) {
            out.push([1.0, 0.0, 0.0, 1.0]);
            continue;
        }
        let n = [n_raw[0] / n_len, n_raw[1] / n_len, n_raw[2] / n_len];
        let t = tan_acc[i];
        let b = bitan_acc[i];
        let ndott = n[0] * t[0] + n[1] * t[1] + n[2] * t[2];
        let ortho = [t[0] - n[0] * ndott, t[1] - n[1] * ndott, t[2] - n[2] * ndott];
        let o_len = ow_core::num::sqrt_f64(ortho[0] * ortho[0] + ortho[1] * ortho[1] + ortho[2] * ortho[2]);
        if o_len.is_finite() && o_len > 1e-8 {
            let tu = [ortho[0] / o_len, ortho[1] / o_len, ortho[2] / o_len];
            let cross = [
                n[1] * tu[2] - n[2] * tu[1],
                n[2] * tu[0] - n[0] * tu[2],
                n[0] * tu[1] - n[1] * tu[0],
            ];
            let handedness = if cross[0] * b[0] + cross[1] * b[1] + cross[2] * b[2] < 0.0 {
                -1.0f32
            } else {
                1.0f32
            };
            out.push([tu[0] as f32, tu[1] as f32, tu[2] as f32, handedness]);
        } else {
            // Safe orthonormal fallback tangent perpendicular to `n` when UVs are degenerate.
            let ref_axis = if n[2].abs() < 0.9 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            };
            let fb = [
                ref_axis[1] * n[2] - ref_axis[2] * n[1],
                ref_axis[2] * n[0] - ref_axis[0] * n[2],
                ref_axis[0] * n[1] - ref_axis[1] * n[0],
            ];
            let fb_len = ow_core::num::sqrt_f64(fb[0] * fb[0] + fb[1] * fb[1] + fb[2] * fb[2]);
            if fb_len.is_finite() && fb_len > 1e-8 {
                out.push([(fb[0] / fb_len) as f32, (fb[1] / fb_len) as f32, (fb[2] / fb_len) as f32, 1.0]);
            } else {
                out.push([1.0, 0.0, 0.0, 1.0]);
            }
        }
    }
    out
}

/// Recovers the world-space camera eye position from an engine reverse-Z `view_proj = P * V` matrix (where rows 0, 1,
/// and 3 scale the orthonormal view axes `right`, `up`, and `forward`). Returns `None` if `view_proj` is degenerate.
pub(crate) fn camera_eye_from_view_proj(vp: &Mat4) -> Option<[f32; 3]> {
    let row = |r: usize| -> Option<([f64; 3], f64)> {
        let v = [
            f64::from(vp.cols[0][r]),
            f64::from(vp.cols[1][r]),
            f64::from(vp.cols[2][r]),
        ];
        let w = f64::from(vp.cols[3][r]);
        let len = ow_core::num::sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
        if !(len.is_finite() && len > 1e-8 && w.is_finite()) {
            return None;
        }
        Some(([v[0] / len, v[1] / len, v[2] / len], -w / len))
    };
    let (r_hat, dr) = row(0)?;
    let (u_hat, du) = row(1)?;
    let (f_hat, df) = row(3)?;
    let eye = [
        (r_hat[0] * dr + u_hat[0] * du + f_hat[0] * df) as f32,
        (r_hat[1] * dr + u_hat[1] * du + f_hat[1] * df) as f32,
        (r_hat[2] * dr + u_hat[2] * du + f_hat[2] * df) as f32,
    ];
    eye.iter().all(|c| c.is_finite()).then_some(eye)
}

/// The palette's bytes: the matrices' 16 floats each, column by column.
fn palette_bytes(palette: &[Mat4]) -> Vec<u8> {
    palette
        .iter()
        .flat_map(|m| m.cols.iter().flatten().flat_map(|v| v.to_le_bytes()))
        .collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn validate_non_negative_rgb(rgb: [f32; 3], label: &str) -> Result<(), String> {
    if !rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return Err(format!("{label} must be finite and non-negative"));
    }
    Ok(())
}

fn sanitize_status_vec4(v: [f32; 4]) -> [f32; 4] {
    let clean_rgb = |c: f32| if c.is_finite() { c.clamp(0.0, 16.0) } else { 0.0 };
    let clean_w = |w: f32| if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
    [clean_rgb(v[0]), clean_rgb(v[1]), clean_rgb(v[2]), clean_w(v[3])]
}

/// Returns the live WGSL shader source compiled by [`SkinnedSharedPipelines`] (compute skinning +
/// vertex/fragment shading including elemental death dissolve and transient hit-flash).
pub fn skinned_shader_wgsl() -> &'static str {
    SHADER
}

/// Sanitizes per-instance elemental death-dissolve parameters into `[edge_r, edge_g, edge_b, progress_01]`.
/// Non-finite (`NaN`/`±Inf`) or negative inputs clamp cleanly to `0.0`; `progress_01` clamps to `0.0..=1.0`
/// and `edge_rgb` channels clamp to `0.0..=16.0` (HDR emissive-safe; **UNVERIFIED**).
pub fn sanitize_dissolve_params(progress_01: f32, edge_rgb: [f32; 3]) -> [f32; 4] {
    sanitize_status_vec4([edge_rgb[0], edge_rgb[1], edge_rgb[2], progress_01])
}

/// Sanitizes per-instance transient hit-flash / crit-flash parameters into `[tint_r, tint_g, tint_b, alpha_01]`.
/// Non-finite (`NaN`/`±Inf`) or negative inputs clamp cleanly to `0.0`; `alpha_01` clamps to `0.0..=1.0`
/// and `tint_rgb` channels clamp to `0.0..=16.0` (HDR emissive-safe; **UNVERIFIED**).
pub fn sanitize_hit_flash_params(alpha_01: f32, tint_rgb: [f32; 3]) -> [f32; 4] {
    sanitize_status_vec4([tint_rgb[0], tint_rgb[1], tint_rgb[2], alpha_01])
}

fn validate_status_vec4(v: [f32; 4], label: &str) -> Result<(), String> {
    if !v[..3].iter().all(|c| c.is_finite() && *c >= 0.0) {
        return Err(format!("{label} RGB must be finite and non-negative"));
    }
    if !(v[3].is_finite() && (0.0..=1.0).contains(&v[3])) {
        return Err(format!("{label} strength must be finite and in 0.0..=1.0"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn pack_material_uniform(
    diffuse_color: [f32; 3],
    emissive_color: [f32; 3],
    alpha_clip: f32,
    flags: [f32; 4],
    master_gun: Option<MasterGunGpuParams>,
    use_masks: bool,
    use_pattern: bool,
    use_decal: bool,
    use_reflect: bool,
    ink_strength: f32,
    specular_intensity: f32,
    specular_power: f32,
    metallic: f32,
    rim_strength: f32,
) -> [u8; MATERIAL_BYTES as usize] {
    let neutral = [0.0; 4];
    pack_material_uniform_full(
        diffuse_color,
        emissive_color,
        alpha_clip,
        flags,
        master_gun,
        use_masks,
        false,
        use_pattern,
        use_decal,
        use_reflect,
        ink_strength,
        specular_intensity,
        specular_power,
        metallic,
        rim_strength,
        neutral,
        neutral,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn pack_material_uniform_with_mask_split(
    diffuse_color: [f32; 3],
    emissive_color: [f32; 3],
    alpha_clip: f32,
    flags: [f32; 4],
    master_gun: Option<MasterGunGpuParams>,
    use_masks: bool,
    masks_horizontal_split: bool,
    use_pattern: bool,
    use_decal: bool,
    use_reflect: bool,
    ink_strength: f32,
    specular_intensity: f32,
    specular_power: f32,
    metallic: f32,
    rim_strength: f32,
) -> [u8; MATERIAL_BYTES as usize] {
    let neutral = [0.0; 4];
    pack_material_uniform_full(
        diffuse_color,
        emissive_color,
        alpha_clip,
        flags,
        master_gun,
        use_masks,
        masks_horizontal_split,
        use_pattern,
        use_decal,
        use_reflect,
        ink_strength,
        specular_intensity,
        specular_power,
        metallic,
        rim_strength,
        neutral,
        neutral,
    )
}

#[allow(clippy::too_many_arguments)]
fn pack_material_uniform_full(
    diffuse_color: [f32; 3],
    emissive_color: [f32; 3],
    alpha_clip: f32,
    flags: [f32; 4],
    master_gun: Option<MasterGunGpuParams>,
    use_masks: bool,
    masks_horizontal_split: bool,
    use_pattern: bool,
    use_decal: bool,
    use_reflect: bool,
    ink_strength: f32,
    specular_intensity: f32,
    specular_power: f32,
    metallic: f32,
    rim_strength: f32,
    status_tint: [f32; 4],
    fresnel_rim: [f32; 4],
) -> [u8; MATERIAL_BYTES as usize] {
    let mg = master_gun.map(MasterGunGpuParams::sanitized).unwrap_or_default();
    let mg_enabled = if mg.enabled { 1.0f32 } else { 0.0 };
    let masks_flag = if use_masks { 1.0f32 } else { 0.0 };
    let masks_horiz_flag = if masks_horizontal_split { 1.0f32 } else { 0.0 };
    let pattern_flag = if use_pattern { 1.0f32 } else { 0.0 };
    let decal_flag = if use_decal { 1.0f32 } else { 0.0 };
    let reflect_flag = if use_reflect { 1.0f32 } else { 0.0 };
    let ink = if ink_strength.is_finite() {
        ink_strength.clamp(0.0, 1.0)
    } else {
        DEFAULT_SKINNED_INK_STRENGTH
    };
    let spec_int = if specular_intensity.is_finite() {
        specular_intensity.clamp(0.0, 2.0)
    } else {
        DEFAULT_SKINNED_SPECULAR_INTENSITY
    };
    let spec_pow = if specular_power.is_finite() {
        specular_power.clamp(2.0, 128.0)
    } else {
        DEFAULT_SKINNED_SPECULAR_POWER
    };
    let metal = if metallic.is_finite() {
        metallic.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rim = if rim_strength.is_finite() {
        rim_strength.clamp(0.0, 1.0)
    } else {
        DEFAULT_SKINNED_RIM_STRENGTH
    };
    let status = sanitize_status_vec4(status_tint);
    let fresnel = sanitize_status_vec4(fresnel_rim);
    let raw: [f32; (MATERIAL_BYTES / 4) as usize] = [
        // 0: diffuse_color (w = detail_channel)
        diffuse_color[0], diffuse_color[1], diffuse_color[2], mg.detail_channel as f32,
        // 1: emissive_and_clip
        emissive_color[0], emissive_color[1], emissive_color[2], alpha_clip,
        // 2: flags
        flags[0], flags[1], flags[2], flags[3],
        // 3: mg_flags
        mg_enabled, masks_flag, pattern_flag, mg.diffuse_scale,
        // 4: mg_flags2 (z = specular_intensity, w = specular_power)
        decal_flag, reflect_flag, spec_int, spec_pow,
        // 5: mg_dcolor_hi
        mg.d_color[0], mg.d_color[1], mg.d_color[2], mg.highlights_intensity,
        // 6-8: Zone A (midtone.w = masks_horizontal_split)
        mg.midtone_a[0], mg.midtone_a[1], mg.midtone_a[2], masks_horiz_flag,
        mg.hilight_a[0], mg.hilight_a[1], mg.hilight_a[2], 0.0,
        mg.shadow_a[0], mg.shadow_a[1], mg.shadow_a[2], mg.shadows_intensity,
        // 9-11: Zone B
        mg.midtone_b[0], mg.midtone_b[1], mg.midtone_b[2], 0.0,
        mg.hilight_b[0], mg.hilight_b[1], mg.hilight_b[2], 0.0,
        mg.shadow_b[0], mg.shadow_b[1], mg.shadow_b[2], mg.wear,
        // 12-14: Zone C
        mg.midtone_c[0], mg.midtone_c[1], mg.midtone_c[2], 0.0,
        mg.hilight_c[0], mg.hilight_c[1], mg.hilight_c[2], 0.0,
        mg.shadow_c[0], mg.shadow_c[1], mg.shadow_c[2], mg.spec_power,
        // 15: mg_pattern_color (w = replace_pattern)
        mg.pattern_color[0], mg.pattern_color[1], mg.pattern_color[2], mg.replace_pattern,
        // 16: mg_pattern_ch_scale (w = reflect_color_scale)
        mg.pattern_channel_scale[0], mg.pattern_channel_scale[1], mg.pattern_channel_scale[2], mg.reflect_color_scale,
        // 17: mg_pattern_uv
        mg.pattern_scale_offset[0], mg.pattern_scale_offset[1], mg.pattern_scale_offset[2], mg.pattern_scale_offset[3],
        // 18: mg_pattern_mask (w = metallic)
        mg.pattern_channels[0], mg.pattern_channels[1], mg.pattern_channels[2], metal,
        // 19: mg_decal_color (w = decal_rotate)
        mg.decal_color[0], mg.decal_color[1], mg.decal_color[2], mg.decal_rotate,
        // 20: mg_decal_ch_scale (w = replace_decal)
        mg.decal_channel_scale[0], mg.decal_channel_scale[1], mg.decal_channel_scale[2], mg.replace_decal,
        // 21: mg_decal_uv
        mg.decal_scale_offset[0], mg.decal_scale_offset[1], mg.decal_scale_offset[2], mg.decal_scale_offset[3],
        // 22: mg_decal_mask (w = use_full_color_decal)
        mg.decal_channels[0], mg.decal_channels[1], mg.decal_channels[2], mg.use_full_color_decal,
        // 23: mg_reflect_color (w = ink_strength)
        mg.reflect_color[0], mg.reflect_color[1], mg.reflect_color[2], ink,
        // 24: mg_reflect_ch_scale (w = rim_strength)
        mg.reflect_channel_scale[0], mg.reflect_channel_scale[1], mg.reflect_channel_scale[2], rim,
        // 25: status_tint (w = coat strength)
        status[0], status[1], status[2], status[3],
        // 26: fresnel_rim (w = shield-hit Fresnel pulse strength)
        fresnel[0], fresnel[1], fresnel[2], fresnel[3],
    ];
    let mut out = [0u8; MATERIAL_BYTES as usize];
    for (i, v) in raw.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn address_mode_index(mode: TexAddressMode) -> usize {
    match mode {
        TexAddressMode::Wrap => 0,
        TexAddressMode::Clamp => 1,
        TexAddressMode::Mirror => 2,
    }
}

fn wgpu_address_mode(mode: TexAddressMode) -> wgpu::AddressMode {
    match mode {
        TexAddressMode::Wrap => wgpu::AddressMode::Repeat,
        TexAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        TexAddressMode::Mirror => wgpu::AddressMode::MirrorRepeat,
    }
}

fn address_sampler_descriptor(u: TexAddressMode, v: TexAddressMode) -> wgpu::SamplerDescriptor<'static> {
    wgpu::SamplerDescriptor {
        label: Some("skin sampler"),
        address_mode_u: wgpu_address_mode(u),
        address_mode_v: wgpu_address_mode(v),
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: SKINNED_SAMPLER_ANISOTROPY_CLAMP,
        ..Default::default()
    }
}

fn create_address_samplers(device: &wgpu::Device) -> [[wgpu::Sampler; 3]; 3] {
    let modes = [TexAddressMode::Wrap, TexAddressMode::Clamp, TexAddressMode::Mirror];
    std::array::from_fn(|u| {
        std::array::from_fn(|v| {
            device.create_sampler(&address_sampler_descriptor(modes[u], modes[v]))
        })
    })
}

fn create_dummy_texture(device: &wgpu::Device, label: &str, srgb: bool) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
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
    let view = tex.create_view(&Default::default());
    (tex, view)
}

fn write_1x1_rgba(queue: &wgpu::Queue, texture: &wgpu::Texture, rgba: [u8; 4]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
}

/// Maps a block-compressed [`CompressedFormat`] + colour-space flag to the matching `wgpu` BCn texture format.
pub fn wgpu_bc_format(format: CompressedFormat, srgb: bool) -> Option<wgpu::TextureFormat> {
    match (format, srgb) {
        (CompressedFormat::Bc1, true) => Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
        (CompressedFormat::Bc1, false) => Some(wgpu::TextureFormat::Bc1RgbaUnorm),
        (CompressedFormat::Bc3, true) => Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb),
        (CompressedFormat::Bc3, false) => Some(wgpu::TextureFormat::Bc3RgbaUnorm),
        _ => None,
    }
}

/// Selects the portable 4x4-block-aligned mip chain of a BC1/BC3 texture fitting within `max_dim`:
/// starts at the first resident mip with `width <= max_dim && height <= max_dim`, requires every uploaded mip to have
/// `width >= 4 && height >= 4 && width % 4 == 0 && height % 4 == 0` with exact expected BC block byte count, and stops
/// cleanly before any lower mip whose halved dimensions would drop below 4x4 or lose 4x4 alignment.
///
/// Stopping at 4x4-aligned mips guarantees valid `wgpu` BC1/BC3 uploads across DX12, Vulkan, and Metal without
/// sub-block copy-size validation quirks. Returns empty when mip 0 is not 4x4-aligned so callers fall back cleanly to
/// RGBA8.
pub fn bc_usable_mip_chain(asset: &CompressedTextureAsset, max_dim: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in asset.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dim && size.1 <= max_dim => {
                if size.0 < 4 || size.1 < 4 || size.0 % 4 != 0 || size.1 % 4 != 0 {
                    return Vec::new();
                }
            }
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        if asset.format.expected_bytes(size.0, size.1) != Ok(mip.data.len()) {
            if chain.is_empty() {
                return Vec::new();
            }
            break;
        }
        chain.push(i);
        let next_w = size.0 / 2;
        let next_h = size.1 / 2;
        if next_w < 4 || next_h < 4 || next_w % 4 != 0 || next_h % 4 != 0 {
            break;
        }
        expect = Some((next_w, next_h));
    }
    chain
}

fn upload_compressed_texture_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    asset: &CompressedTextureAsset,
    srgb: bool,
    max_mip_dim: Option<u32>,
) -> Option<wgpu::TextureView> {
    if !device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        return None;
    }
    let wgpu_format = wgpu_bc_format(asset.format, srgb)?;
    let device_max = device.limits().max_texture_dimension_2d;
    let max_dim = match max_mip_dim {
        Some(cap) if cap > 0 => device_max.min(cap),
        _ => device_max,
    };
    let mut chain = bc_usable_mip_chain(asset, max_dim);
    if chain.is_empty() && max_dim < device_max {
        // Never drop a texture whose only resident 4x4-aligned mip exceeds `max_mip_dim`: pick its smallest aligned mip.
        let full = bc_usable_mip_chain(asset, device_max);
        if let Some(&last) = full.last() {
            chain.push(last);
        }
    }
    let &first = chain.first()?;
    let width = asset.mips[first].width;
    let height = asset.mips[first].height;
    let block_bytes = asset.format.block_bytes() as u32;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: u32::try_from(chain.len()).ok()?,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, &mip_idx) in chain.iter().enumerate() {
        let mip = &asset.mips[mip_idx];
        let blocks_x = mip.width / 4;
        let blocks_y = mip.height / 4;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &mip.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(blocks_x * block_bytes),
                rows_per_image: Some(blocks_y),
            },
            wgpu::Extent3d {
                width: mip.width,
                height: mip.height,
                depth_or_array_layers: 1,
            },
        );
    }
    Some(texture.create_view(&Default::default()))
}

/// Uploads a [`GpuTexture`] to `device`: uses native GPU `BC1`/`BC3` (`PF_DXT1`/`PF_DXT5`) when `device` enables
/// [`wgpu::Features::TEXTURE_COMPRESSION_BC`] and mip 0 is 4x4-aligned, falling back cleanly to CPU RGBA8 decode and
/// upload otherwise.
pub fn upload_gpu_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    asset: &GpuTexture,
    srgb: bool,
    max_mip_dim: Option<u32>,
) -> Option<wgpu::TextureView> {
    match asset {
        GpuTexture::Rgba(rgba) => upload_texture_asset(device, queue, label, rgba, srgb, max_mip_dim),
        GpuTexture::Compressed(compressed) => {
            if let Some(view) =
                upload_compressed_texture_asset(device, queue, label, compressed, srgb, max_mip_dim)
            {
                return Some(view);
            }
            let device_max = device.limits().max_texture_dimension_2d;
            let max_dim = match max_mip_dim {
                Some(cap) if cap > 0 => device_max.min(cap),
                _ => device_max,
            };
            let capped = crate::material::cap_compressed_mips(compressed.clone(), max_dim);
            let rgba = capped.to_rgba().ok()?;
            upload_texture_asset(device, queue, label, &rgba, srgb, max_mip_dim)
        }
        other => {
            let rgba = other.clone().to_rgba().ok()?;
            upload_texture_asset(device, queue, label, &rgba, srgb, max_mip_dim)
        }
    }
}

fn upload_texture_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    asset: &TextureAsset,
    srgb: bool,
    max_mip_dim: Option<u32>,
) -> Option<wgpu::TextureView> {
    let device_max = device.limits().max_texture_dimension_2d;
    let max_dim = match max_mip_dim {
        Some(cap) if cap > 0 => device_max.min(cap),
        _ => device_max,
    };
    let mut chain = usable_mip_chain(asset, max_dim);
    if chain.is_empty() && max_dim < device_max {
        // Never drop a texture whose only resident mip exceeds `max_mip_dim`: pick its smallest valid mip instead.
        let full = usable_mip_chain(asset, device_max);
        if let Some(&last) = full.last() {
            chain.push(last);
        }
    }
    let &first = chain.first()?;
    let width = asset.mips[first].width;
    let height = asset.mips[first].height;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: u32::try_from(chain.len()).ok()?,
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
    for (level, &mip_idx) in chain.iter().enumerate() {
        let mip = &asset.mips[mip_idx];
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &mip.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip.width * 4),
                rows_per_image: Some(mip.height),
            },
            wgpu::Extent3d {
                width: mip.width,
                height: mip.height,
                depth_or_array_layers: 1,
            },
        );
    }
    Some(texture.create_view(&Default::default()))
}

/// Packs up to `max_lights.min(MAX_DYNAMIC_LIGHTS)` valid finite point/spot lights in caller
/// priority order into `out` (resized/zeroed to [`LIGHTS_BUFFER_BYTES`]), matching `crate::render`'s
/// GPU `LightBuffer` layout byte-for-byte. Returns the active light count packed.
///
/// Invalid lights (non-finite position/direction/color/brightness/radius/falloff, non-positive
/// brightness/radius, degenerate spot direction, or invalid spot cones) are skipped cleanly without
/// panicking or uploading NaN/Inf to the GPU.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
fn pack_dynamic_lights_into(
    lights: &[DynamicLight],
    max_lights: usize,
    out: &mut Vec<u8>,
) -> usize {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    let total_bytes = LIGHTS_BUFFER_BYTES as usize;
    if out.len() != total_bytes {
        out.resize(total_bytes, 0u8);
    } else {
        out.fill(0u8);
    }
    let mut active = 0usize;
    let mut offset = 16usize;
    for light in lights {
        if active >= cap {
            break;
        }
        if !light.is_valid() {
            continue;
        }
        let inv_radius = 1.0 / light.radius;
        let scaled_color = [
            light.color[0] * light.brightness,
            light.color[1] * light.brightness,
            light.color[2] * light.brightness,
        ];
        if !inv_radius.is_finite() || !scaled_color.iter().all(|c| c.is_finite()) {
            continue;
        }
        let (kind_f, dir, cos_outer, cos_inner) = if light.kind == DynamicLightKind::Spot {
            let len_sq = f64::from(light.direction[0]) * f64::from(light.direction[0])
                + f64::from(light.direction[1]) * f64::from(light.direction[1])
                + f64::from(light.direction[2]) * f64::from(light.direction[2]);
            if !len_sq.is_finite() || len_sq <= 1e-10 {
                continue;
            }
            let inv_len = 1.0 / ow_core::num::sqrt_f64(len_sq);
            let unit_dir = [
                (f64::from(light.direction[0]) * inv_len) as f32,
                (f64::from(light.direction[1]) * inv_len) as f32,
                (f64::from(light.direction[2]) * inv_len) as f32,
            ];
            let outer_rad = f64::from(light.outer_cone_deg) * (std::f64::consts::PI / 180.0);
            let inner_rad = f64::from(light.inner_cone_deg) * (std::f64::consts::PI / 180.0);
            let c_outer = ow_core::num::cos_f64(outer_rad) as f32;
            let c_inner = ow_core::num::cos_f64(inner_rad) as f32;
            if !unit_dir.iter().all(|c| c.is_finite())
                || !c_outer.is_finite()
                || !c_inner.is_finite()
            {
                continue;
            }
            (1.0f32, unit_dir, c_outer, c_inner)
        } else {
            (0.0f32, [0.0, 0.0, -1.0], -1.0, 1.0)
        };
        let falloff = light.sanitized_falloff_exponent();
        let static_baked_f = if light.is_static_baked { 1.0f32 } else { 0.0f32 };
        let packed_floats: [f32; 16] = [
            light.position[0], light.position[1], light.position[2], inv_radius,
            scaled_color[0], scaled_color[1], scaled_color[2], kind_f,
            dir[0], dir[1], dir[2], cos_outer,
            cos_inner, falloff, static_baked_f, 0.0,
        ];
        debug_assert_eq!(packed_floats.len() * 4, GPU_LIGHT_BYTES);
        for v in packed_floats {
            out[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
            offset += 4;
        }
        active += 1;
    }
    let count_u32 = u32::try_from(active).unwrap_or(0);
    out[0..4].copy_from_slice(&count_u32.to_le_bytes());
    active
}

/// Shared compiled GPU pipelines, bind group layouts, address samplers, dynamic light uniform buffer,
/// and 1x1 canonical fallback textures reused across multiple [`SkinnedMesh`] instances targeting
/// `target_format`.
///
/// Compiling the skinned compute + `Master_Gun` render pipelines once and sharing them via `Arc` eliminates
/// redundant WGSL shader/PSO compilations when rendering weapon thumbnails and 3D Inspect meshes, and
/// lets a single [`SkinnedSharedPipelines::set_dynamic_lights`] call update frame dynamic lights across
/// all pooled story actors, loot containers, and world pickups.
pub struct SkinnedSharedPipelines {
    target_format: wgpu::TextureFormat,
    _shader: wgpu::ShaderModule,
    _shadow_caster_shader: wgpu::ShaderModule,
    compute_layout: wgpu::BindGroupLayout,
    compute: wgpu::ComputePipeline,
    globals_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    draw: wgpu::RenderPipeline,
    shadow_caster_pipeline: wgpu::RenderPipeline,
    shadow_caster_buf: wgpu::Buffer,
    shadow_caster_group: wgpu::BindGroup,
    samplers: [[wgpu::Sampler; 3]; 3],
    dummy_srgb_tex: wgpu::Texture,
    dummy_srgb: wgpu::TextureView,
    dummy_flat_normal_tex: wgpu::Texture,
    dummy_flat_normal: wgpu::TextureView,
    dummy_zero_masks_tex: wgpu::Texture,
    dummy_zero_masks: wgpu::TextureView,
    dummy_identity_pattern_tex: wgpu::Texture,
    dummy_identity_pattern: wgpu::TextureView,
    dummy_transparent_decal_tex: wgpu::Texture,
    dummy_transparent_decal: wgpu::TextureView,
    _dummy_shadow_tex: wgpu::Texture,
    dummy_shadow_view: wgpu::TextureView,
    dummy_shadow_sampler: wgpu::Sampler,
    default_material_group: wgpu::BindGroup,
    dynamic_lights_buf: wgpu::Buffer,
    dynamic_lights_scratch: Mutex<Vec<u8>>,
    dynamic_light_count: AtomicUsize,
    dummies_initialized: Once,
}

impl SkinnedSharedPipelines {
    /// Compiles the skinned compute & render pipelines and allocates shared samplers + 1x1 dummy textures once
    /// for `format`.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let shadow_caster_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin shadow caster shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_CASTER_SHADER.into()),
        });
        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin compute"),
            entries: &[
                storage(0, true),
                storage(1, true),
                storage(2, true),
                storage(3, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let compute_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("skin compute"),
                bind_group_layouts: &[Some(&compute_layout)],
                immediate_size: 0,
            });
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skin compute"),
            layout: Some(&compute_pipeline_layout),
            module: &shader,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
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
            ],
        });
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin material"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                tex_entry(3),
                tex_entry(4),
                tex_entry(5),
                tex_entry(6),
                samp_entry(7),
                samp_entry(8),
                samp_entry(9),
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
        let samplers = create_address_samplers(device);
        let repeat_sampler = &samplers[0][0];
        let (dummy_srgb_tex, dummy_srgb) = create_dummy_texture(device, "skin dummy srgb", true);
        let (dummy_flat_normal_tex, dummy_flat_normal) =
            create_dummy_texture(device, "skin dummy flat normal", false);
        let (dummy_zero_masks_tex, dummy_zero_masks) =
            create_dummy_texture(device, "skin dummy zero masks", false);
        let (dummy_identity_pattern_tex, dummy_identity_pattern) =
            create_dummy_texture(device, "skin dummy identity pattern", true);
        let (dummy_transparent_decal_tex, dummy_transparent_decal) =
            create_dummy_texture(device, "skin dummy transparent decal", true);
        let dummy_shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("skin dummy shadow map"),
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
        let dummy_shadow_view = dummy_shadow_tex.create_view(&Default::default());
        let dummy_shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("skin dummy shadow sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let default_material_group = SkinnedMesh::make_material_group(
            device,
            &material_layout,
            repeat_sampler,
            repeat_sampler,
            repeat_sampler,
            &dummy_srgb,
            &dummy_flat_normal,
            &dummy_srgb,
            &dummy_zero_masks,
            &dummy_identity_pattern,
            &dummy_transparent_decal,
            &dummy_srgb,
            &pack_material_uniform(
                SKIN_COLOR,
                [0.0; 3],
                -1.0,
                [0.0, 0.0, 0.0, 1.0],
                None,
                false,
                false,
                false,
                false,
                DEFAULT_SKINNED_INK_STRENGTH,
                DEFAULT_SKINNED_SPECULAR_INTENSITY,
                DEFAULT_SKINNED_SPECULAR_POWER,
                0.0,
                DEFAULT_SKINNED_RIM_STRENGTH,
            ),
        );
        let draw_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skin draw"),
            bind_group_layouts: &[Some(&globals_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("skin draw"),
            layout: Some(&draw_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: OUT_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: UV_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![3 => Float32x2, 4 => Float32x2],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: crate::render::FRONT_FACE,
                cull_mode: None,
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

        let shadow_caster_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("skin shadow caster globals"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let shadow_caster_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("skin shadow caster"),
                bind_group_layouts: &[Some(&shadow_caster_layout)],
                immediate_size: 0,
            });
        let shadow_caster_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("skin shadow caster"),
                layout: Some(&shadow_caster_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_caster_shader,
                    entry_point: Some("vs_shadow_skinned"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: OUT_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: crate::render::FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 1.75,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });
        let shadow_caster_init = palette_bytes(std::slice::from_ref(&Mat4::IDENTITY));
        debug_assert_eq!(shadow_caster_init.len(), SHADOW_CASTER_BYTES as usize);
        let shadow_caster_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin shadow caster uniform"),
            contents: &shadow_caster_init,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let shadow_caster_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin shadow caster"),
            layout: &shadow_caster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_caster_buf.as_entire_binding(),
            }],
        });

        let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
        let dynamic_lights_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin dynamic lights"),
            contents: &zero_lights,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        Self {
            target_format: format,
            _shader: shader,
            _shadow_caster_shader: shadow_caster_shader,
            compute_layout,
            compute,
            globals_layout,
            material_layout,
            draw,
            shadow_caster_pipeline,
            shadow_caster_buf,
            shadow_caster_group,
            samplers,
            dummy_srgb_tex,
            dummy_srgb,
            dummy_flat_normal_tex,
            dummy_flat_normal,
            dummy_zero_masks_tex,
            dummy_zero_masks,
            dummy_identity_pattern_tex,
            dummy_identity_pattern,
            dummy_transparent_decal_tex,
            dummy_transparent_decal,
            _dummy_shadow_tex: dummy_shadow_tex,
            dummy_shadow_view,
            dummy_shadow_sampler,
            default_material_group,
            dynamic_lights_buf,
            dynamic_lights_scratch: Mutex::new(Vec::new()),
            dynamic_light_count: AtomicUsize::new(0),
            dummies_initialized: Once::new(),
        }
    }

    /// Target colour attachment format this shared pipeline set was compiled for.
    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Writes the light-space `light_view_proj` matrix used by [`SkinnedMesh::draw_shadow`] across
    /// all pooled skinned meshes sharing this [`SkinnedSharedPipelines`] bundle. Non-finite
    /// matrices are ignored cleanly without panic.
    pub fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        if !light_view_proj.is_finite() {
            return;
        }
        let bytes = palette_bytes(std::slice::from_ref(light_view_proj));
        debug_assert_eq!(bytes.len(), SHADOW_CASTER_BYTES as usize);
        queue.write_buffer(&self.shadow_caster_buf, 0, &bytes);
    }

    /// Packs up to `max_lights.min(MAX_DYNAMIC_LIGHTS)` valid finite point/spot lights in caller
    /// priority order and writes them ONCE into this bundle's shared GPU `LightBuffer`, illuminating
    /// every [`SkinnedMesh`] sharing this [`SkinnedSharedPipelines`] (story actors, loot containers,
    /// world pickups, and multi-part characters). Returns the active light count packed.
    ///
    /// Invalid or non-finite lights are sanitized away cleanly with zero panic.
    ///
    /// **Status: UNVERIFIED** clean-room host dynamic lighting upload.
    pub fn set_dynamic_lights(
        &self,
        queue: &wgpu::Queue,
        lights: &[DynamicLight],
        max_lights: usize,
    ) -> usize {
        let mut scratch = self
            .dynamic_lights_scratch
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let active = pack_dynamic_lights_into(lights, max_lights, &mut scratch);
        queue.write_buffer(&self.dynamic_lights_buf, 0, &scratch);
        self.dynamic_light_count.store(active, Ordering::Relaxed);
        active
    }

    /// Writes an already-packed [`LIGHTS_BUFFER_BYTES`]-byte GPU `LightBuffer` directly into this
    /// bundle's shared dynamic light buffer with zero re-packing. Ignores slices whose byte length
    /// does not equal [`LIGHTS_BUFFER_BYTES`].
    pub fn write_dynamic_lights_packed(
        &self,
        queue: &wgpu::Queue,
        packed_bytes: &[u8],
        active_count: usize,
    ) {
        if packed_bytes.len() == LIGHTS_BUFFER_BYTES as usize {
            queue.write_buffer(&self.dynamic_lights_buf, 0, packed_bytes);
            self.dynamic_light_count
                .store(active_count.min(MAX_DYNAMIC_LIGHTS), Ordering::Relaxed);
        }
    }

    /// Number of active dynamic point/spot lights currently uploaded to this shared pipeline bundle.
    pub fn dynamic_light_count(&self) -> usize {
        self.dynamic_light_count.load(Ordering::Relaxed)
    }

    /// Uploads the 5 canonical 1x1 fallback textures at most once per [`SkinnedSharedPipelines`] instance.
    pub fn ensure_dummy_textures_initialized(&self, queue: &wgpu::Queue) {
        self.dummies_initialized.call_once(|| {
            write_1x1_rgba(queue, &self.dummy_srgb_tex, [0, 0, 0, 255]);
            write_1x1_rgba(queue, &self.dummy_flat_normal_tex, FLAT_NORMAL);
            write_1x1_rgba(queue, &self.dummy_zero_masks_tex, [0, 0, 0, 255]);
            write_1x1_rgba(queue, &self.dummy_identity_pattern_tex, [255, 255, 255, 255]);
            write_1x1_rgba(queue, &self.dummy_transparent_decal_tex, [0, 0, 0, 0]);
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct DrawSection {
    material: usize,
    index_start: u32,
    index_end: u32,
}

/// Computes the tight bind-pose local [`Aabb`] and bounding sphere `(center, radius)` in model space
/// (uu) for non-empty, finite `vertices`.
fn compute_local_bounds(vertices: &[ow_assets::skeletal::SkinVertex]) -> (Aabb, [f32; 3], f32) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for v in vertices {
        for k in 0..3 {
            min[k] = min[k].min(v.position[k]);
            max[k] = max[k].max(v.position[k]);
        }
    }
    let center_f64 = [
        (f64::from(min[0]) + f64::from(max[0])) * 0.5,
        (f64::from(min[1]) + f64::from(max[1])) * 0.5,
        (f64::from(min[2]) + f64::from(max[2])) * 0.5,
    ];
    let mut max_dist_sq = 0.0f64;
    for v in vertices {
        let dx = f64::from(v.position[0]) - center_f64[0];
        let dy = f64::from(v.position[1]) - center_f64[1];
        let dz = f64::from(v.position[2]) - center_f64[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 > max_dist_sq {
            max_dist_sq = d2;
        }
    }
    let radius_f64 = ow_core::num::sqrt_f64(max_dist_sq);
    let center = [
        center_f64[0] as f32,
        center_f64[1] as f32,
        center_f64[2] as f32,
    ];
    let radius = if radius_f64.is_finite() {
        radius_f64 as f32
    } else {
        f32::INFINITY
    };
    (Aabb { min, max }, center, radius)
}

/// Validates `materials`, uploads their diffuse/normal/emissive/mask/pattern/decal/reflect textures
/// (with optional `max_mip_dim` cap), and constructs per-section material bind groups using `shared`.
fn build_material_groups(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    shared: &SkinnedSharedPipelines,
    materials: &[SkinnedMaterialSpec],
    max_mip_dim: Option<u32>,
) -> Result<Vec<wgpu::BindGroup>, String> {
    // Validate every material input upfront before allocating GPU resources.
    for (i, spec) in materials.iter().enumerate() {
        let mat = &spec.base;
        validate_non_negative_rgb(mat.diffuse_tint, &format!("material[{i}].diffuse_tint"))?;
        validate_non_negative_rgb(mat.emissive_color, &format!("material[{i}].emissive_color"))?;
        validate_non_negative_rgb(mat.color_fallback, &format!("material[{i}].color_fallback"))?;
        if let Some(clip) = mat.alpha_clip
            && !(clip.is_finite() && (0.0..=1.0).contains(&clip))
        {
            return Err(format!(
                "material[{i}].alpha_clip must be finite and in 0.0..=1.0"
            ));
        }
        if !(spec.ink_strength.is_finite() && (0.0..=1.0).contains(&spec.ink_strength)) {
            return Err(format!(
                "material[{i}].ink_strength must be finite and in 0.0..=1.0"
            ));
        }
        if !(spec.specular_intensity.is_finite() && (0.0..=2.0).contains(&spec.specular_intensity)) {
            return Err(format!(
                "material[{i}].specular_intensity must be finite and in 0.0..=2.0"
            ));
        }
        if !(spec.specular_power.is_finite() && (2.0..=128.0).contains(&spec.specular_power)) {
            return Err(format!(
                "material[{i}].specular_power must be finite and in 2.0..=128.0"
            ));
        }
        if !(spec.metallic.is_finite() && (0.0..=1.0).contains(&spec.metallic)) {
            return Err(format!(
                "material[{i}].metallic must be finite and in 0.0..=1.0"
            ));
        }
        if !(spec.rim_strength.is_finite() && (0.0..=1.0).contains(&spec.rim_strength)) {
            return Err(format!(
                "material[{i}].rim_strength must be finite and in 0.0..=1.0"
            ));
        }
        validate_status_vec4(spec.status_tint, &format!("material[{i}].status_tint"))?;
        validate_status_vec4(spec.fresnel_rim, &format!("material[{i}].fresnel_rim"))?;
    }
    // Populate canonical 1x1 fallback textures once per shared pipeline set.
    shared.ensure_dummy_textures_initialized(queue);

    let mut groups = Vec::with_capacity(materials.len());
    for (i, spec) in materials.iter().enumerate() {
        let mat = &spec.base;
        let upload_slot = |gpu: Option<&GpuTexture>,
                           rgba: Option<&TextureAsset>,
                           label: String,
                           srgb: bool|
         -> Option<wgpu::TextureView> {
            gpu.and_then(|t| upload_gpu_texture(device, queue, &label, t, srgb, max_mip_dim))
                .or_else(|| {
                    rgba.and_then(|t| {
                        upload_texture_asset(device, queue, &label, t, srgb, max_mip_dim)
                    })
                })
        };
        let uploaded_diff = upload_slot(
            spec.gpu_diffuse.as_ref(),
            mat.diffuse.as_ref(),
            format!("skin diff[{i}]"),
            true,
        );
        let uploaded_norm = upload_slot(
            spec.gpu_normal.as_ref(),
            mat.normal.as_ref(),
            format!("skin norm[{i}]"),
            false,
        );
        let uploaded_emis = upload_slot(
            spec.gpu_emissive.as_ref(),
            mat.emissive.as_ref(),
            format!("skin emis[{i}]"),
            true,
        );
        let uploaded_masks = upload_slot(
            spec.gpu_masks.as_ref(),
            spec.masks.as_ref(),
            format!("skin masks[{i}]"),
            spec.masks_srgb,
        );
        let uploaded_pattern = upload_slot(
            spec.gpu_pattern.as_ref(),
            spec.pattern.as_ref(),
            format!("skin pattern[{i}]"),
            true,
        );
        let uploaded_decal = upload_slot(
            spec.gpu_decal.as_ref(),
            spec.decal.as_ref(),
            format!("skin decal[{i}]"),
            true,
        );
        let uploaded_reflect = upload_slot(
            spec.gpu_reflect.as_ref(),
            spec.reflect.as_ref(),
            format!("skin reflect[{i}]"),
            true,
        );

        let use_diff = if uploaded_diff.is_some() { 1.0 } else { 0.0 };
        let use_norm = if uploaded_norm.is_some() { 1.0 } else { 0.0 };
        let use_emis = if uploaded_emis.is_some() { 1.0 } else { 0.0 };

        let mg_active = spec.master_gun.is_some_and(|p| p.enabled);
        let diffuse_color = if uploaded_diff.is_some() || mg_active {
            mat.diffuse_tint
        } else {
            [
                mat.color_fallback[0] * mat.diffuse_tint[0],
                mat.color_fallback[1] * mat.diffuse_tint[1],
                mat.color_fallback[2] * mat.diffuse_tint[2],
            ]
        };
        let has_emissive_input = spec.gpu_emissive.is_some() || mat.emissive.is_some();
        let emissive_color = if has_emissive_input && uploaded_emis.is_none() {
            [0.0, 0.0, 0.0]
        } else if mat.emissive_color.iter().any(|&c| c > 0.0) {
            mat.emissive_color
        } else if let Some(mg) = spec.master_gun {
            mg.sanitized().emissive_color
        } else {
            [0.0, 0.0, 0.0]
        };
        let alpha_clip = mat.alpha_clip.unwrap_or(-1.0);
        let params = pack_material_uniform_full(
            diffuse_color,
            emissive_color,
            alpha_clip,
            [use_diff, use_norm, use_emis, 0.0],
            spec.master_gun,
            uploaded_masks.is_some(),
            spec.masks_horizontal_split,
            uploaded_pattern.is_some(),
            uploaded_decal.is_some(),
            uploaded_reflect.is_some(),
            spec.ink_strength,
            spec.specular_intensity,
            spec.specular_power,
            spec.metallic,
            spec.rim_strength,
            spec.status_tint,
            spec.fresnel_rim,
        );

        let diff_view = uploaded_diff.as_ref().unwrap_or(&shared.dummy_srgb);
        let norm_view = uploaded_norm.as_ref().unwrap_or(&shared.dummy_flat_normal);
        let emis_view = uploaded_emis.as_ref().unwrap_or(&shared.dummy_srgb);
        let masks_view = uploaded_masks.as_ref().unwrap_or(&shared.dummy_zero_masks);
        let pat_view = uploaded_pattern.as_ref().unwrap_or(&shared.dummy_identity_pattern);
        let dec_view = uploaded_decal.as_ref().unwrap_or(&shared.dummy_transparent_decal);
        let refl_view = uploaded_reflect.as_ref().unwrap_or(&shared.dummy_srgb);
        let pat_samp = &shared.samplers[address_mode_index(spec.pattern_address[0])]
            [address_mode_index(spec.pattern_address[1])];
        let dec_samp = &shared.samplers[address_mode_index(spec.decal_address[0])]
            [address_mode_index(spec.decal_address[1])];
        groups.push(SkinnedMesh::make_material_group(
            device,
            &shared.material_layout,
            &shared.samplers[0][0],
            pat_samp,
            dec_samp,
            diff_view,
            norm_view,
            emis_view,
            masks_view,
            pat_view,
            dec_view,
            refl_view,
            &params,
        ));
    }
    Ok(groups)
}

/// Returns the deterministic compute-skinning cadence interval in frames (`1`, `2`, or `4`) for a
/// world skinned actor at distance `dist_uu` from the camera (**UNVERIFIED** host skinning-LOD
/// heuristic):
/// - `< 1,800 uu` (or non-finite / negative): `1` (skin every frame)
/// - `1,800..=4,000 uu`: `2` (skin every 2nd frame)
/// - `> 4,000 uu`: `4` (skin every 4th frame)
pub fn compute_skin_lod_interval_frames(dist_uu: f32) -> u32 {
    if !dist_uu.is_finite() || dist_uu < SKIN_LOD_NEAR_DIST_UU {
        1
    } else if dist_uu <= SKIN_LOD_MID_DIST_UU {
        2
    } else {
        4
    }
}

/// Returns `true` when a world skinned actor at distance `dist_uu` should execute its GPU compute
/// skinning pass on `frame_index`, staggering actors across frames via
/// `(frame_index.wrapping_add(actor_seed)) % u64::from(interval) == 0` so per-frame skinning cost
/// stays steady (**UNVERIFIED** host skinning-LOD heuristic).
///
/// Setting `force_dirty = true` (e.g. first frame after pool slot allocation, clip transition, or
/// teleport) unconditionally returns `true`.
pub fn should_skin_this_frame(
    dist_uu: f32,
    frame_index: u64,
    actor_seed: u64,
    force_dirty: bool,
) -> bool {
    if force_dirty {
        return true;
    }
    let interval = u64::from(compute_skin_lod_interval_frames(dist_uu));
    interval <= 1 || frame_index.wrapping_add(actor_seed) % interval == 0
}

/// Records GPU compute skinning dispatches for every mesh in `meshes` inside **one single**
/// [`wgpu::ComputePass`], avoiding per-actor compute-pass begin/end overhead and skipping redundant
/// compute-pipeline re-binds whenever consecutive meshes share the same [`SkinnedSharedPipelines`].
///
/// Callers must upload each mesh's per-frame bone palette and placement transform via
/// [`SkinnedMesh::upload_skin_inputs`] beforehand. Passing an empty slice is a no-op (no compute
/// pass is opened).
pub fn encode_skin_batch(encoder: &mut wgpu::CommandEncoder, meshes: &[&SkinnedMesh]) {
    if meshes.is_empty() {
        return;
    }
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("skin batch"),
        timestamp_writes: None,
    });
    let mut bound_pipelines: Option<*const SkinnedSharedPipelines> = None;
    for mesh in meshes {
        let ptr = Arc::as_ptr(&mesh.shared);
        if bound_pipelines != Some(ptr) {
            pass.set_pipeline(&mesh.shared.compute);
            bound_pipelines = Some(ptr);
        }
        mesh.encode_skin_dispatch_bound(&mut pass);
    }
}

/// Shared, immutable GPU template resources for a skeletal mesh archetype: bind-pose vertex/weight
/// storage buffers, static UV buffer, index buffer, submesh draw ranges, uploaded material textures
/// & bind groups, and tight local bind-pose bounds.
///
/// Wrap in `Arc<SkinnedTemplateGpu>` (or extract via [`SkinnedMesh::share_template`]) and spawn
/// multiple independent [`SkinnedMesh`] instances with [`SkinnedMesh::from_shared_template`] so
/// repeated NPCs, enemies, and loot containers share 100% of immutable geometry and texture VRAM
/// while allocating only tiny per-instance skinned vertex & bone palette buffers.
#[derive(Clone)]
pub struct SkinnedTemplateGpu {
    vertex_count: u32,
    bone_count: usize,
    src: wgpu::Buffer,
    bones: wgpu::Buffer,
    uvs: wgpu::Buffer,
    indices: wgpu::Buffer,
    sections: Vec<DrawSection>,
    material_groups: Vec<wgpu::BindGroup>,
    local_aabb: Aabb,
    local_sphere_center: [f32; 3],
    local_sphere_radius: f32,
}

impl SkinnedTemplateGpu {
    /// Uploads immutable bind-pose geometry (`src`, `bones`, `uvs`, `indices`, draw sections, and
    /// tight local bounds) for `mesh` in flat-colour mode (empty `material_groups`).
    ///
    /// When `normals` is `None`, bind-pose normals are computed via [`bind_normals`]. Refuses a
    /// mesh with `0` or more than [`MAX_BONES`] bones, no vertices, mismatched normals, non-finite
    /// vertex/normal/UV/weight values, out-of-range section or vertex indices, or vertices naming a
    /// missing bone.
    pub fn from_mesh(
        device: &wgpu::Device,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
    ) -> Result<Self, String> {
        let computed;
        let normals = match normals {
            Some(n) => n,
            None => {
                computed = bind_normals(mesh);
                &computed
            }
        };
        let bone_count = mesh.bones.len();
        if bone_count == 0 || bone_count > MAX_BONES {
            return Err(format!(
                "{bone_count} bones: the palette holds 1 to {MAX_BONES}"
            ));
        }
        if mesh.vertices.is_empty() || normals.len() != mesh.vertices.len() {
            return Err("no vertices, or not one normal per vertex".into());
        }
        let vertex_count = u32::try_from(mesh.vertices.len()).map_err(|_| "too many vertices")?;
        let index_count = u32::try_from(mesh.indices.len()).map_err(|_| "too many indices")?;
        if mesh.indices.iter().any(|i| *i >= vertex_count) {
            return Err("an index points past the vertices".into());
        }
        for (v, n) in mesh.vertices.iter().zip(normals) {
            if !v.position.iter().all(|c| c.is_finite())
                || !n.iter().all(|c| c.is_finite())
                || !v.uv.iter().all(|c| c.is_finite())
                || !v.uv1.iter().all(|c| c.is_finite())
            {
                return Err("a vertex position, normal, or UV is not finite".into());
            }
            if v.influences.len() > 4 || v.influences.iter().any(|i| i.bone >= bone_count) {
                return Err(
                    "a vertex has more than four influences or names a missing bone".into(),
                );
            }
            for inf in &v.influences {
                if !inf.weight.is_finite() {
                    return Err("a vertex influence weight is not finite".into());
                }
            }
        }
        let (local_aabb, local_sphere_center, local_sphere_radius) =
            compute_local_bounds(&mesh.vertices);
        let tangents = bind_tangents(mesh, normals);
        let mut src = Vec::with_capacity(mesh.vertices.len() * 16);
        let mut bones = Vec::with_capacity(mesh.vertices.len() * 4);
        let mut uv_data = Vec::with_capacity(mesh.vertices.len() * 4);
        for ((v, n), t) in mesh.vertices.iter().zip(normals).zip(&tangents) {
            let mut w = [0.0f32; 4];
            let mut b = [0u32; 4];
            for (k, inf) in v.influences.iter().enumerate() {
                w[k] = inf.weight;
                b[k] = u32::try_from(inf.bone).map_err(|_| "bone index")?;
            }
            src.extend_from_slice(&[
                v.position[0],
                v.position[1],
                v.position[2],
                1.0,
                n[0],
                n[1],
                n[2],
                0.0,
                t[0],
                t[1],
                t[2],
                t[3],
            ]);
            src.extend_from_slice(&w);
            bones.extend_from_slice(&b);
            uv_data.extend_from_slice(&v.uv);
            uv_data.extend_from_slice(&v.uv1);
        }
        let mut sections = Vec::new();
        if !mesh.sections.is_empty() {
            for sec in &mesh.sections {
                let count = sec
                    .triangle_count
                    .checked_mul(3)
                    .ok_or("section triangle count overflow")?;
                let end = sec
                    .first_index
                    .checked_add(count)
                    .ok_or("section index range overflow")?;
                if end > mesh.indices.len() {
                    return Err(format!(
                        "section index range {}..{} exceeds {} indices",
                        sec.first_index,
                        end,
                        mesh.indices.len()
                    ));
                }
                if count > 0 {
                    sections.push(DrawSection {
                        material: sec.material,
                        index_start: u32::try_from(sec.first_index)
                            .map_err(|_| "section start index")?,
                        index_end: u32::try_from(end).map_err(|_| "section end index")?,
                    });
                }
            }
        } else if index_count > 0 {
            sections.push(DrawSection {
                material: 0,
                index_start: 0,
                index_end: index_count,
            });
        }

        let src = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin source"),
            contents: &floats(&src),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bones = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin bones"),
            contents: &bones
                .iter()
                .flat_map(|b| b.to_le_bytes())
                .collect::<Vec<u8>>(),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let uvs = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin uvs"),
            contents: &floats(&uv_data),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin indices"),
            contents: &mesh
                .indices
                .iter()
                .flat_map(|i| i.to_le_bytes())
                .collect::<Vec<u8>>(),
            usage: wgpu::BufferUsages::INDEX,
        });

        Ok(Self {
            vertex_count,
            bone_count,
            src,
            bones,
            uvs,
            indices,
            sections,
            material_groups: Vec::new(),
            local_aabb,
            local_sphere_center,
            local_sphere_radius,
        })
    }

    /// Uploads immutable bind-pose geometry and per-section [`SkinnedMaterialInput`] textures/bind
    /// groups using `shared`'s material layout and canonical samplers.
    pub fn from_mesh_textured(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: &SkinnedSharedPipelines,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialInput],
    ) -> Result<Self, String> {
        let specs: Vec<SkinnedMaterialSpec> = materials
            .iter()
            .cloned()
            .map(SkinnedMaterialSpec::from)
            .collect();
        Self::from_mesh_with_specs(device, queue, shared, mesh, normals, &specs)
    }

    /// Uploads immutable bind-pose geometry and extended per-section [`SkinnedMaterialSpec`]
    /// textures/bind groups using `shared`.
    pub fn from_mesh_with_specs(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: &SkinnedSharedPipelines,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialSpec],
    ) -> Result<Self, String> {
        Self::from_mesh_with_specs_and_mip_cap(device, queue, shared, mesh, normals, materials, None)
    }

    /// Uploads immutable bind-pose geometry and extended per-section [`SkinnedMaterialSpec`]
    /// textures/bind groups using `shared`, capping uploaded texture mips to `max_mip_dim`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_mesh_with_specs_and_mip_cap(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: &SkinnedSharedPipelines,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialSpec],
        max_mip_dim: Option<u32>,
    ) -> Result<Self, String> {
        let mut template = Self::from_mesh(device, mesh, normals)?;
        template.material_groups =
            build_material_groups(device, queue, shared, materials, max_mip_dim)?;
        Ok(template)
    }

    /// Number of vertices in this shared skeletal template.
    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }

    /// Number of skeleton bones expected by this shared template's bone palette.
    pub fn bone_count(&self) -> usize {
        self.bone_count
    }

    /// Number of non-empty draw sections recorded for this shared template.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Number of compiled per-section material bind groups stored on this template.
    pub fn material_count(&self) -> usize {
        self.material_groups.len()
    }

    /// Tight bind-pose axis-aligned bounding box in local model space (uu).
    pub fn local_aabb(&self) -> Aabb {
        self.local_aabb
    }

    /// Tight bind-pose bounding sphere `(center, radius)` in local model space (uu).
    pub fn local_bounding_sphere(&self) -> ([f32; 3], f32) {
        (self.local_sphere_center, self.local_sphere_radius)
    }

    /// Returns `true` if an instance of this template placed at `world_pos` with uniform `scale`
    /// may intersect `frustum`, expanding the yaw-invariant local bounding sphere by
    /// [`SKINNED_FRUSTUM_ANIM_MARGIN`] (`1.35x`, **UNVERIFIED**) so animated limbs/wings/lids never
    /// false-cull near viewport edges.
    ///
    /// Conservatively returns `true` if `world_pos` or `scale` is non-finite, `scale < 0.0`, or
    /// `frustum` is invalid.
    pub fn is_visible_in_frustum(
        &self,
        world_pos: [f32; 3],
        scale: f32,
        frustum: &crate::render::Frustum,
    ) -> bool {
        if !world_pos.iter().all(|c| c.is_finite()) || !scale.is_finite() || scale < 0.0 {
            return true;
        }
        let s = f64::from(scale);
        let cx = f64::from(self.local_sphere_center[0]);
        let cy = f64::from(self.local_sphere_center[1]);
        let cz = f64::from(self.local_sphere_center[2]);
        // Preserve Z height offset for upright Z-up actors while folding any XY pivot offset into
        // the radius so arbitrary yaw rotations never shift geometry outside the culling sphere.
        let xy_offset = ow_core::num::sqrt_f64(cx * cx + cy * cy);
        let world_center = [
            world_pos[0],
            world_pos[1],
            (f64::from(world_pos[2]) + cz * s) as f32,
        ];
        let radius = ((f64::from(self.local_sphere_radius) + xy_offset)
            * s
            * f64::from(SKINNED_FRUSTUM_ANIM_MARGIN)) as f32;
        frustum.intersects_sphere(world_center, radius)
    }

    /// Returns `true` if an instance of this template placed by full 3D transform `world_mat` may
    /// intersect `frustum`, expanding the transformed local bounding sphere by
    /// [`SKINNED_FRUSTUM_ANIM_MARGIN`] (`1.35x`, **UNVERIFIED**).
    ///
    /// Conservatively returns `true` when `world_mat` is non-finite or `frustum` is invalid.
    pub fn is_visible_in_frustum_with_transform(
        &self,
        world_mat: &Mat4,
        frustum: &crate::render::Frustum,
    ) -> bool {
        if !world_mat.is_finite() {
            return true;
        }
        let c = self.local_sphere_center;
        let wc = world_mat.apply([c[0], c[1], c[2], 1.0]);
        let world_center = [wc[0], wc[1], wc[2]];
        let col_len_sq = |col: usize| -> f64 {
            let x = f64::from(world_mat.cols[col][0]);
            let y = f64::from(world_mat.cols[col][1]);
            let z = f64::from(world_mat.cols[col][2]);
            x * x + y * y + z * z
        };
        let max_col_sq = col_len_sq(0).max(col_len_sq(1)).max(col_len_sq(2));
        if !max_col_sq.is_finite() {
            return true;
        }
        let max_scale = ow_core::num::sqrt_f64(max_col_sq);
        let radius = (f64::from(self.local_sphere_radius)
            * max_scale
            * f64::from(SKINNED_FRUSTUM_ANIM_MARGIN)) as f32;
        frustum.intersects_sphere(world_center, radius)
    }
}

/// A skeletal mesh instance on the GPU: a shared immutable [`Arc<SkinnedTemplateGpu>`] (bind-pose
/// geometry, indices, static UVs, material textures/bind groups, and local bounds) paired with
/// per-instance dynamic bone palette, skinned output buffer, draw globals, and shared pipelines.
pub struct SkinnedMesh {
    template: Arc<SkinnedTemplateGpu>,
    palette: wgpu::Buffer,
    out: wgpu::Buffer,
    /// Kept with the mesh; the compute bind group reads it.
    params: wgpu::Buffer,
    compute_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    shared: Arc<SkinnedSharedPipelines>,
    depth: Option<(wgpu::TextureView, u32, u32)>,
    color: [f32; 3],
    height_fog: Option<crate::render::FogParams>,
    skip_inline_fog: bool,
    rim_color: Option<[f32; 4]>,
    emissive_scale: f32,
    foot_ground_z: Option<f32>,
    rerez_digistruct: Option<(f32, f32)>,
    shadow_view_proj: Mat4,
    shadow_params: [f32; 4],
    shadow_bound_ptr: usize,
    status_tint: [f32; 4],
    fresnel_rim: [f32; 4],
    death_dissolve: [f32; 4],
    hit_flash: [f32; 4],
}

impl SkinnedMesh {
    /// Uploads `mesh` (with its bind `normals`) for drawing into `format` targets in a single flat colour
    /// ([`SKIN_COLOR`], changeable via [`SkinnedMesh::set_color`]). Refuses a mesh with more than [`MAX_BONES`]
    /// bones, no vertices, non-finite vertex/normal/UV coordinates, out-of-range section or vertex indices, or a
    /// vertex naming a bone it does not have.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        mesh: &SkeletalMesh,
        normals: &[[f32; 3]],
    ) -> Result<SkinnedMesh, String> {
        let shared = Arc::new(SkinnedSharedPipelines::new(device, format));
        Self::new_with_shared_flat(device, shared, mesh, normals)
    }

    /// Uploads `mesh` (with its bind `normals`) in flat colour mode reusing precompiled [`SkinnedSharedPipelines`].
    pub fn new_with_shared_flat(
        device: &wgpu::Device,
        shared: Arc<SkinnedSharedPipelines>,
        mesh: &SkeletalMesh,
        normals: &[[f32; 3]],
    ) -> Result<SkinnedMesh, String> {
        let template = Arc::new(SkinnedTemplateGpu::from_mesh(device, mesh, Some(normals))?);
        Ok(Self::from_shared_template(device, shared, template))
    }

    /// Creates a lightweight [`SkinnedMesh`] instance sharing 100% of `template`'s immutable
    /// bind-pose buffers, index buffer, static UVs, material textures, and material bind groups.
    ///
    /// Allocates ONLY per-instance dynamic GPU buffers (skinned vertex output buffer, bone palette
    /// storage buffer, compute params uniform, draw globals uniform) and their compute/draw bind
    /// groups.
    pub fn from_shared_template(
        device: &wgpu::Device,
        shared_pipelines: Arc<SkinnedSharedPipelines>,
        template: Arc<SkinnedTemplateGpu>,
    ) -> SkinnedMesh {
        let palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin palette"),
            size: (template.bone_count * 64) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned vertices"),
            size: u64::from(template.vertex_count) * OUT_VERTEX_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin params"),
            size: PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let compute_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin compute"),
            layout: &shared_pipelines.compute_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: template.src.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: template.bones.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: palette.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: out.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin globals"),
            layout: &shared_pipelines.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: shared_pipelines.dynamic_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&shared_pipelines.dummy_shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&shared_pipelines.dummy_shadow_sampler),
                },
            ],
        });

        SkinnedMesh {
            template,
            palette,
            out,
            params,
            compute_group,
            globals,
            globals_group,
            shared: shared_pipelines,
            depth: None,
            color: SKIN_COLOR,
            height_fog: None,
            skip_inline_fog: false,
            rim_color: None,
            emissive_scale: 1.0,
            foot_ground_z: None,
            rerez_digistruct: None,
            shadow_view_proj: Mat4::IDENTITY,
            shadow_params: [0.0; 4],
            shadow_bound_ptr: 0,
            status_tint: [0.0; 4],
            fresnel_rim: [0.0; 4],
            death_dissolve: [0.0; 4],
            hit_flash: [0.0; 4],
        }
    }

    /// Binds a live directional sun shadow map and comparison sampler to this mesh's globals bind
    /// group, rebuilding the bind group only when the texture view pointer changes (zero per-frame
    /// GPU allocations after the first bind; **UNVERIFIED**).
    pub fn set_directional_shadow_map(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        let ptr = view as *const wgpu::TextureView as usize;
        if self.shadow_bound_ptr == ptr {
            return;
        }
        self.globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin globals shadow"),
            layout: &self.shared.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.shared.dynamic_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        self.shadow_bound_ptr = ptr;
    }

    /// Updates the directional shadow matrix and parameters `[strength, bias, inv_dim, active]`
    /// written into `Globals` by [`Self::set_view`] / [`Self::set_story_actor_view`].
    pub fn set_directional_shadow(&mut self, shadow_vp: Mat4, shadow_params: [f32; 4]) {
        self.shadow_view_proj = shadow_vp;
        self.shadow_params = shadow_params;
    }

    /// Clones the shared [`Arc<SkinnedTemplateGpu>`] handle backing this mesh so additional
    /// instances can be spawned via [`SkinnedMesh::from_shared_template`] with zero geometry or
    /// texture VRAM duplication.
    pub fn share_template(&self) -> Arc<SkinnedTemplateGpu> {
        Arc::clone(&self.template)
    }

    /// Borrows the shared [`Arc<SkinnedTemplateGpu>`] handle backing this mesh.
    pub fn template(&self) -> &Arc<SkinnedTemplateGpu> {
        &self.template
    }

    /// Uploads `mesh` for flat-shaded drawing with an explicit linear RGB `color`.
    pub fn new_with_color(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        mesh: &SkeletalMesh,
        normals: &[[f32; 3]],
        color: [f32; 3],
    ) -> Result<SkinnedMesh, String> {
        validate_non_negative_rgb(color, "color")?;
        let mut gpu = Self::new(device, format, mesh, normals)?;
        gpu.set_color(color);
        Ok(gpu)
    }

    /// Uploads `mesh` with per-section textured/normal-mapped/emissive materials.
    ///
    /// - `normals`: optional bind-pose normals; when `None`, computed automatically via [`bind_normals`].
    /// - `materials`: indexed by each `SkinSection::material` (matching `SkeletalMesh::materials`). Any section whose
    ///   material index exceeds `materials.len()` falls back to the flat colour ([`SkinnedMesh::set_color`]).
    pub fn new_textured(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialInput],
    ) -> Result<SkinnedMesh, String> {
        let specs: Vec<SkinnedMaterialSpec> = materials.iter().cloned().map(SkinnedMaterialSpec::from).collect();
        Self::new_with_specs(device, queue, format, mesh, normals, &specs)
    }

    /// Uploads `mesh` with extended per-section [`SkinnedMaterialSpec`]s (including live GPU `Master_Gun` paint
    /// parameters, `p_Masks`, `p_Pattern`, tangent-space normal maps, and skinned comic ink contours).
    pub fn new_with_specs(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialSpec],
    ) -> Result<SkinnedMesh, String> {
        let shared = Arc::new(SkinnedSharedPipelines::new(device, format));
        Self::new_with_shared_pipelines(device, queue, shared, mesh, normals, materials)
    }

    /// Uploads `mesh` with extended per-section [`SkinnedMaterialSpec`]s reusing precompiled
    /// [`SkinnedSharedPipelines`] (zero shader/PSO recompilation).
    pub fn new_with_shared_pipelines(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialSpec],
    ) -> Result<SkinnedMesh, String> {
        Self::new_with_shared_pipelines_and_mip_cap(device, queue, shared, mesh, normals, materials, None)
    }

    /// Uploads `mesh` with extended per-section [`SkinnedMaterialSpec`]s reusing precompiled
    /// [`SkinnedSharedPipelines`] and capping uploaded texture mip dimensions to `max_mip_dim` (e.g. `Some(256)`
    /// for `256x112` thumbnails to skip uploading 1024²/2048² mips).
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_shared_pipelines_and_mip_cap(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
        mesh: &SkeletalMesh,
        normals: Option<&[[f32; 3]]>,
        materials: &[SkinnedMaterialSpec],
        max_mip_dim: Option<u32>,
    ) -> Result<SkinnedMesh, String> {
        let template = Arc::new(SkinnedTemplateGpu::from_mesh_with_specs_and_mip_cap(
            device,
            queue,
            &shared,
            mesh,
            normals,
            materials,
            max_mip_dim,
        )?);
        Ok(Self::from_shared_template(device, shared, template))
    }

    /// Returns the shared pipeline bundle backing this mesh.
    pub fn shared_pipelines(&self) -> &Arc<SkinnedSharedPipelines> {
        &self.shared
    }

    /// Replaces the per-section material bind groups (indexed by `SkinSection::material`). Passing an empty slice
    /// reverts every section to the flat global colour (`self.color`).
    pub fn set_section_materials(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        materials: &[SkinnedMaterialInput],
    ) -> Result<(), String> {
        let specs: Vec<SkinnedMaterialSpec> = materials.iter().cloned().map(SkinnedMaterialSpec::from).collect();
        self.set_section_material_specs(device, queue, &specs)
    }

    /// Replaces the per-section material bind groups using extended [`SkinnedMaterialSpec`] inputs (supporting live
    /// GPU `Master_Gun` shading, `p_Masks`, `p_Pattern`, and normal maps with safe 1x1 fallback textures).
    pub fn set_section_material_specs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        materials: &[SkinnedMaterialSpec],
    ) -> Result<(), String> {
        self.set_section_material_specs_with_mip_cap(device, queue, materials, None)
    }

    /// Replaces the per-section material bind groups using extended [`SkinnedMaterialSpec`] inputs with an optional
    /// maximum uploaded mip dimension (`max_mip_dim`, e.g. `Some(256)` for small thumbnails).
    ///
    /// Uses copy-on-write on the underlying [`Arc<SkinnedTemplateGpu>`] so calling this on a mesh
    /// sharing a template leaves all sibling instances immutable while still reusing the immutable
    /// geometry buffers.
    pub fn set_section_material_specs_with_mip_cap(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        materials: &[SkinnedMaterialSpec],
        max_mip_dim: Option<u32>,
    ) -> Result<(), String> {
        let groups = build_material_groups(device, queue, &self.shared, materials, max_mip_dim)?;
        Arc::make_mut(&mut self.template).material_groups = groups;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn make_material_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        mat_sampler: &wgpu::Sampler,
        pattern_sampler: &wgpu::Sampler,
        decal_sampler: &wgpu::Sampler,
        diffuse: &wgpu::TextureView,
        normal: &wgpu::TextureView,
        emissive: &wgpu::TextureView,
        masks: &wgpu::TextureView,
        pattern: &wgpu::TextureView,
        decal: &wgpu::TextureView,
        reflect: &wgpu::TextureView,
        params: &[u8; MATERIAL_BYTES as usize],
    ) -> wgpu::BindGroup {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin material uniform"),
            contents: params,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin material"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(diffuse),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(normal),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(emissive),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(masks),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(pattern),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(decal),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(reflect),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(mat_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(pattern_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(decal_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Number of vertices in this mesh.
    pub fn vertex_count(&self) -> u32 {
        self.template.vertex_count
    }

    pub fn bone_count(&self) -> usize {
        self.template.bone_count
    }

    /// Number of non-empty draw sections recorded for this mesh.
    pub fn section_count(&self) -> usize {
        self.template.sections.len()
    }

    /// Tight bind-pose axis-aligned bounding box in local model space (uu).
    pub fn local_aabb(&self) -> Aabb {
        self.template.local_aabb()
    }

    /// Tight bind-pose bounding sphere `(center, radius)` in local model space (uu).
    pub fn local_bounding_sphere(&self) -> ([f32; 3], f32) {
        self.template.local_bounding_sphere()
    }

    /// Returns `true` if this mesh placed at `world_pos` with uniform `scale` may intersect
    /// `frustum`, expanding the yaw-invariant local bounding sphere by
    /// [`SKINNED_FRUSTUM_ANIM_MARGIN`] (`1.35x`, **UNVERIFIED**) so animated limbs/wings/lids never
    /// false-cull at screen edges.
    pub fn is_visible_in_frustum(
        &self,
        world_pos: [f32; 3],
        scale: f32,
        frustum: &crate::render::Frustum,
    ) -> bool {
        self.template.is_visible_in_frustum(world_pos, scale, frustum)
    }

    /// Returns `true` if this mesh placed by full 3D transform `world_mat` may intersect `frustum`,
    /// expanding the transformed local bounding sphere by [`SKINNED_FRUSTUM_ANIM_MARGIN`] (`1.35x`,
    /// **UNVERIFIED**).
    pub fn is_visible_in_frustum_with_transform(
        &self,
        world_mat: &Mat4,
        frustum: &crate::render::Frustum,
    ) -> bool {
        self.template
            .is_visible_in_frustum_with_transform(world_mat, frustum)
    }

    /// The mesh's internal first-person reverse-Z depth view (populated after [`SkinnedMesh::draw`]), so a second
    /// viewmodel (such as a held 3D weapon) can draw into it via [`SkinnedMesh::draw_into_depth`] and occlude against
    /// this mesh without clearing depth.
    pub fn depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.depth.as_ref().map(|(view, _, _)| view)
    }

    /// Validates and uploads this instance's bone `palette` (one model-space matrix per bone) and
    /// world `place` transform to the GPU without opening a compute pass.
    ///
    /// Pair with [`SkinnedMesh::encode_skin_into_pass`] or [`encode_skin_batch`] to skin many
    /// actors in a single [`wgpu::ComputePass`]. Refuses a palette of another length, or a palette
    /// or placement with a non-finite entry.
    pub fn upload_skin_inputs(
        &self,
        queue: &wgpu::Queue,
        palette: &[Mat4],
        place: &Mat4,
    ) -> Result<(), String> {
        let bone_count = self.template.bone_count;
        if palette.len() != bone_count {
            return Err(format!(
                "a palette of {} matrices for {bone_count} bones",
                palette.len(),
            ));
        }
        if !palette.iter().all(Mat4::is_finite) {
            return Err("a palette matrix is not finite".into());
        }
        if !place.is_finite() {
            return Err("the placement is not finite".into());
        }
        queue.write_buffer(&self.palette, 0, &palette_bytes(palette));
        let mut params = [0u8; PARAMS_BYTES as usize];
        let mut offset = 0usize;
        for col in &place.cols {
            for &v in col {
                params[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
                offset += 4;
            }
        }
        params[64..68].copy_from_slice(&self.template.vertex_count.to_le_bytes());
        queue.write_buffer(&self.params, 0, &params);
        Ok(())
    }

    /// Records this mesh's compute skinning pipeline bind, bind group, and workgroup dispatch into
    /// an existing caller-owned [`wgpu::ComputePass`].
    ///
    /// Call [`SkinnedMesh::upload_skin_inputs`] beforehand. To skin multiple actors in one compute
    /// pass without redundant pipeline re-binds, prefer [`encode_skin_batch`].
    pub fn encode_skin_into_pass<'a>(&'a self, pass: &mut wgpu::ComputePass<'a>) {
        pass.set_pipeline(&self.shared.compute);
        self.encode_skin_dispatch_bound(pass);
    }

    fn encode_skin_dispatch_bound<'a>(&'a self, pass: &mut wgpu::ComputePass<'a>) {
        if self.template.vertex_count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.compute_group, &[]);
        pass.dispatch_workgroups(self.template.vertex_count.div_ceil(WORKGROUP), 1, 1);
    }

    /// Writes the palette (one model-space matrix per bone) and the placement, and records the skinning pass.
    /// Refuses a palette of another length, or a palette or placement with a non-finite entry.
    pub fn skin(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        palette: &[Mat4],
        place: &Mat4,
    ) -> Result<(), String> {
        self.upload_skin_inputs(queue, palette, place)?;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("skin"),
            timestamp_writes: None,
        });
        self.encode_skin_into_pass(&mut pass);
        Ok(())
    }

    fn depth_view(&mut self, device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
        if let Some((view, w, h)) = &self.depth
            && *w == width
            && *h == height
        {
            return view.clone();
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("skin depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        self.depth = Some((view.clone(), width, height));
        view
    }

    /// Records the draw of the skinned vertices over `target` (its colour kept, a freshly cleared reverse-Z depth
    /// buffer stored for optional sharing via [`SkinnedMesh::depth_texture_view`]), seen through `view_proj` and lit
    /// by `lighting`. Call after [`SkinnedMesh::skin`] in the same encoder.
    // The frame's parts, as `crate::render::SceneRenderer::encode` takes them (the same allow there).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        lighting: &Lighting,
    ) {
        if size.0 == 0 || size.1 == 0 {
            self.depth = None;
            return;
        }
        self.set_view(queue, view_proj, lighting);
        let depth = self.depth_view(device, size.0, size.1);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("skin draw"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.draw_in(&mut pass);
    }

    /// Records the draw of the skinned vertices over `target` using an existing reverse-Z `depth` buffer without
    /// clearing it (`LoadOp::Load`, `StoreOp::Store`), so a held 3D weapon shares Maya's arms' cleared first-person
    /// depth buffer and occludes properly against her hands. Call after [`SkinnedMesh::skin`] in the same encoder.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_into_depth(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        view_proj: &Mat4,
        lighting: &Lighting,
    ) {
        self.set_view(queue, view_proj, lighting);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("skin draw into depth"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.draw_in(&mut pass);
    }

    /// The draw's colour, linear RGB ([`SKIN_COLOR`] unless set): used by untextured meshes and any section without
    /// an assigned [`SkinnedMaterialInput`].
    pub fn set_color(&mut self, color: [f32; 3]) {
        self.color = color;
    }

    /// Sets an explicit world height-fog override for this skinned mesh (`None` inherits `lighting.fog`
    /// passed to [`SkinnedMesh::set_view`]; gated on `eye_dist > 140.0` in WGSL so first-person viewmodels
    /// never fog; **UNVERIFIED**).
    pub fn set_height_fog(&mut self, fog: Option<crate::render::FogParams>) {
        self.height_fog = fog;
    }

    /// Enables or disables skipping inline height fog in the skinned fragment shader (`true` when
    /// the fullscreen `HeightFog` pass is active, preventing double-fogging on skinned characters;
    /// `false` by default for standalone inline fog; **UNVERIFIED**).
    pub fn set_skip_inline_fog(&mut self, skip: bool) {
        self.skip_inline_fog = skip;
    }

    /// Returns whether inline height fog is skipped for this skinned mesh.
    pub fn skip_inline_fog(&self) -> bool {
        self.skip_inline_fog
    }

    /// Sets an explicit linear RGB grazing rim colour `[r, g, b, blend_weight]` (`None` inherits
    /// `lighting.rim_color()` or [`DEFAULT_SKINNED_RIM_COLOR`]; **UNVERIFIED**).
    pub fn set_rim_color(&mut self, rim_color: Option<[f32; 4]>) {
        self.rim_color = rim_color.map(|rc| {
            let clean = |v: f32, hi: f32, fb: f32| {
                if v.is_finite() { v.clamp(0.0, hi) } else { fb }
            };
            [
                clean(rc[0], 16.0, DEFAULT_SKINNED_RIM_COLOR[0]),
                clean(rc[1], 16.0, DEFAULT_SKINNED_RIM_COLOR[1]),
                clean(rc[2], 16.0, DEFAULT_SKINNED_RIM_COLOR[2]),
                clean(rc[3], 1.0, 1.0),
            ]
        });
    }

    /// Sets the runtime emissive intensity multiplier (`p_EmissiveScale`, default `1.0`; non-finite or
    /// negative values clamp cleanly to `0.0`; **UNVERIFIED**).
    pub fn set_emissive_scale(&mut self, scale: f32) {
        self.emissive_scale = if scale.is_finite() && scale >= 0.0 {
            scale.min(64.0)
        } else {
            0.0
        };
    }

    /// Enables or disables subtle near-foot grounded ambient-occlusion darkening relative to world
    /// ground surface `ground_z` (`None` disables; **UNVERIFIED**).
    pub fn set_foot_grounding(&mut self, ground_z: Option<f32>) {
        self.foot_ground_z = ground_z.filter(|z| z.is_finite());
    }

    /// Enables or disables the bottom-to-top New-U `Player_ReRez` digistruct materialization clip
    /// `(cutoff_world_z, band_height_uu)` (`None` disables for bit-identical normal shading;
    /// **UNVERIFIED**).
    pub fn set_rerez_digistruct(&mut self, cutoff_and_band: Option<(f32, f32)>) {
        self.rerez_digistruct = cutoff_and_band.filter(|&(z, b)| z.is_finite() && b.is_finite() && b > 0.0);
    }

    /// Sets per-instance elemental status coating `[r, g, b, strength]` (`strength` clamped finite
    /// `0.0..=1.0`, `[0.0; 4]` = neutral / bit-identical; **UNVERIFIED**). Written into `Globals`
    /// on the next [`Self::set_view`] / [`Self::set_story_actor_view`], so pooled actors sharing
    /// an immutable [`SkinnedTemplateGpu`] can change status every frame with zero allocations.
    pub fn set_status_tint(&mut self, status_tint: [f32; 4]) {
        self.status_tint = sanitize_status_vec4(status_tint);
    }

    /// Returns the active per-instance elemental status coating `[r, g, b, strength]`.
    pub fn status_tint(&self) -> [f32; 4] {
        self.status_tint
    }

    /// Sets per-instance Fresnel shield-hit shell `[r, g, b, strength]` (`strength` clamped finite
    /// `0.0..=1.0`, `[0.0; 4]` = neutral / bit-identical; **UNVERIFIED**).
    pub fn set_fresnel_rim(&mut self, fresnel_rim: [f32; 4]) {
        self.fresnel_rim = sanitize_status_vec4(fresnel_rim);
    }

    /// Returns the active per-instance Fresnel shield-hit shell `[r, g, b, strength]`.
    pub fn fresnel_rim(&self) -> [f32; 4] {
        self.fresnel_rim
    }

    /// Sets per-instance procedural elemental death dissolve (`progress_01` clamped finite `0.0..=1.0`,
    /// `edge_rgb` clamped finite `0.0..=16.0` linear RGB; `0.0` = neutral / bit-identical; **UNVERIFIED**).
    /// Written into `Globals` on the next [`Self::set_view`] / [`Self::set_story_actor_view`] with
    /// zero extra bind groups and zero per-frame allocations.
    pub fn set_death_dissolve(&mut self, progress_01: f32, edge_rgb: [f32; 3]) {
        self.death_dissolve = sanitize_dissolve_params(progress_01, edge_rgb);
    }

    /// Returns the active per-instance elemental death dissolve `[edge_r, edge_g, edge_b, progress_01]`.
    pub fn death_dissolve(&self) -> [f32; 4] {
        self.death_dissolve
    }

    /// Sets per-instance transient hit-flash / crit-flash impulse (`alpha_01` clamped finite `0.0..=1.0`,
    /// `tint_rgb` clamped finite `0.0..=16.0` linear RGB; `0.0` = neutral / bit-identical; **UNVERIFIED**).
    /// Written into `Globals` on the next [`Self::set_view`] / [`Self::set_story_actor_view`] with
    /// zero extra bind groups and zero per-frame allocations.
    pub fn set_hit_flash(&mut self, alpha_01: f32, tint_rgb: [f32; 3]) {
        self.hit_flash = sanitize_hit_flash_params(alpha_01, tint_rgb);
    }

    /// Returns the active per-instance transient hit-flash `[tint_r, tint_g, tint_b, alpha_01]`.
    pub fn hit_flash(&self) -> [f32; 4] {
        self.hit_flash
    }

    /// Updates the light-space `light_view_proj` uniform used by [`Self::draw_shadow`].
    pub fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        self.shared
            .set_shadow_caster_view_proj(queue, light_view_proj);
    }

    /// Packs up to `max_lights.min(MAX_DYNAMIC_LIGHTS)` valid finite point/spot lights in caller
    /// priority order and uploads them into the GPU `LightBuffer` bound by this mesh's
    /// [`SkinnedSharedPipelines`] (for standalone meshes like Maya's arms, held weapons, and
    /// podium/Re-Rez Maya; for pooled meshes sharing a [`SkinnedSharedPipelines`], calling
    /// [`SkinnedSharedPipelines::set_dynamic_lights`] once per frame updates all of them together).
    /// Returns the active light count packed.
    ///
    /// Invalid or non-finite lights are sanitized away cleanly with zero panic.
    ///
    /// **Status: UNVERIFIED** clean-room host dynamic lighting upload.
    pub fn set_dynamic_lights(
        &self,
        queue: &wgpu::Queue,
        lights: &[DynamicLight],
        max_lights: usize,
    ) -> usize {
        self.shared.set_dynamic_lights(queue, lights, max_lights)
    }

    /// Writes an already-packed [`LIGHTS_BUFFER_BYTES`]-byte GPU `LightBuffer` directly into this
    /// mesh's bound [`SkinnedSharedPipelines`] dynamic light buffer.
    pub fn write_dynamic_lights_packed(
        &self,
        queue: &wgpu::Queue,
        packed_bytes: &[u8],
        active_count: usize,
    ) {
        self.shared
            .write_dynamic_lights_packed(queue, packed_bytes, active_count);
    }

    /// Number of active dynamic point/spot lights currently uploaded to this mesh's GPU light buffer.
    pub fn dynamic_light_count(&self) -> usize {
        self.shared.dynamic_light_count()
    }

    /// Writes the draw's view-projection, lighting, colour, recovered camera eye, height fog,
    /// and emissive scale, for [`SkinnedMesh::draw_in`] (call before the pass).
    pub fn set_view(&self, queue: &wgpu::Queue, view_proj: &Mat4, lighting: &Lighting) {
        self.write_view(queue, view_proj, lighting, 0.0, false);
    }

    /// Only story actors opt into twilight adaptation and unconditional zero-rim suppression.
    /// Shared pipelines also draw loot, arms, and Re-Rez holograms.
    pub(crate) fn set_story_actor_view(&self, queue: &wgpu::Queue, view_proj: &Mat4, lighting: &Lighting) {
        let blue = lighting.sun[2] + lighting.sky_upper[2];
        let red = lighting.sun[0] + lighting.sky_upper[0];
        // UNVERIFIED transition from neutral daylight to strongly blue illumination.
        let weight = ((0.60 - red / blue.max(1e-4)) / 0.45).clamp(0.0, 1.0);
        self.write_view(
            queue,
            view_proj,
            lighting,
            if blue > 1e-4 { weight } else { 0.0 },
            true,
        );
    }

    fn write_view(
        &self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        lighting: &Lighting,
        twilight: f32,
        is_story_actor: bool,
    ) {
        let effective_fog = self.height_fog.unwrap_or(lighting.fog);
        let packed_fog = pack_skinned_fog_channels(&effective_fog, self.skip_inline_fog);
        let p_col = packed_fog.primary_color;
        let p_start = packed_fog.primary_start;
        let p_end = packed_fog.primary_end;
        let p_max = packed_fog.primary_max_opacity;
        let p_dens = packed_fog.primary_density;
        let p_height = packed_fog.primary_height;
        let p_falloff = packed_fog.primary_falloff;
        let p_ext = packed_fog.primary_extinction;
        let p_slab = packed_fog.primary_is_slab;
        let fog2 = packed_fog.secondary;
        // Reuses the former `RimShader_Color` slot for `raw_ue3_exp` plus optional New-U
        // `Player_ReRez` bottom-to-top digistruct sweep (`cutoff_z`, `band_uu`).
        let (digi_cut_z, digi_band) = self.rerez_digistruct.unwrap_or((0.0f32, 0.0f32));
        let fog_parity_extra = [packed_fog.raw_ue3_exp, digi_cut_z, digi_band, 0.0f32];
        let (eye, has_eye) = match camera_eye_from_view_proj(view_proj) {
            Some(e) => (e, 1.0f32),
            None => ([0.0; 3], 0.0f32),
        };
        let (foot_z, foot_en) = match self.foot_ground_z {
            Some(z) => (z, 1.0f32),
            None => (0.0f32, 0.0f32),
        };

        let clean_nonneg = |v: f32| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
        let clean_finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let clean_twilight = if twilight.is_finite() {
            twilight.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut globals = palette_bytes(std::slice::from_ref(view_proj));
        globals.extend(floats(&[
            clean_finite(lighting.sun_direction[0]),
            clean_finite(lighting.sun_direction[1]),
            clean_finite(lighting.sun_direction[2]),
            p_start,
            clean_nonneg(lighting.sun[0]),
            clean_nonneg(lighting.sun[1]),
            clean_nonneg(lighting.sun[2]),
            p_end,
            clean_nonneg(lighting.sky_upper[0]),
            clean_nonneg(lighting.sky_upper[1]),
            clean_nonneg(lighting.sky_upper[2]),
            p_max,
            clean_nonneg(lighting.sky_lower[0]),
            clean_nonneg(lighting.sky_lower[1]),
            clean_nonneg(lighting.sky_lower[2]),
            p_height,
            clean_nonneg(lighting.exposure),
            p_dens,
            p_falloff,
            packed_fog.inscatter_strength,
            clean_nonneg(self.color[0]),
            clean_nonneg(self.color[1]),
            clean_nonneg(self.color[2]),
            clean_nonneg(self.emissive_scale),
            eye[0],
            eye[1],
            eye[2],
            has_eye,
            p_col[0],
            p_col[1],
            p_col[2],
            p_ext,
            if p_slab { 1.0 } else { 0.0 },
            foot_z,
            foot_en,
            clean_twilight,
            fog2.map_or(0.0, |l| l.color[0]),
            fog2.map_or(0.0, |l| l.color[1]),
            fog2.map_or(0.0, |l| l.color[2]),
            fog2.map_or(0.0, |l| l.max_opacity),
            fog2.map_or(0.0, |l| l.start),
            fog2.map_or(0.0, |l| l.density),
            fog2.map_or(0.0, |l| l.height),
            fog2.map_or(0.0, |l| l.height_falloff),
            fog2.map_or(0.0, |l| if l.is_slab { 1.0 } else { 0.0 }),
            fog2.map_or(0.0, |l| l.extinction_distance),
            if is_story_actor { 1.0 } else { 0.0 },
            packed_fog.skip_inline_fog,
            fog_parity_extra[0],
            fog_parity_extra[1],
            fog_parity_extra[2],
            fog_parity_extra[3],
        ]));
        globals.extend(palette_bytes(std::slice::from_ref(&self.shadow_view_proj)));
        globals.extend(floats(&self.shadow_params));
        globals.extend(floats(&self.status_tint));
        globals.extend(floats(&self.fresnel_rim));
        globals.extend(floats(&self.death_dissolve));
        globals.extend(floats(&self.hit_flash));
        debug_assert_eq!(globals.len(), GLOBALS_BYTES as usize);
        queue.write_buffer(&self.globals, 0, &globals);
    }

    /// Draws this mesh's already-skinned `dst` vertex buffer into a caller-owned depth-only
    /// `Depth32Float` directional shadow render pass (`vs_shadow_skinned`, `CompareFunction::LessEqual`;
    /// **UNVERIFIED**). Call [`Self::skin`] and [`Self::set_shadow_caster_view_proj`] (or
    /// [`SkinnedSharedPipelines::set_shadow_caster_view_proj`]) before opening the pass.
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.template.sections.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shared.shadow_caster_pipeline);
        pass.set_bind_group(0, &self.shared.shadow_caster_group, &[]);
        pass.set_vertex_buffer(0, self.out.slice(..));
        pass.set_index_buffer(self.template.indices.slice(..), wgpu::IndexFormat::Uint32);
        for sec in &self.template.sections {
            pass.draw_indexed(sec.index_start..sec.index_end, 0, 0..1);
        }
    }

    /// Convenience helper that writes `light_view_proj`, opens a depth-only `Depth32Float` shadow
    /// render pass on `depth_view` (`Clear(1.0)` when `clear` is `true`, otherwise `Load`), and
    /// calls [`Self::draw_shadow`].
    pub fn draw_shadow_into(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        depth_view: &wgpu::TextureView,
        light_view_proj: &Mat4,
        clear: bool,
    ) {
        if self.template.sections.is_empty() || !light_view_proj.is_finite() {
            return;
        }
        self.set_shadow_caster_view_proj(queue, light_view_proj);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("skin shadow caster pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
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
        self.draw_shadow(&mut pass);
    }

    /// Draws the skinned vertices section by section into a pass the caller owns, which must have this mesh's target
    /// format and a [`DEPTH_FORMAT`] depth attachment (the scene pass of `crate::render::SceneRenderer::encode_with`
    /// does). Call after [`SkinnedMesh::skin`] and [`SkinnedMesh::set_view`], before the pass begins.
    pub fn draw_in(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.template.sections.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shared.draw);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_vertex_buffer(0, self.out.slice(..));
        pass.set_vertex_buffer(1, self.template.uvs.slice(..));
        pass.set_index_buffer(self.template.indices.slice(..), wgpu::IndexFormat::Uint32);
        for sec in &self.template.sections {
            let mat_group = self
                .template
                .material_groups
                .get(sec.material)
                .unwrap_or(&self.shared.default_material_group);
            pass.set_bind_group(1, mat_group, &[]);
            pass.draw_indexed(sec.index_start..sec.index_end, 0, 0..1);
        }
    }

    /// Reads the currently skinned vertex positions out of `self.out` without dispatching a new
    /// compute pass (blocking). For tests verifying [`encode_skin_batch`].
    #[cfg(test)]
    fn read_back_current_vertices(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Vec<[f32; 3]>, String> {
        let bytes = u64::from(self.template.vertex_count) * OUT_VERTEX_BYTES;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin readback current"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("skin readback current"),
        });
        encoder.copy_buffer_to_buffer(&self.out, 0, &readback, 0, bytes);
        queue.submit([encoder.finish()]);
        Self::map_readback_positions(device, &readback)
    }

    fn map_readback_positions(
        device: &wgpu::Device,
        readback: &wgpu::Buffer,
    ) -> Result<Vec<[f32; 3]>, String> {
        let slice = readback.slice(..);
        // wgpu wants a Send callback; a Mutex in an Arc carries the outcome back to this thread.
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(r);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        match mapped
            .lock()
            .map_err(|_| "the readback callback panicked")?
            .take()
        {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the readback buffer was not mapped".into()),
        }
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let out = data
            .chunks_exact(OUT_VERTEX_BYTES as usize)
            .map(|v| {
                let f = |k: usize| f32::from_le_bytes([v[k], v[k + 1], v[k + 2], v[k + 3]]);
                [f(0), f(4), f(8)]
            })
            .collect();
        drop(data);
        readback.unmap();
        Ok(out)
    }

    /// Skins with `palette` and `place` and reads the skinned positions back (blocking): one `[x, y, z]` per vertex.
    /// For tests.
    pub fn read_back(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        palette: &[Mat4],
        place: &Mat4,
    ) -> Result<Vec<[f32; 3]>, String> {
        let bytes = u64::from(self.template.vertex_count) * OUT_VERTEX_BYTES;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin readback"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("skin readback"),
        });
        self.skin(queue, &mut encoder, palette, place)?;
        encoder.copy_buffer_to_buffer(&self.out, 0, &readback, 0, bytes);
        queue.submit([encoder.finish()]);
        Self::map_readback_positions(device, &readback)
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod sampler_tests {
    use super::*;

    #[test]
    fn skinned_address_samplers_enable_16x_anisotropic_filtering_with_linear_mips() {
        assert_eq!(SKINNED_SAMPLER_ANISOTROPY_CLAMP, 16);
        assert!(SKINNED_SAMPLER_ANISOTROPY_CLAMP > 1);
        assert_eq!(GLOBALS_BYTES, 416);
        assert_eq!(GLOBALS_BYTES % 16, 0);
        assert_eq!(MATERIAL_BYTES, 432);
        assert_eq!(MATERIAL_BYTES % 16, 0);
        assert_eq!(SHADOW_CASTER_BYTES, 64);
        assert_eq!(SHADOW_CASTER_BYTES % 16, 0);
        assert_eq!(DEFAULT_SKINNED_RIM_COLOR, [0.55, 0.72, 0.96, 1.0]);
        assert!((SKINNED_HEIGHT_FOG_MIN_DIST_UU - 140.0).abs() < 1e-6);
        let modes = [TexAddressMode::Wrap, TexAddressMode::Clamp, TexAddressMode::Mirror];
        for u in modes {
            for v in modes {
                let desc = address_sampler_descriptor(u, v);
                assert_eq!(desc.anisotropy_clamp, SKINNED_SAMPLER_ANISOTROPY_CLAMP);
                assert_eq!(desc.mag_filter, wgpu::FilterMode::Linear);
                assert_eq!(desc.min_filter, wgpu::FilterMode::Linear);
                assert_eq!(desc.mipmap_filter, wgpu::MipmapFilterMode::Linear);
            }
        }
    }

    #[test]
    fn skin_material_status_tint_and_fresnel_rim_default_zero_and_pack_aligned() {
        let default_spec = SkinnedMaterialSpec::default();
        assert_eq!(default_spec.status_tint, [0.0; 4]);
        assert_eq!(default_spec.fresnel_rim, [0.0; 4]);

        let white_rgb = [1.0; 3];
        let zero_rgb = [0.0; 3];
        let no_clip = -1.0f32;
        let zero_flags = [0.0; 4];
        let zero_f = 0.0f32;
        let spec_pow = 16.0f32;
        let slag_status = [0.62, 0.10, 0.96, 0.85];
        let shield_fresnel = [0.10, 0.85, 1.20, 0.60];
        let bytes = pack_material_uniform_full(
            white_rgb,
            zero_rgb,
            no_clip,
            zero_flags,
            None,
            false,
            false,
            false,
            false,
            false,
            zero_f,
            zero_f,
            spec_pow,
            zero_f,
            zero_f,
            slag_status,
            shield_fresnel,
        );
        let read_f = |word: usize| -> f32 {
            f32::from_le_bytes(bytes[word * 4..(word + 1) * 4].try_into().unwrap())
        };
        // Row 25 (words 100..104) = status_tint, Row 26 (words 104..108) = fresnel_rim.
        assert_eq!([read_f(100), read_f(101), read_f(102), read_f(103)], slag_status);
        assert_eq!([read_f(104), read_f(105), read_f(106), read_f(107)], shield_fresnel);

        // Sanitization clamps negative/NaN/Inf and >1.0 strengths cleanly.
        let sanitized = sanitize_status_vec4([f32::NAN, -2.0, f32::INFINITY, 2.5]);
        assert_eq!(sanitized, [0.0, 0.0, 0.0, 1.0]);
        assert!(validate_status_vec4([0.5, 0.2, 0.8, 1.0], "ok").is_ok());
        assert!(validate_status_vec4([0.5, 0.2, 0.8, 1.5], "hi").is_err());
        assert!(validate_status_vec4([-0.1, 0.2, 0.8, 0.5], "neg").is_err());
        assert!(validate_status_vec4([f32::NAN, 0.2, 0.8, 0.5], "nan").is_err());
        assert!(SHADOW_CASTER_SHADER.contains("fn vs_shadow_skinned"));
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn skinned_mesh_supports_scene_hdr_format_and_fog_rim_emissive_setters() {
        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            panic!("no headless GPU adapter available");
        };
        let bones = vec![ow_assets::skeletal::Bone::new(
            "Root",
            None,
            ow_assets::skeletal::BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        )];
        let vertices = vec![
            ow_assets::skeletal::SkinVertex::new(
                [-10.0, 0.0, -10.0],
                [0.0, 0.0],
                0,
                vec![ow_assets::skeletal::Influence::new(0, 1.0)],
            ),
            ow_assets::skeletal::SkinVertex::new(
                [10.0, 0.0, -10.0],
                [1.0, 0.0],
                1,
                vec![ow_assets::skeletal::Influence::new(0, 1.0)],
            ),
            ow_assets::skeletal::SkinVertex::new(
                [0.0, 0.0, 10.0],
                [0.5, 1.0],
                2,
                vec![ow_assets::skeletal::Influence::new(0, 1.0)],
            ),
        ];
        let mesh = SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2],
            vec![ow_assets::skeletal::SkinSection::new(0, 0, 1)],
            vec!["Mat0".into()],
        );
        let mut skinned = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            crate::render::SCENE_HDR_FORMAT,
            &mesh,
            None,
            &[SkinnedMaterialSpec::flat([0.4, 0.5, 0.6])],
        )
        .expect("SkinnedMesh targeting SCENE_HDR_FORMAT");

        let mut fog = crate::render::FogParams::disabled();
        fog.max_opacity = 0.85;
        fog.density = 0.0005;
        fog.start = 200.0;
        fog.color = [0.6, 0.75, 0.9];
        skinned.set_height_fog(Some(fog));
        skinned.set_rim_color(Some([0.45, 0.72, 1.0, 0.75]));
        skinned.set_emissive_scale(2.5);
        skinned.set_foot_grounding(Some(0.0));

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hdr skin target"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::SCENE_HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("hdr skin draw"),
        });
        skinned
            .skin(&queue, &mut encoder, &[Mat4::IDENTITY], &Mat4::IDENTITY)
            .unwrap();
        skinned.draw(
            &device,
            &queue,
            &mut encoder,
            &view,
            (32, 32),
            &Mat4::IDENTITY,
            &Lighting::viewer(),
        );
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        assert!(errors.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod bc_upload_tests {
    use super::*;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    fn synthetic_bc_texture(
        name: &str,
        pixel_format: &str,
        block_bytes: u32,
        sizes: &[(u32, u32)],
    ) -> CompressedTextureAsset {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname(pixel_format, 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[sizes.len() as u32]));
        for &(w, h) in sizes {
            let bytes = w.div_ceil(4) * h.div_ceil(4) * block_bytes;
            payload.extend(words(&[0, bytes, bytes, 0]));
            // Valid BC1/BC3 block bytes (opaque white blocks).
            payload.extend(std::iter::repeat_n(0xffu8, bytes as usize));
            payload.extend(words(&[w, h]));
        }
        b.add_export(class, name, payload);
        let pkg = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
        match ow_assets::texture::read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, std::path::Path::new("."))
            .unwrap()
        {
            GpuTexture::Compressed(c) => c,
            other => panic!("expected CompressedTextureAsset, got {other:?}"),
        }
    }

    #[test]
    fn wgpu_bc_format_maps_bc1_and_bc3_for_srgb_and_linear() {
        assert_eq!(
            wgpu_bc_format(CompressedFormat::Bc1, true),
            Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb)
        );
        assert_eq!(
            wgpu_bc_format(CompressedFormat::Bc1, false),
            Some(wgpu::TextureFormat::Bc1RgbaUnorm)
        );
        assert_eq!(
            wgpu_bc_format(CompressedFormat::Bc3, true),
            Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb)
        );
        assert_eq!(
            wgpu_bc_format(CompressedFormat::Bc3, false),
            Some(wgpu::TextureFormat::Bc3RgbaUnorm)
        );
    }

    #[test]
    fn bc_usable_mip_chain_stops_at_4x4_aligned_mips_and_rejects_unaligned_top_mip() {
        let sq = synthetic_bc_texture(
            "SquareBc1",
            "PF_DXT1",
            8,
            &[(32, 32), (16, 16), (8, 8), (4, 4), (2, 2), (1, 1)],
        );
        // Full chain keeps 32, 16, 8, 4 and stops before 2x2 / 1x1.
        let chain = bc_usable_mip_chain(&sq, 4096);
        let dims: Vec<(u32, u32)> = chain.iter().map(|&i| (sq.mips[i].width, sq.mips[i].height)).collect();
        assert_eq!(dims, vec![(32, 32), (16, 16), (8, 8), (4, 4)]);

        // Capped at 16 skips 32x32 and keeps 16, 8, 4.
        let capped = bc_usable_mip_chain(&sq, 16);
        let capped_dims: Vec<(u32, u32)> = capped.iter().map(|&i| (sq.mips[i].width, sq.mips[i].height)).collect();
        assert_eq!(capped_dims, vec![(16, 16), (8, 8), (4, 4)]);

        // Rectangular 2:1 chain (like 8192x4096 UHD weapon atlas) stops at 8x4 before 4x2.
        let rect = synthetic_bc_texture(
            "RectBc3",
            "PF_DXT5",
            16,
            &[(64, 32), (32, 16), (16, 8), (8, 4), (4, 2), (2, 1)],
        );
        let rchain = bc_usable_mip_chain(&rect, 4096);
        let rdims: Vec<(u32, u32)> = rchain.iter().map(|&i| (rect.mips[i].width, rect.mips[i].height)).collect();
        assert_eq!(rdims, vec![(64, 32), (32, 16), (16, 8), (8, 4)]);

        // Unaligned top mip returns empty so upload_gpu_texture falls back cleanly to RGBA8.
        let unaligned = synthetic_bc_texture("Unaligned", "PF_DXT1", 8, &[(10, 10), (5, 5)]);
        assert!(bc_usable_mip_chain(&unaligned, 4096).is_empty());
    }

    fn headless_device(request_bc: bool) -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })?;
        let mut required_features = wgpu::Features::empty();
        if request_bc && adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        }
        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
            ..Default::default()
        }))
        .ok()?;
        let errors = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn simple_quad_mesh() -> SkeletalMesh {
        let bones = vec![Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]))];
        let vertices = vec![
            SkinVertex::new([-10.0, 0.0, -10.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([10.0, 0.0, -10.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([10.0, 0.0, 10.0], [1.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([-10.0, 0.0, 10.0], [0.0, 1.0], 3, vec![Influence::new(0, 1.0)]),
        ];
        SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["Mat0".into()],
        )
    }

    /// Headless GPU proof: native BC1/BC3 upload (`srgb = true` & `srgb = false`, mip chains down to 4x4 with
    /// trailing 2x2/1x1 truncated cleanly), `SkinnedMesh` draw with compressed materials, and no-BC RGBA8 fallback
    /// all succeed with 0 `wgpu` validation errors.
    #[test]
    #[ignore]
    fn bc1_and_bc3_native_upload_and_draw_have_zero_validation_errors() {
        let Some((device, queue, errors)) = headless_device(true) else {
            panic!("no headless GPU adapter available");
        };
        let bc1_diff = synthetic_bc_texture(
            "Bc1Diff",
            "PF_DXT1",
            8,
            &[(64, 32), (32, 16), (16, 8), (8, 4), (4, 2), (2, 1), (1, 1)],
        );
        let bc1_norm = synthetic_bc_texture(
            "Bc1Norm",
            "PF_DXT1",
            8,
            &[(32, 32), (16, 16), (8, 8), (4, 4), (2, 2), (1, 1)],
        );
        let bc3_emis = synthetic_bc_texture(
            "Bc3Emis",
            "PF_DXT5",
            16,
            &[(32, 32), (16, 16), (8, 8), (4, 4), (2, 2), (1, 1)],
        );
        let bc3_masks = synthetic_bc_texture(
            "Bc3Masks",
            "PF_DXT5",
            16,
            &[(32, 32), (16, 16), (8, 8), (4, 4)],
        );
        let unaligned_bc1 = synthetic_bc_texture("UnalignedBc1", "PF_DXT1", 8, &[(6, 6), (3, 3)]);

        assert!(
            device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            "expected adapter on this runner to support TEXTURE_COMPRESSION_BC"
        );

        // Direct upload_gpu_texture checks for BC1/BC3 in both sRGB and linear, plus unaligned fallback.
        assert!(upload_gpu_texture(&device, &queue, "bc1 srgb", &GpuTexture::Compressed(bc1_diff.clone()), true, None).is_some());
        assert!(upload_gpu_texture(&device, &queue, "bc1 lin", &GpuTexture::Compressed(bc1_norm.clone()), false, None).is_some());
        assert!(upload_gpu_texture(&device, &queue, "bc3 srgb", &GpuTexture::Compressed(bc3_emis.clone()), true, None).is_some());
        assert!(upload_gpu_texture(&device, &queue, "bc3 lin", &GpuTexture::Compressed(bc3_masks.clone()), false, None).is_some());
        assert!(upload_gpu_texture(&device, &queue, "unaligned fb", &GpuTexture::Compressed(unaligned_bc1), true, None).is_some());

        // Full SkinnedMesh upload + skin + draw with compressed BC1/BC3 materials.
        let mesh = simple_quad_mesh();
        let spec = SkinnedMaterialSpec::flat([0.5, 0.5, 0.5])
            .with_compressed_diffuse(Some(bc1_diff.clone()))
            .with_compressed_normal(Some(bc1_norm))
            .with_compressed_emissive(Some(bc3_emis))
            .with_compressed_masks(Some(bc3_masks));
        let mut skinned = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &mesh,
            None,
            &[spec],
        )
        .expect("SkinnedMesh with BC1/BC3 specs");

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bc skin target"),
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
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bc skin draw"),
        });
        skinned
            .skin(&queue, &mut encoder, &[Mat4::IDENTITY], &Mat4::IDENTITY)
            .unwrap();
        skinned.draw(
            &device,
            &queue,
            &mut encoder,
            &view,
            (64, 64),
            &Mat4::IDENTITY,
            &Lighting::viewer(),
        );
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let recorded = errors.lock().unwrap();
        assert!(
            recorded.is_empty(),
            "unexpected wgpu validation errors during BC1/BC3 upload/draw: {recorded:?}"
        );

        // Also verify fallback on a device created WITHOUT TEXTURE_COMPRESSION_BC.
        let (fb_device, fb_queue, fb_errors) = headless_device(false).expect("fallback device");
        assert!(!fb_device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC));
        assert!(upload_gpu_texture(&fb_device, &fb_queue, "no-bc fallback", &GpuTexture::Compressed(bc1_diff), true, None).is_some());
        fb_queue.submit([]);
        fb_device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let fb_recorded = fb_errors.lock().unwrap();
        assert!(
            fb_recorded.is_empty(),
            "unexpected wgpu validation errors during no-BC fallback: {fb_recorded:?}"
        );
    }
}

#[cfg(test)]
pub(crate) mod sky_balance_tests {
    use super::*;
    use crate::frame::ToEngine;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
    use ow_core::units::Rotator;

    fn paint_quad() -> SkeletalMesh {
        // Synthetic quad in YZ plane at X = 0 facing -X toward camera at origin looking along +X.
        let bones = vec![Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        )];
        let inf = vec![Influence::new(0, 1.0)];
        let vertices = vec![
            SkinVertex::new([0.0, -24.0, -24.0], [0.0, 1.0], 0, inf.clone()),
            SkinVertex::new([0.0, 24.0, -24.0], [1.0, 1.0], 1, inf.clone()),
            SkinVertex::new([0.0, 24.0, 24.0], [1.0, 0.0], 2, inf.clone()),
            SkinVertex::new([0.0, -24.0, 24.0], [0.0, 0.0], 3, inf),
        ];
        SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["SynthGreyMat".into()],
        )
    }

    /// The production HDR, reverse-Z and resolve passes at arbitrary size, including the blue midtone curve.
    pub(crate) fn resolved_frame_sized(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        vp: &Mat4,
        blue_mid: f32,
        clear: wgpu::Color,
        depth: f32,
        mut draw: impl FnMut(&mut wgpu::RenderPass<'_>),
    ) -> Vec<u8> {
        use crate::postprocess::{PostProcessConfig, PostProcessPass};
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut post = PostProcessPass::new(device, queue, format).unwrap();
        *post.config_mut() = PostProcessConfig::hdr(crate::lighting::PostProcessSettings {
            mid_tones: [1.0, 1.0, blue_mid],
            bloom_scale: 0.4,
            ..Default::default()
        });
        let (color, z) = post.begin_scene(device, size.0, size.1);
        crate::anim::arms::capture_with(device, queue, format, size, &mut |encoder, target| {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(clear),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &z,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(depth),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                draw(&mut pass);
            }
            post.encode_resolve(device, queue, encoder, target, size, vp, crate::camera::NEAR);
            Ok(())
        })
        .unwrap()
    }

    /// The production HDR, reverse-Z and resolve passes, including the blue midtone curve.
    pub(crate) fn resolved_frame(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vp: &Mat4,
        blue_mid: f32,
        clear: wgpu::Color,
        depth: f32,
        draw: impl FnMut(&mut wgpu::RenderPass<'_>),
    ) -> Vec<u8> {
        resolved_frame_sized(device, queue, (64, 64), vp, blue_mid, clear, depth, draw)
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn story_twilight_textured_hdr_grade_and_shared_view_isolation() {
        use crate::story_actors::*;
        let (device, queue, errors) = super::tests::headless().expect("headless GPU");
        let mesh = paint_quad();
        // Invented sRGB paint, grey hide and charcoal swatches. Each spans a wide UV band.
        let pixels: Vec<u8> = [[231u8, 211, 108, 255], [155, 155, 155, 255], [46, 46, 46, 255]]
            .into_iter()
            .flat_map(|p| p.repeat(8))
            .collect();
        let spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(rgba_to_gpu_texture("paint", 24, 1, &pixels, 32))
            .with_ink_strength(STORY_ACTOR_INK_STRENGTH)
            .with_rim_strength(STORY_ACTOR_RIM_STRENGTH)
            .with_specular_intensity(STORY_ACTOR_SPECULAR_INTENSITY)
            .with_specular_power(STORY_ACTOR_SPECULAR_POWER);
        let gpu = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            crate::render::SCENE_HDR_FORMAT,
            &mesh,
            Some(&[[-0.65, 0.76, 0.0]; 4]),
            &[spec],
        )
        .unwrap();
        let place = Placement::new([300.0, 0.0, 0.0], Rotator::default(), 6.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(64, 64)
            .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.skin(&queue, &mut encoder, &[Mat4::IDENTITY], &place).unwrap();
        queue.submit([encoder.finish()]);

        let mut fog =
            crate::render::FogParams::height_fog([0.13, 0.39, 2.6], 0.0, 0.0002, 50.0, 0.001, 0.9, 0.2);
        fog.is_slab = true;
        let twilight = Lighting {
            sun_direction: [-0.6, -0.38, 0.7],
            sun: [0.2, 0.7, 2.2],
            sky_upper: [0.01, 0.17, 0.85],
            sky_lower: [0.02, 0.05, 0.16],
            exposure: 1.0 / 3.05,
            fog,
        }
        .with_rim_color(Some([0.46, 0.58, 0.82]));
        let render = |lighting: &Lighting, story: bool, blue_mid: f32| {
            if story {
                gpu.set_story_actor_view(&queue, &vp, lighting);
            } else {
                gpu.set_view(&queue, &vp, lighting);
            }
            let frame = resolved_frame(&device, &queue, &vp, blue_mid, wgpu::Color::BLACK, 0.0, |pass| {
                gpu.draw_in(pass)
            });
            [17, 32, 47].map(|x: usize| {
                let i = (32 * 64 + x) * 4;
                [frame[i], frame[i + 1], frame[i + 2]]
            })
        };
        let shared = render(&twilight, false, 0.8);
        let actor = render(&twilight, true, 0.8);
        let clear = twilight.with_fog(crate::render::FogParams::disabled());
        let dry = render(&clear, true, 0.8);
        let shared_dry = render(&clear, false, 0.8);
        let daylight = Lighting::viewer().with_rim_color(Some([0.75; 3]));
        let day = render(&daylight, true, 1.0);
        eprintln!("shared {shared:?}, story {actor:?}, daylight {day:?}");
        eprintln!("without fog: shared {shared_dry:?}, story {dry:?}");
        assert_eq!(shared, render(&twilight, false, 0.8));
        assert!(
            shared[2][2] > shared_dry[2][2] + 40,
            "blue haze must affect dark paint"
        );
        assert!(actor[2][2] < shared[2][2] && actor[2][2] > dry[2][2]);
        assert_ne!(dry, shared_dry, "reflected light must adapt independently of fog");
        assert_eq!(day, render(&daylight, false, 1.0));
        assert!(day[1][0].abs_diff(day[1][2]) <= 1 && day[0][0] > day[0][2]);
        let mut lumas = [0.0f32; 3];
        let mut hues = [0.0f32; 3];
        for (i, pixel) in actor.into_iter().enumerate() {
            let [r, g, b] = pixel.map(f32::from);
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let saturation = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let hue = if i == 0 && g >= b && b >= r && (g - r) > 0.0 {
                // With lifted twilight fill `vec3(0.92, 0.98, 1.12)` (Order #5), warm yellow paint
                // reads warmer near neutral-cool (`G >= B >= R`) instead of crushing deep cobalt.
                120.0 + 60.0 * (b - r) / (g - r)
            } else {
                assert!(b > g && g > r, "{pixel:?}");
                240.0 - 60.0 * (g - r) / (b - r)
            };
            lumas[i] = luma;
            hues[i] = hue;
            let fmt = |x: f32, places| ow_core::fmt::fmt_f(f64::from(x), places);
            eprintln!(
                "swatch {i}: H={} S={} Y={}",
                fmt(hue, 1),
                fmt(saturation, 3),
                fmt(luma, 1)
            );
            if i == 0 {
                assert!(
                    saturation <= 0.60 && (65.0..=88.0).contains(&luma),
                    "Claptrap yellow panel out of target range: H={hue} S={saturation} Y={luma} pixel={pixel:?}"
                );
            } else if i == 1 {
                assert!(
                    (205.0..=222.0).contains(&hue) && saturation <= 0.60,
                    "grey hide out of target range: H={hue} S={saturation} pixel={pixel:?}"
                );
            }
            assert!(saturation <= 0.62);
        }
        assert!(
            lumas[0] - lumas[2] >= 8.0 && hues[0] < hues[2],
            "Claptrap yellow must stay measurably brighter (dY >= 8) and warmer than charcoal trim: Y={lumas:?} H={hues:?}"
        );
        let dry_luma = |p: [u8; 3]| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
        assert!(
            dry_luma(dry[0]) - dry_luma(dry[2]) >= 15.0,
            "close-up (no-fog) yellow panel must stay well brighter than charcoal trim: dry={dry:?}"
        );
        assert!(actor[0][0] > actor[2][0] && actor[1][1] > actor[2][1]);
        assert!(errors.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn master_creature_knuckle_dragger_zone_b_amber_survives_glacial_twilight_gpu() {
        use crate::story_actors::{
            STORY_ACTOR_INK_STRENGTH, STORY_ACTOR_RIM_STRENGTH, STORY_ACTOR_SPECULAR_INTENSITY,
            STORY_ACTOR_SPECULAR_POWER, rgba_to_gpu_texture,
        };

        let (device, queue, errors) = super::tests::headless().expect("headless GPU");
        let mesh = paint_quad();
        let place = Placement::new([300.0, 0.0, 0.0], Rotator::default(), 6.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(64, 64)
            .unwrap();

        let make_horiz_masks = |left_px: [u8; 4], right_px: [u8; 4]| -> GpuTexture {
            let mut rgba = Vec::with_capacity(8 * 4 * 4);
            for _y in 0..4 {
                for x in 0..8 {
                    rgba.extend_from_slice(if x < 4 { &left_px } else { &right_px });
                }
            }
            rgba_to_gpu_texture("synth_kd_masks", 8, 4, &rgba, 16).expect("masks GpuTexture")
        };
        let make_solid = |label: &str, px: [u8; 4]| -> GpuTexture {
            let rgba: Vec<u8> = std::iter::repeat_n(px, 4 * 4).flatten().collect();
            rgba_to_gpu_texture(label, 4, 4, &rgba, 16).expect("solid GpuTexture")
        };

        // Sun-facing creature fur swatch under Glacial_P twilight + Scene_MidTones = [1.0, 1.0, 0.8].
        let twilight = Lighting {
            sun_direction: [-0.6, -0.38, 0.7],
            sun: [0.2, 0.7, 2.2],
            sky_upper: [0.01, 0.17, 0.85],
            sky_lower: [0.02, 0.05, 0.16],
            exposure: 1.0 / 3.05,
            fog: crate::render::FogParams::disabled(),
        }
        .with_rim_color(Some([0.46, 0.58, 0.82]));

        let diff_fur = make_solid("synth_kd_fur_dif", [165, 165, 165, 255]);
        let masks_zone_b = make_horiz_masks([0, 0, 0, 255], [0, 255, 0, 255]);
        let masks_zone_a = make_horiz_masks([0, 0, 0, 255], [255, 0, 0, 255]);

        let kd_mg = MasterGunGpuParams {
            enabled: true,
            d_color: [0.05, 0.05, 0.05],
            midtone_a: [0.25, 0.35, 0.70],
            hilight_a: [0.35, 0.45, 0.80],
            shadow_a: [0.06, 0.08, 0.16],
            midtone_b: [1.460, 0.917, 0.298],
            hilight_b: [1.65, 1.10, 0.42],
            shadow_b: [0.04, 0.03, 0.02],
            midtone_c: [0.45, 0.25, 0.08],
            hilight_c: [0.55, 0.35, 0.14],
            shadow_c: [0.10, 0.06, 0.02],
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            reflect_channel_scale: [0.0; 3],
            reflect_color_scale: 0.0,
            detail_channel: 3,
            diffuse_scale: 1.0,
            ..MasterGunGpuParams::default()
        };

        let render_center = |masks: GpuTexture, mg: MasterGunGpuParams| -> [u8; 3] {
            let spec = SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(diff_fur.clone()))
                .with_gpu_masks(Some(masks))
                .with_master_gun(Some(mg))
                .with_masks_horizontal_split(true)
                .with_masks_srgb(true)
                .with_ink_strength(STORY_ACTOR_INK_STRENGTH)
                .with_rim_strength(STORY_ACTOR_RIM_STRENGTH)
                .with_specular_intensity(STORY_ACTOR_SPECULAR_INTENSITY)
                .with_specular_power(STORY_ACTOR_SPECULAR_POWER);
            let gpu = SkinnedMesh::new_with_specs(
                &device,
                &queue,
                crate::render::SCENE_HDR_FORMAT,
                &mesh,
                Some(&[[-0.6, -0.38, 0.7]; 4]),
                &[spec],
            )
            .unwrap();
            let mut encoder = device.create_command_encoder(&Default::default());
            gpu.skin(&queue, &mut encoder, &[Mat4::IDENTITY], &place).unwrap();
            queue.submit([encoder.finish()]);
            gpu.set_story_actor_view(&queue, &vp, &twilight);
            let frame = resolved_frame(&device, &queue, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
                gpu.draw_in(pass)
            });
            let i = (32 * 64 + 32) * 4;
            [frame[i], frame[i + 1], frame[i + 2]]
        };

        let zone_b_amber = render_center(masks_zone_b.clone(), kd_mg);
        let zone_a_slate = render_center(masks_zone_a, kd_mg);
        let white_fur = render_center(
            masks_zone_b,
            MasterGunGpuParams {
                midtone_b: [0.98, 0.98, 1.00],
                hilight_b: [1.05, 1.05, 1.08],
                ..kd_mg
            },
        );
        eprintln!(
            "Glacial twilight Master_Creature (Scene_MidTones blue=0.8): KD Zone B amber={zone_b_amber:?}, Zone A slate={zone_a_slate:?}, Bullymong white fur={white_fur:?}"
        );

        // Zone B golden amber must retain genuine warm amber R > G > B separation even under
        // Glacial twilight + Scene_MidTones=[1.0, 1.0, 0.8] (not crushed to monochrome blue).
        assert!(
            zone_b_amber[0] >= 90 && zone_b_amber[0] > zone_b_amber[1] && zone_b_amber[1] > zone_b_amber[2],
            "Knuckle Dragger Zone B must preserve warm golden-amber R > G > B under Glacial twilight, got {zone_b_amber:?}"
        );
        let amber_warmth = i32::from(zone_b_amber[0]) - i32::from(zone_b_amber[2]);
        let slate_warmth = i32::from(zone_a_slate[0]) - i32::from(zone_a_slate[2]);
        assert!(
            amber_warmth > slate_warmth + 40,
            "Zone B amber must separate strongly warmer than Zone A slate hide: amber={zone_b_amber:?} slate={zone_a_slate:?}"
        );
        let white_y = 0.2126 * f32::from(white_fur[0])
            + 0.7152 * f32::from(white_fur[1])
            + 0.0722 * f32::from(white_fur[2]);
        assert!(
            white_y >= 88.0,
            "Bullymong snow-white fur must remain bright under Glacial twilight, got {white_fur:?} (Y={white_y})"
        );
        assert!(errors.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn distant_story_actor_height_fog_stays_rich_and_preserves_claptrap_and_amber_gpu() {
        use crate::story_actors::{
            STORY_ACTOR_INK_STRENGTH, STORY_ACTOR_RIM_STRENGTH, STORY_ACTOR_SPECULAR_INTENSITY,
            STORY_ACTOR_SPECULAR_POWER, rgba_to_gpu_texture,
        };

        let (device, queue, errors) = super::tests::headless().expect("headless GPU");
        let mesh = paint_quad();
        let make_solid = |label: &str, px: [u8; 4]| -> GpuTexture {
            let rgba: Vec<u8> = std::iter::repeat_n(px, 4 * 4).flatten().collect();
            rgba_to_gpu_texture(label, 4, 4, &rgba, 16).expect("solid GpuTexture")
        };
        let make_horiz_masks = |left_px: [u8; 4], right_px: [u8; 4]| -> GpuTexture {
            let mut rgba = Vec::with_capacity(8 * 4 * 4);
            for _y in 0..4 {
                for x in 0..8 {
                    rgba.extend_from_slice(if x < 4 { &left_px } else { &right_px });
                }
            }
            rgba_to_gpu_texture("synth_distant_masks", 8, 4, &rgba, 16).expect("masks GpuTexture")
        };

        // Synthetic arctic twilight HeightFog deep below slab ceiling (Z = 4800 << Height = 8500)
        // with StartDistance = 0 and horizon HDR blue boost matching live glacial calibration.
        let mut fog =
            crate::render::FogParams::height_fog([0.13, 0.39, 2.60], 0.0, 0.0002, 8_500.0, 0.001, 0.92, 0.2);
        fog.is_slab = true;
        let twilight = Lighting {
            sun_direction: [-0.6, -0.38, 0.7],
            sun: [0.2, 0.7, 2.2],
            sky_upper: [0.01, 0.17, 0.85],
            sky_lower: [0.02, 0.05, 0.16],
            exposure: 1.0 / 3.05,
            fog,
        }
        .with_rim_color(Some([0.46, 0.58, 0.82]));

        let eye = [0.0f32, 0.0, 4_800.0];
        let vp = crate::camera::FlyCamera::at(eye, Rotator::default())
            .view_projection(64, 64)
            .unwrap();
        let luma = |p: [u8; 3]| {
            0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
        };

        let render_at = |dist: f32, normal: [f32; 3], spec: SkinnedMaterialSpec| -> [u8; 3] {
            let gpu = SkinnedMesh::new_with_specs(
                &device,
                &queue,
                crate::render::SCENE_HDR_FORMAT,
                &mesh,
                Some(&[normal; 4]),
                &[spec],
            )
            .unwrap();
            let scale = (dist / 50.0).max(1.0);
            let place = Placement::new([dist, 0.0, eye[2]], Rotator::default(), scale, [1.0; 3])
                .affine()
                .unwrap()
                .to_engine();
            let mut enc = device.create_command_encoder(&Default::default());
            gpu.skin(&queue, &mut enc, &[Mat4::IDENTITY], &place).unwrap();
            queue.submit([enc.finish()]);
            gpu.set_story_actor_view(&queue, &vp, &twilight);
            let frame = resolved_frame(&device, &queue, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
                gpu.draw_in(pass);
            });
            let i = (32 * 64 + 32) * 4;
            [frame[i], frame[i + 1], frame[i + 2]]
        };

        // 1. Dark creature hide at 900 uu and 1300 uu stays rich (Y <= 85, NOT 132+ ghost!).
        let dark_hide_spec = |px: [u8; 4]| {
            SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(make_solid("synth_hide", px)))
                .with_ink_strength(STORY_ACTOR_INK_STRENGTH)
                .with_rim_strength(STORY_ACTOR_RIM_STRENGTH)
                .with_specular_intensity(STORY_ACTOR_SPECULAR_INTENSITY)
                .with_specular_power(STORY_ACTOR_SPECULAR_POWER)
        };
        let hide_900 = render_at(900.0, [-0.65, 0.76, 0.0], dark_hide_spec([46, 46, 46, 255]));
        let hide_1300 = render_at(1_300.0, [-0.65, 0.76, 0.0], dark_hide_spec([46, 46, 46, 255]));
        let mid_hide_900 = render_at(900.0, [-0.65, 0.76, 0.0], dark_hide_spec([120, 120, 120, 255]));
        let far_6000 = render_at(6_000.0, [-0.65, 0.76, 0.0], dark_hide_spec([46, 46, 46, 255]));
        let y_hide_900 = luma(hide_900);
        let y_hide_1300 = luma(hide_1300);
        let y_mid_900 = luma(mid_hide_900);
        let y_far_6000 = luma(far_6000);

        // 2. Knuckle Dragger Zone A slate & Zone B golden amber at 900 uu under active HeightFog.
        let diff_fur = make_solid("synth_kd_fog_fur", [165, 165, 165, 255]);
        let kd_mg = MasterGunGpuParams {
            enabled: true,
            d_color: [0.05, 0.05, 0.05],
            midtone_a: [0.25, 0.35, 0.70],
            hilight_a: [0.35, 0.45, 0.80],
            shadow_a: [0.06, 0.08, 0.16],
            midtone_b: [1.460, 0.917, 0.298],
            hilight_b: [1.65, 1.10, 0.42],
            shadow_b: [0.04, 0.03, 0.02],
            midtone_c: [0.45, 0.25, 0.08],
            hilight_c: [0.55, 0.35, 0.14],
            shadow_c: [0.10, 0.06, 0.02],
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            reflect_channel_scale: [0.0; 3],
            reflect_color_scale: 0.0,
            detail_channel: 3,
            diffuse_scale: 1.0,
            ..MasterGunGpuParams::default()
        };
        let make_kd_spec = |zone_px: [u8; 4]| {
            SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(diff_fur.clone()))
                .with_gpu_masks(Some(make_horiz_masks([0, 0, 0, 255], zone_px)))
                .with_master_gun(Some(kd_mg))
                .with_masks_horizontal_split(true)
                .with_masks_srgb(true)
                .with_ink_strength(STORY_ACTOR_INK_STRENGTH)
                .with_rim_strength(STORY_ACTOR_RIM_STRENGTH)
                .with_specular_intensity(STORY_ACTOR_SPECULAR_INTENSITY)
                .with_specular_power(STORY_ACTOR_SPECULAR_POWER)
        };
        let kd_slate_900 = render_at(900.0, [-0.6, -0.38, 0.7], make_kd_spec([255, 0, 0, 255]));
        let kd_amber_900 = render_at(900.0, [-0.6, -0.38, 0.7], make_kd_spec([0, 255, 0, 255]));
        let y_kd_slate_900 = luma(kd_slate_900);

        // 3. Claptrap yellow torso at 330 uu under the same twilight HeightFog.
        let clap_330 = render_at(330.0, [-0.65, 0.76, 0.0], dark_hide_spec([231, 211, 108, 255]));
        let [cr, cg, cb] = clap_330.map(f32::from);
        let clap_mx = cr.max(cg).max(cb);
        let clap_mn = cr.min(cg).min(cb);
        let clap_s = if clap_mx > 0.0 {
            (clap_mx - clap_mn) / clap_mx
        } else {
            0.0
        };
        let clap_h = if cb >= cg && cg > cr {
            240.0 - 60.0 * (cg - cr) / (cb - cr)
        } else if cg >= cb && cb >= cr && (cg - cr) > 0.0 {
            120.0 + 60.0 * (cb - cr) / (cg - cr)
        } else {
            panic!("Claptrap at 330 uu must keep balanced twilight order, got {clap_330:?}");
        };
        let clap_y = luma(clap_330);

        let fmt = |x: f32, p| ow_core::fmt::fmt_f(f64::from(x), p);
        eprintln!(
            "Distant twilight HeightFog: hide900={hide_900:?}(Y={}) hide1300={hide_1300:?}(Y={}) mid900={mid_hide_900:?}(Y={}) kdSlate900={kd_slate_900:?}(Y={}) kdAmber900={kd_amber_900:?} far6000={far_6000:?}(Y={}) clap330={clap_330:?}(H={} S={} Y={})",
            fmt(y_hide_900, 1),
            fmt(y_hide_1300, 1),
            fmt(y_mid_900, 1),
            fmt(y_kd_slate_900, 1),
            fmt(y_far_6000, 1),
            fmt(clap_h, 1),
            fmt(clap_s, 3),
            fmt(clap_y, 1),
        );

        assert!(
            y_hide_900 <= 55.0 && y_hide_1300 <= 65.0 && y_mid_900 <= 78.0 && y_kd_slate_900 <= 96.0,
            "story actors at 900-1300 uu must stay rich (hide Y <= 78, KD slate Y <= 96) instead of washing into Y=130+ fog ghosts: hide900={y_hide_900} hide1300={y_hide_1300} mid900={y_mid_900} kdSlate900={y_kd_slate_900}"
        );
        assert!(
            y_kd_slate_900 - y_hide_900 >= 25.0,
            "900 uu story actor must retain strong internal light/shadow contrast (dY >= 25): kdSlate={y_kd_slate_900} hide={y_hide_900}"
        );
        assert!(
            kd_amber_900[0] > kd_amber_900[1] && kd_amber_900[1] >= kd_amber_900[2],
            "Knuckle Dragger Zone B must keep warm golden amber at 900 uu through twilight HeightFog, got {kd_amber_900:?}"
        );
        assert!(
            y_far_6000 > y_hide_900 + 40.0,
            "distant story actors at 6000 uu must still blend smoothly into shared horizon fog: far={y_far_6000} near={y_hide_900}"
        );
        assert!(
            clap_s <= 0.60 && (65.0..=88.0).contains(&clap_y),
            "Claptrap at 330 uu must keep target twilight range (S <= 0.60, Y 65-88), got H={clap_h} S={clap_s} Y={clap_y} rgb={clap_330:?}"
        );
        assert!(errors.lock().unwrap().is_empty());
    }

    fn apply_sky_balance(sky: [f32; 3]) -> [f32; 3] {
        let sky_b = sky[2].max(1e-4);
        [sky[0].max(0.42 * sky_b), sky[1].max(0.62 * sky_b), sky[2]]
    }

    fn srgb_u8_to_linear(v: u8) -> f32 {
        let s = f32::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ow_core::num::pow_f32((s + 0.055) / 1.055, 2.4)
        }
    }

    #[test]
    fn skinned_shader_applies_sky_bal_ambient_floor_and_preserves_neutral_daytime_sky() {
        // Exact compiled BL2 `FGPUSkinVertexFactory` quadratic SkyLight hemisphere (`RE-Shader-1`).
        assert!(
            SHADER.contains("let sky_up_t = 0.5 * shaded_n.z + 0.5;")
                && SHADER.contains("let sky_down_t = 0.5 - 0.5 * shaded_n.z;")
                && SHADER.contains("let w_up = sky_up_t * sky_up_t;")
                && SHADER.contains("let w_down = sky_down_t * sky_down_t;")
                && SHADER.contains("let sky = w_up * globals.sky_upper.rgb + w_down * globals.sky_lower.rgb;"),
            "skinned fragment shader must evaluate exact compiled quadratic SkyLight hemisphere"
        );
        // Exact compiled Phong specular (`R.L`) and zero `RimShader_Color` binding (`RE-Shader-1`).
        assert!(
            SHADER.contains("let r_spec = reflect(-v_dir, shaded_n);")
                && SHADER.contains("rdotl = max(dot(r_spec, sun_u), 0.0);")
                && SHADER.contains("pow(max(rdotl, 1e-6), spec_pow)"),
            "skinned fragment shader must use Phong R.L specular with max(..., 1e-6) pow() guard"
        );
        assert!(
            !SHADER.contains("globals.rim_color"),
            "skinned fragment shader must never read host-invented RimShader_Color"
        );
        // Exact BL2 HeightFog (`INV_LN2` sharp-ceiling classic slab + `raw_ue3_units` `exp2` +
        // directional sun inscattering) with ad-hoc `blue_excess` / `SLAB_TAPER_RATE` hacks retired.
        assert!(
            SHADER.contains("const INV_LN2: f32 = 1.44269504;")
                && SHADER.contains("fn eval_classic_slab_transmittance(")
                && SHADER.contains("fn eval_exp_fog_transmittance(")
                && SHADER.contains("fn apply_fog_sun_inscatter(")
                && SHADER.contains("out_rgb = out_rgb * fog.transmittance + fog.inscatter;")
                && !SHADER.contains("SLAB_TAPER_RATE")
                && !SHADER.contains("blue_excess"),
            "skinned fragment shader must use exact BL2 INV_LN2 HeightFog + sun inscattering and retire SLAB_TAPER_RATE / blue_excess hacks"
        );
        assert_eq!(DEFAULT_SKINNED_RIM_STRENGTH, 0.0);
        assert_eq!(DEFAULT_WEAPON_RIM_STRENGTH, 0.0);
        assert!(
            SHADER.contains("let sky_b = max(sky.b, 1e-4);"),
            "skinned fragment shader must clamp sky_b"
        );
        assert!(
            SHADER.contains("let sky_bal_story = vec3<f32>(max(sky.r, 0.42 * sky_b), max(sky.g, 0.62 * sky_b), sky.b);")
                && SHADER.contains("let sky_bal = select(sky, sky_bal_story, is_story_actor_lit);"),
            "skinned fragment shader must floor red/green ambient channels for story actors while keeping world props on physical sky"
        );
        assert!(
            SHADER.contains("let light = (sky_bal + sun) * globals.params.x;"),
            "skinned fragment shader must shade with balanced ambient sky_bal"
        );

        // Saturated twilight sky (R/B << 0.42, G/B << 0.62) floors R to 0.42*B and G to 0.62*B.
        let twilight = [0.01, 0.09, 0.50];
        let bal = apply_sky_balance(twilight);
        assert!((bal[0] / bal[2] - 0.42).abs() < 1e-6, "got {bal:?}");
        assert!((bal[1] / bal[2] - 0.62).abs() < 1e-6, "got {bal:?}");
        assert!((bal[2] - twilight[2]).abs() < 1e-6);

        // Neutral daytime sky (Sanctuary-like R ~= G ~= B) is completely unchanged.
        let daytime = [0.48, 0.50, 0.52];
        assert_eq!(apply_sky_balance(daytime), daytime);
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn skinned_sky_bal_floor_renders_without_cobalt_crush_and_zero_validation_errors() {
        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            panic!("no headless GPU adapter available");
        };

        // Validate WGSL shader compilation on both HDR and sRGB targets.
        let _hdr_pipes = SkinnedSharedPipelines::new(&device, crate::render::SCENE_HDR_FORMAT);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;

        let mesh = paint_quad();
        let spec = SkinnedMaterialSpec::flat([0.8, 0.8, 0.8])
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let mut gpu = SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec.clone()])
            .expect("SkinnedMesh builds cleanly");
        // Upward-facing normal (N.z = +1) receives w_up = 1.0 vs horizon normal (N.z = 0) w_up = 0.25.
        let mut gpu_up = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            format,
            &mesh,
            Some(&[[0.0, 0.0, 1.0]; 4]),
            &[spec],
        )
        .expect("SkinnedMesh with upward normals builds cleanly");

        let place = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();

        let render_center = |gpu: &mut SkinnedMesh, lighting: &Lighting| -> [u8; 3] {
            let rgba = crate::anim::arms::capture_with(
                &device,
                &queue,
                format,
                (64, 64),
                &mut |encoder, view| {
                    {
                        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("sky_bal clear"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            ..Default::default()
                        });
                    }
                    gpu.skin(&queue, encoder, &[Mat4::IDENTITY], &place)?;
                    gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, lighting);
                    Ok(())
                },
            )
            .expect("headless capture succeeds");
            let px = &rgba[(32 * 64 + 32) * 4..][..3];
            [px[0], px[1], px[2]]
        };

        // 1. Heavily saturated twilight ambient (zero sun, R/B ~= 0.008, G/B ~= 0.123).
        // Quadratic SkyLight at N.z = 0 gives w_up = 0.25, w_down = 0.25 (0.5x linear mix).
        let mut twilight_lighting = Lighting::viewer();
        twilight_lighting.sun = [0.0, 0.0, 0.0];
        twilight_lighting.sky_upper = [0.005, 0.08, 0.65];
        twilight_lighting.sky_lower = [0.005, 0.08, 0.65];
        twilight_lighting.exposure = 1.0;
        let tw_px = render_center(&mut gpu, &twilight_lighting);
        let tw_lin = tw_px.map(srgb_u8_to_linear);
        let r_over_b = tw_lin[0] / tw_lin[2].max(1e-6);
        let g_over_b = tw_lin[1] / tw_lin[2].max(1e-6);
        assert!(
            tw_px[0] > 80 && tw_px[1] > 100 && tw_px[2] > 125,
            "quadratic twilight ambient must lift R/G out of cobalt crush, got sRGB {tw_px:?}"
        );
        assert!(
            (r_over_b - 0.42).abs() < 0.03,
            "linear R/B ratio must match 0.42 sky_bal floor, got {r_over_b:?} (sRGB {tw_px:?})"
        );
        assert!(
            (g_over_b - 0.62).abs() < 0.03,
            "linear G/B ratio must match 0.62 sky_bal floor, got {g_over_b:?} (sRGB {tw_px:?})"
        );

        // 2. Neutral daytime ambient (zero sun, R == G == B): must stay completely neutral grey,
        // and horizon (N.z = 0, w_up + w_down = 0.5) must be half linear energy of zenith (N.z = +1, w_up = 1.0).
        let mut neutral_lighting = Lighting::viewer();
        neutral_lighting.sun = [0.0, 0.0, 0.0];
        neutral_lighting.sky_upper = [0.50, 0.50, 0.50];
        neutral_lighting.sky_lower = [0.50, 0.50, 0.50];
        neutral_lighting.exposure = 1.0;
        let day_px = render_center(&mut gpu, &neutral_lighting);
        let up_px = render_center(&mut gpu_up, &neutral_lighting);
        let day_lin = srgb_u8_to_linear(day_px[0]);
        let up_lin = srgb_u8_to_linear(up_px[0]);
        assert!(
            day_px[0] > 110
                && day_px[0].abs_diff(day_px[1]) <= 1
                && day_px[1].abs_diff(day_px[2]) <= 1,
            "neutral daytime sky must remain unbiased grey, got sRGB {day_px:?}"
        );
        assert!(
            (day_lin / up_lin.max(1e-6) - 0.50).abs() < 0.03,
            "quadratic SkyLight must halve horizon (N.z=0) vs zenith (N.z=+1): horizon={day_px:?} ({day_lin}) zenith={up_px:?} ({up_lin})"
        );

        // 3. Story actors under twilight receive zero rim halo even when material rim_strength > 0.
        let mut story_rim = Lighting::viewer();
        story_rim.sun_direction = [-1.0, 0.0, 0.0];
        story_rim.sun = [0.2, 0.7, 2.2];
        story_rim.sky_upper = [0.01, 0.17, 0.85];
        story_rim.sky_lower = [0.02, 0.05, 0.16];
        story_rim.exposure = 1.0 / 3.05;
        let story_rim = story_rim.with_rim_color(Some([0.46, 0.58, 0.82]));
        let make_story = |rim_strength: f32| -> [u8; 3] {
            let s = SkinnedMaterialSpec::flat([0.15, 0.15, 0.18])
                .with_ink_strength(0.0)
                .with_specular_intensity(0.0)
                .with_rim_strength(rim_strength);
            let m = SkinnedMesh::new_with_specs(
                &device,
                &queue,
                crate::render::SCENE_HDR_FORMAT,
                &mesh,
                Some(&[[-0.3, 0.954, 0.0]; 4]),
                &[s],
            )
            .unwrap();
            let mut enc = device.create_command_encoder(&Default::default());
            m.skin(&queue, &mut enc, &[Mat4::IDENTITY], &place).unwrap();
            queue.submit([enc.finish()]);
            m.set_story_actor_view(&queue, &vp, &story_rim);
            let frame = resolved_frame(&device, &queue, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
                m.draw_in(pass);
            });
            let i = (32 * 64 + 32) * 4;
            [frame[i], frame[i + 1], frame[i + 2]]
        };
        assert_eq!(
            make_story(0.95),
            make_story(0.0),
            "story actors must receive zero RimShader_Color Fresnel halo under twilight"
        );

        let recorded = errors.lock().unwrap();
        assert!(
            recorded.is_empty(),
            "unexpected wgpu validation errors during sky_bal GPU test: {recorded:?}"
        );
    }

    #[test]
    fn master_creature_horizontal_masks_uniform_packing_and_shader_split() {
        assert!(
            SHADER.contains("let masks_horiz = material.mg_mid_a.w > 0.5;"),
            "fragment shader must read masks_horizontal_split from mg_mid_a.w"
        );
        assert!(
            SHADER.contains("clamp(mask_u * 0.5, mask_pad_u, 0.5 - mask_pad_u)")
                && SHADER.contains("clamp(mask_u * 0.5 + 0.5, 0.5 + mask_pad_u, 1.0 - mask_pad_u)"),
            "fragment shader must split horizontal Master_Creature p_Masks into left/right u halves"
        );
        assert!(
            SHADER.contains("paint = paint * diff_sample.rgb;"),
            "horizontal Master_Creature path must multiply 3-zone paint by RGB diffuse"
        );

        let default_spec = SkinnedMaterialSpec::default();
        assert!(!default_spec.masks_horizontal_split);
        assert!(!default_spec.masks_srgb);
        let creature_spec = default_spec
            .with_masks_horizontal_split(true)
            .with_masks_srgb(true);
        assert!(creature_spec.masks_horizontal_split);
        assert!(creature_spec.masks_srgb);

        let read_mg_mid_a_w = |bytes: &[u8; MATERIAL_BYTES as usize]| -> f32 {
            // Row 6 (0-indexed), lane 3 (.w) = float index 27.
            f32::from_le_bytes(bytes[27 * 4..28 * 4].try_into().unwrap())
        };
        let vert = pack_material_uniform_with_mask_split(
            [1.0; 3],
            [0.0; 3],
            -1.0,
            [1.0, 0.0, 0.0, 0.0],
            Some(MasterGunGpuParams {
                enabled: true,
                ..MasterGunGpuParams::default()
            }),
            true,
            false,
            false,
            false,
            false,
            0.0,
            0.0,
            16.0,
            0.0,
            0.0,
        );
        let horiz = pack_material_uniform_with_mask_split(
            [1.0; 3],
            [0.0; 3],
            -1.0,
            [1.0, 0.0, 0.0, 0.0],
            Some(MasterGunGpuParams {
                enabled: true,
                ..MasterGunGpuParams::default()
            }),
            true,
            true,
            false,
            false,
            false,
            0.0,
            0.0,
            16.0,
            0.0,
            0.0,
        );
        assert_eq!(read_mg_mid_a_w(&vert), 0.0);
        assert_eq!(read_mg_mid_a_w(&horiz), 1.0);
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn master_creature_horizontal_masks_and_srgb_sampling_gpu() {
        use crate::story_actors::rgba_to_gpu_texture;

        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            panic!("no headless GPU adapter available");
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mesh = paint_quad();
        let place = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(64, 64)
            .unwrap();
        let mut neutral = Lighting::viewer();
        neutral.sun = [0.0, 0.0, 0.0];
        neutral.sky_upper = [1.0, 1.0, 1.0];
        neutral.sky_lower = [1.0, 1.0, 1.0];
        // `paint_quad()` faces the horizon (N.z = 0), where quadratic SkyLight has w_up + w_down = 0.50;
        // exposure = 2.0 delivers unit irradiance (1.0) so this test isolates Master_Creature mask decode.
        neutral.exposure = 2.0;

        // Build a horizontally split 8x4 p_Masks texture:
        // left half (x 0..4) = light/dark mask, right half (x 4..8) = RGB zone mask.
        let make_horiz_masks = |left_px: [u8; 4], right_px: [u8; 4]| -> GpuTexture {
            let mut rgba = Vec::with_capacity(8 * 4 * 4);
            for _y in 0..4 {
                for x in 0..8 {
                    rgba.extend_from_slice(if x < 4 { &left_px } else { &right_px });
                }
            }
            rgba_to_gpu_texture("synth_creature_masks", 8, 4, &rgba, 16).expect("masks GpuTexture")
        };
        let make_solid = |label: &str, px: [u8; 4]| -> GpuTexture {
            let rgba: Vec<u8> = std::iter::repeat_n(px, 4 * 4).flatten().collect();
            rgba_to_gpu_texture(label, 4, 4, &rgba, 16).expect("solid GpuTexture")
        };

        let render_lr = |spec: SkinnedMaterialSpec| -> ([u8; 3], [u8; 3]) {
            let mut gpu =
                SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec])
                    .expect("SkinnedMesh builds cleanly");
            let rgba = crate::anim::arms::capture_with(
                &device,
                &queue,
                format,
                (64, 64),
                &mut |encoder, view| {
                    {
                        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("creature_masks clear"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            ..Default::default()
                        });
                    }
                    gpu.skin(&queue, encoder, &[Mat4::IDENTITY], &place)?;
                    gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &neutral);
                    Ok(())
                },
            )
            .expect("headless capture succeeds");
            let sample = |x: usize| {
                let px = &rgba[(32 * 64 + x) * 4..][..3];
                [px[0], px[1], px[2]]
            };
            (sample(22), sample(42))
        };

        // Synthetic mid-grey creature diffuse (~0.13 linear, sRGB 101/255) and horizontal mask
        // with neutral left half and pure Zone B green [0, 255, 0] right half.
        let diff_mid = make_solid("synth_beast_dif", [101, 101, 101, 255]);
        let masks_zone_b = make_horiz_masks([0, 0, 0, 255], [0, 255, 0, 255]);

        // 1. Warm golden-amber Zone B (Knuckle Dragger-style) vs dark d_color / slate-blue Zone A / dark shadow_b.
        let amber_mg = MasterGunGpuParams {
            enabled: true,
            d_color: [0.05, 0.05, 0.05],
            midtone_a: [0.25, 0.35, 0.70],
            hilight_a: [0.35, 0.45, 0.80],
            shadow_a: [0.06, 0.08, 0.16],
            midtone_b: [1.46, 0.92, 0.30],
            hilight_b: [1.65, 1.10, 0.42],
            shadow_b: [0.04, 0.03, 0.02],
            midtone_c: [0.45, 0.25, 0.08],
            hilight_c: [0.55, 0.35, 0.14],
            shadow_c: [0.10, 0.06, 0.02],
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            reflect_channel_scale: [0.0; 3],
            reflect_color_scale: 0.0,
            detail_channel: 3,
            diffuse_scale: 1.0,
            ..MasterGunGpuParams::default()
        };
        let amber_horiz_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(diff_mid.clone()))
            .with_gpu_masks(Some(masks_zone_b.clone()))
            .with_master_gun(Some(amber_mg))
            .with_masks_horizontal_split(true)
            .with_masks_srgb(true)
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let (amber_l, amber_r) = render_lr(amber_horiz_spec);
        eprintln!("Master_Creature horiz amber: left={amber_l:?}, right={amber_r:?}");
        for (side, px) in [("left", amber_l), ("right", amber_r)] {
            assert!(
                px[0] >= 105 && px[0] > px[1] + 15 && px[1] > px[2] + 20,
                "horizontal Master_Creature Zone B ({side}) must output warm golden-amber, got {px:?}"
            );
        }
        assert!(
            amber_l[0].abs_diff(amber_r[0]) <= 2
                && amber_l[1].abs_diff(amber_r[1]) <= 2
                && amber_l[2].abs_diff(amber_r[2]) <= 2,
            "horizontal split must sample Zone B uniformly across u: left={amber_l:?} right={amber_r:?}"
        );

        // Control: vertical (Master_Gun) split on the same horizontal mask scrambles left (d_color)
        // and crushes right (zone B green misread as shadow light_mask.g = 1 -> shadow_b).
        let amber_vert_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(diff_mid.clone()))
            .with_gpu_masks(Some(masks_zone_b.clone()))
            .with_master_gun(Some(amber_mg))
            .with_masks_horizontal_split(false)
            .with_masks_srgb(false)
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let (vert_l, vert_r) = render_lr(amber_vert_spec);
        eprintln!("Master_Gun vert control on horiz mask: left={vert_l:?}, right={vert_r:?}");
        assert!(
            vert_l[0] < 55 && vert_r[0] < 55,
            "vertical split on horizontal mask should scramble to dark d_color/shadow_b, got left={vert_l:?} right={vert_r:?}"
        );

        // 2. Snow-white Zone B (Bullymong-style fur) outputs clean bright neutral across both halves.
        let white_mg = MasterGunGpuParams {
            midtone_b: [0.98, 0.98, 1.00],
            hilight_b: [1.05, 1.05, 1.08],
            ..amber_mg
        };
        let white_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(diff_mid))
            .with_gpu_masks(Some(masks_zone_b))
            .with_master_gun(Some(white_mg))
            .with_masks_horizontal_split(true)
            .with_masks_srgb(true)
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let (white_l, white_r) = render_lr(white_spec);
        eprintln!("Master_Creature horiz white: left={white_l:?}, right={white_r:?}");
        for (side, px) in [("left", white_l), ("right", white_r)] {
            assert!(
                px[0] >= 90 && px[1] >= 90 && px[2] >= 90 && px[0].abs_diff(px[2]) <= 6,
                "horizontal Master_Creature Zone B ({side}) must output clean bright white fur, got {px:?}"
            );
        }

        // 3. sRGB vs Linear masks upload: left-half highlight [128, 0, 0] with highlights_intensity = 2.0
        // saturates to 1.0 when uploaded linear (0.502 * 2 >= 1.0) but decodes to ~0.216 * 2 = 0.432 when sRGB.
        let diff_white = make_solid("synth_white_dif", [255, 255, 255, 255]);
        let masks_mid_hi = make_horiz_masks([128, 0, 0, 255], [0, 255, 0, 255]);
        let srgb_mg = MasterGunGpuParams {
            midtone_b: [0.20, 0.20, 0.20],
            hilight_b: [1.00, 1.00, 1.00],
            shadow_b: [0.05, 0.05, 0.05],
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            ..amber_mg
        };
        let (lin_l, _) = render_lr(
            SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(diff_white.clone()))
                .with_gpu_masks(Some(masks_mid_hi.clone()))
                .with_master_gun(Some(srgb_mg))
                .with_masks_horizontal_split(true)
                .with_masks_srgb(false)
                .with_ink_strength(0.0)
                .with_rim_strength(0.0)
                .with_specular_intensity(0.0),
        );
        let (srgb_l, _) = render_lr(
            SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(diff_white))
                .with_gpu_masks(Some(masks_mid_hi))
                .with_master_gun(Some(srgb_mg))
                .with_masks_horizontal_split(true)
                .with_masks_srgb(true)
                .with_ink_strength(0.0)
                .with_rim_strength(0.0)
                .with_specular_intensity(0.0),
        );
        eprintln!("Master_Creature masks sRGB check: linear={lin_l:?}, srgb={srgb_l:?}");
        assert!(
            lin_l[0] >= 245 && (160..=215).contains(&srgb_l[0]) && srgb_l[0] + 30 < lin_l[0],
            "sRGB masks must decode mid-grey highlight to ~0.432 blend instead of saturating: linear={lin_l:?} srgb={srgb_l:?}"
        );

        let recorded = errors.lock().unwrap();
        assert!(
            recorded.is_empty(),
            "unexpected wgpu validation errors during Master_Creature masks GPU test: {recorded:?}"
        );
    }

    #[test]
    fn story_actor_twilight_fill_interior_bevel_ink_and_creature_emissive_mask_gating() {
        // 1. Twilight ambient fill lift, softened ground_ao floor, and 1.0x reflected attenuation.
        assert!(
            SHADER.contains("(sky_bal * vec3<f32>(0.92, 0.98, 1.12) + sun) * globals.params.x"),
            "skinned shader must use lifted twilight ambient multiplier vec3(0.92, 0.98, 1.12)"
        );
        assert!(
            SHADER.contains("ground_ao = mix(0.80, 1.0, foot_t);"),
            "skinned shader must soften ground_ao floor to 0.80"
        );
        assert!(
            SHADER.contains("reflected = mix(reflected, adapted, twilight);")
                && !SHADER.contains("adapted * 0.93"),
            "skinned shader must drop extra 0.93 twilight attenuation to 1.0"
        );

        // 2. Story actors yield outer silhouettes to screen-space ink and keep subtle interior bevel_ink.
        assert!(
            SHADER.contains("let is_story_actor = globals.fog2_extra.z > 0.5;")
                && SHADER.contains("let interior_mask = smoothstep(edge_lo, edge_hi, contour_n);")
                && SHADER.contains(
                    "let story_bevel = bevel_ink * interior_mask * clamp(ink_strength * 3.5, 0.0, 0.22);"
                ),
            "skinned shader must suppress grazing silhouette double-inking on story actors while keeping interior bevel_ink"
        );

        // 3. Master_Creature light_mask.b widened quadratic soft-knee gating + linear HDR headroom ceiling (16.0).
        assert!(
            SHADER.contains("let mask_b = smoothstep(0.22, 0.72, light_mask.b);")
                && SHADER.contains("let emis_w = mask_b * mask_b;")
                && SHADER.contains("emis_rgb = clamp_hdr_rgb(raw_mg_emis, SKINNED_HDR_CEILING);"),
            "Master_Creature emissive must gate close-up mask seams with smoothstep(0.22, 0.72, light_mask.b)^2 and preserve HDR headroom up to 16.0"
        );

        // Numeric check of widened soft-knee smoothstep(0.22, 0.72, mask_b)^2 gating and 16.0 HDR ceiling.
        let smoothstep = |edge0: f32, edge1: f32, x: f32| -> f32 {
            let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let eval_creature_emissive = |emissive_rgb: [f32; 3], mask_b_in: f32| -> [f32; 3] {
            let mask_b = smoothstep(0.22, 0.72, mask_b_in);
            let emis_w = mask_b * mask_b;
            let raw = emissive_rgb.map(|c| (c * emis_w).max(0.0));
            let peak = raw[0].max(raw[1]).max(raw[2]);
            if peak > SKINNED_HDR_CEILING {
                raw.map(|c| c * (SKINNED_HDR_CEILING / peak))
            } else {
                raw
            }
        };

        // Low-res mask seam bleed (<= 0.22) produces zero emissive even with high red p_EmissiveColor.
        assert_eq!(eval_creature_emissive([18.0, 0.2, 0.1], 0.0), [0.0; 3]);
        assert_eq!(eval_creature_emissive([18.0, 0.2, 0.1], 0.15), [0.0; 3]);
        assert_eq!(eval_creature_emissive([18.0, 0.2, 0.1], 0.22), [0.0; 3]);

        // Magnified seam-edge transition ramps gently without jumping to bright pixelated squares.
        let seam_edge = eval_creature_emissive([1.5, 0.2, 0.1], 0.35);
        assert!(seam_edge[0] > 0.0 && seam_edge[0] < 0.06, "soft knee edge got {seam_edge:?}");
        let mid = eval_creature_emissive([1.5, 0.2, 0.1], 0.47);
        assert!((mid[0] - 0.375).abs() < 1e-3, "mid ramp got {mid:?}");

        // Genuine emissive mask (>= 0.72) preserves linear HDR headroom while extreme spikes cap cleanly at 16.0.
        let spike = eval_creature_emissive([30.0, 1.5, 0.5], 0.85);
        assert!(
            (spike[0] - SKINNED_HDR_CEILING).abs() < 1e-5,
            "spike peak must cap at {SKINNED_HDR_CEILING}, got {spike:?}"
        );
        assert!(spike[0] > spike[1] && spike[1] > spike[2], "cap must preserve hue: {spike:?}");

        // Numeric check: lifted twilight fill increases ambient energy by ~+35% on twilight sky
        // while leaving twilight == 0.0 (daytime / viewmodels) completely untouched.
        let sky_bal = apply_sky_balance([0.01, 0.09, 0.50]);
        let old_fill = (sky_bal[0] * 0.68 * 0.2126
            + sky_bal[1] * 0.72 * 0.7152
            + sky_bal[2] * 1.00 * 0.0722)
            * 0.93;
        let new_fill = sky_bal[0] * 0.92 * 0.2126
            + sky_bal[1] * 0.98 * 0.7152
            + sky_bal[2] * 1.12 * 0.0722;
        let ratio = new_fill / old_fill;
        assert!(
            (1.30..=1.55).contains(&ratio),
            "lifted twilight fill should deliver ~+35-45% ambient lift, got ratio={ratio}"
        );
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn master_creature_emissive_mask_edge_gating_suppresses_seam_streaks_gpu() {
        use crate::story_actors::rgba_to_gpu_texture;

        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            panic!("no headless GPU adapter available");
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mesh = paint_quad();
        let place = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(64, 64)
            .unwrap();
        let mut dark = Lighting::viewer();
        dark.sun = [0.0; 3];
        dark.sky_upper = [0.0; 3];
        dark.sky_lower = [0.0; 3];
        dark.exposure = 1.0;

        let make_horiz_masks = |left_px: [u8; 4], right_px: [u8; 4]| -> GpuTexture {
            let mut rgba = Vec::with_capacity(8 * 4 * 4);
            for _y in 0..4 {
                for x in 0..8 {
                    rgba.extend_from_slice(if x < 4 { &left_px } else { &right_px });
                }
            }
            rgba_to_gpu_texture("synth_emis_masks", 8, 4, &rgba, 16).expect("masks")
        };
        let diff_white = rgba_to_gpu_texture(
            "synth_emis_dif",
            4,
            4,
            &std::iter::repeat_n([255u8, 255, 255, 255], 16)
                .flatten()
                .collect::<Vec<_>>(),
            16,
        )
        .expect("diffuse");

        let render_center = |mask_b_srgb: u8| -> [u8; 3] {
            let mg = MasterGunGpuParams {
                enabled: true,
                emissive_color: [24.0, 0.0, 0.0],
                detail_channel: 3,
                diffuse_scale: 1.0,
                ..MasterGunGpuParams::default()
            };
            let spec = SkinnedMaterialSpec::default()
                .with_gpu_diffuse(Some(diff_white.clone()))
                .with_gpu_masks(Some(make_horiz_masks(
                    [0, 0, mask_b_srgb, 255],
                    [255, 0, 0, 255],
                )))
                .with_master_gun(Some(mg))
                .with_masks_horizontal_split(true)
                .with_masks_srgb(true)
                .with_ink_strength(0.0)
                .with_rim_strength(0.0)
                .with_specular_intensity(0.0);
            let mut gpu =
                SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec])
                    .expect("SkinnedMesh builds");
            let rgba = crate::anim::arms::capture_with(
                &device,
                &queue,
                format,
                (64, 64),
                &mut |encoder, view| {
                    {
                        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("emis_gate clear"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            ..Default::default()
                        });
                    }
                    gpu.skin(&queue, encoder, &[Mat4::IDENTITY], &place)?;
                    gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &dark);
                    Ok(())
                },
            )
            .expect("capture");
            let px = &rgba[(32 * 64 + 32) * 4..][..3];
            [px[0], px[1], px[2]]
        };

        // sRGB 95/255 (~0.115 linear) and sRGB 128/255 (~0.216 linear < 0.22 gate) -> zero red seam streak!
        let seam_bleed = render_center(95);
        let jaw_seam_bleed = render_center(128);
        // sRGB 220/255 decodes to linear ~0.716 (top of soft-knee ramp) -> bright genuine red emissive!
        let true_emis = render_center(220);
        assert_eq!(
            seam_bleed,
            [0, 0, 0],
            "low-res UV mask edge bleed (linear < 0.22) must emit zero red streak, got {seam_bleed:?}"
        );
        assert_eq!(
            jaw_seam_bleed,
            [0, 0, 0],
            "close-up jaw seam bleed (sRGB 128 -> linear ~0.216 < 0.22) must emit zero red square, got {jaw_seam_bleed:?}"
        );
        assert!(
            true_emis[0] >= 240 && true_emis[1] == 0 && true_emis[2] == 0,
            "genuine emissive mask (~0.72) must stay bright red, got {true_emis:?}"
        );
        assert!(errors.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod dynamic_lights_tests {
    use super::*;
    use crate::frame::ToEngine;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_core::units::Rotator;

    fn test_quad() -> SkeletalMesh {
        // Synthetic quad in YZ plane at X = 0 facing -X toward camera at origin looking along +X.
        let bones = vec![Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        )];
        let inf = vec![Influence::new(0, 1.0)];
        let vertices = vec![
            SkinVertex::new([0.0, -24.0, -24.0], [0.0, 1.0], 0, inf.clone()),
            SkinVertex::new([0.0, 24.0, -24.0], [1.0, 1.0], 1, inf.clone()),
            SkinVertex::new([0.0, 24.0, 24.0], [1.0, 0.0], 2, inf.clone()),
            SkinVertex::new([0.0, -24.0, 24.0], [0.0, 0.0], 3, inf),
        ];
        SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["SynthDynLightMat".into()],
        )
    }

    #[test]
    fn dynamic_lights_uniform_layout_matches_render_and_wgsl_bindings() {
        // 1. Exact GPU uniform layout parity with `crate::render::LIGHTS_BUFFER_BYTES` (16-byte aligned).
        assert_eq!(GPU_LIGHT_BYTES, 64);
        assert_eq!(
            LIGHTS_BUFFER_BYTES,
            (16 + MAX_DYNAMIC_LIGHTS * GPU_LIGHT_BYTES) as u64
        );
        assert_eq!(LIGHTS_BUFFER_BYTES % 16, 0);

        // 2. WGSL declares the exact `LightBuffer` uniform binding and compiled D3D9 quadratic falloff + Phong loop.
        assert!(SHADER.contains("struct GpuLight {"));
        assert!(SHADER.contains("struct LightBuffer {"));
        assert!(SHADER.contains("@group(0) @binding(1) var<uniform> dynamic_lights: LightBuffer;
@group(0) @binding(2) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(3) var dir_shadow_sampler: sampler_comparison;"));
        assert!(SHADER.contains("let light_count = min(dynamic_lights.count.x, 128u);"));
        assert!(SHADER.contains("let norm_d_sq = dist_sq * (inv_r * inv_r);"));
        assert!(SHADER.contains("let base_atten = 1.0 - clamp(norm_d_sq, 0.0, 1.0);"));
        assert!(SHADER.contains("spot_atten = s * s;"));
        assert!(SHADER.contains("let dl_rdotl = max(dot(r_world, l_dir), 0.0);"));

        // 3. Byte-for-byte packing parity with `crate::render::pack_dynamic_lights` for point & spot lights.
        let point = DynamicLight::point(
            "Synth.Point",
            [120.0, -45.0, 80.0],
            [1.0, 0.55, 0.15],
            3.5,
            400.0,
        )
        .with_falloff_exponent(1.8)
        .with_static_baked(true);
        let spot = DynamicLight::spot(
            "Synth.Spot",
            [10.0, 20.0, 30.0],
            [0.0, 3.0, -4.0],
            [0.4, 0.8, 1.0],
            2.25,
            600.0,
            15.0,
            38.0,
        )
        .with_falloff_exponent(2.4);

        for single in [point, spot] {
            let (render_bytes, render_active) =
                crate::render::pack_dynamic_lights(std::slice::from_ref(&single));
            let mut skinned_bytes = Vec::new();
            let skinned_active = pack_dynamic_lights_into(
                std::slice::from_ref(&single),
                MAX_DYNAMIC_LIGHTS,
                &mut skinned_bytes,
            );
            assert_eq!(skinned_active, render_active);
            assert_eq!(skinned_bytes.len(), LIGHTS_BUFFER_BYTES as usize);
            assert_eq!(skinned_bytes, render_bytes);
        }
    }

    #[test]
    fn pack_dynamic_lights_sanitizes_empty_nan_inf_and_exceeding_max_lights() {
        let mut buf = Vec::new();

        // Empty slice -> 0 active lights, zeroed `LIGHTS_BUFFER_BYTES` buffer.
        assert_eq!(pack_dynamic_lights_into(&[], 32, &mut buf), 0);
        assert_eq!(buf.len(), LIGHTS_BUFFER_BYTES as usize);
        assert!(buf.iter().all(|&b| b == 0));

        // Zero cap -> 0 active lights even when valid lights are supplied.
        let valid_orange = DynamicLight::point(
            "Transient.MuzzleFlash",
            [20.0, 0.0, 0.0],
            [1.0, 0.5, 0.1],
            4.0,
            250.0,
        );
        assert_eq!(
            pack_dynamic_lights_into(std::slice::from_ref(&valid_orange), 0, &mut buf),
            0
        );
        assert!(buf.iter().all(|&b| b == 0));

        // Invalid lights (NaN/Inf/non-positive/overflowing/degenerate spot) are skipped cleanly without panic.
        let bad_nan_pos = DynamicLight::point("Bad.NanPos", [f32::NAN, 0.0, 0.0], [1.0; 3], 2.0, 300.0);
        let bad_inf_color = DynamicLight::point("Bad.InfCol", [0.0; 3], [f32::INFINITY, 1.0, 1.0], 2.0, 300.0);
        let bad_neg_radius = DynamicLight::point("Bad.NegRad", [0.0; 3], [1.0; 3], 2.0, -50.0);
        let bad_zero_bright = DynamicLight::point("Bad.ZeroB", [0.0; 3], [1.0; 3], 0.0, 300.0);
        let bad_nan_falloff = DynamicLight::point("Bad.NanFall", [0.0; 3], [1.0; 3], 2.0, 300.0)
            .with_falloff_exponent(f32::NAN);
        let bad_overflow = DynamicLight::point("Bad.Overflow", [0.0; 3], [f32::MAX, 1.0, 1.0], f32::MAX, 300.0);
        let bad_spot_dir = DynamicLight::spot("Bad.SpotDir", [0.0; 3], [0.0, 0.0, 0.0], [1.0; 3], 2.0, 300.0, 10.0, 30.0);
        let bad_spot_cone = DynamicLight::spot("Bad.SpotCone", [0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], 2.0, 300.0, 10.0, 95.0);
        let valid_spot = DynamicLight::spot(
            "Good.Spot",
            [40.0, 5.0, 10.0],
            [1.0, 0.0, 0.0],
            [0.3, 0.7, 1.0],
            2.5,
            500.0,
            12.0,
            36.0,
        );

        let mixed = [
            bad_nan_pos,
            valid_orange.clone(),
            bad_inf_color,
            bad_neg_radius,
            bad_zero_bright,
            bad_nan_falloff,
            bad_overflow,
            bad_spot_dir,
            bad_spot_cone,
            valid_spot,
        ];
        let active = pack_dynamic_lights_into(&mixed, 8, &mut buf);
        assert_eq!(active, 2);
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 2);
        // Every packed float across the entire light array is finite.
        for chunk in buf[16..].chunks_exact(4) {
            let v = f32::from_le_bytes(chunk.try_into().unwrap());
            assert!(v.is_finite(), "non-finite float packed into LightBuffer: {v}");
        }
        // Caller priority order preserved: valid_orange at slot 0 (x = 20.0), valid_spot at slot 1 (x = 40.0).
        let slot0_x = f32::from_le_bytes(buf[16..20].try_into().unwrap());
        let slot1_x = f32::from_le_bytes(buf[16 + GPU_LIGHT_BYTES..20 + GPU_LIGHT_BYTES].try_into().unwrap());
        assert!((slot0_x - 20.0).abs() < 1e-6);
        assert!((slot1_x - 40.0).abs() < 1e-6);

        // Exceeding both caller `max_lights` and `MAX_DYNAMIC_LIGHTS` clamps cleanly with zero panic.
        let many: Vec<DynamicLight> = (0..(MAX_DYNAMIC_LIGHTS + 32))
            .map(|i| {
                DynamicLight::point(
                    format!("Synth.Many_{i}"),
                    [i as f32 * 10.0, 0.0, 0.0],
                    [1.0, 0.8, 0.5],
                    2.0,
                    300.0,
                )
            })
            .collect();
        assert_eq!(pack_dynamic_lights_into(&many, 5, &mut buf), 5);
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 5);
        assert_eq!(
            pack_dynamic_lights_into(&many, MAX_DYNAMIC_LIGHTS + 64, &mut buf),
            MAX_DYNAMIC_LIGHTS
        );
        assert_eq!(
            u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize,
            MAX_DYNAMIC_LIGHTS
        );
        assert_eq!(
            pack_dynamic_lights_into(&many, usize::MAX, &mut buf),
            MAX_DYNAMIC_LIGHTS
        );
    }

    #[test]
    fn skinned_dynamic_lights_gpu_point_spot_shared_and_master_creature() {
        use crate::story_actors::rgba_to_gpu_texture;

        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            return;
        };

        // 1. Validate WGSL pipeline compilation on both SCENE_HDR_FORMAT and Rgba8UnormSrgb.
        let hdr_shared = SkinnedSharedPipelines::new(&device, crate::render::SCENE_HDR_FORMAT);
        assert_eq!(hdr_shared.dynamic_light_count(), 0);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let shared = Arc::new(SkinnedSharedPipelines::new(&device, format));
        assert_eq!(shared.dynamic_light_count(), 0);

        // 2. Exercise `set_dynamic_lights` sanitization (empty, finite, NaN/Inf, >max) on GPU buffers.
        let nan_light = DynamicLight::point("Bad.Nan", [f32::NAN, 0.0, 0.0], [1.0; 3], 3.0, 200.0);
        let inf_light = DynamicLight::point("Bad.Inf", [0.0; 3], [f32::INFINITY, 0.0, 0.0], 3.0, 200.0);
        let valid_light = DynamicLight::point("Good.Orange", [20.0, 0.0, 0.0], [1.0, 0.42, 0.06], 4.0, 250.0);
        assert_eq!(shared.set_dynamic_lights(&queue, &[], 32), 0);
        assert_eq!(shared.dynamic_light_count(), 0);
        assert_eq!(
            shared.set_dynamic_lights(&queue, &[nan_light.clone(), valid_light.clone(), inf_light.clone()], 32),
            1
        );
        assert_eq!(shared.dynamic_light_count(), 1);
        let oversized: Vec<DynamicLight> = (0..(MAX_DYNAMIC_LIGHTS + 16))
            .map(|i| DynamicLight::point(format!("Over.{i}"), [i as f32, 0.0, 0.0], [1.0; 3], 1.0, 200.0))
            .collect();
        assert_eq!(shared.set_dynamic_lights(&queue, &oversized, 12), 12);
        assert_eq!(shared.dynamic_light_count(), 12);
        assert_eq!(shared.set_dynamic_lights(&queue, &oversized, MAX_DYNAMIC_LIGHTS + 50), MAX_DYNAMIC_LIGHTS);
        assert_eq!(shared.dynamic_light_count(), MAX_DYNAMIC_LIGHTS);
        assert_eq!(shared.set_dynamic_lights(&queue, &[], 32), 0);

        // 3. Build a standalone textured skinned mesh (Maya arms / NPC / loot crate) and two shared-pipeline
        //    meshes (Master_Creature + standard textured) facing -X at X = 50 toward camera at origin.
        let mesh = test_quad();
        let make_solid = |label: &str, px: [u8; 4]| -> GpuTexture {
            let rgba: Vec<u8> = std::iter::repeat_n(px, 4 * 4).flatten().collect();
            rgba_to_gpu_texture(label, 4, 4, &rgba, 16).expect("solid GpuTexture")
        };
        let make_horiz_masks = |left_px: [u8; 4], right_px: [u8; 4]| -> GpuTexture {
            let mut rgba = Vec::with_capacity(8 * 4 * 4);
            for _y in 0..4 {
                for x in 0..8 {
                    rgba.extend_from_slice(if x < 4 { &left_px } else { &right_px });
                }
            }
            rgba_to_gpu_texture("synth_dyn_creature_masks", 8, 4, &rgba, 16).expect("masks GpuTexture")
        };

        let diff_grey = make_solid("synth_dyn_grey", [128, 128, 128, 255]);
        let std_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(diff_grey.clone()))
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.30)
            .with_specular_power(20.0);

        let creature_mg = MasterGunGpuParams {
            enabled: true,
            d_color: [0.10, 0.10, 0.10],
            midtone_a: [0.55, 0.55, 0.58],
            hilight_a: [0.75, 0.75, 0.80],
            shadow_a: [0.15, 0.15, 0.18],
            midtone_b: [0.65, 0.65, 0.65],
            hilight_b: [0.85, 0.85, 0.85],
            shadow_b: [0.18, 0.18, 0.18],
            highlights_intensity: 1.0,
            shadows_intensity: 1.0,
            reflect_channel_scale: [0.0; 3],
            reflect_color_scale: 0.0,
            detail_channel: 3,
            diffuse_scale: 1.0,
            ..MasterGunGpuParams::default()
        };
        let creature_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(diff_grey))
            .with_gpu_masks(Some(make_horiz_masks([0, 0, 0, 255], [0, 255, 0, 255])))
            .with_master_gun(Some(creature_mg))
            .with_masks_horizontal_split(true)
            .with_masks_srgb(true)
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.25)
            .with_specular_power(18.0);

        let mut standalone = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            format,
            &mesh,
            None,
            &[std_spec.clone()],
        )
        .expect("standalone SkinnedMesh");
        let mut shared_creature = SkinnedMesh::new_with_shared_pipelines(
            &device,
            &queue,
            Arc::clone(&shared),
            &mesh,
            None,
            &[creature_spec],
        )
        .expect("shared Master_Creature SkinnedMesh");
        let mut shared_standard = SkinnedMesh::new_with_shared_pipelines(
            &device,
            &queue,
            Arc::clone(&shared),
            &mesh,
            None,
            &[std_spec],
        )
        .expect("shared standard SkinnedMesh");

        let place = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(64, 64)
            .unwrap();
        let mut dim_ambient = Lighting::viewer();
        dim_ambient.sun = [0.0, 0.0, 0.0];
        dim_ambient.sky_upper = [0.08, 0.08, 0.08];
        dim_ambient.sky_lower = [0.08, 0.08, 0.08];
        dim_ambient.exposure = 1.0;

        let render_center = |gpu: &mut SkinnedMesh| -> [u8; 3] {
            let rgba = crate::anim::arms::capture_with(
                &device,
                &queue,
                format,
                (64, 64),
                &mut |encoder, view| {
                    {
                        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("dyn_light clear"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            ..Default::default()
                        });
                    }
                    gpu.skin(&queue, encoder, &[Mat4::IDENTITY], &place)?;
                    gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &dim_ambient);
                    Ok(())
                },
            )
            .expect("headless capture succeeds");
            let px = &rgba[(32 * 64 + 32) * 4..][..3];
            [px[0], px[1], px[2]]
        };

        // 4. Standalone mesh: 0 lights vs nearby bright orange point light vs cleared back to 0.
        let standalone_dark = render_center(&mut standalone);
        assert_eq!(standalone.set_dynamic_lights(&queue, &[nan_light, valid_light.clone(), inf_light], 16), 1);
        assert_eq!(standalone.dynamic_light_count(), 1);
        let standalone_lit = render_center(&mut standalone);
        assert_eq!(standalone.set_dynamic_lights(&queue, &[], 16), 0);
        let standalone_cleared = render_center(&mut standalone);
        assert_eq!(
            standalone_cleared, standalone_dark,
            "clearing dynamic lights must restore exact 0-light baseline"
        );
        assert!(
            standalone_lit[0] > standalone_dark[0] + 60
                && standalone_lit[1] > standalone_dark[1] + 35
                && standalone_lit[0] > standalone_lit[1]
                && standalone_lit[1] > standalone_lit[2],
            "nearby bright orange point light must visibly brighten standalone skinned mesh with warm orange shift: dark={standalone_dark:?} lit={standalone_lit:?}"
        );

        // 5. Spot light cone check: aimed at surface brightens; aimed away leaves baseline unchanged.
        let spot_at = DynamicLight::spot(
            "Synth.SpotAt",
            [20.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.45, 0.10],
            4.0,
            250.0,
            20.0,
            40.0,
        );
        let spot_away = DynamicLight::spot(
            "Synth.SpotAway",
            [20.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [1.0, 0.45, 0.10],
            4.0,
            250.0,
            20.0,
            40.0,
        );
        assert_eq!(standalone.set_dynamic_lights(&queue, &[spot_away], 16), 1);
        let px_spot_away = render_center(&mut standalone);
        assert_eq!(
            px_spot_away, standalone_dark,
            "spot light aimed away from skinned surface must contribute zero light: dark={standalone_dark:?} away={px_spot_away:?}"
        );
        assert_eq!(standalone.set_dynamic_lights(&queue, &[spot_at], 16), 1);
        let px_spot_at = render_center(&mut standalone);
        assert!(
            px_spot_at[0] > standalone_dark[0] + 60 && px_spot_at[0] > px_spot_at[2] + 40,
            "spot light aimed at skinned surface must visibly brighten it: dark={standalone_dark:?} at={px_spot_at:?}"
        );

        // 6. Static-baked streetlamp/furnace light (`is_static_baked = true`) also illuminates skinned meshes.
        let baked_lamp = DynamicLight::point(
            "Sanctuary.Streetlamp",
            [20.0, 0.0, 0.0],
            [1.0, 0.72, 0.35],
            3.0,
            400.0,
        )
        .with_static_baked(true);
        assert_eq!(standalone.set_dynamic_lights(&queue, &[baked_lamp], 16), 1);
        let px_baked = render_center(&mut standalone);
        assert!(
            px_baked[0] > standalone_dark[0] + 35 && px_baked[0] > px_baked[2],
            "static-baked streetlamp/furnace light must illuminate skinned mesh: dark={standalone_dark:?} baked={px_baked:?}"
        );

        // 7. Shared `SkinnedSharedPipelines`: ONE `shared.set_dynamic_lights(...)` call updates BOTH
        //    `Master_Creature` and standard skinned meshes automatically!
        let creature_dark = render_center(&mut shared_creature);
        let pooled_std_dark = render_center(&mut shared_standard);
        assert_eq!(shared.set_dynamic_lights(&queue, &[valid_light.clone()], 32), 1);
        let creature_lit = render_center(&mut shared_creature);
        let pooled_std_lit = render_center(&mut shared_standard);
        assert!(
            creature_lit[0] > creature_dark[0] + 50
                && creature_lit[0] > creature_lit[1]
                && creature_lit[1] > creature_lit[2],
            "shared pipeline dynamic light must illuminate Master_Creature mesh: dark={creature_dark:?} lit={creature_lit:?}"
        );
        assert!(
            pooled_std_lit[0] > pooled_std_dark[0] + 60
                && pooled_std_lit[0] > pooled_std_lit[1]
                && pooled_std_lit[1] > pooled_std_lit[2],
            "shared pipeline dynamic light must illuminate pooled standard skinned mesh: dark={pooled_std_dark:?} lit={pooled_std_lit:?}"
        );

        // 8. `write_dynamic_lights_packed` accepts `crate::render::pack_dynamic_lights` bytes directly
        //    and safely ignores malformed lengths.
        let (packed_render_bytes, packed_count) = crate::render::pack_dynamic_lights(&[valid_light]);
        assert_eq!(packed_count, 1);
        shared.write_dynamic_lights_packed(&queue, &[0u8; 16], 99);
        assert_eq!(shared.dynamic_light_count(), 1);
        shared.write_dynamic_lights_packed(&queue, &packed_render_bytes, packed_count);
        assert_eq!(shared.dynamic_light_count(), 1);
        let pooled_packed_lit = render_center(&mut shared_standard);
        assert_eq!(
            pooled_packed_lit, pooled_std_lit,
            "write_dynamic_lights_packed with render.rs bytes must match set_dynamic_lights bit-for-bit"
        );
        standalone.write_dynamic_lights_packed(&queue, &vec![0u8; LIGHTS_BUFFER_BYTES as usize], 0);
        assert_eq!(standalone.dynamic_light_count(), 0);
        assert_eq!(render_center(&mut standalone), standalone_dark);

        eprintln!(
            "skinned dynamic lights GPU: dark={standalone_dark:?} orange_point={standalone_lit:?} spot_at={px_spot_at:?} spot_away={px_spot_away:?} baked_lamp={px_baked:?} creature_dark={creature_dark:?} creature_lit={creature_lit:?}"
        );

        // Ensure zero wgpu validation errors across all pipelines and draw calls.
        let recorded = errors.lock().unwrap();
        assert!(
            recorded.is_empty(),
            "unexpected wgpu validation errors during skinned dynamic lights GPU test: {recorded:?}"
        );
    }
}

#[cfg(test)]
mod template_cull_lod_batch_tests {
    use super::*;
    use crate::frame::ToEngine;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_core::units::Rotator;

    fn two_bone_quad(half_extent: f32) -> SkeletalMesh {
        // Synthetic 2-bone mesh centered at [0, 0, 0] in the YZ plane facing -X toward camera.
        // Every vertex is skinned 100% by bone 1 (`Limb`) so independent per-instance bone
        // palettes visibly deform each instance independently.
        let bones = vec![
            Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])),
            Bone::new("Limb", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])),
        ];
        let inf = vec![Influence::new(1, 1.0)];
        let h = half_extent;
        let vertices = vec![
            SkinVertex::new([0.0, -h, -h], [0.0, 1.0], 0, inf.clone()),
            SkinVertex::new([0.0, h, -h], [1.0, 1.0], 1, inf.clone()),
            SkinVertex::new([0.0, h, h], [1.0, 0.0], 2, inf.clone()),
            SkinVertex::new([0.0, -h, h], [0.0, 0.0], 3, inf),
        ];
        SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["SynthSharedMat".into()],
        )
    }

    fn upright_asymmetric_actor() -> SkeletalMesh {
        // Synthetic upright actor: feet at z = 0, head at z = 160, forward offset in X (-15..+25).
        let bones = vec![Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        )];
        let inf = vec![Influence::new(0, 1.0)];
        let vertices = vec![
            SkinVertex::new([-15.0, -20.0, 0.0], [0.0, 1.0], 0, inf.clone()),
            SkinVertex::new([25.0, 20.0, 0.0], [1.0, 1.0], 1, inf.clone()),
            SkinVertex::new([5.0, 0.0, 160.0], [0.5, 0.0], 2, inf),
        ];
        SkeletalMesh::new(
            bones,
            vertices,
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthActorMat".into()],
        )
    }

    fn translation_mat4(t: [f32; 3]) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.cols[3] = [t[0], t[1], t[2], 1.0];
        m
    }

    #[test]
    fn distance_skin_lod_cadence_and_staggering_invariants() {
        assert_eq!(SKIN_LOD_NEAR_DIST_UU, 1_800.0);
        assert_eq!(SKIN_LOD_MID_DIST_UU, 4_000.0);
        assert_eq!(SKINNED_FRUSTUM_ANIM_MARGIN, 1.35);

        // Near (< 1,800 uu) plus conservative fallbacks (negative, NaN, Inf) => interval 1.
        for dist in [-100.0, 0.0, 450.0, 1_799.99, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let got = compute_skin_lod_interval_frames(dist);
            assert_eq!(got, 1, "expected near/conservative interval 1 for dist={dist:?}");
        }

        // Mid (1,800..=4,000 uu) => interval 2.
        for dist in [1_800.0, 2_500.0, 3_999.5, 4_000.0] {
            let got = compute_skin_lod_interval_frames(dist);
            assert_eq!(got, 2, "expected mid interval 2 for dist={dist:?}");
        }

        // Far (> 4,000 uu) => interval 4.
        for dist in [4_000.01, 5_500.0, 25_000.0] {
            let got = compute_skin_lod_interval_frames(dist);
            assert_eq!(got, 4, "expected far interval 4 for dist={dist:?}");
        }

        // `force_dirty = true` ALWAYS returns true regardless of distance, frame, or seed.
        for dist in [0.0, 2_400.0, 9_000.0] {
            for frame in [0u64, 1, 2, 3, 7, u64::MAX] {
                for seed in [0u64, 1, 2, 3, u64::MAX] {
                    assert!(
                        should_skin_this_frame(dist, frame, seed, true),
                        "force_dirty must always skin: dist={dist:?} frame={frame} seed={seed}"
                    );
                }
            }
        }

        // Near (< 1,800 uu): every actor skins on every frame.
        for frame in 0..16u64 {
            for seed in 0..8u64 {
                assert!(should_skin_this_frame(900.0, frame, seed, false));
            }
        }

        // Mid (2,500 uu, interval = 2): each actor skins exactly once per 2 consecutive frames,
        // and two actors with consecutive seeds stagger 1 per frame with zero overlap.
        for seed in 0..6u64 {
            let mut hits = 0u32;
            for frame in 0..12u64 {
                if should_skin_this_frame(2_500.0, frame, seed, false) {
                    hits += 1;
                }
            }
            assert_eq!(hits, 6, "mid actor seed={seed} must skin 6 of 12 frames");
        }
        for frame in 0..12u64 {
            let active_this_frame = (0..2u64)
                .filter(|&seed| should_skin_this_frame(2_500.0, frame, seed, false))
                .count();
            assert_eq!(
                active_this_frame, 1,
                "2 mid actors with seeds 0..2 must stagger to exactly 1 skin/frame on frame {frame}"
            );
        }

        // Far (6,000 uu, interval = 4): each actor skins exactly once per 4 consecutive frames,
        // 4 actors with seeds 0..4 stagger evenly to 1 skin/frame, and u64::MAX wraps cleanly.
        for seed in 0..8u64 {
            let mut hits = 0u32;
            for frame in 0..24u64 {
                if should_skin_this_frame(6_000.0, frame, seed, false) {
                    hits += 1;
                }
            }
            assert_eq!(hits, 6, "far actor seed={seed} must skin 6 of 24 frames");
        }
        for frame in 0..24u64 {
            let active_this_frame = (0..4u64)
                .filter(|&seed| should_skin_this_frame(6_000.0, frame, seed, false))
                .count();
            assert_eq!(
                active_this_frame, 1,
                "4 far actors with seeds 0..4 must stagger to exactly 1 skin/frame on frame {frame}"
            );
        }
        // Wrapping arithmetic near u64::MAX must never panic and stays periodic mod 4.
        let wrap_hits = (0..4u64)
            .filter(|&delta| {
                should_skin_this_frame(6_000.0, u64::MAX.wrapping_sub(delta), 3, false)
            })
            .count();
        assert_eq!(wrap_hits, 1);
    }

    #[test]
    fn shared_template_frustum_visibility_bounds_and_edge_margin() {
        let Some((device, _queue, errors)) = crate::anim::gpu::tests::headless() else {
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let shared = Arc::new(SkinnedSharedPipelines::new(&device, format));

        // 1. Symmetric quad centered at origin: local_aabb = [0, -10, -10]..[0, 10, 10],
        //    local_sphere_center = [0, 0, 0], local_sphere_radius = sqrt(200) ~= 14.1421.
        let quad = two_bone_quad(10.0);
        let tmpl = Arc::new(
            SkinnedTemplateGpu::from_mesh(&device, &quad, None).expect("quad template uploads"),
        );
        assert_eq!(tmpl.local_aabb(), Aabb {
            min: [0.0, -10.0, -10.0],
            max: [0.0, 10.0, 10.0],
        });
        let (center, radius) = tmpl.local_bounding_sphere();
        let expected_r = ow_core::num::sqrt_f64(200.0) as f32;
        assert_eq!(center, [0.0, 0.0, 0.0]);
        assert!((radius - expected_r).abs() < 1e-4, "radius={radius:?} expected={expected_r:?}");

        let inst = SkinnedMesh::from_shared_template(&device, Arc::clone(&shared), Arc::clone(&tmpl));
        assert_eq!(inst.local_aabb(), tmpl.local_aabb());
        assert_eq!(inst.local_bounding_sphere(), tmpl.local_bounding_sphere());

        // Camera at origin looking along +X with 90 deg FOV (aspect 1.0): right frustum plane is
        // y = +x, so perpendicular distance outside the right plane at (x, x + dy, 0) is dy / sqrt(2).
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection_with_fov(64, 64, 90.0)
            .expect("90-deg view_proj");
        let frustum = crate::render::Frustum::from_view_proj(&vp);

        // Clearly in front of camera -> visible.
        assert!(inst.is_visible_in_frustum([500.0, 0.0, 0.0], 1.0, &frustum));
        // Far behind camera -> culled.
        assert!(!inst.is_visible_in_frustum([-500.0, 0.0, 0.0], 1.0, &frustum));
        // Far off to the side -> culled.
        assert!(!inst.is_visible_in_frustum([200.0, 1_000.0, 0.0], 1.0, &frustum));

        // Edge-margin check: place center just outside the right frustum plane at perpendicular
        // distance `1.15 * radius` (outside raw bind-pose sphere `1.0 * r`, INSIDE 1.35x margin).
        let sqrt2 = ow_core::num::sqrt_f64(2.0) as f32;
        let edge_pos = [300.0, 300.0 + 1.15 * radius * sqrt2, 0.0];
        assert!(
            !frustum.intersects_sphere(edge_pos, radius),
            "raw un-margined bind sphere must lie strictly outside right frustum plane"
        );
        assert!(
            inst.is_visible_in_frustum(edge_pos, 1.0, &frustum),
            "1.35x animation margin must keep edge actor visible to prevent limb false-culling"
        );

        // Outside the 1.35x margin (`1.60 * radius` past the plane) -> cleanly culled at scale 1.0,
        // but visible again when scaled up to 2.0x.
        let past_margin_pos = [300.0, 300.0 + 1.60 * radius * sqrt2, 0.0];
        assert!(!inst.is_visible_in_frustum(past_margin_pos, 1.0, &frustum));
        assert!(inst.is_visible_in_frustum(past_margin_pos, 2.0, &frustum));

        // Non-finite inputs and negative scale conservatively return `true` (never false-cull).
        assert!(inst.is_visible_in_frustum([f32::NAN, 0.0, 0.0], 1.0, &frustum));
        assert!(inst.is_visible_in_frustum([-500.0, 0.0, 0.0], f32::NAN, &frustum));
        assert!(inst.is_visible_in_frustum([-500.0, 0.0, 0.0], -1.0, &frustum));

        // Transform-based culling matches full 3D Mat4 placement.
        let in_front_mat = Placement::new([400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let behind_mat = Placement::new([-400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        assert!(inst.is_visible_in_frustum_with_transform(&in_front_mat, &frustum));
        assert!(!inst.is_visible_in_frustum_with_transform(&behind_mat, &frustum));
        assert!(inst.is_visible_in_frustum_with_transform(&Mat4 { cols: [[f32::NAN; 4]; 4] }, &frustum));

        // 2. Upright asymmetric actor: local Z offset (`[0..160]`) and XY pivot offset (`cx = +5`).
        let actor_tmpl = Arc::new(
            SkinnedTemplateGpu::from_mesh(&device, &upright_asymmetric_actor(), None)
                .expect("actor template"),
        );
        assert_eq!(actor_tmpl.local_aabb(), Aabb {
            min: [-15.0, -20.0, 0.0],
            max: [25.0, 20.0, 160.0],
        });
        assert!(actor_tmpl.is_visible_in_frustum([300.0, 0.0, -80.0], 1.0, &frustum));
        assert!(!actor_tmpl.is_visible_in_frustum([-600.0, 0.0, 0.0], 1.0, &frustum));

        assert!(errors.lock().unwrap().is_empty());
    }

    #[test]
    fn shared_template_single_pass_batch_skinning_and_independent_draws_gpu() {
        use crate::story_actors::rgba_to_gpu_texture;

        let Some((device, queue, errors)) = crate::anim::gpu::tests::headless() else {
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let shared = Arc::new(SkinnedSharedPipelines::new(&device, format));
        let mesh = two_bone_quad(10.0);

        // 1. Create ONE immutable flat `Arc<SkinnedTemplateGpu>` and spawn 3 instances sharing it.
        let template = Arc::new(
            SkinnedTemplateGpu::from_mesh(&device, &mesh, None).expect("flat template uploads"),
        );
        assert_eq!(template.vertex_count(), 4);
        assert_eq!(template.bone_count(), 2);
        assert_eq!(template.section_count(), 1);
        assert_eq!(template.material_count(), 0);

        let mut inst_a = SkinnedMesh::from_shared_template(
            &device,
            Arc::clone(&shared),
            Arc::clone(&template),
        );
        let mut inst_b = SkinnedMesh::from_shared_template(
            &device,
            Arc::clone(&shared),
            inst_a.share_template(),
        );
        let mut inst_c = SkinnedMesh::from_shared_template(
            &device,
            Arc::clone(&shared),
            inst_b.share_template(),
        );

        // All 3 instances share the exact same `Arc<SkinnedTemplateGpu>` allocation.
        assert!(Arc::ptr_eq(&template, &inst_a.share_template()));
        assert!(Arc::ptr_eq(&inst_a.share_template(), &inst_b.share_template()));
        assert!(Arc::ptr_eq(&inst_b.share_template(), &inst_c.share_template()));
        assert_eq!(Arc::strong_count(&template), 4);

        // Copy-on-write material override on `inst_c` detaches ONLY `inst_c`, preserving shared
        // template immutability on `inst_a` and `inst_b`.
        inst_c
            .set_section_material_specs(
                &device,
                &queue,
                &[SkinnedMaterialSpec::flat([0.1, 0.1, 0.9])],
            )
            .expect("CoW material override succeeds");
        assert!(Arc::ptr_eq(&template, &inst_a.share_template()));
        assert!(Arc::ptr_eq(&inst_a.share_template(), &inst_b.share_template()));
        assert!(!Arc::ptr_eq(&template, &inst_c.share_template()));
        assert_eq!(inst_a.template().material_count(), 0);
        assert_eq!(inst_c.template().material_count(), 1);

        // Validate `upload_skin_inputs` error guards (wrong bone count & non-finite matrices).
        assert!(inst_a.upload_skin_inputs(&queue, &[Mat4::IDENTITY], &Mat4::IDENTITY).is_err());
        let mut nan_mat = Mat4::IDENTITY;
        nan_mat.cols[0][0] = f32::NAN;
        assert!(
            inst_a
                .upload_skin_inputs(&queue, &[Mat4::IDENTITY, nan_mat], &Mat4::IDENTITY)
                .is_err()
        );
        assert!(
            inst_a
                .upload_skin_inputs(&queue, &[Mat4::IDENTITY, Mat4::IDENTITY], &nan_mat)
                .is_err()
        );

        // 2. Give `inst_a` and `inst_b` independent bone palettes, world placements, and colours:
        //    - `inst_a`: bright red, bone 1 shifted -12 uu in Y + placed at [60, -14, 0] -> Y = -26 (left half).
        //    - `inst_b`: bright green, bone 1 shifted +12 uu in Y + placed at [60, +14, 0] -> Y = +26 (right half).
        inst_a.set_color([0.95, 0.04, 0.04]);
        inst_b.set_color([0.04, 0.95, 0.04]);

        let palette_a = [Mat4::IDENTITY, translation_mat4([0.0, -12.0, 0.0])];
        let palette_b = [Mat4::IDENTITY, translation_mat4([0.0, 12.0, 0.0])];
        let place_a = Placement::new([60.0, -14.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let place_b = Placement::new([60.0, 14.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();

        inst_a
            .upload_skin_inputs(&queue, &palette_a, &place_a)
            .expect("upload inst_a skin inputs");
        inst_b
            .upload_skin_inputs(&queue, &palette_b, &place_b)
            .expect("upload inst_b skin inputs");

        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection_with_fov(64, 64, 90.0)
            .unwrap();
        let mut neutral = Lighting::viewer();
        neutral.sun = [0.0; 3];
        neutral.sky_upper = [1.0; 3];
        neutral.sky_lower = [1.0; 3];
        neutral.exposure = 2.0;

        inst_a.set_view(&queue, &vp, &neutral);
        inst_b.set_view(&queue, &vp, &neutral);

        // Skin BOTH instances in ONE single `wgpu::ComputePass` via `encode_skin_batch`, then draw
        // both into ONE offscreen render pass!
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("batch test depth"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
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

        let viewport = (64, 64);
        let rgba = crate::anim::arms::capture_with(
            &device,
            &queue,
            format,
            viewport,
            &mut |encoder, color_view| {
                // Empty slice is a safe no-op.
                encode_skin_batch(encoder, &[]);
                // Single-pass batched compute skinning for both shared-template instances.
                encode_skin_batch(encoder, &[&inst_a, &inst_b]);

                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shared template batch draw"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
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
                inst_a.draw_in(&mut pass);
                inst_b.draw_in(&mut pass);
                Ok(())
            },
        )
        .expect("offscreen batched capture succeeds");

        // Verify exact GPU compute readback of BOTH instances' skinned buffers written in that
        // single batched compute pass (bind vertex + bone 1 Y shift + world placement).
        let verts_a = inst_a
            .read_back_current_vertices(&device, &queue)
            .expect("read back inst_a");
        let verts_b = inst_b
            .read_back_current_vertices(&device, &queue)
            .expect("read back inst_b");
        for (v, (got_a, got_b)) in mesh.vertices.iter().zip(verts_a.iter().zip(&verts_b)) {
            let exp_a = [v.position[0] + 60.0, v.position[1] - 26.0, v.position[2]];
            let exp_b = [v.position[0] + 60.0, v.position[1] + 26.0, v.position[2]];
            for k in 0..3 {
                assert!(
                    (got_a[k] - exp_a[k]).abs() < 1e-3,
                    "inst_a vertex mismatch: got={got_a:?} expected={exp_a:?}"
                );
                assert!(
                    (got_b[k] - exp_b[k]).abs() < 1e-3,
                    "inst_b vertex mismatch: got={got_b:?} expected={exp_b:?}"
                );
            }
        }

        // Verify independent rendered positions & colours in the offscreen framebuffer:
        // left pixel (x=18, y=32) = red inst_a, center (x=32, y=32) = black gap,
        // right pixel (x=46, y=32) = green inst_b.
        let px = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * 64 + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        let left_px = px(18, 32);
        let mid_px = px(32, 32);
        let right_px = px(46, 32);
        assert!(
            left_px[0] > 150 && left_px[0] > left_px[1] + 80 && left_px[0] > left_px[2] + 80,
            "left instance must render red independently, got {left_px:?}"
        );
        assert_eq!(mid_px, [0, 0, 0], "center gap between independent instances must stay unlit black");
        assert!(
            right_px[1] > 150 && right_px[1] > right_px[0] + 80 && right_px[1] > right_px[2] + 80,
            "right instance must render green independently, got {right_px:?}"
        );

        // 3. Textured shared template (`from_mesh_with_specs`) + direct `encode_skin_into_pass`:
        //    share ONE uploaded blue diffuse texture across 2 instances placed left & right.
        let blue_rgba: Vec<u8> = std::iter::repeat_n([30u8, 90, 235, 255], 16)
            .flatten()
            .collect();
        let blue_tex = rgba_to_gpu_texture("synth_shared_blue", 4, 4, &blue_rgba, 16)
            .expect("synthetic diffuse GpuTexture");
        let tex_spec = SkinnedMaterialSpec::default()
            .with_gpu_diffuse(Some(blue_tex))
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let tex_tmpl = Arc::new(
            SkinnedTemplateGpu::from_mesh_with_specs(&device, &queue, &shared, &mesh, None, &[tex_spec])
                .expect("textured SkinnedTemplateGpu uploads"),
        );
        assert_eq!(tex_tmpl.material_count(), 1);
        let tex_a = SkinnedMesh::from_shared_template(
            &device,
            Arc::clone(&shared),
            Arc::clone(&tex_tmpl),
        );
        let tex_b = SkinnedMesh::from_shared_template(
            &device,
            Arc::clone(&shared),
            tex_a.share_template(),
        );
        assert!(Arc::ptr_eq(&tex_a.share_template(), &tex_b.share_template()));

        tex_a
            .upload_skin_inputs(&queue, &palette_a, &place_a)
            .expect("upload tex_a");
        tex_b
            .upload_skin_inputs(&queue, &palette_b, &place_b)
            .expect("upload tex_b");
        tex_a.set_view(&queue, &vp, &neutral);
        tex_b.set_view(&queue, &vp, &neutral);

        let tex_rgba = crate::anim::arms::capture_with(
            &device,
            &queue,
            format,
            viewport,
            &mut |encoder, color_view| {
                {
                    let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("manual shared pass"),
                        timestamp_writes: None,
                    });
                    tex_a.encode_skin_into_pass(&mut cpass);
                    tex_b.encode_skin_into_pass(&mut cpass);
                }
                let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("textured shared template draw"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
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
                tex_a.draw_in(&mut rpass);
                tex_b.draw_in(&mut rpass);
                Ok(())
            },
        )
        .expect("textured shared capture succeeds");

        let tex_px = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * 64 + x) * 4;
            [tex_rgba[i], tex_rgba[i + 1], tex_rgba[i + 2]]
        };
        let tex_left = tex_px(18, 32);
        let tex_mid = tex_px(32, 32);
        let tex_right = tex_px(46, 32);
        assert!(
            tex_left[2] > 180 && tex_left[2] > tex_left[0] + 100,
            "left textured shared instance must render blue, got {tex_left:?}"
        );
        assert_eq!(tex_mid, [0, 0, 0]);
        assert_eq!(
            tex_left, tex_right,
            "both instances sharing the textured template must render matching diffuse tint at their independent positions"
        );

        let recorded = errors.lock().unwrap();
        assert!(
            recorded.is_empty(),
            "unexpected wgpu validation errors during shared template / batch skinning GPU test: {recorded:?}"
        );
    }

    #[test]
    fn skinned_shader_eliminates_pow_zero_hazards_and_soft_compresses_specular_and_blizzard_fog() {
        // Every `pow(` call in `SHADER` must be guarded by a strict `> 1e-6` branch (zero eager
        // `select(..., pow(...), ...)` and zero unguarded `pow(max(..., 0.0), ...)`).
        assert!(
            !SHADER.contains("pow(cos_angle"),
            "fog inscatter must use cos^6 multiplication instead of pow(cos_angle, 6.0)"
        );
        assert!(
            !SHADER.contains("pow(max(1.0 - ndotv_shaded, 0.0)"),
            "Fresnel terms must use multiplication instead of pow(max(1.0 - ndotv_shaded, 0.0), n)"
        );
        assert!(
            SHADER.contains("if (rdotl > 1e-6 && sun_vis > 0.0)")
                && SHADER.contains("if (base_atten > 1e-6)")
                && SHADER.contains("if (dl_rdotl > 1e-6 && dl_vis > 0.0)"),
            "every remaining runtime pow() in SHADER must be strictly guarded by > 1e-6"
        );
        // Count non-comment `pow(` calls in SHADER: only 4 strictly guarded `pow(max(..., 1e-6), ...)`
        // runtime pows should remain (Master_Gun sun spec, standard sun spec, dynamic light falloff,
        // dynamic light spec).
        let pow_calls = SHADER
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| l.matches("pow(").count())
            .sum::<usize>();
        let guarded_pow_calls = SHADER
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| l.matches("pow(max(").count())
            .sum::<usize>();
        assert_eq!(pow_calls, 4, "expected exactly 4 strictly guarded pow() calls in SHADER");
        assert_eq!(
            guarded_pow_calls, pow_calls,
            "every runtime pow() in SHADER must guard its base with max(..., 1e-6)"
        );

        // Direct specular preserves hue-preserving linear HDR headroom up to `SKINNED_HDR_CEILING` (16.0).
        assert!(
            SHADER.contains("spec_rgb = clamp_hdr_rgb(raw_mg_spec, SKINNED_HDR_CEILING);")
                && SHADER.contains("spec_rgb = clamp_hdr_rgb(raw_std_spec, SKINNED_HDR_CEILING);"),
            "direct specular on Master_Gun and standard skinned materials must clamp hue-preservingly at SKINNED_HDR_CEILING"
        );

        // Exact BL2 HeightFog parity replaces legacy `SLAB_TAPER_RATE` and ad-hoc `blue_excess` /
        // `near_weight` blizzard fog workarounds while preserving `skip_inline_fog`, `eye_dist > 140.0`,
        // and `SKINNED_HDR_CEILING = 16.0`.
        assert!(
            SHADER.contains("const INV_LN2: f32 = 1.44269504;")
                && SHADER.contains("let raw_ue3_exp = globals.fog_parity_extra.x > 0.5;")
                && SHADER.contains("if (!skip_inline_fog && has_eye && (fog_max > 0.0 || fog2_max > 0.0) && eye_dist > 140.0)")
                && SHADER.contains("out_rgb = out_rgb * fog.transmittance + fog.inscatter;")
                && !SHADER.contains("SLAB_TAPER_RATE")
                && !SHADER.contains("blue_excess")
                && !SHADER.contains("near_weight"),
            "skinned shader must use exact BL2 HeightFog + sun inscattering with skip_inline_fog and 140 uu viewmodel guard"
        );
    }

    #[test]
    fn w7_3_skinned_hdr_emissive_specular_contrast_and_guarded_pow_gpu() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
        use ow_core::units::Rotator;

        // 1. Static WGSL audit: every runtime `pow(` base in `SHADER` must be guarded by `max(..., 1e-6)`.
        for line in SHADER.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || !trimmed.contains("pow(") {
                continue;
            }
            assert!(
                trimmed.contains("pow(max(") && trimmed.contains("1e-6)"),
                "unguarded WGSL pow() found in anim/gpu.rs SHADER: {trimmed}"
            );
        }

        let Some((device, queue, errors)) = super::tests::headless() else {
            return;
        };
        let shared = Arc::new(SkinnedSharedPipelines::new(&device, crate::render::SCENE_HDR_FORMAT));
        let width = 32u32;
        let height = 32u32;
        let cam_pos = [-80.0, 0.0, 0.0];
        let vp = crate::camera::FlyCamera::at(cam_pos, Rotator::default())
            .view_projection(width, height)
            .unwrap();

        let quad = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([0.0, -24.0, -24.0], [0.0, 1.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 24.0, -24.0], [1.0, 1.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 24.0, 24.0], [1.0, 0.0], 2, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, -24.0, 24.0], [0.0, 0.0], 3, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["Synth.EmissiveBeacon".into()],
        );
        let normals = [[-1.0, 0.0, 0.0]; 4];

        let render_center_hdr = |spec: SkinnedMaterialSpec, lighting: &Lighting| -> [f32; 3] {
            let mut gpu = SkinnedMesh::new_with_shared_pipelines(
                &device,
                &queue,
                Arc::clone(&shared),
                &quad,
                Some(&normals),
                &[spec],
            )
            .expect("SkinnedMesh targeting SCENE_HDR_FORMAT");
            let mut enc = device.create_command_encoder(&Default::default());
            gpu.skin(&queue, &mut enc, &[Mat4::IDENTITY], &Mat4::IDENTITY).unwrap();
            let target = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("w7_3 skin hdr target"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::render::SCENE_HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            gpu.draw(&device, &queue, &mut enc, &view, (width, height), &vp, lighting);
            let bytes_per_row = (width * 8).next_multiple_of(256);
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("w7_3 skin hdr readback"),
                size: u64::from(bytes_per_row * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            queue.submit([enc.finish()]);
            let slice = staging.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let f16_to_f32 = |lo: u8, hi: u8| -> f32 {
                let bits = u16::from_le_bytes([lo, hi]);
                let sign = u32::from(bits >> 15) << 31;
                let exp = u32::from((bits >> 10) & 0x1f);
                let frac = u32::from(bits & 0x3ff);
                let f32_bits = if exp == 0 {
                    if frac == 0 {
                        sign
                    } else {
                        let mut m = frac;
                        let mut e = 127i32 - 14;
                        while (m & 0x400) == 0 {
                            m <<= 1;
                            e -= 1;
                        }
                        sign | ((e as u32) << 23) | ((m & 0x3ff) << 13)
                    }
                } else if exp == 31 {
                    sign | (0xff << 23) | (frac << 13)
                } else {
                    sign | ((exp + 112) << 23) | (frac << 13)
                };
                f32::from_bits(f32_bits)
            };
            let raw = slice.get_mapped_range().unwrap();
            let o = ((height / 2) * bytes_per_row + (width / 2) * 8) as usize;
            let px = [
                f16_to_f32(raw[o], raw[o + 1]),
                f16_to_f32(raw[o + 2], raw[o + 3]),
                f16_to_f32(raw[o + 4], raw[o + 5]),
            ];
            drop(raw);
            staging.unmap();
            px
        };

        // 2. Skinned HDR emissive beacon outputs linear HDR pixels > 1.0 preserving emerald hue.
        let black_lighting = Lighting {
            sun_direction: [0.0, 0.0, 1.0],
            sun: [0.0; 3],
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            exposure: 1.0,
            fog: crate::render::FogParams::disabled(),
        };
        let hdr_spec = SkinnedMaterialSpec::flat([0.12, 0.95, 0.28])
            .with_emissive_color([0.22, 6.20, 1.15])
            .with_ink_strength(0.0);
        let emis_px = render_center_hdr(hdr_spec, &black_lighting);
        assert!(
            emis_px[1] > 2.5 && emis_px[1] > emis_px[0] * 4.0 && emis_px[1] > emis_px[2] * 2.5,
            "skinned HDR emissive must output linear G > 2.5 emerald-green ready for bloom, got {emis_px:?}"
        );

        // 3. Master_Creature raised spike highlight vs dark crease preserves dark crevices while popping highlights.
        let mk_mask_tex = |light_rgba: [u8; 4]| -> GpuTexture {
            // Horizontal split: left half = light/shadow mask, right half = zone mask (R=1 -> Zone A).
            let mut rgba = Vec::with_capacity(4 * 2 * 4);
            for _y in 0..2 {
                for x in 0..4 {
                    if x < 2 {
                        rgba.extend_from_slice(&light_rgba);
                    } else {
                        rgba.extend_from_slice(&[255, 0, 0, 255]);
                    }
                }
            }
            crate::story_actors::rgba_to_gpu_texture("w7_3_mask", 4, 2, &rgba, 4).unwrap()
        };
        let mut mg = MasterGunGpuParams::default();
        mg.enabled = true;
        mg.midtone_a = [0.22, 0.25, 0.48];
        mg.hilight_a = [0.40, 0.65, 0.72];
        mg.shadow_a = [0.08, 0.09, 0.18];
        mg.highlights_intensity = 1.0;
        mg.shadows_intensity = 1.0;
        mg.spec_power = 16.0;
        mg.detail_channel = 3;
        mg.diffuse_scale = 1.0;
        let sunlit = Lighting {
            sun_direction: [-1.0, 0.0, 0.0],
            sun: [1.8, 1.8, 1.8],
            sky_upper: [0.35, 0.45, 0.65],
            sky_lower: [0.15, 0.18, 0.24],
            exposure: 1.0,
            fog: crate::render::FogParams::disabled(),
        };
        let mut spike_spec = SkinnedMaterialSpec::flat([1.0, 1.0, 1.0])
            .with_specular_intensity(0.32)
            .with_ink_strength(0.0);
        spike_spec.master_gun = Some(mg.clone());
        spike_spec.gpu_masks = Some(mk_mask_tex([255, 0, 0, 255]));
        spike_spec.masks_horizontal_split = true;
        spike_spec.masks_srgb = true;

        let mut crease_spec = SkinnedMaterialSpec::flat([1.0, 1.0, 1.0])
            .with_specular_intensity(0.32)
            .with_ink_strength(0.0);
        crease_spec.master_gun = Some(mg);
        crease_spec.gpu_masks = Some(mk_mask_tex([0, 255, 0, 255]));
        crease_spec.masks_horizontal_split = true;
        crease_spec.masks_srgb = true;

        let spike_px = render_center_hdr(spike_spec, &sunlit);
        let crease_px = render_center_hdr(crease_spec, &sunlit);
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!(
            luma(spike_px) > luma(crease_px) * 2.5,
            "raised Master_Creature highlight must strongly exceed dark crease without washout: spike={spike_px:?} crease={crease_px:?}"
        );
        assert!(errors.lock().unwrap().is_empty(), "unexpected wgpu validation errors");
    }
}
