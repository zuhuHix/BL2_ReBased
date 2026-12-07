//! Owner: lane G4-PLAY-MAYA-GUNS-WIRING (Track G Wave 2). Native first-person Maya arms (`Hands_Siren` from
//! `GD_Siren_Streaming_SF.upk`), 4-slot 3D Gestalt weapon assembly (`ow_assets::gestalt_mesh`), clean-room
//! `Master_Gun` manufacturer paint texture baking, rigid bone attachment (`R_Weapon_Bone`), shared reverse-Z depth
//! rendering, and world-space `Muzzle` socket computation for `ow-host --play`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-20-play-maya-guns-wiring.md`.
//!
//! **UNVERIFIED status (AGENTS.md rule 7):** Every visual, pose, attachment, and material rule in this module is a
//! clean-room host approximation and remains **UNVERIFIED** in the running game:
//! - Native Maya arms decoding from `GD_Siren_Streaming_SF.upk` (`Char_Siren.Hands_Siren`) via
//!   `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Procedural 2-bone analytical IK first-person arm posing (used when no UModel `.psa` clips are provided via
//!   `--arms DIR`).
//! - 3D Gestalt weapon assembly via `ow_assets::gestalt_mesh::{assemble_gestalt_weapon, decode_gestalt_def,
//!   filter_gestalt_mesh}` (supporting both same-package and `ExternalSkeletalMesh` cross-package references).
//! - Clean-room `Master_Gun` CPU paint bake (blending `p_DColor` + `p_MidtoneA`/`B`/`C` + `p_Hilight*`/`p_Shadow*`
//!   through `p_Masks` and `p_Diffuse` detail atlas channel; `tools/weapon_paint_model.py`, UNVERIFIED).
//! - Weapon bone attachment (`R_Weapon_Bone` / `Weapon` / `R_Hand`) with `+90°` yaw alignment (mapping BL2's `-Y`
//!   barrel axis onto `+X` forward) and `Muzzle` socket world-space lookup via `anim::gpu::socket_world_affine`.

use std::path::Path;

use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, GestaltMeshError, assemble_gestalt_weapon, decode_gestalt_def, filter_gestalt_mesh,
};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_assets::texture::{PixelFormat, TextureAsset, TextureMip, read_texture};
use ow_core::num::{acos_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::anim::arms::{Arms, ArmsAction, ArmsLayer, CAMERA_BONE};
use crate::anim::gpu::{SKIN_COLOR, SkinnedMaterialInput, SkinnedMesh, socket_world_affine};
use crate::anim::math::{Quat, conjugate, mul as quat_mul, normalize as quat_norm, rotate as quat_rotate};
use crate::anim::pose::{Local, Pose, Skeleton};
use crate::anim::skin::skin_matrices;
use crate::anim::tree::report::HANDS_TREE;
use crate::anim::tree::{ClipLibrary, TreeDef, load_tree};
use crate::draw::pick_from;
use crate::frame::{Affine, Mat4, Placement, ToEngine, rotator_axes};
use crate::loadout::{LoadoutSlot, PlayLoadout, WeaponFamily};
use crate::material::{MaterialLibrary, SkinnedMaterialResolved, decode_texture};
use crate::render::Lighting;
use crate::scene::Scene;
use crate::sim::ViewPose;

/// Package holding Maya's native first-person arms mesh (`Char_Siren.Hands_Siren`) and textures.
pub const SIREN_STREAMING_PACKAGE: &str = "GD_Siren_Streaming_SF.upk";
/// Export path of Maya's first-person arms `SkeletalMesh` inside `GD_Siren_Streaming_SF.upk`.
pub const SIREN_HANDS_PATH: &str = "Char_Siren.Hands_Siren";
/// Candidate bone names searched in order on Maya's arms skeleton for weapon attachment (`UNVERIFIED`).
pub const WEAPON_ATTACH_BONES: [&str; 3] = ["R_Weapon_Bone", "Weapon", "R_Hand"];
/// Default steel fallback linear RGB for weapon sections whose material has no decodable diffuse (`UNVERIFIED`).
const WEAPON_FALLBACK_COLOR: [f32; 3] = [0.22, 0.24, 0.27];
/// Maximum texture dimension for CPU-baked `Master_Gun` paint textures so startup stays fast (`UNVERIFIED`).
const MAX_PAINT_DIM: u32 = 512;

/// Summary diagnostics for Maya's natively loaded first-person arms.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct NativeArmsReport {
    pub source: String,
    pub bones: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub diffuse_textures: usize,
    pub normal_textures: usize,
    pub procedural_pose: bool,
}

/// Summary diagnostics for one assembled 3D Gestalt weapon slot.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct WeaponVisualReport {
    pub slot_index: usize,
    pub title: String,
    pub weapon_type: String,
    pub vertices: usize,
    pub triangles: usize,
    pub sections: usize,
    pub materials: usize,
    pub diffuse_textures: usize,
    pub normal_textures: usize,
    pub has_muzzle_socket: bool,
    pub note: Option<String>,
}

fn is_stub_path(path: &str) -> bool {
    path.to_ascii_lowercase().contains("common_textures.stub.")
}

fn sanitize_rgb(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        [rgb[0].min(4.0), rgb[1].min(4.0), rgb[2].min(4.0)]
    } else {
        fallback
    }
}

fn linear_to_srgb_u8(linear: f32) -> u8 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0;
    }
    let c = f64::from(linear.clamp(0.0, 1.0));
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * pow_f64(c, 1.0 / 2.4) - 0.055
    };
    let byte = (s.clamp(0.0, 1.0) * 255.0 + 0.5).floor();
    // Bounded in 0..=255.
    byte as u8
}

fn srgb_u8_to_linear(byte: u8) -> f32 {
    let c = f64::from(byte) / 255.0;
    let l = if c <= 0.04045 {
        c / 12.92
    } else {
        pow_f64((c + 0.055) / 1.055, 2.4)
    };
    l as f32
}

/// Decodes a `Texture2D` either through the scene/library `decode_texture` or directly from `fallback_pkg` when
/// the texture lives in a streaming package not mounted by the level (e.g. `GD_Siren_Streaming_SF.upk`).
fn decode_texture_with_pkg_fallback(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    fallback_pkg: Option<&Package>,
) -> Option<TextureAsset> {
    if is_stub_path(path) {
        return None;
    }
    if let Ok(tex) = decode_texture(defs, scene, library, path) {
        return Some(tex);
    }
    let pkg = fallback_pkg?;
    let short = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = short.rsplit('.').next().unwrap_or(short);
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("Texture2D") {
            continue;
        }
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if exp_path.eq_ignore_ascii_case(short) || exp_leaf.eq_ignore_ascii_case(leaf) {
            if let Ok(tex) = read_texture(pkg, exp, 4, &NoArrayTypes, &scene.assets.tfc_root) {
                return Some(tex);
            }
        }
    }
    None
}

