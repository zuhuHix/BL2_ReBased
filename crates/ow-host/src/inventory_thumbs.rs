//! Owner: lane VP-INV2 (`lane/vp-inv2-3d-weapon-and-gear-thumbnails`). Self-contained, zero-overhead-when-closed
//! 3D Borderlands 2 Gestalt weapon thumbnail renderer, 4x-supersampled anti-aliased gear/fallback icon rasterizer,
//! bounded lazy LRU GPU thumbnail cache, and occlusion-aware GPU cell compositor for `UI_StatusMenu.StatusMenu`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-18-inventory-3d-weapon-thumbnails.md`.
//!
//! ## Verification status (`AGENTS.md` rule 7)
//! Every host presentation rule in this module is a clean-room approximation and remains **UNVERIFIED** in the
//! running game (no live `bl-sdk` session was run on this lane):
//! - Offscreen 2x-supersampled (`512x224` -> `256x112`) 3D Gestalt weapon thumbnail rendering via
//!   [`crate::viewmodel::assemble_weapon_slot_visual`] + [`crate::anim::gpu::SkinnedMesh`] (`Master_Gun` multi-region
//!   shading, tangent-space normal maps, comic ink contours), side-3/4 telephoto perspective camera fitting, and
//!   studio lighting preset (**UNVERIFIED**).
//! - Pure-Rust 4x4-supersampled SDF/polygon gear (`160x120`) and fallback weapon (`256x112`) icons derived from the
//!   original placeholder silhouettes in `tools/hud_overlay/inventory.js` with metallic bevel shading and rarity
//!   tinting (**UNVERIFIED**).
//! - Bounded LRU GPU cache (`64` textures, ~7 MiB VRAM cap) and occlusion-aware WGSL cell compositor with `contain`
//!   aspect-ratio fitting, scroll `clip_rect_px`, and up to 2 screen-space `card_occluders_px` (**UNVERIFIED**).

use std::collections::BTreeMap;
use std::path::PathBuf;

use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::{DetMap, ParityMode};
use ow_core::num::{pow_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use wgpu::util::DeviceExt;

use crate::anim::gpu::SkinnedMesh;
use crate::frame::{
    Affine, Mat4, Placement, ToEngine, perspective_reverse_z_infinite, rotator_axes, view_matrix,
};
use crate::inventory::{GearSlotKind, InventoryOverlayView};
use crate::inventory_movie::{
    CellVisualSlot, InventoryVisualLayout, STATUS_MENU_STAGE_HEIGHT, STATUS_MENU_STAGE_WIDTH,
};
use crate::loadout::{LoadoutSlot, WeaponFamily};
use crate::material::MaterialLibrary;
use crate::render::{DEPTH_FORMAT, Lighting};
use crate::scene::{Scene, SceneAssets};
use crate::viewmodel::{
    WeaponVisualReport, WeaponVisualSlot, assemble_weapon_slot_visual,
    native_weapon_bone_alignment,
};

// ---------------------------------------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------------------------------------

/// Cached 3D weapon and fallback weapon thumbnail width in texels (`UNVERIFIED` host choice).
pub const WEAPON_THUMB_WIDTH: u32 = 256;
/// Cached 3D weapon and fallback weapon thumbnail height in texels (`UNVERIFIED` host choice).
pub const WEAPON_THUMB_HEIGHT: u32 = 112;
/// Internal 2x SSAA render target width for anti-aliased 3D weapon thumbnails (`UNVERIFIED` host choice).
const WEAPON_SSAA_WIDTH: u32 = WEAPON_THUMB_WIDTH * 2;
/// Internal 2x SSAA render target height for anti-aliased 3D weapon thumbnails (`UNVERIFIED` host choice).
const WEAPON_SSAA_HEIGHT: u32 = WEAPON_THUMB_HEIGHT * 2;

/// Cached gear icon width in texels (`160x120`, 4:3 matching `tools/hud_overlay/inventory.js`; `UNVERIFIED`).
pub const GEAR_ICON_WIDTH: u32 = 160;
/// Cached gear icon height in texels (`UNVERIFIED`).
pub const GEAR_ICON_HEIGHT: u32 = 120;

/// Default bounded cache capacity (~64 textures, <= ~7 MiB VRAM; `UNVERIFIED` host choice).
pub const DEFAULT_THUMB_CACHE_CAPACITY: usize = 64;

/// Maximum simultaneous screen-space item card occluders (`mainCard.bkgd`, `compareCard.bkgd`).
pub const MAX_CARD_OCCLUDERS: usize = 2;

/// Texture format shared by all cached 3D weapon and CPU-rendered gear thumbnails.
///
/// `SkinnedMesh` outputs linear RGB (hardware encodes linear -> sRGB into `Rgba8UnormSrgb`), and CPU icon
/// rasterizers emit sRGB RGBA8 bytes (hardware decodes sRGB -> linear on sample in [`InventoryThumbCompositor`]).
pub const THUMB_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Default vertical FOV in degrees for the 3D weapon thumbnail telephoto studio camera (`UNVERIFIED`).
pub const WEAPON_THUMB_FOV_DEG: f32 = 26.0;
/// Target fraction of thumbnail half-extents filled by the weapon (0.90 = ~10% total margin; `UNVERIFIED`).
pub const WEAPON_THUMB_FILL_FRACTION: f64 = 0.90;
/// Subtle upward nose-tilt applied to weapons in thumbnail profile (degrees; `UNVERIFIED`).
const WEAPON_THUMB_NOSE_UP_DEG: f64 = 6.0;
/// Side-3/4 horizontal camera yaw in degrees (base `-90°` looks from `+Y` toward `-Y` so `+X` barrel points right;
/// `-102°` adds a `12°` 3/4 perspective reveal of barrel/receiver depth; `UNVERIFIED`).
const WEAPON_THUMB_CAM_YAW_DEG: f64 = -102.0;
/// Slight downward camera pitch in degrees so top rails, scopes, and receiver bevels read clearly (`UNVERIFIED`).
const WEAPON_THUMB_CAM_PITCH_DEG: f64 = -8.0;

// ---------------------------------------------------------------------------------------------------------------
// Deterministic thumbnail cache key
// ---------------------------------------------------------------------------------------------------------------

fn quantize_rgb(rgb: [f32; 3]) -> [u8; 3] {
    let q = |v: f32| -> u8 {
        if !v.is_finite() {
            return 0;
        }
        let clamped = f64::from(v.clamp(0.0, 1.0)) * 255.0 + 0.5;
        trunc_i32_f64(clamped).clamp(0, 255) as u8
    };
    [q(rgb[0]), q(rgb[1]), q(rgb[2])]
}

fn fnv1a_part_overrides(overrides: &[(String, [f32; 4])]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mix_bytes = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (name, val) in overrides {
        for b in name.bytes() {
            mix_bytes(&mut hash, &[b.to_ascii_lowercase()]);
        }
        mix_bytes(&mut hash, &[0xff]);
        for &c in val {
            let bits = if c.is_finite() {
                if c == 0.0 { 0u32 } else { c.to_bits() }
            } else {
                0x7fc0_0000
            };
            mix_bytes(&mut hash, &bits.to_le_bytes());
        }
    }
    hash
}

/// Deterministic cache key identifying an inventory thumbnail texture (`O(log N)` lookup via `BTreeMap`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThumbKey {
    /// Rolled 3D BL2 Gestalt weapon keyed by item id + full visual assembly fingerprint.
    Weapon3d {
        item_id: u64,
        family: WeaponFamily,
        gestalt_def_path: Option<String>,
        gestalt_fragments: Vec<String>,
        skin_material_path: Option<String>,
        part_override_hash: u64,
        rarity_rgb: [u8; 3],
    },
    /// Fallback 2D silhouette weapon icon (shared across identical family + rarity).
    WeaponFallback {
        family: WeaponFamily,
        rarity_rgb: [u8; 3],
    },
    /// Anti-aliased gear icon (shared across identical gear slot kind + rarity).
    Gear {
        kind: GearSlotKind,
        rarity_rgb: [u8; 3],
    },
}

impl ThumbKey {
    /// Builds the deterministic [`ThumbKey`] for a rolled [`LoadoutSlot`].
    pub fn for_weapon(item_id: u64, slot: &LoadoutSlot) -> Self {
        Self::Weapon3d {
            item_id,
            family: slot.weapon_type,
            gestalt_def_path: slot.gestalt_def_path.clone(),
            gestalt_fragments: slot.gestalt_fragments.clone(),
            skin_material_path: slot.skin_material_path.clone(),
            part_override_hash: fnv1a_part_overrides(&slot.part_vector_overrides),
            rarity_rgb: quantize_rgb(slot.rarity_color),
        }
    }

