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

use std::sync::{Arc, Mutex};

use ow_assets::skeletal::SkeletalMesh;
use ow_assets::texture::TextureAsset;
use wgpu::util::DeviceExt;

use crate::anim::pose::{Pose, Skeleton};
use crate::bsp_draw::usable_mip_chain;
use crate::frame::{Affine, Mat4, Placement};
use crate::render::{DEPTH_FORMAT, Lighting};

/// Most bones the palette holds (the installed arms have 47, the body 27).
pub const MAX_BONES: usize = 256;
/// Compute workgroup size (vertices per group).
pub const WORKGROUP: u32 = 64;
/// The arms' flat colour, linear RGB (a host choice: a neutral skin tone).
pub const SKIN_COLOR: [f32; 3] = [0.55, 0.42, 0.36];
/// Bytes of one skinned vertex in the output buffer: position (vec4) and normal (vec4).
pub const OUT_VERTEX_BYTES: u64 = 32;
/// Bytes of one static UV entry in vertex buffer 1: `vec2<f32>`.
const UV_VERTEX_BYTES: u64 = 8;
/// Bytes of the compute uniform: the placement (mat4) and the vertex count (vec4<u32>).
const PARAMS_BYTES: u64 = 80;
/// Bytes of the draw uniform: view-projection, sun direction, sun, sky upper, sky lower, exposure, colour.
const GLOBALS_BYTES: u64 = 160;
/// Bytes of the per-section material uniform: `diffuse_color`, `emissive_and_clip`, `flags`.
const MATERIAL_BYTES: u64 = 48;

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

// Each source vertex is three vec4s: (position, 1), (normal, 0), (weights). Its four bone indices are one vec4<u32>.
@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= params.count.x) {
        return;
    }
    let p = vec4<f32>(src[3u * i].xyz, 1.0);
    let n = vec4<f32>(src[3u * i + 1u].xyz, 0.0);
    let w = src[3u * i + 2u];
    let b = bones[i];
    var sp = vec4<f32>(0.0);
    var sn = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (w[k] != 0.0) {
            let m = palette[b[k]];
            sp = sp + w[k] * (m * p);
            sn = sn + w[k] * (m * n);
        }
    }
    // Skinned in model space; then placed (module notes).
    dst[2u * i] = params.place * vec4<f32>(sp.xyz, 1.0);
    dst[2u * i + 1u] = params.place * vec4<f32>(sn.xyz, 0.0);
}

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sun: vec4<f32>,
    sky_upper: vec4<f32>,
    sky_lower: vec4<f32>,
    params: vec4<f32>,
    color: vec4<f32>,
};

struct SkinMaterial {
    // xyz = linear diffuse tint (or fallback * tint when untextured), w = unused
    diffuse_color: vec4<f32>,
    // xyz = linear emissive colour/multiplier, w = alpha clip threshold (< 0 disables)
    emissive_and_clip: vec4<f32>,
    // x = use_diffuse_tex, y = use_normal_tex, z = use_emissive_tex, w = use_global_color
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var emissive_tex: texture_2d<f32>;
@group(1) @binding(3) var mat_sampler: sampler;
@group(1) @binding(4) var<uniform> material: SkinMaterial;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) world_pos: vec3<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.clip = globals.view_proj * vec4<f32>(position.xyz, 1.0);
    out.normal = normal.xyz;
    out.uv = uv;
    out.world_pos = position.xyz;
    return out;
}