/// Picks the first decodable non-stub `TextureAsset` from `candidates`.
fn pick_decoded_texture(
    candidates: &[crate::draw::DiffuseCandidate],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> Option<TextureAsset> {
    let non_stub: Vec<_> = candidates.iter().filter(|c| !c.stub && !is_stub_path(&c.path)).cloned().collect();
    if non_stub.is_empty() {
        return None;
    }
    let mut failed: Vec<String> = Vec::new();
    loop {
        let pick = pick_from(&non_stub, &|p| !failed.iter().any(|f| f == p))?;
        let path = pick.path.clone();
        if let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, &path, fallback_pkg) {
            return Some(tex);
        }
        failed.push(path);
    }
}

/// Selects the largest mip of `asset` whose width and height are within `max_dim` (falls back to smallest valid mip).
fn select_mip(asset: &TextureAsset, max_dim: u32) -> Option<&TextureMip> {
    asset
        .mips
        .iter()
        .find(|m| m.width > 0 && m.height > 0 && m.width <= max_dim && m.height <= max_dim && m.rgba.len() == (m.width as usize) * (m.height as usize) * 4)
        .or_else(|| {
            asset.mips.iter().rev().find(|m| {
                m.width > 0 && m.height > 0 && m.rgba.len() == (m.width as usize) * (m.height as usize) * 4
            })
        })
}

fn sample_rgba_nearest(mip: &TextureMip, u: f32, v: f32) -> [u8; 4] {
    let w = mip.width as usize;
    let h = mip.height as usize;
    let uu = u.rem_euclid(1.0);
    let vv = v.rem_euclid(1.0);
    let x = ((uu * w as f32).floor() as usize).min(w - 1);
    let y = ((vv * h as f32).floor() as usize).min(h - 1);
    let i = (y * w + x) * 4;
    [mip.rgba[i], mip.rgba[i + 1], mip.rgba[i + 2], mip.rgba[i + 3]]
}

fn detail_channel_for_family(family: WeaponFamily) -> usize {
    // Matches tools/render_weapon_previews.py DETAIL_CHANNELS (UNVERIFIED host approximation).
    match family {
        WeaponFamily::Pistol => 2,
        WeaponFamily::Shotgun => 1,
        WeaponFamily::Launcher => 0,
        WeaponFamily::AssaultRifle => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::SniperRifle => 2,
    }
}

fn vec_rgb(resolved: &SkinnedMaterialResolved, name: &str, default: [f32; 3]) -> [f32; 3] {
    resolved
        .vector(name)
        .map(|v| sanitize_rgb([v[0], v[1], v[2]], default))
        .unwrap_or(default)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Clean-room CPU albedo bake for Borderlands 2 `Master_Gun` weapon materials (`UNVERIFIED` host visual
/// approximation following `tools/weapon_paint_model.py`: stacked `p_Masks` light/zone map + zone A/B/C
/// `Midtone`/`Hilight`/`Shadow` vectors over `p_DColor`, multiplied by the family's `p_Diffuse` detail channel).
fn bake_master_gun_diffuse(
    resolved: &SkinnedMaterialResolved,
    family: WeaponFamily,
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
) -> Option<TextureAsset> {
    let is_master_gun = resolved
        .base
        .as_deref()
        .is_some_and(|b| b.to_ascii_lowercase().contains("master_gun"))
        || resolved.named_texture("p_masks").is_some()
        || resolved.vector("p_midtonea").is_some();
    if !is_master_gun {
        return None;
    }

    let masks_tex = resolved
        .named_texture("p_masks")
        .and_then(|p| decode_texture_with_pkg_fallback(defs, scene, library, p, None));
    let detail_tex = resolved
        .named_texture("p_diffuse")
        .and_then(|p| decode_texture_with_pkg_fallback(defs, scene, library, p, None));

    let masks_mip = masks_tex.as_ref().and_then(|t| select_mip(t, MAX_PAINT_DIM));
    let detail_mip = detail_tex.as_ref().and_then(|t| select_mip(t, MAX_PAINT_DIM));

    let (width, height) = match (masks_mip, detail_mip) {
        (Some(m), _) => (m.width.min(MAX_PAINT_DIM), (m.height / 2).max(1).min(MAX_PAINT_DIM)),
        (None, Some(d)) => (d.width.min(MAX_PAINT_DIM), d.height.min(MAX_PAINT_DIM)),
        (None, None) => (4, 4),
    };

    let d_color = vec_rgb(resolved, "p_dcolor", [0.22, 0.24, 0.27]);
    let mid_a = vec_rgb(resolved, "p_midtonea", d_color);
    let hi_a = vec_rgb(resolved, "p_hilighta", mid_a);
    let sh_a = vec_rgb(resolved, "p_shadowa", mid_a);

    let mid_b = vec_rgb(resolved, "p_midtoneb", d_color);
    let hi_b = vec_rgb(resolved, "p_hilightb", mid_b);
    let sh_b = vec_rgb(resolved, "p_shadowb", mid_b);

    let mid_c = vec_rgb(resolved, "p_midtonec", d_color);
    let hi_c = vec_rgb(resolved, "p_hilightc", mid_c);
    let sh_c = vec_rgb(resolved, "p_shadowc", mid_c);

    let hi_int = resolved.scalar("p_highlightsintensity").filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 2.0);
    let sh_int = resolved.scalar("p_shadowsintensity").filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 2.0);
    let detail_ch = detail_channel_for_family(family);

    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        let v0 = (y as f32 + 0.5) / (height as f32);
        for x in 0..width {
            let u0 = (x as f32 + 0.5) / (width as f32);
            let mut rgb = d_color;

            if let Some(mm) = masks_mip {
                // Upper half = light/dark map (linear); lower half = RGB zone mask (linear).
                let light_px = sample_rgba_nearest(mm, u0, v0 * 0.5);
                let mask_px = sample_rgba_nearest(mm, u0, v0 * 0.5 + 0.5);
                let high = (f32::from(light_px[0]) / 255.0 * hi_int).clamp(0.0, 1.0);
                let low = (f32::from(light_px[1]) / 255.0 * sh_int).clamp(0.0, 1.0);
                let ma = f32::from(mask_px[0]) / 255.0;
                let mb = f32::from(mask_px[1]) / 255.0;
                let mc = f32::from(mask_px[2]) / 255.0;

                let za = lerp3(lerp3(mid_a, hi_a, high), sh_a, low);
                let zb = lerp3(lerp3(mid_b, hi_b, high), sh_b, low);
                let zc = lerp3(lerp3(mid_c, hi_c, high), sh_c, low);

                rgb = lerp3(rgb, za, ma);
                rgb = lerp3(rgb, zb, mb);
                rgb = lerp3(rgb, zc, mc);
            } else {
                rgb = mid_a;
            }

            if let Some(dm) = detail_mip {
                let d_px = sample_rgba_nearest(dm, u0, v0);
                let detail = srgb_u8_to_linear(d_px[detail_ch]);
                // Keep detail modulation well-lit and crisp under host lighting (UNVERIFIED).
                let factor = 0.25 + 0.95 * detail;
                rgb = [rgb[0] * factor, rgb[1] * factor, rgb[2] * factor];
            }

            // Apply Master_Gun's compiled DIFFUSE_SCALE (0.4 in tools/weapon_paint_model.py, UNVERIFIED) before
            // soft hue-preserving shoulder so bright metals stay rich and readable without blowing out.
            rgb = [rgb[0] * 0.45, rgb[1] * 0.45, rgb[2] * 0.45];
            let peak = rgb[0].max(rgb[1]).max(rgb[2]);
            if peak > 1.0 {
                let scale = 1.0 / peak;
                rgb = [rgb[0] * scale, rgb[1] * scale, rgb[2] * scale];
            }
            rgba.extend_from_slice(&[
                linear_to_srgb_u8(rgb[0]),
                linear_to_srgb_u8(rgb[1]),
                linear_to_srgb_u8(rgb[2]),
                255,
            ]);
        }
    }

    let Some((base_tex, base_mip)) = masks_tex
        .as_ref()
        .zip(masks_mip)
        .or_else(|| detail_tex.as_ref().zip(detail_mip))
    else {
        return None;
    };
    let mut tex = base_tex.clone();
    let mut mip = base_mip.clone();
    let byte_len = u32::try_from(rgba.len()).ok()?;
    mip.index = 0;
    mip.flags = 0;
    mip.width = width;
    mip.height = height;
    mip.decoded_bytes = byte_len;
    mip.stored_bytes = byte_len;
    mip.offset = 0;
    mip.rgba = rgba;
    tex.path = format!("baked:{}", resolved.base.as_deref().unwrap_or("Master_Gun"));
    tex.format = PixelFormat::A8R8G8B8;
    tex.cache_name.clear();
    tex.serialized_mip_count = 1;
    tex.mips = vec![mip];
    Some(tex)
}