    /// Builds the deterministic [`ThumbKey`] for a fallback 2D weapon silhouette.
    pub fn for_weapon_fallback(family: WeaponFamily, rarity_color: [f32; 3]) -> Self {
        Self::WeaponFallback {
            family,
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Builds the deterministic [`ThumbKey`] for a non-weapon gear slot icon.
    pub fn for_gear(kind: GearSlotKind, rarity_color: [f32; 3]) -> Self {
        Self::Gear {
            kind,
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3D Weapon Thumbnail Framing & Studio Lighting (UNVERIFIED host approximation)
// ---------------------------------------------------------------------------------------------------------------

/// Computed world placement, telephoto camera matrix, and tight projected NDC extents for a 3D weapon thumbnail.
#[derive(Debug, Clone)]
pub struct WeaponThumbFraming {
    pub placement: Affine,
    pub view_proj: Mat4,
    pub eye: [f32; 3],
    pub aabb_min: [f32; 3],
    pub aabb_max: [f32; 3],
    pub ndc_min: [f32; 2],
    pub ndc_max: [f32; 2],
}

fn deg_to_ru(deg: f64) -> i32 {
    trunc_i32_f64(deg * (65536.0 / 360.0) + if deg >= 0.0 { 0.5 } else { -0.5 })
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize3_f32(v: [f32; 3]) -> [f32; 3] {
    let len = sqrt_f64(
        f64::from(v[0]) * f64::from(v[0])
            + f64::from(v[1]) * f64::from(v[1])
            + f64::from(v[2]) * f64::from(v[2]),
    );
    if len.is_finite() && len > 1e-8 {
        [
            (f64::from(v[0]) / len) as f32,
            (f64::from(v[1]) / len) as f32,
            (f64::from(v[2]) / len) as f32,
        ]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Crisp studio lighting preset for 3D weapon inventory thumbnails (`UNVERIFIED` host approximation).
///
/// Uses a bright warm key shining from upper-front-left onto the weapon's `+Y` profile face, a cool ECHO sky rim
/// on top bevels, and a lifted underside fill so dark gunmetal pops clearly against BL2's dark blue-steel cells.
pub fn studio_weapon_lighting() -> Lighting {
    Lighting {
        sun_direction: normalize3_f32([-0.34, 0.72, 0.60]),
        sun: [1.30, 1.22, 1.10],
        sky_upper: [0.58, 0.72, 0.90],
        sky_lower: [0.30, 0.33, 0.40],
        exposure: 1.16,
        ..Lighting::viewer()
    }
}

/// Evaluates the exact rest-pose skinned position of vertex `v` in model space, matching `anim/gpu.rs` `cs_main`.
fn bind_skinned_vertex_position(
    v: &ow_assets::skeletal::SkinVertex,
    palette: &[Mat4],
) -> [f64; 3] {
    if v.influences.is_empty() || palette.is_empty() {
        return [
            f64::from(v.position[0]),
            f64::from(v.position[1]),
            f64::from(v.position[2]),
        ];
    }
    let mut acc = [0.0f64; 3];
    let mut any = false;
    for inf in v.influences.iter().take(4) {
        if inf.weight == 0.0 || !inf.weight.is_finite() {
            continue;
        }
        let Some(m) = palette.get(inf.bone) else {
            continue;
        };
        let p = m.apply([v.position[0], v.position[1], v.position[2], 1.0]);
        let w = f64::from(inf.weight);
        acc[0] += w * f64::from(p[0]);
        acc[1] += w * f64::from(p[1]);
        acc[2] += w * f64::from(p[2]);
        any = true;
    }
    if any {
        acc
    } else {
        [
            f64::from(v.position[0]),
            f64::from(v.position[1]),
            f64::from(v.position[2]),
        ]
    }
}

/// Computes the world-space placement and tight perspective `view_proj` framing `visual` in Borderlands 2's
/// classic side-3/4 inventory profile (`+X` barrel pointing right, `+Z` scope/top pointing up, slight upward nose
/// tilt and 3/4 depth angle, tightly fit around every rest-pose vertex with ~10% margin; **UNVERIFIED**).
pub fn compute_weapon_thumb_framing(
    visual: &WeaponVisualSlot,
    width: u32,
    height: u32,
) -> Result<WeaponThumbFraming, String> {
    if width == 0 || height == 0 {
        return Err("thumbnail dimensions must be non-zero".into());
    }
    if visual.assembled.mesh.vertices.is_empty() {
        return Err("weapon mesh has no vertices".into());
    }

    // 1. Align BL2 local weapon axes (-Y barrel forward, +X right, +Z up) to (+X barrel right, +Y toward camera,
    //    +Z up), then apply a gentle nose-up pitch tilt around +Y so the silhouette looks dynamic in rectangular cells.
    let align_axes = native_weapon_bone_alignment();
    let nose_up = Placement::new(
        [0.0, 0.0, 0.0],
        Rotator::new(deg_to_ru(WEAPON_THUMB_NOSE_UP_DEG), 0, 0),
        1.0,
        [1.0, 1.0, 1.0],
    )
    .affine()
    .ok_or_else(|| "invalid nose-up placement".to_string())?;
    let base_rot = align_axes.then(&nose_up);

    // 2. Transform all rest-pose skinned vertices through `base_rot` and compute tight AABB.
    let mut rotated_pts: Vec<[f64; 3]> = Vec::with_capacity(visual.assembled.mesh.vertices.len());
    let mut aabb_min = [f64::INFINITY; 3];
    let mut aabb_max = [f64::NEG_INFINITY; 3];
    for v in &visual.assembled.mesh.vertices {
        let sp = bind_skinned_vertex_position(v, &visual.bind_palette);
        let rp = base_rot.point(sp);
        if !rp.iter().all(|c| c.is_finite()) {
            continue;
        }
        for k in 0..3 {
            if rp[k] < aabb_min[k] {
                aabb_min[k] = rp[k];
            }
            if rp[k] > aabb_max[k] {
                aabb_max[k] = rp[k];
            }
        }
        rotated_pts.push(rp);
    }
    if rotated_pts.is_empty()
        || !aabb_min.iter().all(|c| c.is_finite())
        || !aabb_max.iter().all(|c| c.is_finite())
    {
        return Err("weapon mesh has no finite vertices".into());
    }

    // 3. Center the weapon's AABB midpoint at world origin so lighting & camera stay near origin.
    let center = [
        0.5 * (aabb_min[0] + aabb_max[0]),
        0.5 * (aabb_min[1] + aabb_max[1]),
        0.5 * (aabb_min[2] + aabb_max[2]),
    ];
    let recenter = Affine {
        rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [-center[0], -center[1], -center[2]],
    };
    let placement = base_rot.then(&recenter);
    if !placement.is_finite() {
        return Err("computed weapon thumbnail placement is not finite".into());
    }

    let centered_pts: Vec<[f64; 3]> = rotated_pts
        .iter()
        .map(|p| [p[0] - center[0], p[1] - center[1], p[2] - center[2]])
        .collect();
    let centered_min = [
        (aabb_min[0] - center[0]) as f32,
        (aabb_min[1] - center[1]) as f32,
        (aabb_min[2] - center[2]) as f32,
    ];
    let centered_max = [
        (aabb_max[0] - center[0]) as f32,
        (aabb_max[1] - center[1]) as f32,
        (aabb_max[2] - center[2]) as f32,
    ];

    // 4. Camera basis: side-3/4 view looking from +Y (slightly front-right and elevated) toward origin.
    let cam_rot = Rotator::new(
        deg_to_ru(WEAPON_THUMB_CAM_PITCH_DEG),
        deg_to_ru(WEAPON_THUMB_CAM_YAW_DEG),
        0,
    );
    let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);

    let aspect = f64::from(width) / f64::from(height);
    let half_fov_rad = f64::from(WEAPON_THUMB_FOV_DEG) * (std::f64::consts::PI / 360.0);
    let tan_y = tan_f64(half_fov_rad);
    let tan_x = tan_y * aspect;
    let fill = WEAPON_THUMB_FILL_FRACTION;

    // 5. Solve exact perspective distance so EVERY vertex projects inside [-fill, +fill] NDC,
    //    then perform 2 optical recentering iterations in camera right/up space to balance perspective foreshortening.
    let mut target = [0.0f64; 3];
    let near = 1.0f32;

    for _iter in 0..3 {
        let mut req_dist = 10.0f64;
        for p in &centered_pts {
            let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
            let vr = dot3(rel, cam_right);
            let vu = dot3(rel, cam_up);
            let vf = dot3(rel, cam_fwd);
            // View depth z = dist + vf must keep |vr|/(z*tan_x) <= fill, |vu|/(z*tan_y) <= fill, and z >= near * 4.
            let d_x = vr.abs() / (fill * tan_x) - vf;
            let d_y = vu.abs() / (fill * tan_y) - vf;
            let d_near = f64::from(near) * 4.0 - vf;
            req_dist = req_dist.max(d_x).max(d_y).max(d_near);
        }
        let dist = req_dist;

        // Measure actual perspective NDC bounds from this eye and shift target so NDC midpoint sits at (0, 0).
        let mut ndc_x_min = f64::INFINITY;
        let mut ndc_x_max = f64::NEG_INFINITY;
        let mut ndc_y_min = f64::INFINITY;
        let mut ndc_y_max = f64::NEG_INFINITY;
        for p in &centered_pts {
            let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
            let vr = dot3(rel, cam_right);
            let vu = dot3(rel, cam_up);
            let z = (dist + dot3(rel, cam_fwd)).max(0.1);
            let nx = vr / (z * tan_x);
            let ny = vu / (z * tan_y);
            ndc_x_min = ndc_x_min.min(nx);
            ndc_x_max = ndc_x_max.max(nx);
            ndc_y_min = ndc_y_min.min(ny);
            ndc_y_max = ndc_y_max.max(ny);
        }
        let mid_nx = 0.5 * (ndc_x_min + ndc_x_max);
        let mid_ny = 0.5 * (ndc_y_min + ndc_y_max);
        let shift_r = mid_nx * dist * tan_x;
        let shift_u = mid_ny * dist * tan_y;
        target[0] += cam_right[0] * shift_r + cam_up[0] * shift_u;
        target[1] += cam_right[1] * shift_r + cam_up[1] * shift_u;
        target[2] += cam_right[2] * shift_r + cam_up[2] * shift_u;
    }

    // Final safety distance pass at settled optical target so nothing clips after recentering.
    let mut final_dist = 10.0f64;
    for p in &centered_pts {
        let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
        let vr = dot3(rel, cam_right);
        let vu = dot3(rel, cam_up);
        let vf = dot3(rel, cam_fwd);
        let d_x = vr.abs() / (fill * tan_x) - vf;
        let d_y = vu.abs() / (fill * tan_y) - vf;
        let d_near = f64::from(near) * 4.0 - vf;
        final_dist = final_dist.max(d_x).max(d_y).max(d_near);
    }

    let eye = [
        (target[0] - cam_fwd[0] * final_dist) as f32,
        (target[1] - cam_fwd[1] * final_dist) as f32,
        (target[2] - cam_fwd[2] * final_dist) as f32,
    ];
    let view = view_matrix(eye, cam_rot).ok_or_else(|| "invalid thumbnail view matrix".to_string())?;
    let proj = perspective_reverse_z_infinite(WEAPON_THUMB_FOV_DEG, aspect as f32, near)
        .ok_or_else(|| "invalid thumbnail projection matrix".to_string())?;
    let view_proj = proj.mul(&view);
    if !view_proj.is_finite() {
        return Err("thumbnail view_proj is not finite".into());
    }

    // Record exact final NDC bounds for verification/tests.
    let mut ndc_min = [f32::INFINITY; 2];
    let mut ndc_max = [f32::NEG_INFINITY; 2];
    for p in &centered_pts {
        let clip = view_proj.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
        if clip[3].abs() > 1e-6 {
            let nx = clip[0] / clip[3];
            let ny = clip[1] / clip[3];
            ndc_min[0] = ndc_min[0].min(nx);
            ndc_min[1] = ndc_min[1].min(ny);
            ndc_max[0] = ndc_max[0].max(nx);
            ndc_max[1] = ndc_max[1].max(ny);
        }
    }

    Ok(WeaponThumbFraming {
        placement,
        view_proj,
        eye,
        aabb_min: centered_min,
        aabb_max: centered_max,
        ndc_min,
        ndc_max,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// 2x SSAA Alpha-Weighted Resolve Shader + WeaponThumbRenderer
// ---------------------------------------------------------------------------------------------------------------

const SSAA_RESOLVE_SHADER: &str = r#"
@group(0) @binding(0) var ssaa_tex: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // Alpha-weighted 2x2 downsample from 512x224 -> 256x112 with zero dark-halo edge bleeding.
    let base = vec2<i32>(i32(pos.x) * 2, i32(pos.y) * 2);
    let s0 = textureLoad(ssaa_tex, base + vec2<i32>(0, 0), 0);
    let s1 = textureLoad(ssaa_tex, base + vec2<i32>(1, 0), 0);
    let s2 = textureLoad(ssaa_tex, base + vec2<i32>(0, 1), 0);
    let s3 = textureLoad(ssaa_tex, base + vec2<i32>(1, 1), 0);
    let a_sum = s0.a + s1.a + s2.a + s3.a;
    if (a_sum <= 0.0001) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let rgb = (s0.rgb * s0.a + s1.rgb * s1.a + s2.rgb * s2.a + s3.rgb * s3.a) / a_sum;
    return vec4<f32>(rgb, a_sum * 0.25);
}
"#;

/// Offscreen 3D BL2 Gestalt weapon thumbnail renderer (`512x224` 2x SSAA -> `256x112` `Rgba8UnormSrgb`).
///
/// Reuses `crate::viewmodel::assemble_weapon_slot_visual` and `crate::anim::gpu::SkinnedMesh` (`Master_Gun`
/// multi-region paint shading, tangent-space normal maps, comic ink contours) with a shared reusable scratch color
/// + reverse-Z depth target and a cached base-Gestalt `NativeSkeletalMesh` map so rendering multiple weapons of the
/// same family decodes each base `.upk` skeletal mesh only once.
pub struct WeaponThumbRenderer {
    _ssaa_color: wgpu::Texture,
    ssaa_color_view: wgpu::TextureView,
    _ssaa_depth: wgpu::Texture,
    ssaa_depth_view: wgpu::TextureView,
    resolve_pipeline: wgpu::RenderPipeline,
    resolve_bind_group: wgpu::BindGroup,
    lighting: Lighting,
    base_cache: DetMap<String, NativeSkeletalMesh>,
}

impl WeaponThumbRenderer {
    /// Creates the offscreen 3D weapon thumbnail renderer (call lazily when the inventory opens for zero overhead
    /// while closed).
    pub fn new(device: &wgpu::Device) -> Self {
        let ssaa_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host weapon thumb ssaa color"),
            size: wgpu::Extent3d {
                width: WEAPON_SSAA_WIDTH,
                height: WEAPON_SSAA_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: THUMB_TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ssaa_color_view = ssaa_color.create_view(&wgpu::TextureViewDescriptor::default());

        let ssaa_depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host weapon thumb ssaa depth"),
            size: wgpu::Extent3d {
                width: WEAPON_SSAA_WIDTH,
                height: WEAPON_SSAA_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let ssaa_depth_view = ssaa_depth.create_view(&wgpu::TextureViewDescriptor::default());

        let resolve_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host weapon thumb ssaa resolve shader"),
            source: wgpu::ShaderSource::Wgsl(SSAA_RESOLVE_SHADER.into()),
        });
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host weapon thumb resolve layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let resolve_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host weapon thumb resolve bind group"),
            layout: &resolve_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&ssaa_color_view),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host weapon thumb resolve pipeline layout"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host weapon thumb resolve pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &resolve_shader,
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
                module: &resolve_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: THUMB_TEXTURE_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            _ssaa_color: ssaa_color,
            ssaa_color_view,
            _ssaa_depth: ssaa_depth,
            ssaa_depth_view,
            resolve_pipeline,
            resolve_bind_group,
            lighting: studio_weapon_lighting(),
            base_cache: DetMap::new(),
        }
    }

    /// Overrides the studio lighting used for subsequent weapon thumbnail renders.
    pub fn with_lighting(mut self, lighting: Lighting) -> Self {
        self.lighting = lighting;
        self
    }

    /// Clears cached base Gestalt `NativeSkeletalMesh`es to free CPU memory when inventory closes.
    pub fn clear_base_mesh_cache(&mut self) {
        self.base_cache.clear();
    }

    /// Renders an already-assembled [`WeaponVisualSlot`] into a fresh transparent `256x112` `Rgba8UnormSrgb`
    /// `wgpu::Texture` (2x SSAA with alpha-weighted resolve, reverse-Z depth, full `Master_Gun` + normal maps +
    /// comic ink contours).
    pub fn render_weapon_visual(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        visual: &WeaponVisualSlot,
    ) -> Result<wgpu::Texture, String> {
        let framing = compute_weapon_thumb_framing(visual, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)?;
        let skinned = SkinnedMesh::new_with_specs(
            device,
            queue,
            THUMB_TEXTURE_FORMAT,
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
        )?;

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host weapon thumb 256x112"),
            size: wgpu::Extent3d {
                width: WEAPON_THUMB_WIDTH,
                height: WEAPON_THUMB_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: THUMB_TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host weapon thumb encode"),
        });

        skinned.skin(
            queue,
            &mut encoder,
            &visual.bind_palette,
            &framing.placement.to_engine(),
        )?;
        skinned.set_view(queue, &framing.view_proj, &self.lighting);

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host weapon thumb ssaa pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.ssaa_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.ssaa_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            skinned.draw_in(&mut pass);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host weapon thumb resolve pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.resolve_pipeline);
            pass.set_bind_group(0, &self.resolve_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Assembles a rolled [`LoadoutSlot`] via [`assemble_weapon_slot_visual`] and renders its transparent `256x112`
    /// 3D thumbnail texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_weapon_slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        slot: &LoadoutSlot,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Result<(wgpu::Texture, WeaponVisualReport), String> {
        let (visual, report) = assemble_weapon_slot_visual(
            0,
            slot,
            defs,
            space,
            scene,
            library,
            &mut self.base_cache,
        )?;
        let tex = self.render_weapon_visual(device, queue, &visual)?;
        Ok((tex, report))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 4x-Supersampled Pure-Rust Anti-Aliased Gear & Fallback Weapon Icons (UNVERIFIED placeholder art)
// ---------------------------------------------------------------------------------------------------------------

fn sd_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    if denom <= 1e-12 {
        return sqrt_f64(pax * pax + pay * pay);
    }
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    sqrt_f64(dx * dx + dy * dy)
}

fn sd_circle(px: f64, py: f64, cx: f64, cy: f64, r: f64) -> f64 {
    let dx = px - cx;
    let dy = py - cy;
    sqrt_f64(dx * dx + dy * dy) - r
}

fn sd_rounded_box(px: f64, py: f64, x0: f64, y0: f64, x1: f64, y1: f64, radius: f64) -> f64 {
    let cx = 0.5 * (x0 + x1);
    let cy = 0.5 * (y0 + y1);
    let bx = (0.5 * (x1 - x0) - radius).max(0.0);
    let by = (0.5 * (y1 - y0) - radius).max(0.0);
    let qx = (px - cx).abs() - bx;
    let qy = (py - cy).abs() - by;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    sqrt_f64(ox * ox + oy * oy) + qx.max(qy).min(0.0) - radius
}

/// Exact signed distance to a simple closed polygon (`< 0` inside, `> 0` outside).
fn sd_polygon(px: f64, py: f64, pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 1e6;
    }
    let mut d2 = f64::INFINITY;
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (ax, ay) = pts[i];
        let (bx, by) = pts[j];
        let ex = bx - ax;
        let ey = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let denom = ex * ex + ey * ey;
        let t = if denom > 1e-12 {
            ((wx * ex + wy * ey) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = wx - ex * t;
        let dy = wy - ey * t;
        let cand = dx * dx + dy * dy;
        if cand < d2 {
            d2 = cand;
        }
        let cond_y = (ay > py) != (by > py);
        if cond_y {
            let x_int = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    let dist = sqrt_f64(d2);
    if inside { -dist } else { dist }
}

fn sd_polyline(px: f64, py: f64, pts: &[(f64, f64)]) -> f64 {
    let mut best = 1e6f64;
    for win in pts.windows(2) {
        let d = sd_segment(px, py, win[0].0, win[0].1, win[1].0, win[1].1);
        if d < best {
            best = d;
        }
    }
    best
}

fn eval_cubic_bezier(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    steps: usize,
    out: &mut Vec<(f64, f64)>,
) {
    for s in 1..=steps {
        let t = s as f64 / steps as f64;
        let u = 1.0 - t;
        let u2 = u * u;
        let t2 = t * t;
        let x = u2 * u * p0.0 + 3.0 * u2 * t * p1.0 + 3.0 * u * t2 * p2.0 + t2 * t * p3.0;
        let y = u2 * u * p0.1 + 3.0 * u2 * t * p1.1 + 3.0 * u * t2 * p2.1 + t2 * t * p3.1;
        out.push((x, y));
    }
}

fn shield_outline_polygon() -> Vec<(f64, f64)> {
    // Matches `tools/hud_overlay/inventory.js` shield SVG path:
    // `M32 4 54 12v14c0 12-10 18-22 20C20 44 10 38 10 26V12z`
    let mut pts = Vec::with_capacity(32);
    pts.push((32.0, 4.0));
    pts.push((54.0, 12.0));
    pts.push((54.0, 26.0));
    eval_cubic_bezier((54.0, 26.0), (54.0, 38.0), (44.0, 44.0), (32.0, 46.0), 10, &mut pts);
    eval_cubic_bezier((32.0, 46.0), (20.0, 44.0), (10.0, 38.0), (10.0, 26.0), 10, &mut pts);
    pts.push((10.0, 12.0));
    pts
}

fn shield_inner_crest() -> Vec<(f64, f64)> {
    // Symmetric inner shield crest echoing `tools/hud_overlay/inventory.js` shield SVG (`M32 9 19 15v11...`).
    let mut pts = Vec::with_capacity(24);
    pts.push((32.0, 9.5));
    pts.push((45.0, 15.0));
    pts.push((45.0, 26.0));
    eval_cubic_bezier((45.0, 26.0), (45.0, 34.0), (40.0, 39.0), (32.0, 41.0), 8, &mut pts);
    eval_cubic_bezier((32.0, 41.0), (24.0, 39.0), (19.0, 34.0), (19.0, 26.0), 8, &mut pts);
    pts.push((19.0, 15.0));
    pts.push((32.0, 9.5));
    pts
}

fn grenade_spoon_curve() -> Vec<(f64, f64)> {
    // Curved safety lever sweeping down the right shoulder of the grenade.
    let mut pts = vec![(36.0, 11.5)];
    eval_cubic_bezier((36.0, 11.5), (44.0, 11.0), (48.0, 15.0), (48.0, 22.0), 10, &mut pts);
    pts
}

fn grenade_specular_arc() -> Vec<(f64, f64)> {
    // Highlight arc inside the upper-left quadrant of the grenade body.
    let mut pts = vec![(22.5, 25.5)];
    eval_cubic_bezier((22.5, 25.5), (23.5, 21.0), (27.5, 19.0), (31.5, 19.0), 8, &mut pts);
    pts
}

fn sanitize_rarity_srgb(rgb: [f32; 3]) -> [f64; 3] {
    let c = |v: f32| -> f64 {
        if v.is_finite() {
            f64::from(v.clamp(0.0, 1.0))
        } else {
            0.85
        }
    };
    [c(rgb[0]), c(rgb[1]), c(rgb[2])]
}

fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() <= 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let s = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * s,
        a[1] + (b[1] - a[1]) * s,
        a[2] + (b[2] - a[2]) * s,
    ]
}

fn to_u8_srgb(v: f64) -> u8 {
    trunc_i32_f64(v.clamp(0.0, 1.0) * 255.0 + 0.5).clamp(0, 255) as u8
}

/// Shades one supersampled point `(vx, vy)` in viewBox space given signed distance to the icon body (`d_fill`),
/// distance to accent detail strokes (`d_line`), and normalized `(nx, ny)` coordinates in `0..=1`.
fn shade_icon_sample(
    d_fill: f64,
    d_line: f64,
    nx: f64,
    ny: f64,
    rarity: [f64; 3],
    ink_width: f64,
    rim_width: f64,
    line_half_width: f64,
) -> [f64; 4] {
    // Subtle outer rarity aura + crisp comic ink border around the metallic body.
    let halo_width = ink_width * 1.45;
    if d_fill > ink_width + halo_width {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Metallic bevel gradient: brighter rarity-tinted brushed steel at top-left, deeper shaded gunmetal bottom-right.
    let diag = (1.0 - (0.38 * nx + 0.62 * ny)).clamp(0.0, 1.0);
    let sheen = pow_f64((1.0 - ((nx - 0.32).abs() * 1.2 + (ny - 0.25).abs() * 1.4)).clamp(0.0, 1.0), 2.2);
    let dark_metal = [
        0.10 + 0.28 * rarity[0],
        0.12 + 0.28 * rarity[1],
        0.16 + 0.28 * rarity[2],
    ];
    let bright_metal = [
        (0.28 + 0.66 * rarity[0]).min(1.0),
        (0.30 + 0.66 * rarity[1]).min(1.0),
        (0.35 + 0.66 * rarity[2]).min(1.0),
    ];
    let rim_glow = [
        (0.32 + 0.68 * rarity[0]).min(1.0),
        (0.32 + 0.68 * rarity[1]).min(1.0),
        (0.32 + 0.68 * rarity[2]).min(1.0),
    ];
    let accent_color = [
        (0.55 + 0.45 * rarity[0]).min(1.0),
        (0.58 + 0.42 * rarity[1]).min(1.0),
        (0.62 + 0.38 * rarity[2]).min(1.0),
    ];
    let ink_color = [0.035, 0.045, 0.075];

    if d_fill <= 0.0 {
        // Interior: metallic body + bevel rim + bright top-left specular + crisp accent lines.
        let mut col = lerp3(dark_metal, bright_metal, diag);
        col = lerp3(col, [0.96, 0.98, 1.0], sheen * 0.26);

        let depth = -d_fill;
        let rim_factor = 1.0 - smoothstep_f64(0.0, rim_width, depth);
        col = lerp3(col, rim_glow, rim_factor * 0.80);

        // Crisp bevel inner shadow just inside the rim on the lower-right side.
        let inner_band = smoothstep_f64(rim_width * 0.6, rim_width * 1.2, depth)
            * (1.0 - smoothstep_f64(rim_width * 1.2, rim_width * 2.5, depth));
        col = lerp3(col, dark_metal, inner_band * (1.0 - diag) * 0.40);

        // Crisp accent stroke lines inside the icon.
        if d_line < line_half_width * 1.5 {
            let line_cov = 1.0 - smoothstep_f64(line_half_width * 0.65, line_half_width * 1.35, d_line);
            col = lerp3(col, accent_color, line_cov * 0.92);
        }
        return [col[0], col[1], col[2], 1.0];
    }

    // Outside body: check if an external detail stroke (like Class Mod IC pins or weapon muzzle rod) lives here.
    if d_line < line_half_width * 1.25 {
        let line_cov = 1.0 - smoothstep_f64(line_half_width * 0.55, line_half_width * 1.25, d_line);
        let col = lerp3(ink_color, accent_color, line_cov);
        return [col[0], col[1], col[2], line_cov.max(0.85)];
    }

    // Comic ink border around the silhouette.
    if d_fill <= ink_width {
        let edge_t = smoothstep_f64(ink_width * 0.72, ink_width, d_fill);
        let col = lerp3(ink_color, rarity, edge_t * 0.35);
        return [col[0], col[1], col[2], 1.0 - edge_t * 0.25];
    }

    // Subtle rarity outer glow halo for crisp readability against dark ECHO cells.
    let halo_t = 1.0 - smoothstep_f64(ink_width, ink_width + halo_width, d_fill);
    let alpha = halo_t * halo_t * 0.28;
    [rarity[0], rarity[1], rarity[2], alpha]
}

/// Generic 4x4-supersampled SDF rasterizer producing straight sRGB RGBA8 (`width * height * 4` bytes).
fn rasterize_icon_4x4<F>(
    width: u32,
    height: u32,
    vb_w: f64,
    vb_h: f64,
    rarity_color: [f32; 3],
    ink_width: f64,
    rim_width: f64,
    line_half_width: f64,
    eval_sdf: F,
) -> Vec<u8>
where
    F: Fn(f64, f64) -> (f64, f64),
{
    let rarity = sanitize_rarity_srgb(rarity_color);
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    let inv_w = 1.0 / f64::from(width);
    let inv_h = 1.0 / f64::from(height);
    // 4x4 uniform stratified subpixel offsets (16 samples/pixel = razor-sharp anti-aliasing).
    const OFFSETS: [f64; 4] = [0.125, 0.375, 0.625, 0.875];

    for py in 0..height {
        for px in 0..width {
            let mut r_acc = 0.0f64;
            let mut g_acc = 0.0f64;
            let mut b_acc = 0.0f64;
            let mut a_acc = 0.0f64;

            for &oy in &OFFSETS {
                let ny = (f64::from(py) + oy) * inv_h;
                let vy = ny * vb_h;
                for &ox in &OFFSETS {
                    let nx = (f64::from(px) + ox) * inv_w;
                    let vx = nx * vb_w;
                    let (d_fill, d_line) = eval_sdf(vx, vy);
                    let s = shade_icon_sample(
                        d_fill,
                        d_line,
                        nx,
                        ny,
                        rarity,
                        ink_width,
                        rim_width,
                        line_half_width,
                    );
                    if s[3] > 0.0 {
                        r_acc += s[0] * s[3];
                        g_acc += s[1] * s[3];
                        b_acc += s[2] * s[3];
                        a_acc += s[3];
                    }
                }
            }

            let idx = ((py as usize) * (width as usize) + (px as usize)) * 4;
            if a_acc > 1e-5 {
                let inv_a = 1.0 / a_acc;
                out[idx] = to_u8_srgb(r_acc * inv_a);
                out[idx + 1] = to_u8_srgb(g_acc * inv_a);
                out[idx + 2] = to_u8_srgb(b_acc * inv_a);
                out[idx + 3] = to_u8_srgb(a_acc / 16.0);
            }
        }
    }
    out
}

/// Renders a crisp 4x4-supersampled anti-aliased `160x120` RGBA8 sRGB icon for a Borderlands 2 non-weapon gear item
/// (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`), tinted with `rarity_color` (`UNVERIFIED` placeholder art
/// matching `tools/hud_overlay/inventory.js` `gearIconShapes`).
pub fn render_gear_icon_rgba(kind: GearSlotKind, rarity_color: [f32; 3]) -> Vec<u8> {
    match kind {
        GearSlotKind::Shield => {
            let body = shield_outline_polygon();
            let inner = shield_inner_crest();
            rasterize_icon_4x4(
                GEAR_ICON_WIDTH,
                GEAR_ICON_HEIGHT,
                64.0,
                48.0,
                rarity_color,
                1.45,
                2.2,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body);
                    let d_crest = sd_polyline(x, y, &inner);
                    let d_rib = sd_segment(x, y, 32.0, 9.5, 32.0, 41.0);
                    (d_fill, d_crest.min(d_rib))
                },
            )
        }
        GearSlotKind::GrenadeMod => {
            let spoon = grenade_spoon_curve();
            let arc = grenade_specular_arc();
            rasterize_icon_4x4(
                GEAR_ICON_WIDTH,
                GEAR_ICON_HEIGHT,
                64.0,
                48.0,
                rarity_color,
                1.45,
                2.1,
                1.05,
                |x, y| {
                    let d_body = sd_circle(x, y, 32.0, 29.5, 14.5);
                    let d_cap = sd_rounded_box(x, y, 27.5, 9.5, 36.5, 18.5, 1.8);
                    let d_fill = d_body.min(d_cap);
                    let d_spoon = sd_polyline(x, y, &spoon);
                    let d_arc = sd_polyline(x, y, &arc);
                    let d_band = sd_segment(x, y, 19.0, 29.5, 45.0, 29.5);
                    let d_ring = sd_circle(x, y, 22.5, 13.0, 3.0).abs();
                    (d_fill, d_spoon.min(d_arc).min(d_band).min(d_ring))
                },
            )
        }
        GearSlotKind::ClassMod => rasterize_icon_4x4(
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
            64.0,
            48.0,
            rarity_color,
            1.40,
            2.1,
            1.10,
            |x, y| {
                let d_fill = sd_rounded_box(x, y, 15.0, 10.0, 49.0, 38.0, 4.0);
                // 3 IC pins on left, 3 on right, and central processor die rectangle.
                let mut d_line = 1e6f64;
                for &py in &[18.0, 24.0, 30.0] {
                    d_line = d_line.min(sd_segment(x, y, 7.5, py, 15.0, py));
                    d_line = d_line.min(sd_segment(x, y, 49.0, py, 56.5, py));
                }
                let chip_box = sd_rounded_box(x, y, 24.0, 18.0, 40.0, 30.0, 1.5).abs();
                let chip_diag = sd_segment(x, y, 27.0, 24.0, 37.0, 24.0);
                (d_fill, d_line.min(chip_box).min(chip_diag))
            },
        ),
        GearSlotKind::Relic => {
            let diamond = [(32.0, 3.0), (52.0, 19.0), (32.0, 45.0), (12.0, 19.0)];
            rasterize_icon_4x4(
                GEAR_ICON_WIDTH,
                GEAR_ICON_HEIGHT,
                64.0,
                48.0,
                rarity_color,
                1.40,
                2.0,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &diamond);
                    let mut d_line = sd_segment(x, y, 12.0, 19.0, 52.0, 19.0);
                    d_line = d_line.min(sd_segment(x, y, 32.0, 3.0, 24.0, 19.0));
                    d_line = d_line.min(sd_segment(x, y, 24.0, 19.0, 32.0, 45.0));
                    d_line = d_line.min(sd_segment(x, y, 32.0, 3.0, 40.0, 19.0));
                    d_line = d_line.min(sd_segment(x, y, 40.0, 19.0, 32.0, 45.0));
                    (d_fill, d_line)
                },
            )
        }
    }
}

/// Renders a crisp 4x4-supersampled anti-aliased `256x112` RGBA8 sRGB fallback weapon silhouette pointing right,
/// tinted with `rarity_color` (`UNVERIFIED` placeholder art derived from `tools/hud_overlay/inventory.js`
/// `weaponIconShapes`, used when a weapon lacks Gestalt parts).
pub fn render_weapon_fallback_rgba(family: WeaponFamily, rarity_color: [f32; 3]) -> Vec<u8> {
    match family {
        WeaponFamily::Pistol => {
            // Barrel pointing right: slide on top, angled grip on left-rear, muzzle detail on right.
            let body = [
                (16.0, 10.0),
                (72.0, 10.0),
                (72.0, 22.0),
                (44.0, 22.0),
                (40.0, 27.0),
                (37.0, 38.0),
                (26.0, 38.0),
                (30.0, 22.0),
                (16.0, 22.0),
            ];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.35,
                2.0,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body);
                    let mut d_line = sd_segment(x, y, 72.0, 13.5, 83.0, 13.5);
                    d_line = d_line.min(sd_segment(x, y, 24.0, 14.5, 64.0, 14.5));
                    d_line = d_line.min(sd_segment(x, y, 42.0, 22.0, 50.0, 22.0));
                    (d_fill, d_line)
                },
            )
        }
        WeaponFamily::Smg => {
            // Stock on left, compact receiver + angled mag, barrel shroud pointing right.
            let body = [
                (14.0, 11.0),
                (66.0, 11.0),
                (66.0, 22.0),
                (52.0, 22.0),
                (49.0, 26.0),
                (51.0, 38.0),
                (41.0, 38.0),
                (38.0, 22.0),
                (14.0, 22.0),
            ];
            let shroud = [(66.0, 12.0), (76.0, 12.0), (76.0, 20.0), (66.0, 20.0)];
            let muzzle = [(76.0, 13.0), (84.0, 13.0), (84.0, 19.0), (76.0, 19.0)];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.30,
                1.9,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body)
                        .min(sd_polygon(x, y, &shroud))
                        .min(sd_polygon(x, y, &muzzle));
                    let d_line = sd_segment(x, y, 20.0, 14.5, 60.0, 14.5)
                        .min(sd_segment(x, y, 8.0, 16.0, 14.0, 16.0));
                    (d_fill, d_line)
                },
            )
        }
        WeaponFamily::AssaultRifle => {
            let body = [
                (12.0, 12.0),
                (68.0, 12.0),
                (74.0, 16.0),
                (90.0, 18.0),
                (90.0, 27.0),
                (72.0, 27.0),
                (67.0, 31.0),
                (60.0, 31.0),
                (60.0, 40.0),
                (51.0, 40.0),
                (48.0, 31.0),
                (12.0, 31.0),
            ];
            let optic = [(40.0, 6.0), (56.0, 6.0), (56.0, 12.0), (40.0, 12.0)];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.25,
                1.8,
                0.90,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body).min(sd_polygon(x, y, &optic));
                    let d_line = sd_segment(x, y, 12.0, 15.5, 60.0, 15.5)
                        .min(sd_segment(x, y, 4.0, 15.5, 12.0, 15.5))
                        .min(sd_segment(x, y, 62.0, 18.5, 72.0, 18.5));
                    (d_fill, d_line)
                },
            )
        }
        WeaponFamily::Shotgun => {
            let body = [
                (6.0, 14.0),
                (60.0, 14.0),
                (68.0, 17.0),
                (86.0, 19.0),
                (86.0, 27.0),
                (70.0, 27.0),
                (62.0, 31.0),
                (60.0, 31.0),
                (52.0, 34.0),
                (6.0, 34.0),
            ];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.30,
                1.9,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body);
                    let d_line = sd_segment(x, y, 6.0, 17.5, 56.0, 17.5)
                        .min(sd_segment(x, y, 18.0, 26.5, 48.0, 26.5));
                    (d_fill, d_line)
                },
            )
        }
        WeaponFamily::SniperRifle => {
            let body = [
                (4.0, 15.0),
                (64.0, 15.0),
                (72.0, 17.0),
                (92.0, 20.0),
                (92.0, 27.0),
                (70.0, 27.0),
                (64.0, 30.0),
                (52.0, 30.0),
                (52.0, 36.0),
                (42.0, 36.0),
                (40.0, 30.0),
                (4.0, 30.0),
            ];
            let scope = [(30.0, 6.0), (56.0, 6.0), (56.0, 13.0), (30.0, 13.0)];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.25,
                1.8,
                0.90,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &body).min(sd_polygon(x, y, &scope));
                    let d_line = sd_segment(x, y, 4.0, 18.5, 60.0, 18.5)
                        .min(sd_segment(x, y, 33.0, 9.5, 53.0, 9.5));
                    (d_fill, d_line)
                },
            )
        }
        WeaponFamily::Launcher => {
            let tube = [(10.0, 9.0), (60.0, 9.0), (60.0, 25.0), (10.0, 25.0)];
            let muzzle = [(60.0, 12.0), (74.0, 12.0), (74.0, 22.0), (60.0, 22.0)];
            let grip = [(46.0, 25.0), (56.0, 25.0), (58.0, 37.0), (44.0, 37.0)];
            rasterize_icon_4x4(
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                96.0,
                44.0,
                rarity_color,
                1.30,
                2.0,
                0.95,
                |x, y| {
                    let d_fill = sd_polygon(x, y, &tube)
                        .min(sd_polygon(x, y, &muzzle))
                        .min(sd_polygon(x, y, &grip));
                    let d_line = sd_segment(x, y, 10.0, 14.0, 60.0, 14.0)
                        .min(sd_segment(x, y, 10.0, 20.0, 60.0, 20.0))
                        .min(sd_segment(x, y, 74.0, 16.5, 84.0, 16.5));
                    (d_fill, d_line)
                },
            )
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Bounded Lazy LRU Thumbnail Cache (0 GPU overhead when closed, O(log N) cached lookup)
// ---------------------------------------------------------------------------------------------------------------

/// One cached thumbnail texture + view stored in [`InventoryThumbCache`].
pub struct CachedThumb {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    /// `true` for a live 3D BL2 Gestalt render, `false` for a 2D anti-aliased gear or fallback icon.
    pub is_3d: bool,
    last_used_tick: u64,
}

impl CachedThumb {
    /// Intrinsic `(width, height)` in texels.
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Uploads an sRGB RGBA8 byte buffer (`width * height * 4`) to a `THUMB_TEXTURE_FORMAT` `wgpu::Texture`.
///
/// Validates dimensions and buffer byte length at runtime so invalid inputs return `Err` cleanly without panicking.
pub fn upload_rgba_thumb_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<wgpu::Texture, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4));
    if width == 0 || height == 0 || expected != Some(rgba.len()) {
        return Err(format!(
            "invalid RGBA thumbnail upload for {label}: {width}x{height} expects {:?} bytes, got {}",
            expected,
            rgba.len()
        ));
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: THUMB_TEXTURE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    Ok(texture)
}