// Clean-room screen-space cotangent frame perturbation guarded against degenerate derivatives (UNVERIFIED).
fn perturb_normal(
    unit_n: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
    map_sample: vec3<f32>,
) -> vec3<f32> {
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

    let map_xy = map_sample.xy * 2.0 - 1.0;
    let map_z = max(map_sample.z * 2.0 - 1.0, 0.001);
    let perturbed = t * map_xy.x + b * map_xy.y + unit_n * map_z;
    let p_len = length(perturbed);
    if (p_len <= 1e-6) {
        return unit_n;
    }
    return perturbed / p_len;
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

    var base_rgb = material.diffuse_color.rgb;
    var base_a = 1.0;
    if (material.flags.w > 0.5) {
        base_rgb = globals.color.rgb;
    } else if (material.flags.x > 0.5) {
        base_rgb = diff_sample.rgb * material.diffuse_color.rgb;
        base_a = diff_sample.a;
    }
    if (material.emissive_and_clip.w >= 0.0 && base_a < material.emissive_and_clip.w) {
        discard;
    }

    var n = in.normal;
    if (!front) {
        n = -n;
    }
    // The scene shader's lit rule (crate::render, H8).
    let len = length(n);
    var unit = vec3<f32>(0.0, 0.0, 1.0);
    if (len > 1e-6) {
        unit = n / len;
    }
    var shaded_n = unit;
    if (material.flags.y > 0.5 && len > 1e-6) {
        shaded_n = perturb_normal(unit, dp1, dp2, duv1, duv2, norm_sample);
    }
    var sun = vec3<f32>(0.0, 0.0, 0.0);
    let sun_len = length(globals.sun_dir.xyz);
    if (len > 1e-6 && sun_len > 1e-6) {
        sun = globals.sun.rgb * max(dot(shaded_n, globals.sun_dir.xyz / sun_len), 0.0);
    }
    let sky = mix(globals.sky_lower.rgb, globals.sky_upper.rgb, shaded_n.z * 0.5 + 0.5);
    let light = (sky + sun) * globals.params.x;

    // Emissive glow with soft high-intensity roll-off matching crate::render (UNVERIFIED).
    var emis_rgb = vec3<f32>(0.0, 0.0, 0.0);
    if (material.flags.w <= 0.5) {
        let emis_tex = select(vec3<f32>(1.0, 1.0, 1.0), emis_sample, material.flags.z > 0.5);
        let raw_emis = max(emis_tex * material.emissive_and_clip.rgb, vec3<f32>(0.0));
        emis_rgb = raw_emis / (vec3<f32>(1.0) + raw_emis * 0.25);
    }
    return vec4<f32>(base_rgb * light + emis_rgb, 1.0);
}
"#;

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