/// Builds a safe [`SkinnedMaterialInput`] for one material path, strictly excluding `Common_Textures.Stub.*` from
/// normal and emissive channels and keeping emissive zeroed unless an actual non-stub emissive texture exists.
fn build_skinned_material_input(
    mat_path: &str,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialInput {
    if mat_path.is_empty() || mat_path.eq_ignore_ascii_case("None") {
        return SkinnedMaterialInput::flat(fallback_color);
    }
    let resolved = library.resolve_skinned_material(defs, space, scene, mat_path);
    let baked_weapon_diffuse = weapon_family
        .and_then(|fam| bake_master_gun_diffuse(&resolved, fam, defs, scene, library));

    let diffuse = baked_weapon_diffuse
        .or_else(|| pick_decoded_texture(&resolved.diffuse, defs, scene, library, fallback_pkg));
    let normal = pick_decoded_texture(&resolved.normal, defs, scene, library, fallback_pkg).or_else(|| {
        for key in ["p_normal", "p_normalmap", "p_nrm", "p_detailnormal", "normal"] {
            if let Some(p) = resolved.named_texture(key)
                && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
            {
                return Some(tex);
            }
        }
        None
    });
    let emissive = pick_decoded_texture(&resolved.emissive, defs, scene, library, fallback_pkg);

    let diffuse_tint = if weapon_family.is_some() {
        // Baked Master_Gun diffuse already folds manufacturer colours.
        [1.0, 1.0, 1.0]
    } else {
        sanitize_rgb(resolved.diffuse_tint, [1.0, 1.0, 1.0])
    };
    let emissive_color = if emissive.is_some() {
        sanitize_rgb(resolved.emissive_color, [0.0, 0.0, 0.0])
    } else {
        [0.0, 0.0, 0.0]
    };
    let color_fallback = resolved
        .constant_color
        .map(|c| sanitize_rgb(c, fallback_color))
        .unwrap_or(fallback_color);

    SkinnedMaterialInput {
        diffuse,
        normal,
        emissive,
        diffuse_tint,
        emissive_color,
        color_fallback,
        alpha_clip: resolved.alpha_clip,
    }
}

/// Resolves per-section [`SkinnedMaterialInput`]s for Maya's first-person arms mesh (`Hands_Siren`), using both
/// `MaterialLibrary` and direct fallback to `GD_Siren_Streaming_SF.upk` when available.
pub fn resolve_arms_materials(
    cooked: &Path,
    material_paths: &[String],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    siren_pkg: Option<&Package>,
) -> Vec<SkinnedMaterialInput> {
    let owned_pkg = if siren_pkg.is_none() {
        ow_core::install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE)
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| Package::load(&p).ok())
    } else {
        None
    };
    let pkg = siren_pkg.or(owned_pkg.as_deref());

    if material_paths.is_empty() {
        return vec![SkinnedMaterialInput::flat(SKIN_COLOR)];
    }
    let mut out = Vec::with_capacity(material_paths.len());
    for mat_path in material_paths {
        let mut mat = build_skinned_material_input(
            mat_path,
            None,
            SKIN_COLOR,
            defs,
            space,
            scene,
            library,
            pkg,
        );
        // Direct Siren hands texture fallback when `Mati_Siren_Hands` wasn't indexed in DefStore yet.
        if mat.diffuse.is_none()
            && mat_path.to_ascii_lowercase().contains("siren_hands")
            && let Some(p) = pkg
        {
            mat.diffuse = decode_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Dif",
                Some(p),
            );
        }
        if mat.normal.is_none()
            && mat_path.to_ascii_lowercase().contains("siren_hands")
            && let Some(p) = pkg
        {
            mat.normal = decode_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Nrm",
                Some(p),
            );
        }
        out.push(mat);
    }
    out
}