/// Bounded LRU cache of rendered inventory thumbnail textures (`BTreeMap` `O(log N)` lookup, zero GPU allocation
/// when constructed or while the inventory is closed, per-frame render budget throttling).
pub struct InventoryThumbCache {
    capacity: usize,
    tick: u64,
    entries: BTreeMap<ThumbKey, CachedThumb>,
    renders_this_frame: usize,
    max_renders_per_frame: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl Default for InventoryThumbCache {
    fn default() -> Self {
        Self::new(DEFAULT_THUMB_CACHE_CAPACITY)
    }
}

impl InventoryThumbCache {
    /// Creates an empty cache with bounded capacity `capacity.max(1)` and zero GPU allocations.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: BTreeMap::new(),
            renders_this_frame: 0,
            max_renders_per_frame: usize::MAX,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    /// Resets the per-frame render budget (`max_renders_per_frame` controls how many cache misses may render per
    /// frame while the inventory is open; cached hits always cost `0` budget and `0.0 ms` GPU render work).
    pub fn begin_frame(&mut self, max_renders_per_frame: usize) {
        self.renders_this_frame = 0;
        self.max_renders_per_frame = max_renders_per_frame;
    }

    pub fn can_render_more(&self) -> bool {
        self.renders_this_frame < self.max_renders_per_frame
    }