fn pack_material_uniform(
    diffuse_color: [f32; 3],
    emissive_color: [f32; 3],
    alpha_clip: f32,
    flags: [f32; 4],
) -> [u8; MATERIAL_BYTES as usize] {
    let raw = [
        diffuse_color[0],
        diffuse_color[1],
        diffuse_color[2],
        1.0,
        emissive_color[0],
        emissive_color[1],
        emissive_color[2],
        alpha_clip,
        flags[0],
        flags[1],
        flags[2],
        flags[3],
    ];
    let mut out = [0u8; MATERIAL_BYTES as usize];
    for (i, v) in raw.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn create_dummy_texture_view(device: &wgpu::Device, label: &str, srgb: bool) -> wgpu::TextureView {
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
    tex.create_view(&Default::default())
}

fn upload_texture_asset(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    asset: &TextureAsset,
    srgb: bool,
) -> Option<wgpu::TextureView> {
    let max_dim = device.limits().max_texture_dimension_2d;
    let chain = usable_mip_chain(asset, max_dim);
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

#[derive(Debug, Clone, Copy)]
struct DrawSection {
    material: usize,
    index_start: u32,
    index_end: u32,
}

/// A skeletal mesh on the GPU: its bind vertices, static UVs, bone palette, skinned output, per-section material
/// bind groups, and the compute + render pipelines.
pub struct SkinnedMesh {
    vertex_count: u32,
    bone_count: usize,
    palette: wgpu::Buffer,
    out: wgpu::Buffer,
    uvs: wgpu::Buffer,
    indices: wgpu::Buffer,
    sections: Vec<DrawSection>,
    /// Kept with the mesh; the compute bind group reads it.
    params: wgpu::Buffer,
    compute: wgpu::ComputePipeline,
    compute_group: wgpu::BindGroup,
    draw: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dummy_srgb: wgpu::TextureView,
    dummy_linear: wgpu::TextureView,
    default_material_group: wgpu::BindGroup,
    material_groups: Vec<wgpu::BindGroup>,
    depth: Option<(wgpu::TextureView, u32, u32)>,
    color: [f32; 3],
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
        let mut src = Vec::with_capacity(mesh.vertices.len() * 12);
        let mut bones = Vec::with_capacity(mesh.vertices.len() * 4);
        let mut uv_data = Vec::with_capacity(mesh.vertices.len() * 2);
        for (v, n) in mesh.vertices.iter().zip(normals) {
            if !v.position.iter().all(|c| c.is_finite())
                || !n.iter().all(|c| c.is_finite())
                || !v.uv.iter().all(|c| c.is_finite())
            {
                return Err("a vertex position, normal, or UV is not finite".into());
            }
            if v.influences.len() > 4 || v.influences.iter().any(|i| i.bone >= bone_count) {
                return Err(
                    "a vertex has more than four influences or names a missing bone".into(),
                );
            }
            let mut w = [0.0f32; 4];
            let mut b = [0u32; 4];
            for (k, inf) in v.influences.iter().enumerate() {
                if !inf.weight.is_finite() {
                    return Err("a vertex influence weight is not finite".into());
                }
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
            ]);
            src.extend_from_slice(&w);
            bones.extend_from_slice(&b);
            uv_data.extend_from_slice(&v.uv);
        }
        if mesh.indices.iter().any(|i| *i >= vertex_count) {
            return Err("an index points past the vertices".into());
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
        let palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin palette"),
            size: (bone_count * 64) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned vertices"),
            size: u64::from(vertex_count) * OUT_VERTEX_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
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
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin params"),
            size: PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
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
        let compute_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin compute"),
            layout: &compute_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: src.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: bones.as_entire_binding(),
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
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skin globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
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
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin material"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("skin sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let dummy_srgb = create_dummy_texture_view(device, "skin dummy srgb", true);
        let dummy_linear = create_dummy_texture_view(device, "skin dummy linear", false);
        let default_material_group = Self::make_material_group(
            device,
            &material_layout,
            &sampler,
            &dummy_srgb,
            &dummy_linear,
            &dummy_srgb,
            &pack_material_uniform(SKIN_COLOR, [0.0; 3], -1.0, [0.0, 0.0, 0.0, 1.0]),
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
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: UV_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![2 => Float32x2],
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
        Ok(SkinnedMesh {
            vertex_count,
            bone_count,
            palette,
            out,
            uvs,
            indices,
            sections,
            params,
            compute,
            compute_group,
            draw,
            globals,
            globals_group,
            material_layout,
            sampler,
            dummy_srgb,
            dummy_linear,
            default_material_group,
            material_groups: Vec::new(),
            depth: None,
            color: SKIN_COLOR,
        })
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
        let computed;
        let normals = match normals {
            Some(n) => n,
            None => {
                computed = bind_normals(mesh);
                &computed
            }
        };
        let mut gpu = Self::new(device, format, mesh, normals)?;
        gpu.set_section_materials(device, queue, materials)?;
        Ok(gpu)
    }

    /// Replaces the per-section material bind groups (indexed by `SkinSection::material`). Passing an empty slice
    /// reverts every section to the flat global colour (`self.color`).
    pub fn set_section_materials(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        materials: &[SkinnedMaterialInput],
    ) -> Result<(), String> {
        // Validate every material input upfront before mutating GPU bind groups.
        for (i, mat) in materials.iter().enumerate() {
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
        }
        let mut groups = Vec::with_capacity(materials.len());
        for (i, mat) in materials.iter().enumerate() {
            let uploaded_diff = mat.diffuse.as_ref().and_then(|t| {
                upload_texture_asset(device, queue, &format!("skin diff[{i}]"), t, true)
            });
            let uploaded_norm = mat.normal.as_ref().and_then(|t| {
                upload_texture_asset(device, queue, &format!("skin norm[{i}]"), t, false)
            });
            let uploaded_emis = mat.emissive.as_ref().and_then(|t| {
                upload_texture_asset(device, queue, &format!("skin emis[{i}]"), t, true)
            });

            let use_diff = if uploaded_diff.is_some() { 1.0 } else { 0.0 };
            let use_norm = if uploaded_norm.is_some() { 1.0 } else { 0.0 };
            let use_emis = if uploaded_emis.is_some() { 1.0 } else { 0.0 };

            let diffuse_color = if uploaded_diff.is_some() {
                mat.diffuse_tint
            } else {
                [
                    mat.color_fallback[0] * mat.diffuse_tint[0],
                    mat.color_fallback[1] * mat.diffuse_tint[1],
                    mat.color_fallback[2] * mat.diffuse_tint[2],
                ]
            };
            let emissive_color = if mat.emissive.is_some() && uploaded_emis.is_none() {
                [0.0, 0.0, 0.0]
            } else {
                mat.emissive_color
            };
            let alpha_clip = mat.alpha_clip.unwrap_or(-1.0);
            let params = pack_material_uniform(
                diffuse_color,
                emissive_color,
                alpha_clip,
                [use_diff, use_norm, use_emis, 0.0],
            );

            let diff_view = uploaded_diff.as_ref().unwrap_or(&self.dummy_srgb);
            let norm_view = uploaded_norm.as_ref().unwrap_or(&self.dummy_linear);
            let emis_view = uploaded_emis.as_ref().unwrap_or(&self.dummy_srgb);
            groups.push(Self::make_material_group(
                device,
                &self.material_layout,
                &self.sampler,
                diff_view,
                norm_view,
                emis_view,
                &params,
            ));
        }
        self.material_groups = groups;
        Ok(())
    }

    fn make_material_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        diffuse: &wgpu::TextureView,
        normal: &wgpu::TextureView,
        emissive: &wgpu::TextureView,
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
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    pub fn bone_count(&self) -> usize {
        self.bone_count
    }

    /// Number of non-empty draw sections recorded for this mesh.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// The mesh's internal first-person reverse-Z depth view (populated after [`SkinnedMesh::draw`]), so a second
    /// viewmodel (such as a held 3D weapon) can draw into it via [`SkinnedMesh::draw_into_depth`] and occlude against
    /// this mesh without clearing depth.
    pub fn depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.depth.as_ref().map(|(view, _, _)| view)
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
        if palette.len() != self.bone_count {
            return Err(format!(
                "a palette of {} matrices for {} bones",
                palette.len(),
                self.bone_count
            ));
        }
        if !palette.iter().all(Mat4::is_finite) {
            return Err("a palette matrix is not finite".into());
        }
        if !place.is_finite() {
            return Err("the placement is not finite".into());
        }
        queue.write_buffer(&self.palette, 0, &palette_bytes(palette));
        let mut params = palette_bytes(std::slice::from_ref(place));
        for v in [self.vertex_count, 0, 0, 0] {
            params.extend_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.params, 0, &params);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("skin"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.compute);
        pass.set_bind_group(0, &self.compute_group, &[]);
        pass.dispatch_workgroups(self.vertex_count.div_ceil(WORKGROUP), 1, 1);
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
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

    /// Writes the draw's view-projection, lighting and colour, for [`SkinnedMesh::draw_in`] (call before the pass).
    pub fn set_view(&self, queue: &wgpu::Queue, view_proj: &Mat4, lighting: &Lighting) {
        let mut globals = palette_bytes(std::slice::from_ref(view_proj));
        for v3 in [
            lighting.sun_direction,
            lighting.sun,
            lighting.sky_upper,
            lighting.sky_lower,
        ] {
            globals.extend(floats(&[v3[0], v3[1], v3[2], 0.0]));
        }
        globals.extend(floats(&[lighting.exposure, 0.0, 0.0, 0.0]));
        globals.extend(floats(&[self.color[0], self.color[1], self.color[2], 1.0]));
        queue.write_buffer(&self.globals, 0, &globals);
    }

    /// Draws the skinned vertices section by section into a pass the caller owns, which must have this mesh's target
    /// format and a [`DEPTH_FORMAT`] depth attachment (the scene pass of `crate::render::SceneRenderer::encode_with`
    /// does). Call after [`SkinnedMesh::skin`] and [`SkinnedMesh::set_view`], before the pass begins.
    pub fn draw_in(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.sections.is_empty() {
            return;
        }
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_vertex_buffer(0, self.out.slice(..));
        pass.set_vertex_buffer(1, self.uvs.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        for sec in &self.sections {
            let mat_group = self
                .material_groups
                .get(sec.material)
                .unwrap_or(&self.default_material_group);
            pass.set_bind_group(1, mat_group, &[]);
            pass.draw_indexed(sec.index_start..sec.index_end, 0, 0..1);
        }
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
        let bytes = u64::from(self.vertex_count) * OUT_VERTEX_BYTES;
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
            .chunks_exact(32)
            .map(|v| {
                let f = |k: usize| f32::from_le_bytes([v[k], v[k + 1], v[k + 2], v[k + 3]]);
                [f(0), f(4), f(8)]
            })
            .collect();
        drop(data);
        readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests;