/// Decodes Maya's native first-person arms (`Char_Siren.Hands_Siren`) directly from `GD_Siren_Streaming_SF.upk`
/// using `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`, resolves its diffuse + normal-map materials, and builds a
/// textured [`ArmsLayer`] driven by a clean-room procedural first-person pose (**UNVERIFIED**).
pub fn load_native_maya_arms(
    cooked: &Path,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
) -> Result<(ArmsLayer, NativeArmsReport), String> {
    let siren_upk = ow_core::install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE)
        .map_err(|e| format!("locating {SIREN_STREAMING_PACKAGE}: {e}"))?;
    if !siren_upk.is_file() {
        return Err(format!("missing {}", siren_upk.display()));
    }
    let pkg = Package::load(&siren_upk).map_err(|e| format!("loading {SIREN_STREAMING_PACKAGE}: {e}"))?;
    let hands_idx = (1..=pkg.exports.len())
        .filter_map(|i| i32::try_from(i).ok())
        .find(|&exp| {
            let cls = pkg
                .object(exp)
                .ok()
                .and_then(|e| if e.class != 0 { pkg.path_of(e.class).ok() } else { None })
                .unwrap_or_default();
            cls.ends_with("SkeletalMesh")
                && pkg.path_of(exp).is_ok_and(|p| p.eq_ignore_ascii_case(SIREN_HANDS_PATH))
        })
        .ok_or_else(|| format!("{SIREN_HANDS_PATH} SkeletalMesh export not found in {SIREN_STREAMING_PACKAGE}"))?;

    let native = lod0_to_skeletal_mesh(&pkg, hands_idx)
        .map_err(|e| format!("decoding {SIREN_HANDS_PATH}: {e}"))?;
    let skeleton = Skeleton::new(&native.mesh).map_err(|e| e.to_string())?;
    let camera_bone = native
        .mesh
        .bone_index(CAMERA_BONE)
        .ok_or_else(|| format!("{SIREN_HANDS_PATH} has no {CAMERA_BONE} bone"))?;

    let tree = load_tree(defs, space, HANDS_TREE).unwrap_or_else(|_| TreeDef::empty(HANDS_TREE));
    let materials = resolve_arms_materials(
        cooked,
        &native.material_paths,
        defs,
        space,
        scene,
        library,
        Some(&pkg),
    );
    let diffuse_textures = materials.iter().filter(|m| m.diffuse.is_some()).count();
    let normal_textures = materials.iter().filter(|m| m.normal.is_some()).count();

    let report = NativeArmsReport {
        source: format!("{SIREN_STREAMING_PACKAGE}:{SIREN_HANDS_PATH}"),
        bones: skeleton.bone_count(),
        vertices: native.mesh.vertices.len(),
        triangles: native.mesh.triangle_count(),
        materials: materials.len(),
        diffuse_textures,
        normal_textures,
        procedural_pose: true,
    };

    let arms = Arms::from_native_procedural(
        native.mesh,
        skeleton,
        tree,
        ClipLibrary::new(),
        native.normals,
        camera_bone,
    )?;
    let layer = ArmsLayer::new(arms).with_materials(materials);
    Ok((layer, report))
}

// ---------------------------------------------------------------------------------------------------------------
// Clean-room 2-bone analytical IK procedural first-person arms pose (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

fn v3_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn v3_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn v3_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn v3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn v3_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn v3_len(a: [f64; 3]) -> f64 {
    sqrt_f64(v3_dot(a, a))
}

fn v3_norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = v3_len(a);
    (l.is_finite() && l > 1e-8).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn quat_from_axis_angle(axis: [f64; 3], rad: f64) -> Quat {
    let Some(u) = v3_norm(axis) else {
        return [0.0, 0.0, 0.0, 1.0];
    };
    let half = rad * 0.5;
    let s = sin_f64(half);
    let c = cos_f64(half);
    [u[0] * s, u[1] * s, u[2] * s, c]
}