    pub fn renders_this_frame(&self) -> usize {
        self.renders_this_frame
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn hits(&self) -> u64 {
        self.hits
    }

    pub fn misses(&self) -> u64 {
        self.misses
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Releases all cached GPU textures.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn contains(&self, key: &ThumbKey) -> bool {
        self.entries.contains_key(key)
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    fn evict_if_full(&mut self, incoming_key: &ThumbKey) {
        if self.entries.contains_key(incoming_key) || self.entries.len() < self.capacity {
            return;
        }
        // Deterministic LRU eviction: smallest `last_used_tick`, tie-broken by BTreeMap key order.
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used_tick)
            .map(|(k, _)| k.clone());
        if let Some(evict_key) = oldest {
            self.entries.remove(&evict_key);
            self.evictions = self.evictions.saturating_add(1);
        }
    }

    /// Looks up a cached thumbnail immutably without updating LRU state (used when borrowing multiple views for
    /// a single compositor pass right after [`Self::get`] / `get_or_render_*`).
    pub fn peek(&self, key: &ThumbKey) -> Option<&CachedThumb> {
        self.entries.get(key)
    }

    /// Looks up a cached thumbnail in `O(log N)`, updating its LRU timestamp without touching the GPU.
    pub fn get(&mut self, key: &ThumbKey) -> Option<&CachedThumb> {
        let now = self.next_tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used_tick = now;
            self.hits = self.hits.saturating_add(1);
            return self.entries.get(key);
        }
        None
    }

    /// Convenience helper returning just the cached `&wgpu::TextureView`.
    pub fn get_view(&mut self, key: &ThumbKey) -> Option<&wgpu::TextureView> {
        self.get(key).map(|entry| &entry.view)
    }

    /// Inserts an already-rendered `wgpu::Texture` into the cache, evicting the LRU entry if at capacity.
    pub fn insert_texture(
        &mut self,
        key: ThumbKey,
        texture: wgpu::Texture,
        width: u32,
        height: u32,
        is_3d: bool,
    ) -> &CachedThumb {
        self.evict_if_full(&key);
        let now = self.next_tick();
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.entries.insert(
            key.clone(),
            CachedThumb {
                texture,
                view,
                width,
                height,
                is_3d,
                last_used_tick: now,
            },
        );
        self.entries
            .get(&key)
            .expect("inserted thumbnail entry must exist")
    }

    /// Uploads an sRGB RGBA8 buffer and inserts it into the cache.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: ThumbKey,
        width: u32,
        height: u32,
        rgba: &[u8],
        is_3d: bool,
    ) -> Result<&CachedThumb, String> {
        let tex = upload_rgba_thumb_texture(device, queue, "ow-host cached icon thumb", width, height, rgba)?;
        Ok(self.insert_texture(key, tex, width, height, is_3d))
    }