/// Shortest-arc unit quaternion rotating unit vector `from` onto unit vector `to`.
fn quat_from_to(from: [f64; 3], to: [f64; 3]) -> Quat {
    let d = v3_dot(from, to).clamp(-1.0, 1.0);
    if d > 0.999_999 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    if d < -0.999_999 {
        let ortho = if from[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let axis = v3_norm(v3_cross(from, ortho)).unwrap_or([0.0, 0.0, 1.0]);
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let c = v3_cross(from, to);
    quat_norm([c[0], c[1], c[2], 1.0 + d]).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

/// Converts a proper orthonormal row-basis (`rows[i]` = image of local axis `i`) into a unit quaternion.
fn quat_from_rows(rows: [[f64; 3]; 3]) -> Quat {
    // Column-vector matrix M has M[r][c] = rows[c][r].
    let m00 = rows[0][0];
    let m11 = rows[1][1];
    let m22 = rows[2][2];
    let m10 = rows[0][1];
    let m01 = rows[1][0];
    let m20 = rows[0][2];
    let m02 = rows[2][0];
    let m21 = rows[1][2];
    let m12 = rows[2][1];
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = sqrt_f64(trace + 1.0) * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = sqrt_f64(1.0 + m00 - m11 - m22) * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = sqrt_f64(1.0 + m11 - m00 - m22) * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = sqrt_f64(1.0 + m22 - m00 - m11) * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    quat_norm(q).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

/// Solves a 2-bone chain (`upper`, `fore`, `hand`) in model space using clean-room law-of-cosines IK so `hand`
/// reaches `hand_target_model` with elbow bent toward `pole_dir_model`, and sets `hand` to `hand_model_rot`
/// (**UNVERIFIED** host stand-in).
#[allow(clippy::too_many_arguments)]
fn solve_arm_ik(
    skeleton: &Skeleton,
    locals: &mut [Local],
    upper_idx: usize,
    fore_idx: usize,
    hand_idx: usize,
    hand_target_model: [f64; 3],
    pole_dir_model: [f64; 3],
    hand_model_rot: Quat,
) {
    let Ok(cur) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let p_s = cur.model[upper_idx].translation;
    let p_e = cur.model[fore_idx].translation;
    let p_w = cur.model[hand_idx].translation;
    let u_bind = v3_sub(p_e, p_s);
    let v_bind = v3_sub(p_w, p_e);
    let l1 = v3_len(u_bind);
    let l2 = v3_len(v_bind);
    if !(l1 > 1e-3 && l2 > 1e-3) {
        return;
    }

    let to_target = v3_sub(hand_target_model, p_s);
    let raw_dist = v3_len(to_target);
    let Some(dir) = v3_norm(to_target) else {
        return;
    };
    let max_d = (l1 + l2) * 0.985;
    let min_d = ((l1 - l2).abs() + 0.5).min(max_d * 0.99);
    if !(max_d > 1e-3 && min_d <= max_d) {
        return;
    }
    let dist = raw_dist.clamp(min_d, max_d);

    let cos_a = ((l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist)).clamp(-1.0, 1.0);
    let angle_a = acos_f64(cos_a);

    // Build orthonormal bend plane using `pole_dir_model`.
    let pole_proj = v3_sub(pole_dir_model, v3_scale(dir, v3_dot(pole_dir_model, dir)));
    let bend = v3_norm(pole_proj)
        .or_else(|| v3_norm(v3_cross(dir, [0.0, 0.0, 1.0])))
        .unwrap_or([0.0, 0.0, -1.0]);

    let desired_u = v3_add(v3_scale(dir, cos_f64(angle_a)), v3_scale(bend, sin_f64(angle_a)));
    let Some(u_dir_cur) = v3_norm(u_bind) else {
        return;
    };
    let Some(u_dir_des) = v3_norm(desired_u) else {
        return;
    };
    let delta_upper = quat_from_to(u_dir_cur, u_dir_des);
    let upper_parent_q = skeleton.parents[upper_idx]
        .map(|p| quat_from_rows(cur.model[p].rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let upper_model_q = quat_from_rows(cur.model[upper_idx].rows);
    let upper_new_model = quat_norm(quat_mul(delta_upper, upper_model_q)).unwrap_or(upper_model_q);
    locals[upper_idx].rotation =
        quat_norm(quat_mul(conjugate(upper_parent_q), upper_new_model)).unwrap_or(locals[upper_idx].rotation);

    // Recompute pose with updated upper arm so forearm aims exactly at the clamped target wrist.
    let Ok(mid) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let new_pe = mid.model[fore_idx].translation;
    let new_pw = mid.model[hand_idx].translation;
    let clamped_target = v3_add(p_s, v3_scale(dir, dist));
    let Some(v_cur) = v3_norm(v3_sub(new_pw, new_pe)) else {
        return;
    };
    let Some(v_des) = v3_norm(v3_sub(clamped_target, new_pe)) else {
        return;
    };
    let delta_fore = quat_from_to(v_cur, v_des);
    let fore_parent_q = skeleton.parents[fore_idx]
        .map(|p| quat_from_rows(mid.model[p].rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let fore_model_q = quat_from_rows(mid.model[fore_idx].rows);
    let fore_new_model = quat_norm(quat_mul(delta_fore, fore_model_q)).unwrap_or(fore_model_q);
    locals[fore_idx].rotation =
        quat_norm(quat_mul(conjugate(fore_parent_q), fore_new_model)).unwrap_or(locals[fore_idx].rotation);

    // Align wrist orientation cleanly in model space.
    let Ok(after_fore) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let hand_parent_q = skeleton.parents[hand_idx]
        .map(|p| quat_from_rows(after_fore.model[p].rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    locals[hand_idx].rotation =
        quat_norm(quat_mul(conjugate(hand_parent_q), hand_model_rot)).unwrap_or(locals[hand_idx].rotation);
}

/// Builds a clean-room procedural first-person pose for Maya's native `Hands_Siren` skeleton (**UNVERIFIED** host
/// stand-in when no UModel `.psa` clips are loaded).
///
/// Places Maya's shoulders behind and below the `Camera` bone, aims her right hand and `R_Weapon_Bone` cleanly into
/// the lower-right hip-fire pocket with forward alignment, supports the weapon's foregrip with her left hand, and
/// animates subtle idle breathing, fire kick, reload sweep, and Siren left-hand Phaselock cast!
pub fn evaluate_procedural_arms_pose(
    skeleton: &Skeleton,
    camera_bone: usize,
    time_s: f64,
    action: ArmsAction,
    action_progress: f64,
    family: WeaponFamily,
) -> Result<Pose, String> {
    let mut locals = skeleton.bind.clone();
    let find = |name: &str| {
        skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
    };

    let (Some(ru), Some(rf), Some(rh), Some(lu), Some(lf), Some(lh)) = (
        find("R_Upperarm"),
        find("R_Forearm"),
        find("R_Hand"),
        find("L_Upperarm"),
        find("L_Forearm"),
        find("L_Hand"),
    ) else {
        return Ok(skeleton.bind_pose());
    };

    // Anchor torso relative to the bind Camera bone so shoulders sit slightly behind & below the eye (Camera space:
    // +X forward, +Y right, +Z up; Camera is at bind_model[camera_bone]).
    let cam_pos = skeleton.bind_model[camera_bone].translation;
    if let Some(spine) = find("Spine3") {
        // Shift Spine3 backward and up so R_Upperarm/L_Upperarm sit around [-8, +/-18, -22] in Camera space.
        let bind_spine = skeleton.bind_model[spine].translation;
        let desired_spine = v3_add(cam_pos, [-10.0, 0.0, -34.0]);
        let spine_delta = v3_sub(desired_spine, bind_spine);
        locals[spine].translation = v3_add(locals[spine].translation, spine_delta);
    }

    // Subtle idle breathing wave.
    let breath_z = sin_f64(time_s * 1.9) * 0.45;
    let breath_y = cos_f64(time_s * 0.95) * 0.25;

    // Action envelopes (0..1 smooth curves).
    let p = action_progress.clamp(0.0, 1.0);
    let env = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);

    // Right hand grip target in Camera space (+X forward, +Y right, +Z up).
    let (mut r_cam, mut l_cam) = match family {
        WeaponFamily::Pistol => ([31.0, 12.8, -13.0], [27.0, 6.5, -15.5]),
        WeaponFamily::Smg => ([30.5, 12.2, -13.5], [38.0, 4.5, -14.0]),
        WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => ([30.0, 12.5, -14.0], [41.0, 4.5, -13.5]),
        WeaponFamily::Shotgun | WeaponFamily::Launcher => ([29.5, 12.8, -14.2], [40.0, 4.0, -14.5]),
    };

    r_cam[1] += breath_y;
    r_cam[2] += breath_z;
    l_cam[1] += breath_y * 0.8;
    l_cam[2] += breath_z * 0.8;

    let mut r_pitch = 0.0f64;
    let mut r_roll = 0.0f64;
    let mut l_splay = 0.0f64;

    match action {
        ArmsAction::Fire => {
            let kick = sin_f64(std::f64::consts::PI * p.min(1.0));
            r_cam[0] -= 2.0 * kick;
            r_cam[2] += 0.8 * kick;
            l_cam[0] -= 1.5 * kick;
            r_pitch = 0.08 * kick;
        }
        ArmsAction::Reload => {
            r_cam[0] -= 2.5 * env;
            r_cam[1] -= 2.0 * env;
            r_cam[2] -= 4.0 * env;
            r_pitch = -0.20 * env;
            r_roll = 0.35 * env;
            // Left hand drops to belt and slaps back up toward receiver.
            let dip = sin_f64(std::f64::consts::PI * p);
            l_cam[0] -= 4.0 * dip;
            l_cam[1] -= 3.0 * dip;
            l_cam[2] -= 12.0 * dip;
        }
        ArmsAction::PhaselockCast => {
            // Siren Phaselock cast: left hand sweeps up prominently into left-center of screen with fingers open.
            let lift = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
            l_cam = [
                l_cam[0] + (31.0 - l_cam[0]) * lift,
                l_cam[1] + (-8.5 - l_cam[1]) * lift,
                l_cam[2] + (-4.5 - l_cam[2]) * lift,
            ];
            l_splay = lift;
            // Right arm drops slightly out of the way during the cast.
            r_cam[2] -= 2.5 * lift;
        }
        ArmsAction::Idle => {}
    }

    // Build clean model-space wrist rotations for holding a weapon (+X forward, +Y right, +Z up).
    // In Hands_Siren's bind pose, R_Hand's +X runs down the fingers (-Z world) and +Z runs out the thumb (+X world).
    // Rotating bind R_Hand by -90 deg around Y brings +X (fingers) forward (+X) and keeps palm inward.
    let base_r_hand = quat_from_rows([
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
    ]);
    let r_action_q = quat_mul(
        quat_from_axis_angle([0.0, 1.0, 0.0], -r_pitch),
        quat_from_axis_angle([1.0, 0.0, 0.0], r_roll),
    );
    let r_hand_q = quat_norm(quat_mul(r_action_q, base_r_hand)).unwrap_or(base_r_hand);

    let base_l_hand = if l_splay > 0.01 {
        // Open Siren palm angled slightly toward the camera/forward during Phaselock cast.
        let pitch_q = quat_from_axis_angle([0.0, 1.0, 0.0], -0.45 * l_splay);
        let roll_q = quat_from_axis_angle([1.0, 0.0, 0.0], 0.55 * l_splay);
        quat_mul(
            quat_mul(pitch_q, roll_q),
            quat_from_rows([
                [1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, -1.0],
            ]),
        )
    } else {
        quat_from_rows([
            [0.85, 0.52, 0.0],
            [-0.52, 0.85, 0.0],
            [0.0, 0.0, 1.0],
        ])
    };
    let l_hand_q = quat_norm(base_l_hand).unwrap_or([0.0, 0.0, 0.0, 1.0]);

    let r_target = v3_add(cam_pos, r_cam);
    let l_target = v3_add(cam_pos, l_cam);

    solve_arm_ik(skeleton, &mut locals, ru, rf, rh, r_target, [0.0, 0.65, -0.76], r_hand_q);
    solve_arm_ik(skeleton, &mut locals, lu, lf, lh, l_target, [0.0, -0.65, -0.76], l_hand_q);

    // Orient R_Weapon_Bone cleanly in model space so its +X is forward, +Y is right, +Z is up (+ subtle action tilt).
    if let Some(wb) = find("R_Weapon_Bone")
        && let Ok(posed_hands) = skeleton.pose_from_locals(locals.clone())
    {
        let parent_q = skeleton.parents[wb]
            .map(|pi| quat_from_rows(posed_hands.model[pi].rows))
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let weapon_model_q = quat_norm(r_action_q).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        locals[wb].rotation =
            quat_norm(quat_mul(conjugate(parent_q), weapon_model_q)).unwrap_or(locals[wb].rotation);
        // Position R_Weapon_Bone right in the palm grip pocket (slightly ahead and above R_Hand).
        let hand_pos = posed_hands.model[rh].translation;
        let desired_wb = v3_add(hand_pos, [2.0, -1.0, 4.0]);
        let delta_world = v3_sub(desired_wb, hand_pos);
        locals[wb].translation = quat_rotate(conjugate(parent_q), delta_world);
    }

    // Natural finger curl on right grip and left support (left fingers open during PhaselockCast).
    let r_curl = quat_from_axis_angle([0.0, 1.0, 0.0], 0.55);
    let l_curl = quat_from_axis_angle([0.0, 1.0, 0.0], 0.45 * (1.0 - l_splay));
    for (i, name) in skeleton.names.iter().enumerate() {
        if name.starts_with("R_finger") && !name.starts_with("R_finger0") {
            locals[i].rotation = quat_norm(quat_mul(locals[i].rotation, r_curl)).unwrap_or(locals[i].rotation);
        } else if name.starts_with("L_finger") && !name.starts_with("L_finger0") {
            locals[i].rotation = quat_norm(quat_mul(locals[i].rotation, l_curl)).unwrap_or(locals[i].rotation);
        }
    }

    // Keep Camera bone fixed at its bind transform so Arms::placement anchors reliably to the eye.
    locals[camera_bone] = skeleton.bind[camera_bone];

    skeleton.pose_from_locals(locals).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// 3D Gestalt weapon slot visuals & LoadoutVisuals renderer
// ---------------------------------------------------------------------------------------------------------------

/// One weapon slot's assembled 3D Gestalt mesh, materials, skeleton, and lazily uploaded GPU [`SkinnedMesh`].
pub struct WeaponVisualSlot {
    pub title: String,
    pub family: WeaponFamily,
    pub assembled: AssembledGestaltMesh,
    pub skeleton: Skeleton,
    pub bind_pose: Pose,
    pub bind_palette: Vec<Mat4>,
    pub materials: Vec<SkinnedMaterialInput>,
    gpu: Option<SkinnedMesh>,
}

impl WeaponVisualSlot {
    /// Builds a CPU-side [`WeaponVisualSlot`] from an [`AssembledGestaltMesh`] and per-section materials.
    pub fn from_assembled(
        title: impl Into<String>,
        family: WeaponFamily,
        assembled: AssembledGestaltMesh,
        materials: Vec<SkinnedMaterialInput>,
    ) -> Result<Self, String> {
        let skeleton = Skeleton::new(&assembled.mesh).map_err(|e| e.to_string())?;
        let bind_pose = skeleton.bind_pose();
        let bind_palette: Vec<Mat4> = skin_matrices(&skeleton, &bind_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        Ok(Self {
            title: title.into(),
            family,
            assembled,
            skeleton,
            bind_pose,
            bind_palette,
            materials,
            gpu: None,
        })
    }

    /// Uploads this weapon's mesh and resolved textures/normal maps to the GPU via [`SkinnedMesh::new_textured`].
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let gpu = SkinnedMesh::new_textured(
            device,
            queue,
            format,
            &self.assembled.mesh,
            Some(&self.assembled.normals),
            &self.materials,
        )?;
        self.gpu = Some(gpu);
        Ok(())
    }

    /// Computes this weapon's world-space muzzle position via [`socket_world_affine`] on its mapped `"Muzzle"`
    /// socket when present.
    pub fn muzzle_world_position(&self, weapon_world: &Affine) -> Option<[f32; 3]> {
        let muzzle = self.assembled.socket("Muzzle")?;
        let relative = Placement::new(
            muzzle.socket.relative_location,
            muzzle.socket.relative_rotation,
            1.0,
            muzzle.socket.relative_scale,
        );
        let world = socket_world_affine(
            &self.skeleton,
            &self.bind_pose,
            weapon_world,
            &muzzle.socket.bone_name,
            &relative,
        )?;
        let pos = [
            world.translation[0] as f32,
            world.translation[1] as f32,
            world.translation[2] as f32,
        ];
        pos.iter().all(|c| c.is_finite()).then_some(pos)
    }
}

/// Local weapon-to-bone alignment converting Borderlands 2's weapon-mesh axes (`-Y` barrel forward, `+X` right,
/// `+Z` up) onto a forward-pointing weapon bone (`+X` forward, `+Y` right, `+Z` up) (**UNVERIFIED**).
pub fn weapon_bone_local_alignment(family: WeaponFamily) -> Affine {
    // +90 deg yaw (+16384 rotator units) maps local -Y -> +X (forward), +X -> +Y (right), +Z -> +Z (up), det = +1.
    let offset = match family {
        WeaponFamily::Pistol => [4.0, 0.0, -2.0],
        WeaponFamily::Smg => [6.0, 0.0, -2.5],
        WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => [8.0, 0.0, -2.5],
        WeaponFamily::Shotgun | WeaponFamily::Launcher => [8.0, 0.0, -2.0],
    };
    Placement::new(offset, Rotator::new(0, 16384, 0), 1.0, [1.0, 1.0, 1.0])
        .affine()
        .unwrap_or(Affine::IDENTITY)
}

/// Converts a `WeaponFeel::local_offset()` `(pos_uu, [pitch, yaw, roll]_rad)` into a camera-space [`Affine`]
/// (**UNVERIFIED** host approximation).
pub fn feel_local_affine(pos: [f32; 3], rot_rad: [f32; 3]) -> Affine {
    if !pos.iter().all(|c| c.is_finite()) || !rot_rad.iter().all(|c| c.is_finite()) {
        return Affine::IDENTITY;
    }
    let rad_to_ru = |rad: f32| -> i32 {
        let ru = f64::from(rad) * (32768.0 / std::f64::consts::PI);
        if ru.is_finite() {
            ow_core::num::trunc_i32_f64(ru)
        } else {
            0
        }
    };
    let rot = Rotator::new(rad_to_ru(rot_rad[0]), rad_to_ru(rot_rad[1]), rad_to_ru(rot_rad[2]));
    Placement::new(pos, rot, 1.0, [1.0, 1.0, 1.0])
        .affine()
        .unwrap_or(Affine::IDENTITY)
}

/// All 4 weapon slots' assembled 3D Gestalt meshes, synced with the active loadout slot and rendered into Maya's
/// shared first-person reverse-Z depth buffer (`PlayDrawer`).
pub struct LoadoutVisuals {
    slots: Vec<Option<WeaponVisualSlot>>,
    active: usize,
    last_weapon_world: Option<Affine>,
}

impl LoadoutVisuals {
    pub fn new(slots: Vec<Option<WeaponVisualSlot>>) -> Self {
        Self {
            slots,
            active: 0,
            last_weapon_world: None,
        }
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn assembled_count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    pub fn set_active(&mut self, index: usize) {
        if index < self.slots.len() {
            self.active = index;
        }
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active_slot(&self) -> Option<&WeaponVisualSlot> {
        self.slots.get(self.active).and_then(Option::as_ref)
    }

    pub fn active_family(&self) -> WeaponFamily {
        self.active_slot()
            .map(|s| s.family)
            .unwrap_or(WeaponFamily::Pistol)
    }

    /// Uploads every assembled weapon slot to the GPU.
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        for slot in self.slots.iter_mut().flatten() {
            slot.attach(device, queue, format)?;
        }
        Ok(())
    }

    /// Computes the active weapon's world [`Affine`], preferring `arms_weapon_bone` (`R_Weapon_Bone`) when Maya's
    /// arms are present, else placing the gun directly in camera space with `feel_offset`.
    pub fn compute_weapon_world(
        &self,
        view: &ViewPose,
        arms_weapon_bone: Option<&Affine>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Option<Affine> {
        let family = self.active_family();
        let align = weapon_bone_local_alignment(family);
        if let Some(bone_world) = arms_weapon_bone {
            let world = align.then(bone_world);
            return world.is_finite().then_some(world);
        }
        let eye = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()?;
        let base_cam = Placement::new([34.0, 12.0, -14.0], Rotator::default(), 1.0, [1.0; 3]).affine()?;
        let feel = feel_local_affine(feel_offset.0, feel_offset.1);
        let world = align.then(&base_cam).then(&feel).then(&eye);
        world.is_finite().then_some(world)
    }

    /// Skins and draws the currently equipped 3D Gestalt weapon. When `arms_depth` is `Some`, draws via
    /// [`SkinnedMesh::draw_into_depth`] so the gun occludes cleanly against Maya's hands without clipping into world
    /// geometry.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: &ViewPose,
        lighting: &Lighting,
        arms_weapon_bone: Option<&Affine>,
        arms_depth: Option<&wgpu::TextureView>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Result<(), String> {
        let Some(weapon_world) = self.compute_weapon_world(view, arms_weapon_bone, feel_offset) else {
            return Ok(());
        };
        self.last_weapon_world = Some(weapon_world);
        let Some(slot) = self.slots.get_mut(self.active).and_then(Option::as_mut) else {
            return Ok(());
        };
        let Some(gpu) = slot.gpu.as_mut() else {
            return Ok(());
        };
        let Some(arms_vp) = ArmsLayer::view_projection(view, size) else {
            return Ok(());
        };
        gpu.skin(queue, encoder, &slot.bind_palette, &weapon_world.to_engine())?;
        if let Some(depth) = arms_depth {
            gpu.draw_into_depth(queue, encoder, target, depth, &arms_vp, lighting);
        } else {
            gpu.draw(device, queue, encoder, target, size, &arms_vp, lighting);
        }
        Ok(())
    }

    /// Computes the active weapon's world-space muzzle position using `Muzzle` socket attachment, falling back to a
    /// clean eye-forward offset when the socket or placement is unavailable.
    pub fn active_muzzle_world(&self, view: &ViewPose) -> [f32; 3] {
        if let (Some(slot), Some(world)) = (self.active_slot(), self.last_weapon_world.as_ref())
            && let Some(pos) = slot.muzzle_world_position(world)
        {
            return pos;
        }
        let [fwd, right, up] = rotator_axes(view.rotation);
        [
            view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
            view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
            view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
        ]
    }
}

/// Assembles 3D Gestalt weapon meshes and resolves manufacturer skin materials for every slot in `loadout`
/// (**UNVERIFIED** in the running game).
pub fn load_loadout_visuals(
    loadout: &PlayLoadout,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
) -> (LoadoutVisuals, Vec<WeaponVisualReport>) {
    let mut base_cache: DetMap<String, NativeSkeletalMesh> = DetMap::new();
    let mut slots: Vec<Option<WeaponVisualSlot>> = Vec::with_capacity(loadout.len());
    let mut reports: Vec<WeaponVisualReport> = Vec::with_capacity(loadout.len());

    for (idx, slot) in loadout.slots.iter().enumerate() {
        match assemble_slot_visual(idx, slot, defs, space, scene, library, &mut base_cache) {
            Ok((visual, rep)) => {
                slots.push(Some(visual));
                reports.push(rep);
            }
            Err(reason) => {
                slots.push(None);
                reports.push(WeaponVisualReport {
                    slot_index: idx,
                    title: slot.formatted_title(),
                    weapon_type: slot.weapon_type.label().to_string(),
                    note: Some(reason),
                    ..WeaponVisualReport::default()
                });
            }
        }
    }

    (LoadoutVisuals::new(slots), reports)
}

fn assemble_slot_visual(
    slot_index: usize,
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<(WeaponVisualSlot, WeaponVisualReport), String> {
    let Some(def_path) = slot.gestalt_def_path.as_deref() else {
        return Err("slot has no GestaltMesh definition path".into());
    };
    if slot.gestalt_fragments.is_empty() {
        return Err("slot has no gestalt fragment names".into());
    }
    let def_obj_path = ObjectPath::parse(def_path).map_err(|e| format!("bad GestaltMesh path {def_path}: {e}"))?;
    let def_obj = defs
        .find(space, &def_obj_path)
        .map_err(|e| format!("resolving {def_path}: {e}"))?
        .ok_or_else(|| format!("GestaltMesh {def_path} not found in installed packages"))?;
    let Origin::Export { package: def_pkg_id, index: def_idx } = space
        .heap
        .get(def_obj)
        .map_err(|e| e.to_string())?
        .origin
    else {
        return Err(format!("GestaltMesh {def_path} is not a package export"));
    };

    let frags: Vec<&str> = slot.gestalt_fragments.iter().map(String::as_str).collect();
    let assembled = {
        let def_pkg = defs.packages().get(def_pkg_id);
        match assemble_gestalt_weapon(def_pkg, def_idx, &frags) {
            Ok(a) => a,
            Err(GestaltMeshError::ExternalSkeletalMesh { path, .. }) => {
                let def = decode_gestalt_def(def_pkg, def_idx).map_err(|e| e.to_string())?;
                if !base_cache.contains_key(&path) {
                    let mesh_path = ObjectPath::parse(&path)
                        .map_err(|e| format!("bad external GestaltSkeletalMesh path {path}: {e}"))?;
                    let mesh_obj = defs
                        .find(space, &mesh_path)
                        .map_err(|e| format!("resolving external mesh {path}: {e}"))?
                        .ok_or_else(|| format!("external GestaltSkeletalMesh {path} not found"))?;
                    let Origin::Export { package: m_pkg_id, index: m_idx } = space
                        .heap
                        .get(mesh_obj)
                        .map_err(|e| e.to_string())?
                        .origin
                    else {
                        return Err(format!("external GestaltSkeletalMesh {path} is not a package export"));
                    };
                    let decoded = lod0_to_skeletal_mesh(defs.packages().get(m_pkg_id), m_idx)
                        .map_err(|e| format!("decoding external mesh {path}: {e}"))?;
                    base_cache.insert(path.clone(), decoded);
                }
                let base = base_cache.get(&path).ok_or_else(|| format!("cached mesh {path} missing"))?;
                filter_gestalt_mesh(base, &def, &frags).map_err(|e| e.to_string())?
            }
            Err(e) => return Err(format!("assembling {def_path}: {e}")),
        }
    };

    // Resolve per-section materials: slot.skin_material_path overrides section 0 and any "None" material slot.
    let mat_count = assembled.material_paths.len().max(1);
    let mut materials = Vec::with_capacity(mat_count);
    for m_idx in 0..mat_count {
        let mesh_mat = assembled.material_paths.get(m_idx).map(String::as_str).unwrap_or("None");
        let effective_path = if m_idx == 0 || mesh_mat.eq_ignore_ascii_case("None") || mesh_mat.is_empty() {
            slot.skin_material_path.as_deref().unwrap_or(mesh_mat)
        } else {
            mesh_mat
        };
        let mat_input = build_skinned_material_input(
            effective_path,
            Some(slot.weapon_type),
            WEAPON_FALLBACK_COLOR,
            defs,
            space,
            scene,
            library,
            None,
        );
        materials.push(mat_input);
    }

    let diffuse_textures = materials.iter().filter(|m| m.diffuse.is_some()).count();
    let normal_textures = materials.iter().filter(|m| m.normal.is_some()).count();
    let report = WeaponVisualReport {
        slot_index,
        title: slot.formatted_title(),
        weapon_type: slot.weapon_type.label().to_string(),
        vertices: assembled.vertex_count,
        triangles: assembled.triangle_count,
        sections: assembled.mesh.sections.len(),
        materials: materials.len(),
        diffuse_textures,
        normal_textures,
        has_muzzle_socket: assembled.socket("Muzzle").is_some(),
        note: if assembled.missing_fragments.is_empty() {
            None
        } else {
            Some(format!("missing fragments: {:?}", assembled.missing_fragments))
        },
    };
    let visual = WeaponVisualSlot::from_assembled(slot.formatted_title(), slot.weapon_type, assembled, materials)?;
    Ok((visual, report))
}

#[cfg(test)]
mod tests;