    /// Returns a cached gear icon texture, lazily rasterizing and uploading it once on miss.
    pub fn get_or_render_gear(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        rarity_color: [f32; 3],
    ) -> Option<&CachedThumb> {
        let key = ThumbKey::for_gear(kind, rarity_color);
        if self.entries.contains_key(&key) {
            return self.get(&key);
        }
        if !self.can_render_more() {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.renders_this_frame = self.renders_this_frame.saturating_add(1);
        let rgba = render_gear_icon_rgba(kind, rarity_color);
        self.insert_rgba(
            device,
            queue,
            key,
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
            &rgba,
            false,
        )
        .ok()
    }

    /// Returns a cached fallback 2D weapon icon texture, lazily rasterizing and uploading it once on miss.
    pub fn get_or_render_weapon_fallback(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        family: WeaponFamily,
        rarity_color: [f32; 3],
    ) -> Option<&CachedThumb> {
        let key = ThumbKey::for_weapon_fallback(family, rarity_color);
        if self.entries.contains_key(&key) {
            return self.get(&key);
        }
        if !self.can_render_more() {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.renders_this_frame = self.renders_this_frame.saturating_add(1);
        let rgba = render_weapon_fallback_rgba(family, rarity_color);
        self.insert_rgba(
            device,
            queue,
            key,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
            &rgba,
            false,
        )
        .ok()
    }

    /// Returns a cached 3D Gestalt weapon thumbnail for `(item_id, slot)`, lazily calling `render_3d` on cache
    /// miss (within the per-frame render budget), or falling back cleanly to a 4x-supersampled silhouette when
    /// `render_3d` returns `Err` or the weapon lacks Gestalt parts.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_render_weapon_with<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        slot: &LoadoutSlot,
        render_3d: F,
    ) -> Option<&CachedThumb>
    where
        F: FnOnce(&LoadoutSlot) -> Result<wgpu::Texture, String>,
    {
        let key = ThumbKey::for_weapon(item_id, slot);
        if self.entries.contains_key(&key) {
            return self.get(&key);
        }
        if !self.can_render_more() {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.renders_this_frame = self.renders_this_frame.saturating_add(1);

        if slot.gestalt_def_path.is_some()
            && !slot.gestalt_fragments.is_empty()
            && let Ok(tex) = render_3d(slot)
        {
            return Some(self.insert_texture(
                key,
                tex,
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                true,
            ));
        }

        // Graceful fallback when the weapon has no Gestalt parts (e.g. synthetic or minimal package tests).
        let rgba = render_weapon_fallback_rgba(slot.weapon_type, slot.rarity_color);
        self.insert_rgba(
            device,
            queue,
            key,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
            &rgba,
            false,
        )
        .ok()
    }

    /// Returns a cached 3D Gestalt weapon thumbnail for `(item_id, slot)`, lazily assembling & rendering it on
    /// cache miss (within the per-frame render budget), or falling back cleanly to a 4x-supersampled silhouette
    /// if the weapon lacks Gestalt parts or fails assembly.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_render_weapon(
        &mut self,
        renderer: &mut WeaponThumbRenderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        slot: &LoadoutSlot,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Option<&CachedThumb> {
        self.get_or_render_weapon_with(device, queue, item_id, slot, |s| {
            renderer
                .render_weapon_slot(device, queue, s, defs, space, scene, library)
                .map(|(tex, _report)| tex)
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Aspect-Ratio `contain` Fitting & Occlusion-Aware GPU Cell Compositor
// ---------------------------------------------------------------------------------------------------------------

/// Fits an intrinsic `thumb_size` (`width`, `height`) inside `cell_px` (`[x0, y0, x1, y1]`) preserving aspect
/// ratio (`CSS object-fit: contain`), centered within the cell.
pub fn contain_fit_rect(cell_px: [f32; 4], thumb_size: (u32, u32)) -> [f32; 4] {
    if !cell_px.iter().all(|c| c.is_finite()) {
        return [0.0; 4];
    }
    let cw = (cell_px[2] - cell_px[0]).max(0.0);
    let ch = (cell_px[3] - cell_px[1]).max(0.0);
    if cw <= 0.0 || ch <= 0.0 || thumb_size.0 == 0 || thumb_size.1 == 0 {
        return cell_px;
    }
    let tw = thumb_size.0 as f32;
    let th = thumb_size.1 as f32;
    let scale = (cw / tw).min(ch / th);
    let fit_w = tw * scale;
    let fit_h = th * scale;
    let fx0 = cell_px[0] + 0.5 * (cw - fit_w);
    let fy0 = cell_px[1] + 0.5 * (ch - fit_h);
    [fx0, fy0, fx0 + fit_w, fy0 + fit_h]
}

/// Sanitizes up to [`MAX_CARD_OCCLUDERS`] screen-space card occlusion rectangles (`[x0, y0, x1, y1]` in pixels).
pub fn normalize_card_occluders(raw: &[[f32; 4]]) -> (u32, [[f32; 4]; MAX_CARD_OCCLUDERS]) {
    let mut out = [[0.0f32; 4]; MAX_CARD_OCCLUDERS];
    let mut count = 0usize;
    for &r in raw {
        if count >= MAX_CARD_OCCLUDERS {
            break;
        }
        if !r.iter().all(|c| c.is_finite()) {
            continue;
        }
        let x0 = r[0].min(r[2]);
        let y0 = r[1].min(r[3]);
        let x1 = r[0].max(r[2]);
        let y1 = r[1].max(r[3]);
        if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
            continue;
        }
        out[count] = [x0, y0, x1, y1];
        count += 1;
    }
    (count as u32, out)
}

/// One thumbnail draw call submitted to [`InventoryThumbCompositor::encode`].
pub struct ThumbDrawItem<'a> {
    /// Destination cell rectangle `[x0, y0, x1, y1]` in viewport pixels (origin top-left).
    pub dst_rect_px: [f32; 4],
    /// Optional scroll viewport clip rectangle `[x0, y0, x1, y1]` in viewport pixels (e.g. `storagePanel` list).
    pub clip_rect_px: Option<[f32; 4]>,
    /// Cached thumbnail texture view (`THUMB_TEXTURE_FORMAT`).
    pub texture_view: &'a wgpu::TextureView,
    /// Intrinsic thumbnail `(width, height)` for `contain` aspect-ratio fitting (`(0, 0)` fills `dst_rect_px`).
    pub thumb_size: (u32, u32),
    /// Opacity multiplier in `0.0..=1.0`.
    pub alpha: f32,
}

impl<'a> ThumbDrawItem<'a> {
    /// Convenience constructor with default `alpha = 1.0` and no scroll clip.
    pub fn new(
        dst_rect_px: [f32; 4],
        texture_view: &'a wgpu::TextureView,
        thumb_size: (u32, u32),
    ) -> Self {
        Self {
            dst_rect_px,
            clip_rect_px: None,
            texture_view,
            thumb_size,
            alpha: 1.0,
        }
    }

    pub fn from_cached(dst_rect_px: [f32; 4], cached: &'a CachedThumb) -> Self {
        Self::new(dst_rect_px, &cached.view, cached.size())
    }

    pub fn with_clip(mut self, clip_rect_px: Option<[f32; 4]>) -> Self {
        self.clip_rect_px = clip_rect_px;
        self
    }

    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }
}

const THUMB_COMPOSITOR_SHADER: &str = r#"
struct Globals {
    // xy = viewport width/height, zw = 1/width, 1/height
    viewport: vec4<f32>,
    // x = active card occluder count (0..=2)
    occluder_meta: vec4<f32>,
    occluder0: vec4<f32>,
    occluder1: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var thumb_tex: texture_2d<f32>;
@group(1) @binding(1) var thumb_sampler: sampler;

struct VertexIn {
    @location(0) pos_px: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) alpha: f32,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) clip_rect: vec4<f32>,
    @location(2) alpha: f32,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    let ndc_x = (v.pos_px.x * globals.viewport.z) * 2.0 - 1.0;
    let ndc_y = 1.0 - (v.pos_px.y * globals.viewport.w) * 2.0;
    var out: VertexOut;
    out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = v.uv;
    out.clip_rect = v.clip_rect;
    out.alpha = v.alpha;
    return out;
}

fn in_rect(px: vec2<f32>, r: vec4<f32>) -> bool {
    return px.x >= r.x && px.x <= r.z && px.y >= r.y && px.y <= r.w;
}

fn linear_channel_to_srgb(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn should_discard(px: vec2<f32>, clip_rect: vec4<f32>) -> bool {
    if (!in_rect(px, clip_rect)) {
        return true;
    }
    if (globals.occluder_meta.x > 0.5 && in_rect(px, globals.occluder0)) {
        return true;
    }
    if (globals.occluder_meta.x > 1.5 && in_rect(px, globals.occluder1)) {
        return true;
    }
    return false;
}

@fragment
fn fs_linear_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Sample in uniform control flow before discarding.
    let tex = textureSample(thumb_tex, thumb_sampler, in.uv);
    if (should_discard(in.position.xy, in.clip_rect)) {
        discard;
    }
    let a = clamp(tex.a * in.alpha, 0.0, 1.0);
    if (a <= 0.001) {
        discard;
    }
    return vec4<f32>(tex.rgb, a);
}

@fragment
fn fs_srgb_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Sample in uniform control flow before discarding.
    let tex = textureSample(thumb_tex, thumb_sampler, in.uv);
    if (should_discard(in.position.xy, in.clip_rect)) {
        discard;
    }
    let a = clamp(tex.a * in.alpha, 0.0, 1.0);
    if (a <= 0.001) {
        discard;
    }
    let srgb = vec3<f32>(
        linear_channel_to_srgb(tex.r),
        linear_channel_to_srgb(tex.g),
        linear_channel_to_srgb(tex.b),
    );
    return vec4<f32>(srgb, a);
}
"#;

const COMPOSITOR_GLOBALS_BYTES: u64 = 64;
const COMPOSITOR_VERTEX_STRIDE: u64 = 36; // 9 f32s: pos(2) + uv(2) + clip_rect(4) + alpha(1)

/// Lightweight occlusion-aware GPU cell compositor (`LoadOp::Load`, straight alpha blending, no depth, handling
/// both sRGB and linear target formats, scroll clip rectangles, and up to 2 screen-space ItemCard occluders).
pub struct InventoryThumbCompositor {
    pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    item_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target_format: wgpu::TextureFormat,
}

impl InventoryThumbCompositor {
    /// Compiles the single compositor pipeline targeting `target_format` (handles both sRGB and non-sRGB targets).
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host inventory thumb compositor shader"),
            source: wgpu::ShaderSource::Wgsl(THUMB_COMPOSITOR_SHADER.into()),
        });

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host inventory thumb compositor globals"),
            size: COMPOSITOR_GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host inventory thumb compositor globals layout"),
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
            label: Some("ow-host inventory thumb compositor globals group"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let item_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host inventory thumb item layout"),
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
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host inventory thumb compositor pipeline layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&item_layout)],
            immediate_size: 0,
        });

        let fragment_entry = if target_format.is_srgb() {
            "fs_linear_target"
        } else {
            "fs_srgb_target"
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host inventory thumb compositor pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: COMPOSITOR_VERTEX_STRIDE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32
                    ],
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
                module: &shader,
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
            label: Some("ow-host inventory thumb sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        Self {
            pipeline,
            globals_buffer,
            globals_group,
            item_layout,
            sampler,
            target_format,
        }
    }

    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Composites every [`ThumbDrawItem`] in `items` over `target` (`LoadOp::Load`) inside one render pass,
    /// preserving aspect ratio (`contain`), clipping to each item's `clip_rect_px`, and pixel-perfectly discarding
    /// any fragment covered by up to `2` screen-space `card_occluders_px`.
    ///
    /// No-op when `items` is empty or `viewport_size` has a zero dimension.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport_size: (u32, u32),
        items: &[ThumbDrawItem<'_>],
        card_occluders_px: &[[f32; 4]],
    ) {
        if items.is_empty() || viewport_size.0 == 0 || viewport_size.1 == 0 {
            return;
        }
        let vp_w = viewport_size.0 as f32;
        let vp_h = viewport_size.1 as f32;

        let (occ_count, occ) = normalize_card_occluders(card_occluders_px);
        let globals_f32: [f32; 16] = [
            vp_w,
            vp_h,
            1.0 / vp_w,
            1.0 / vp_h,
            occ_count as f32,
            0.0,
            0.0,
            0.0,
            occ[0][0],
            occ[0][1],
            occ[0][2],
            occ[0][3],
            occ[1][0],
            occ[1][1],
            occ[1][2],
            occ[1][3],
        ];
        let mut globals_bytes = [0u8; COMPOSITOR_GLOBALS_BYTES as usize];
        for (i, v) in globals_f32.iter().enumerate() {
            globals_bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.globals_buffer, 0, &globals_bytes);

        let mut vertices: Vec<f32> = Vec::with_capacity(items.len() * 6 * 9);
        let mut bind_groups: Vec<wgpu::BindGroup> = Vec::with_capacity(items.len());

        for item in items {
            let alpha = if item.alpha.is_finite() {
                item.alpha.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if alpha <= 0.0 {
                continue;
            }
            let fit = contain_fit_rect(item.dst_rect_px, item.thumb_size);
            if !(fit[2] > fit[0] && fit[3] > fit[1]) {
                continue;
            }
            let clip = match item.clip_rect_px {
                Some(c) if c.iter().all(|v| v.is_finite()) => [
                    c[0].min(c[2]),
                    c[1].min(c[3]),
                    c[0].max(c[2]),
                    c[1].max(c[3]),
                ],
                _ => [0.0, 0.0, vp_w, vp_h],
            };
            let push_v = |buf: &mut Vec<f32>, x: f32, y: f32, u: f32, v: f32| {
                buf.extend_from_slice(&[x, y, u, v, clip[0], clip[1], clip[2], clip[3], alpha]);
            };
            // Two triangles forming the quad (TL, BL, TR) and (TR, BL, BR).
            push_v(&mut vertices, fit[0], fit[1], 0.0, 0.0);
            push_v(&mut vertices, fit[0], fit[3], 0.0, 1.0);
            push_v(&mut vertices, fit[2], fit[1], 1.0, 0.0);
            push_v(&mut vertices, fit[2], fit[1], 1.0, 0.0);
            push_v(&mut vertices, fit[0], fit[3], 0.0, 1.0);
            push_v(&mut vertices, fit[2], fit[3], 1.0, 1.0);

            bind_groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ow-host inventory thumb item bind group"),
                layout: &self.item_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(item.texture_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }

        if bind_groups.is_empty() {
            return;
        }

        let vert_bytes: Vec<u8> = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ow-host inventory thumb quads"),
            contents: &vert_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ow-host inventory thumb composite pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_vertex_buffer(0, vertex_buffer.slice(..));
        for (i, group) in bind_groups.iter().enumerate() {
            let start = (i as u32) * 6;
            pass.set_bind_group(1, group, &[]);
            pass.draw(start..(start + 6), 0..1);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Live Inventory Thumbnail Layer (`PlayDrawer` integration; lane VP-INV3, UNVERIFIED host presentation)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum new thumbnails rendered on a single open-inventory frame (`8` equipped + up to `8` visible backpack
/// rows = `16`, so the first open frame populates every visible cell immediately and subsequent frames cost `0`
/// renders via LRU cache hits; `UNVERIFIED` host choice).
pub const DEFAULT_MAX_THUMBS_PER_FRAME: usize = 16;

/// Fractional inner cell insets clearing the left rarity bar, right Favorite/Junk mark, and cell border bevel
/// (`UNVERIFIED` host tuning).
pub const WEAPON_CELL_INSET_LEFT_FRAC: f32 = 0.08;
pub const WEAPON_CELL_INSET_RIGHT_FRAC: f32 = 0.11;
pub const WEAPON_CELL_INSET_VERT_FRAC: f32 = 0.10;
pub const GEAR_CELL_INSET_HORIZ_FRAC: f32 = 0.11;
pub const GEAR_CELL_INSET_VERT_FRAC: f32 = 0.12;

/// Scales a `1280x720` projected `UI_StatusMenu.StatusMenu` stage rect `[x0, y0, x1, y1]` into live viewport
/// pixels matching `UiScaleMode::ExactFit`.
pub fn scale_stage_rect(rect: [f32; 4], viewport_size: (u32, u32)) -> [f32; 4] {
    if !rect.iter().all(|c| c.is_finite()) || viewport_size.0 == 0 || viewport_size.1 == 0 {
        return [0.0; 4];
    }
    let sx = viewport_size.0 as f32 / STATUS_MENU_STAGE_WIDTH as f32;
    let sy = viewport_size.1 as f32 / STATUS_MENU_STAGE_HEIGHT as f32;
    [rect[0] * sx, rect[1] * sy, rect[2] * sx, rect[3] * sy]
}

/// Insets a screen-space cell rectangle `[x0, y0, x1, y1]` by fractional margins so thumbnails stay clear of the
/// cell rarity bar on the left, Favorite/Junk mark on the right, and top/bottom frame bevels.
pub fn inset_cell_rect(
    rect: [f32; 4],
    left_frac: f32,
    right_frac: f32,
    top_frac: f32,
    bottom_frac: f32,
) -> [f32; 4] {
    if !rect.iter().all(|c| c.is_finite()) {
        return [0.0; 4];
    }
    let x0 = rect[0].min(rect[2]);
    let y0 = rect[1].min(rect[3]);
    let x1 = rect[0].max(rect[2]);
    let y1 = rect[1].max(rect[3]);
    let w = (x1 - x0).max(0.0);
    let h = (y1 - y0).max(0.0);
    let nx0 = x0 + w * left_frac.clamp(0.0, 0.45);
    let nx1 = x1 - w * right_frac.clamp(0.0, 0.45);
    let ny0 = y0 + h * top_frac.clamp(0.0, 0.45);
    let ny1 = y1 - h * bottom_frac.clamp(0.0, 0.45);
    [nx0, ny0, nx1.max(nx0), ny1.max(ny0)]
}

/// Shared lazily-opened package/material context used only when [`InventoryThumbLayer`] is given a `cooked`
/// directory without a caller-provided `WeaponSlotBuilder`, avoiding re-opening `WillowGame.upk` per weapon.
struct ThumbPackageContext {
    defs: DefStore,
    space: ObjectSpace,
    scene: Scene,
    library: MaterialLibrary,
}

impl ThumbPackageContext {
    fn open(cooked: &PathBuf) -> Result<Self, String> {
        let defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .map_err(|e| format!("opening cooked packages for inventory thumbnails: {e}"))?;
        let space = ObjectSpace::new();
        let scene = Scene::empty("InventoryThumbs", SceneAssets::new(cooked.clone()));
        let library = MaterialLibrary::default();
        Ok(Self {
            defs,
            space,
            scene,
            library,
        })
    }
}

struct ResolvedThumbDraw {
    key: ThumbKey,
    dst_rect_px: [f32; 4],
    clip_rect_px: Option<[f32; 4]>,
}

/// Callback type assembling a rolled [`LoadoutSlot`] into a [`WeaponVisualSlot`] using already-loaded Sanctuary
/// packages/materials (matches [`crate::play::WeaponSlotBuilder`]).
pub type ThumbWeaponAssembler<'a> = dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String> + 'a;

/// Lazy live-play inventory thumbnail layer owned by [`crate::play::PlayDrawer`].
///
/// Remains `None` on `PlayDrawer` until the first frame `Snapshot::inventory_ui.is_some()` AND
/// `WindowedUiLayer::is_bl2_inventory_ready()`, guaranteeing zero GPU allocations at startup and zero CPU/GPU
/// work while the inventory is closed (`UNVERIFIED` host presentation layer).
pub struct InventoryThumbLayer {
    renderer: WeaponThumbRenderer,
    cache: InventoryThumbCache,
    compositor: InventoryThumbCompositor,
    cooked: Option<PathBuf>,
    packages: Option<ThumbPackageContext>,
    packages_failed: bool,
    last_drawn_cells: usize,
}

impl InventoryThumbLayer {
    /// Creates the offscreen 3D weapon renderer, bounded LRU cache, and occlusion-aware cell compositor.
    /// Call lazily on the first frame native `StatusMenu` is open and ready.
    pub fn new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        cooked: Option<PathBuf>,
    ) -> Self {
        Self {
            renderer: WeaponThumbRenderer::new(device),
            cache: InventoryThumbCache::default(),
            compositor: InventoryThumbCompositor::new(device, target_format),
            cooked,
            packages: None,
            packages_failed: false,
            last_drawn_cells: 0,
        }
    }

    pub fn cache(&self) -> &InventoryThumbCache {
        &self.cache
    }

    pub fn last_drawn_cells(&self) -> usize {
        self.last_drawn_cells
    }

    /// Releases cached CPU base-Gestalt `NativeSkeletalMesh`es when inventory closes while retaining the bounded
    /// GPU thumbnail LRU cache so re-opening inventory is instant.
    pub fn clear_base_mesh_cache(&mut self) {
        self.renderer.clear_base_mesh_cache();
    }

    /// Resolves every occupied Equipped & Backpack cell in `layout` through [`InventoryThumbCache`] (3D BL2
    /// Gestalt weapon renders via `weapon_assembler` or lazily-opened `cooked`, falling back to 4x4 SDF weapon
    /// silhouettes or rarity-tinted 4x4 SDF gear icons) and composites them in one pass right after
    /// `WindowedUiLayer::encode_with_bl2_ui`, pixel-perfectly occluded behind `layout.card_occluders` and
    /// clipped to `layout.backpack_clip_rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        view: &InventoryOverlayView,
        layout: &InventoryVisualLayout,
        mut weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
    ) -> usize {
        if viewport_size.0 == 0 || viewport_size.1 == 0 {
            self.last_drawn_cells = 0;
            return 0;
        }
        if self.compositor.target_format() != target_format {
            self.compositor = InventoryThumbCompositor::new(device, target_format);
        }

        self.cache.begin_frame(DEFAULT_MAX_THUMBS_PER_FRAME);

        let backpack_clip_px = layout
            .backpack_clip_rect
            .map(|r| scale_stage_rect(r, viewport_size));
        let occluders_px: Vec<[f32; 4]> = layout
            .card_occluders
            .iter()
            .map(|&r| scale_stage_rect(r, viewport_size))
            .collect();

        let mut resolved: Vec<ResolvedThumbDraw> =
            Vec::with_capacity(8 + layout.backpack_cells.len());

        // 1. Equipped slots 0..4 (weapons) and 4..8 (2x2 gear).
        for (idx, cell_opt) in layout.equipped_cells.iter().enumerate() {
            let Some(cell) = cell_opt.as_ref() else {
                continue;
            };
            if cell.empty {
                continue;
            }
            let scaled = scale_stage_rect(cell.screen_rect, viewport_size);
            let dst_rect_px = if idx >= 4 {
                inset_cell_rect(
                    scaled,
                    GEAR_CELL_INSET_HORIZ_FRAC,
                    GEAR_CELL_INSET_HORIZ_FRAC,
                    GEAR_CELL_INSET_VERT_FRAC,
                    GEAR_CELL_INSET_VERT_FRAC,
                )
            } else {
                inset_cell_rect(
                    scaled,
                    WEAPON_CELL_INSET_LEFT_FRAC,
                    WEAPON_CELL_INSET_RIGHT_FRAC,
                    WEAPON_CELL_INSET_VERT_FRAC,
                    WEAPON_CELL_INSET_VERT_FRAC,
                )
            };
            if let Some(key) = self.resolve_cell_thumb(
                device,
                queue,
                cell,
                view,
                weapon_assembler.as_deref_mut(),
            ) {
                resolved.push(ResolvedThumbDraw {
                    key,
                    dst_rect_px,
                    clip_rect_px: None,
                });
            }
        }

        // 2. Visible backpack rows clipped cleanly to `storagePanel`'s scroll viewport.
        for cell in &layout.backpack_cells {
            if cell.empty {
                continue;
            }
            let scaled = scale_stage_rect(cell.screen_rect, viewport_size);
            let dst_rect_px = inset_cell_rect(
                scaled,
                WEAPON_CELL_INSET_LEFT_FRAC,
                WEAPON_CELL_INSET_RIGHT_FRAC,
                WEAPON_CELL_INSET_VERT_FRAC,
                WEAPON_CELL_INSET_VERT_FRAC,
            );
            if let Some(key) = self.resolve_cell_thumb(
                device,
                queue,
                cell,
                view,
                weapon_assembler.as_deref_mut(),
            ) {
                resolved.push(ResolvedThumbDraw {
                    key,
                    dst_rect_px,
                    clip_rect_px: backpack_clip_px,
                });
            }
        }

        let draw_items: Vec<ThumbDrawItem<'_>> = resolved
            .iter()
            .filter_map(|r| {
                let cached = self.cache.peek(&r.key)?;
                Some(ThumbDrawItem::from_cached(r.dst_rect_px, cached).with_clip(r.clip_rect_px))
            })
            .collect();

        self.compositor.encode(
            device,
            queue,
            encoder,
            target,
            viewport_size,
            &draw_items,
            &occluders_px,
        );
        self.last_drawn_cells = draw_items.len();
        draw_items.len()
    }

    fn resolve_cell_thumb(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cell: &CellVisualSlot,
        view: &InventoryOverlayView,
        weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
    ) -> Option<ThumbKey> {
        if cell.is_weapon {
            if let Some(item_id) = cell.item_id
                && let Some(slot) = view.weapon_slot(item_id)
            {
                let key = ThumbKey::for_weapon(item_id, slot);
                let renderer = &mut self.renderer;
                let cooked = self.cooked.as_ref();
                let packages = &mut self.packages;
                let packages_failed = &mut self.packages_failed;
                let cached = self.cache.get_or_render_weapon_with(
                    device,
                    queue,
                    item_id,
                    slot,
                    |s| {
                        if let Some(assembler) = weapon_assembler {
                            let visual = assembler(0, s)?;
                            return renderer.render_weapon_visual(device, queue, &visual);
                        }
                        if *packages_failed {
                            return Err("cooked packages unavailable for 3D thumbnails".into());
                        }
                        let Some(cooked_dir) = cooked else {
                            return Err("no cooked directory configured for 3D thumbnails".into());
                        };
                        if packages.is_none() {
                            match ThumbPackageContext::open(cooked_dir) {
                                Ok(ctx) => *packages = Some(ctx),
                                Err(err) => {
                                    *packages_failed = true;
                                    return Err(err);
                                }
                            }
                        }
                        let ctx = packages
                            .as_mut()
                            .ok_or_else(|| "thumbnail package context missing".to_string())?;
                        renderer
                            .render_weapon_slot(
                                device,
                                queue,
                                s,
                                &mut ctx.defs,
                                &mut ctx.space,
                                &ctx.scene,
                                &mut ctx.library,
                            )
                            .map(|(tex, _)| tex)
                    },
                );
                return cached.map(|_| key);
            }
            let family = cell.weapon_family.unwrap_or(WeaponFamily::Pistol);
            let key = ThumbKey::for_weapon_fallback(family, cell.rarity_color);
            return self
                .cache
                .get_or_render_weapon_fallback(device, queue, family, cell.rarity_color)
                .map(|_| key);
        }

        let gear_kind = cell.gear_slot?;
        let key = ThumbKey::for_gear(gear_kind, cell.rarity_color);
        self.cache
            .get_or_render_gear(device, queue, gear_kind, cell.rarity_color)
            .map(|_| key)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Unit & GPU Tests
// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_assets::gestalt_mesh::{
        DecodedGestaltDef, GestaltPartInfo, filter_gestalt_mesh,
    };
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_assets::skeletal_lods::NativeSkeletalMesh;

    use super::*;
    use crate::anim::gpu::SkinnedMaterialSpec;
    use crate::executor::block_on;
    use crate::loadout::{
        DEFAULT_LOADOUT_LEVEL, DEFAULT_LOADOUT_SEED, GestaltParts, LoadoutSlot,
        rarity_color_for_band, roll_starter_loadout, roll_weapon_pool,
    };
    use crate::weapon::WeaponStats;

    fn synthetic_weapon_visual(
        family: WeaponFamily,
        len_y: f32,
        width_x: f32,
        height_z: f32,
    ) -> WeaponVisualSlot {
        // Native BL2 weapon space: barrel extends along -Y, stock along +Y, scope along +Z, grip along -Z.
        let hx = width_x * 0.5;
        let hy = len_y * 0.5;
        let hz = height_z * 0.5;
        let pts = [
            // Box body + long barrel protruding toward -Y + top scope + bottom grip.
            [-hx, -hy, -hz * 0.3],
            [hx, -hy, -hz * 0.3],
            [hx, -hy, hz * 0.5],
            [-hx, -hy, hz * 0.5],
            [-hx, hy, -hz * 0.3],
            [hx, hy, -hz * 0.3],
            [hx, hy, hz * 0.5],
            [-hx, hy, hz * 0.5],
            [0.0, 0.0, hz],       // scope peak (+Z)
            [0.0, hy * 0.3, -hz], // grip bottom (-Z)
        ];
        let vertices: Vec<SkinVertex> = pts
            .iter()
            .enumerate()
            .map(|(i, &p)| SkinVertex::new(p, [0.5, 0.5], i, vec![Influence::new(0, 1.0)]))
            .collect();
        let indices = vec![
            0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6, 0, 4, 5, 0, 5, 1, 2, 6, 7, 2, 7, 3, 2, 6, 8, 0, 4, 9,
        ];
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            vertices,
            indices,
            vec![SkinSection::new(0, 0, 10)],
            vec!["None".to_string()],
        );
        let base = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 1.0, 0.0]; pts.len()],
            vec!["None".to_string()],
            Vec::new(),
            [0.0, 0.0, 0.0],
            [hx, hy, hz],
        );
        let def = DecodedGestaltDef::new(
            1,
            Some("Synthetic.Weapon".to_string()),
            vec![GestaltPartInfo::new("Body", 0, 0, 10)],
            Vec::new(),
            Vec::new(),
        );
        let assembled = filter_gestalt_mesh(&base, &def, &["Body"]).expect("filter synthetic weapon");
        WeaponVisualSlot::from_assembled(
            format!("Synthetic {}", family.label()),
            family,
            assembled,
            vec![SkinnedMaterialSpec::flat([0.45, 0.50, 0.58])],
        )
        .expect("visual slot")
    }

    #[test]
    fn contain_fit_rect_preserves_aspect_and_centers_inside_cell() {
        // 256x112 weapon thumb inside 200x100 cell -> width-limited (scale = 200/256 = 0.78125, h = 87.5).
        let w_fit = contain_fit_rect([10.0, 20.0, 210.0, 120.0], (256, 112));
        assert!((w_fit[0] - 10.0).abs() < 1e-4);
        assert!((w_fit[2] - 210.0).abs() < 1e-4);
        assert!(((w_fit[3] - w_fit[1]) - 87.5).abs() < 1e-3);
        assert!(((w_fit[1] + w_fit[3]) * 0.5 - 70.0).abs() < 1e-3);

        // 160x120 gear icon inside 240x60 cell -> height-limited (scale = 60/120 = 0.5, w = 80).
        let g_fit = contain_fit_rect([0.0, 0.0, 240.0, 60.0], (160, 120));
        assert!((g_fit[1] - 0.0).abs() < 1e-4);
        assert!((g_fit[3] - 60.0).abs() < 1e-4);
        assert!(((g_fit[2] - g_fit[0]) - 80.0).abs() < 1e-3);
        assert!(((g_fit[0] + g_fit[2]) * 0.5 - 120.0).abs() < 1e-3);
    }

    #[test]
    fn weapon_thumb_framing_fits_all_archetypes_right_facing_and_upright_without_clipping() {
        let cases = [
            (WeaponFamily::Pistol, 26.0, 6.0, 18.0),
            (WeaponFamily::Smg, 46.0, 8.0, 22.0),
            (WeaponFamily::Shotgun, 74.0, 9.0, 20.0),
            (WeaponFamily::AssaultRifle, 82.0, 9.0, 26.0),
            (WeaponFamily::SniperRifle, 118.0, 9.0, 24.0),
            (WeaponFamily::Launcher, 105.0, 20.0, 28.0),
        ];
        for (fam, len_y, width_x, height_z) in cases {
            let visual = synthetic_weapon_visual(fam, len_y, width_x, height_z);
            let framing =
                compute_weapon_thumb_framing(&visual, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
                    .expect("framing");
            assert!(framing.view_proj.is_finite());
            // Zero clipping: all vertices stay within [-0.92, +0.92] NDC (~10% margin).
            assert!(
                framing.ndc_min[0] >= -0.92 && framing.ndc_max[0] <= 0.92,
                "{fam:?} X NDC out of margin: {:?}",
                (framing.ndc_min[0], framing.ndc_max[0])
            );
            assert!(
                framing.ndc_min[1] >= -0.92 && framing.ndc_max[1] <= 0.92,
                "{fam:?} Y NDC out of margin: {:?}",
                (framing.ndc_min[1], framing.ndc_max[1])
            );
            // Tight fill: at least one axis fills >= 82% of the frame.
            let span_x = framing.ndc_max[0] - framing.ndc_min[0];
            let span_y = framing.ndc_max[1] - framing.ndc_min[1];
            assert!(
                span_x.max(span_y) >= 1.64,
                "{fam:?} under-filled frame: span=({span_x}, {span_y})"
            );
            // Orientation: muzzle (-Y local) projects to RIGHT (+X NDC) of stock (+Y local),
            // and scope (+Z local) projects ABOVE (+Y NDC) grip (-Z local).
            let proj_pt = |local: [f64; 3]| -> [f32; 2] {
                let w = framing.placement.point(local);
                let c = framing.view_proj.apply([w[0] as f32, w[1] as f32, w[2] as f32, 1.0]);
                [c[0] / c[3], c[1] / c[3]]
            };
            let muzzle = proj_pt([0.0, -f64::from(len_y * 0.5), 0.0]);
            let stock = proj_pt([0.0, f64::from(len_y * 0.5), 0.0]);
            assert!(
                muzzle[0] > stock[0] + 0.5,
                "{fam:?} barrel must point right: muzzle={muzzle:?}, stock={stock:?}"
            );
            let scope = proj_pt([0.0, 0.0, f64::from(height_z * 0.5)]);
            let grip = proj_pt([0.0, 0.0, -f64::from(height_z * 0.5)]);
            assert!(
                scope[1] > grip[1] + 0.3,
                "{fam:?} weapon must be right-side-up: scope={scope:?}, grip={grip:?}"
            );
        }
    }

    #[test]
    fn gear_and_fallback_weapon_icons_render_crisp_antialiased_rarity_tinted_rgba() {
        let mut gear_hashes = Vec::new();
        for (kind, rarity) in [
            (GearSlotKind::Shield, rarity_color_for_band("Rare")),
            (GearSlotKind::GrenadeMod, rarity_color_for_band("Uncommon")),
            (GearSlotKind::ClassMod, rarity_color_for_band("Epic")),
            (GearSlotKind::Relic, rarity_color_for_band("Legendary")),
        ] {
            let rgba = render_gear_icon_rgba(kind, rarity);
            assert_eq!(rgba.len(), (GEAR_ICON_WIDTH * GEAR_ICON_HEIGHT * 4) as usize);
            let opaque = rgba.chunks_exact(4).filter(|p| p[3] >= 240).count();
            let partial = rgba.chunks_exact(4).filter(|p| p[3] > 10 && p[3] < 240).count();
            let transparent = rgba.chunks_exact(4).filter(|p| p[3] == 0).count();
            assert!(opaque > 2000, "{kind:?} should have substantial solid body, got {opaque}");
            assert!(partial > 150, "{kind:?} should have smooth anti-aliased edge pixels, got {partial}");
            assert!(transparent > 3000, "{kind:?} should have transparent margin, got {transparent}");
            gear_hashes.push(rgba);
        }
        // Every gear icon must have a distinct silhouette.
        for i in 0..gear_hashes.len() {
            for j in (i + 1)..gear_hashes.len() {
                assert_ne!(gear_hashes[i], gear_hashes[j], "gear icons {i} and {j} must differ");
            }
        }

        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ] {
            let rgba = render_weapon_fallback_rgba(family, rarity_color_for_band("Rare"));
            assert_eq!(rgba.len(), (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT * 4) as usize);
            let opaque = rgba.chunks_exact(4).filter(|p| p[3] >= 240).count();
            let partial = rgba.chunks_exact(4).filter(|p| p[3] > 10 && p[3] < 240).count();
            assert!(opaque > 1500, "{family:?} fallback icon too sparse: {opaque}");
            assert!(partial > 150, "{family:?} fallback icon lacks anti-aliased edges: {partial}");
        }
    }

    #[test]
    fn thumb_key_and_occluder_normalization_are_deterministic() {
        let stats = WeaponStats::new(25.0, 0.2, Some(1.0), Some(5000.0));
        let mut gestalt = GestaltParts::default();
        gestalt.gestalt_def_path = Some("Weap_Pistol.GestaltDef_Pistol".to_string());
        gestalt.gestalt_fragments = vec!["Body_Vladof".to_string(), "Barrel_Vladof".to_string()];
        gestalt.skin_material_path = Some("Common_GunMaterials.Mat_Vladof".to_string());
        let slot_a = LoadoutSlot::new("Resolute Dart", "Vladof", WeaponFamily::Pistol, "Rare", 8, stats.clone(), gestalt.clone());
        let mut gestalt_b = gestalt;
        gestalt_b.gestalt_fragments.push("Sight_Vladof".to_string());
        let slot_b = LoadoutSlot::new("Resolute Dart", "Vladof", WeaponFamily::Pistol, "Rare", 8, stats, gestalt_b);

        let k1 = ThumbKey::for_weapon(1, &slot_a);
        let k2 = ThumbKey::for_weapon(1, &slot_a);
        let k3 = ThumbKey::for_weapon(1, &slot_b);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);

        // Occluder normalization drops degenerate/non-finite rects and caps at MAX_CARD_OCCLUDERS.
        let (n, occ) = normalize_card_occluders(&[
            [f32::NAN, 0.0, 10.0, 10.0],
            [100.0, 200.0, 100.0, 250.0], // zero width
            [300.0, 400.0, 100.0, 200.0], // reversed coords -> sorted
            [500.0, 100.0, 800.0, 600.0],
            [900.0, 100.0, 1100.0, 600.0], // excess 3rd ignored
        ]);
        assert_eq!(n, 2);
        assert_eq!(occ[0], [100.0, 200.0, 300.0, 400.0]);
        assert_eq!(occ[1], [500.0, 100.0, 800.0, 600.0]);
    }

    #[test]
    fn cache_starts_empty_and_respects_budget_without_gpu() {
        let mut cache = InventoryThumbCache::new(4);
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 4);
        cache.begin_frame(2);
        assert!(cache.can_render_more());
        cache.begin_frame(0);
        assert!(!cache.can_render_more());
    }

    // -----------------------------------------------------------------------------------------------------------
    // Headless GPU test helpers
    // -----------------------------------------------------------------------------------------------------------

    type Errors = Arc<Mutex<Vec<String>>>;

    fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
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
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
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

    fn readback_rgba_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let row_bytes = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = row_bytes.div_ceil(align) * align;
        let buf_size = u64::from(padded_row) * u64::from(height);
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("thumb test readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("thumb test readback enc"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = staging.slice(..);
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut s) = done.lock() {
                *s = Some(r);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
        mapped
            .lock()
            .expect("lock")
            .take()
            .expect("mapped")
            .expect("map ok");
        let data = slice.get_mapped_range().expect("mapped range");
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height as usize {
            let start = y * padded_row as usize;
            out.extend_from_slice(&data[start..start + row_bytes as usize]);
        }
        drop(data);
        staging.unmap();
        out
    }

    #[test]
    #[ignore = "requires GPU adapter"]
    fn gpu_compositor_enforces_lru_cache_clip_rect_and_card_occluders() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        // 1. Verify bounded LRU eviction on InventoryThumbCache (capacity = 2).
        let mut cache = InventoryThumbCache::new(2);
        cache.begin_frame(8);
        let k1 = ThumbKey::for_gear(GearSlotKind::Shield, [0.2, 0.6, 1.0]);
        let k2 = ThumbKey::for_gear(GearSlotKind::Relic, [1.0, 0.6, 0.1]);
        let k3 = ThumbKey::for_gear(GearSlotKind::ClassMod, [0.7, 0.3, 0.95]);
        assert!(cache.get_or_render_gear(&device, &queue, GearSlotKind::Shield, [0.2, 0.6, 1.0]).is_some());
        assert!(cache.get_or_render_gear(&device, &queue, GearSlotKind::Relic, [1.0, 0.6, 0.1]).is_some());
        // Touch k1 so k2 becomes LRU.
        assert!(cache.get(&k1).is_some());
        assert!(cache.get_or_render_gear(&device, &queue, GearSlotKind::ClassMod, [0.7, 0.3, 0.95]).is_some());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.evictions(), 1);
        assert!(cache.contains(&k1));
        assert!(!cache.contains(&k2));
        assert!(cache.contains(&k3));

        // 2. Verify runtime bounds guard in upload_rgba_thumb_texture (zero dims or mismatched len return Err).
        assert!(
            upload_rgba_thumb_texture(&device, &queue, "zero-w", 0, 16, &[]).is_err(),
            "zero width must return Err cleanly"
        );
        assert!(
            upload_rgba_thumb_texture(&device, &queue, "zero-h", 16, 0, &[]).is_err(),
            "zero height must return Err cleanly"
        );
        assert!(
            upload_rgba_thumb_texture(&device, &queue, "short-buf", 16, 16, &[0u8; 16]).is_err(),
            "mismatched RGBA byte length must return Err cleanly"
        );

        // 3. Verify pixel-perfect clip_rect_px and card_occluders_px in InventoryThumbCompositor.
        let (w, h) = (256u32, 128u32);
        let solid_orange = vec![240u8, 140, 30, 255].repeat(16 * 16);
        let solid_tex = upload_rgba_thumb_texture(&device, &queue, "solid", 16, 16, &solid_orange)
            .expect("valid RGBA thumbnail upload");
        let solid_view = solid_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("compositor target"),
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
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear dark blue"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.01,
                            g: 0.02,
                            b: 0.04,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        compositor.encode(
            &device,
            &queue,
            &mut enc,
            &target_view,
            (w, h),
            &[ThumbDrawItem::new([16.0, 16.0, 240.0, 112.0], &solid_view, (0, 0))
                .with_clip(Some([16.0, 16.0, 180.0, 112.0]))],
            &[[80.0, 0.0, 130.0, 128.0]],
        );
        queue.submit([enc.finish()]);

        let px = readback_rgba_texture(&device, &queue, &target, w, h);
        let sample = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // Visible left strip (x=40): orange!
        assert!(sample(40, 64)[0] > 200, "visible pixel should be orange: {:?}", sample(40, 64));
        // Card-occluded middle strip (x=105): background dark blue!
        assert!(sample(105, 64)[0] < 45, "occluded pixel must be discarded: {:?}", sample(105, 64));
        // Visible strip right of occluder, inside clip (x=155): orange!
        assert!(sample(155, 64)[0] > 200, "unoccluded pixel should be orange: {:?}", sample(155, 64));
        // Clipped strip outside clip_rect x=180..240 (x=210): background dark blue!
        assert!(sample(210, 64)[0] < 45, "clipped pixel must be discarded: {:?}", sample(210, 64));

        let errs = errors.lock().expect("errors");
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }

    /// Draws a clean ECHO contact-sheet backdrop (`1280x720`) with cell plates, rarity bars, and an explicit
    /// translucent card-occluder outline on the CPU before compositing the GPU thumbnails on top.
    fn build_contact_sheet_backdrop(
        width: u32,
        height: u32,
        cells: &[([f32; 4], [f32; 3])],
        occluder_rect: [f32; 4],
    ) -> Vec<u8> {
        let mut buf = vec![0u8; (width * height * 4) as usize];
        // Deep BL2 ECHO blue-steel gradient backdrop.
        for y in 0..height {
            let t = y as f64 / height as f64;
            let r = to_u8_srgb(0.03 + 0.02 * (1.0 - t));
            let g = to_u8_srgb(0.07 + 0.04 * (1.0 - t));
            let b = to_u8_srgb(0.13 + 0.06 * (1.0 - t));
            for x in 0..width {
                let i = ((y * width + x) * 4) as usize;
                // Subtle ECHO scanlines every 4 px.
                let scan = if y % 4 == 0 { 0.88 } else { 1.0 };
                buf[i] = ((f64::from(r)) * scan) as u8;
                buf[i + 1] = ((f64::from(g)) * scan) as u8;
                buf[i + 2] = ((f64::from(b)) * scan) as u8;
                buf[i + 3] = 255;
            }
        }
        fn fill_rect(buf: &mut [u8], width: u32, height: u32, rect: [f32; 4], rgba: [u8; 4]) {
            let x0 = (rect[0].max(0.0) as u32).min(width);
            let y0 = (rect[1].max(0.0) as u32).min(height);
            let x1 = (rect[2].max(0.0) as u32).min(width);
            let y1 = (rect[3].max(0.0) as u32).min(height);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * width + x) * 4) as usize;
                    buf[i] = rgba[0];
                    buf[i + 1] = rgba[1];
                    buf[i + 2] = rgba[2];
                    buf[i + 3] = rgba[3];
                }
            }
        }
        fn stroke_rect(buf: &mut [u8], width: u32, height: u32, rect: [f32; 4], thickness: f32, rgba: [u8; 4]) {
            fill_rect(buf, width, height, [rect[0], rect[1], rect[2], rect[1] + thickness], rgba);
            fill_rect(buf, width, height, [rect[0], rect[3] - thickness, rect[2], rect[3]], rgba);
            fill_rect(buf, width, height, [rect[0], rect[1], rect[0] + thickness, rect[3]], rgba);
            fill_rect(buf, width, height, [rect[2] - thickness, rect[1], rect[2], rect[3]], rgba);
        }
        for &(cell, rarity) in cells {
            // Dark ECHO cell interior + crisp cyan border + left rarity accent strip.
            fill_rect(&mut buf, width, height, cell, [14, 28, 44, 255]);
            stroke_rect(&mut buf, width, height, cell, 2.0, [56, 128, 178, 255]);
            let r_bar = [
                to_u8_srgb(f64::from(rarity[0])),
                to_u8_srgb(f64::from(rarity[1])),
                to_u8_srgb(f64::from(rarity[2])),
                255,
            ];
            fill_rect(&mut buf, width, height, [cell[0] + 2.0, cell[1] + 2.0, cell[0] + 9.0, cell[3] - 2.0], r_bar);
        }
        // Paint the simulated ItemCard occluder plate (dark panel with bright gold border).
        fill_rect(&mut buf, width, height, occluder_rect, [18, 22, 32, 255]);
        stroke_rect(&mut buf, width, height, occluder_rect, 3.0, [242, 184, 52, 255]);
        buf
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation and GPU adapter"]
    fn real_install_renders_3d_starter_weapon_and_gear_thumbnails() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("find BL2 install");
        let (device, queue, errors) = headless_gpu().expect("GPU adapter required");

        // 1. Roll Maya's 4 equipped starter weapons + 3 extra backpack weapons (exact main.rs starter mix).
        let loadout = roll_starter_loadout(
            &install.cooked,
            DEFAULT_LOADOUT_SEED,
            DEFAULT_LOADOUT_LEVEL,
            None,
        );
        assert_eq!(loadout.len(), 4, "expected 4 starter equipped weapons");

        let backpack_seed = DEFAULT_LOADOUT_SEED ^ 0x4241_434B_5041_434B;
        let rolled_pool = roll_weapon_pool(&install.cooked, backpack_seed, DEFAULT_LOADOUT_LEVEL, 6, &[]);
        let mut all_weapons: Vec<LoadoutSlot> = loadout.slots.clone();
        for wanted in [
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
            WeaponFamily::Pistol,
        ] {
            if let Some(slot) = rolled_pool.iter().find(|s| s.weapon_type == wanted) {
                all_weapons.push(slot.clone());
            }
        }
        assert_eq!(all_weapons.len(), 7, "expected 4 equipped + 3 backpack weapons");

        // 2. Open Sanctuary scene + DefStore + ObjectSpace + MaterialLibrary so Gestalt meshes & Master_Gun skins decode.
        let mut defs = DefStore::open(
            install.cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let assets = crate::scene::SceneAssets::new(install.cooked.clone());
        let map = ow_core::PackageName::parse("Sanctuary_P").expect("Sanctuary_P");
        let scene = crate::scene::Scene::load(&mut defs, &mut space, &assets, &map).expect("Scene::load Sanctuary");
        let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);

        let mut renderer = WeaponThumbRenderer::new(&device);
        let mut cache = InventoryThumbCache::default();
        cache.begin_frame(32);

        let mut weapon_keys: Vec<ThumbKey> = Vec::with_capacity(all_weapons.len());
        for (idx, slot) in all_weapons.iter().enumerate() {
            let item_id = (idx + 1) as u64;
            let key = ThumbKey::for_weapon(item_id, slot);
            let cached = cache
                .get_or_render_weapon(
                    &mut renderer,
                    &device,
                    &queue,
                    item_id,
                    slot,
                    &mut defs,
                    &mut space,
                    &scene,
                    &mut library,
                )
                .expect("render 3D weapon thumb");
            assert!(
                cached.is_3d,
                "weapon [{}] {} ({:?}) should render 3D Gestalt mesh, not fallback",
                idx + 1,
                slot.formatted_title(),
                slot.weapon_type
            );
            // Verify non-empty rendered alpha on the individual 256x112 thumbnail.
            let thumb_px = readback_rgba_texture(
                &device,
                &queue,
                &cached.texture,
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
            );
            let covered = thumb_px.chunks_exact(4).filter(|p| p[3] >= 128).count();
            assert!(
                covered > 1800,
                "3D weapon [{}] {} too empty: only {covered} covered px",
                idx + 1,
                slot.formatted_title()
            );
            eprintln!(
                "  [3D OK] #{}: {} ({:?}, {}) -> {} covered px",
                idx + 1,
                slot.formatted_title(),
                slot.weapon_type,
                slot.rarity_name,
                covered
            );
            weapon_keys.push(key);
        }

        // Verify cache hit on second lookup incurs 0 new renders.
        let hits_before = cache.hits();
        let renders_before = cache.renders_this_frame();
        assert!(cache.get(&weapon_keys[0]).is_some());
        assert_eq!(cache.hits(), hits_before + 1);
        assert_eq!(cache.renders_this_frame(), renders_before);

        // 3. Render all 4 anti-aliased gear icons with distinct rarities.
        let gear_specs = [
            (GearSlotKind::Shield, "Rare"),
            (GearSlotKind::GrenadeMod, "Uncommon"),
            (GearSlotKind::ClassMod, "Epic"),
            (GearSlotKind::Relic, "Legendary"),
        ];
        let mut gear_keys = Vec::with_capacity(4);
        for &(kind, band) in &gear_specs {
            let col = rarity_color_for_band(band);
            let cached = cache
                .get_or_render_gear(&device, &queue, kind, col)
                .expect("render gear icon");
            assert!(!cached.is_3d);
            gear_keys.push((ThumbKey::for_gear(kind, col), col));
        }

        // Also render 1 fallback weapon icon (12th tile in 3x4 grid) to verify fallback silhouette visually.
        let fb_color = rarity_color_for_band("Legendary");
        let fb_key = ThumbKey::for_weapon_fallback(WeaponFamily::SniperRifle, fb_color);
        let _ = cache
            .get_or_render_weapon_fallback(&device, &queue, WeaponFamily::SniperRifle, fb_color)
            .expect("render fallback weapon icon");

        // 4. Composite all 12 tiles (7 3D weapons + 4 gear icons + 1 fallback sniper) onto a 1280x720 dark ECHO sheet,
        //    with a half-overlapping card_occluder on tile #6 (index 5, row 1 col 2) to prove pixel-perfect occlusion!
        let (sheet_w, sheet_h) = (1280u32, 720u32);
        let cols = 3usize;
        let rows = 4usize;
        let margin_x = 40.0f32;
        let margin_y = 32.0f32;
        let gap_x = 24.0f32;
        let gap_y = 20.0f32;
        let cell_w = ((sheet_w as f32) - margin_x * 2.0 - gap_x * (cols as f32 - 1.0)) / cols as f32;
        let cell_h = ((sheet_h as f32) - margin_y * 2.0 - gap_y * (rows as f32 - 1.0)) / rows as f32;

        let mut cell_rects: Vec<([f32; 4], [f32; 3])> = Vec::with_capacity(12);
        let mut tile_keys: Vec<ThumbKey> = Vec::with_capacity(12);
        for (i, key) in weapon_keys.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let x0 = margin_x + c as f32 * (cell_w + gap_x);
            let y0 = margin_y + r as f32 * (cell_h + gap_y);
            cell_rects.push(([x0, y0, x0 + cell_w, y0 + cell_h], all_weapons[i].rarity_color));
            tile_keys.push(key.clone());
        }
        for (g_i, (key, col)) in gear_keys.iter().enumerate() {
            let i = 7 + g_i;
            let r = i / cols;
            let c = i % cols;
            let x0 = margin_x + c as f32 * (cell_w + gap_x);
            let y0 = margin_y + r as f32 * (cell_h + gap_y);
            cell_rects.push(([x0, y0, x0 + cell_w, y0 + cell_h], *col));
            tile_keys.push(key.clone());
        }
        {
            let i = 11usize;
            let r = i / cols;
            let c = i % cols;
            let x0 = margin_x + c as f32 * (cell_w + gap_x);
            let y0 = margin_y + r as f32 * (cell_h + gap_y);
            cell_rects.push(([x0, y0, x0 + cell_w, y0 + cell_h], fb_color));
            tile_keys.push(fb_key);
        }

        // Half-overlap tile #6 (index 5 = Rocket Launcher) with a simulated ItemCard occluder!
        let occ_cell = cell_rects[5].0;
        let occluder_rect = [
            occ_cell[0] + (occ_cell[2] - occ_cell[0]) * 0.52,
            occ_cell[1] - 6.0,
            occ_cell[2] + 8.0,
            occ_cell[3] + 6.0,
        ];

        let backdrop = build_contact_sheet_backdrop(sheet_w, sheet_h, &cell_rects, occluder_rect);
        let sheet_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vp_inv2 contact sheet"),
            size: wgpu::Extent3d {
                width: sheet_w,
                height: sheet_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &sheet_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &backdrop,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(sheet_w * 4),
                rows_per_image: Some(sheet_h),
            },
            wgpu::Extent3d {
                width: sheet_w,
                height: sheet_h,
                depth_or_array_layers: 1,
            },
        );
        let sheet_view = sheet_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let draw_items: Vec<ThumbDrawItem<'_>> = tile_keys
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let entry = cache.entries.get(key).expect("cached thumb");
                let c = cell_rects[i].0;
                // Inset slightly inside cell plate & rarity bar.
                let inset = [c[0] + 16.0, c[1] + 8.0, c[2] - 10.0, c[3] - 8.0];
                ThumbDrawItem::from_cached(inset, entry)
            })
            .collect();

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vp_inv2 contact sheet composite"),
        });
        compositor.encode(
            &device,
            &queue,
            &mut enc,
            &sheet_view,
            (sheet_w, sheet_h),
            &draw_items,
            &[occluder_rect],
        );
        queue.submit([enc.finish()]);

        let final_rgba = readback_rgba_texture(&device, &queue, &sheet_tex, sheet_w, sheet_h);

        // Verify card occluder interior on tile #6 stayed exact dark card color [18, 22, 32, 255].
        let occ_cx = ((occluder_rect[0] + occluder_rect[2]) * 0.5) as u32;
        let occ_cy = ((occluder_rect[1] + occluder_rect[3]) * 0.5) as u32;
        let oi = ((occ_cy * sheet_w + occ_cx) * 4) as usize;
        assert_eq!(
            &final_rgba[oi..oi + 4],
            &[18, 22, 32, 255],
            "card occluder center pixel must remain completely unoverwritten"
        );

        let png_bytes =
            ow_assets::png::encode(sheet_w, sheet_h, &final_rgba).expect("encode contact sheet PNG");
        let out_path = std::env::var_os("OW_VP_INV2_SHEET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("ow-host-vp-inv2-thumbs-sheet.png"));
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).expect("create scratch dir");
        }
        std::fs::write(&out_path, &png_bytes).expect("write contact sheet PNG");
        eprintln!(
            "Saved VP-INV2 contact sheet ({}x{}, {} bytes) to {}",
            sheet_w,
            sheet_h,
            png_bytes.len(),
            out_path.display()
        );

        let errs = errors.lock().expect("errors");
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }
}
