//! Owner: lane G4-PLAY-MAYA-GUNS-WIRING / P4-PLAY-POLISH-WIRING. Native first-person Maya arms (`Hands_Siren`
//! and native `.upk` `AnimSequence` clips from `GD_Siren_Streaming_SF.upk`), 4-slot 3D Gestalt weapon assembly
//! (`ow_assets::gestalt_mesh`), live GPU `Master_Gun` multi-region shading + tangent-space normal maps + comic ink
//! contours (`SkinnedMaterialSpec`), rigid bone attachment (`R_Weapon_Bone`), shared reverse-Z depth rendering, and
//! world-space `Muzzle` socket computation for `ow-host --play`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-12/2026-12-07-20-play-maya-guns-wiring.md`,
//! `docs/decisions/2026-12/2026-12-08-08-play-polish-wiring.md`.
//!
//! **UNVERIFIED status (AGENTS.md rule 7):** Every visual, pose, attachment, and material rule in this module is a
//! clean-room host approximation and remains **UNVERIFIED** in the running game:
//! - Native Maya arms decoding from `GD_Siren_Streaming_SF.upk` (`Char_Siren.Hands_Siren`) via
//!   `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Native `.upk` `AnimSequence` clip playback via `ow_assets::anim_seq::load_siren_hands_anim_sets` (per-weapon
//!   `Idle`, `Draw` equip, `Fire` / additive `ADD_Fire_Recoil`, `Reload_*`, and `Phase_Lock_Lift`),
//!   with procedural 2-bone analytical IK retained only as fallback when no native clips are loaded.
//! - 3D Gestalt weapon assembly via `ow_assets::gestalt_mesh::{assemble_gestalt_weapon, decode_gestalt_def,
//!   filter_gestalt_mesh}` (supporting both same-package and `ExternalSkeletalMesh` cross-package references).
//! - Live GPU `Master_Gun` shading via `SkinnedMaterialSpec` (`p_Masks`, `p_Pattern`, `p_Diffuse` detail channel,
//!   `MasterGunGpuParams`, tangent-space normal maps, and comic ink contours; `UNVERIFIED`).
//! - Weapon bone attachment (`R_Weapon_Bone` / `Weapon` / `R_Hand`) with `+90°` yaw alignment (mapping BL2's `-Y`
//!   barrel axis onto `+X` forward) and `Muzzle` socket world-space lookup via `anim::gpu::socket_world_affine`.

use std::path::Path;

use ow_assets::anim_seq::load_siren_hands_anim_sets;
use ow_assets::animation::AnimSet;
use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltMeshError, GestaltPartInfo,
    GestaltSocketMapping, assemble_gestalt_weapon, decode_gestalt_def, filter_gestalt_mesh,
};
use ow_assets::skeletal::SkeletalMesh;
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture, read_texture_for_gpu};
use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::anim::arms::{
    Arms, ArmsAction, ArmsLayer, CAMERA_BONE, NativeFireClip, NativeHandsClips, NativeWeaponClips,
};
use crate::anim::gpu::{
    DEFAULT_SKINNED_INK_STRENGTH, DEFAULT_SKINNED_RIM_STRENGTH, DEFAULT_SKINNED_SPECULAR_INTENSITY,
    DEFAULT_SKINNED_SPECULAR_POWER, DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH,
    DEFAULT_WEAPON_SPECULAR_INTENSITY, MasterGunGpuParams, SKIN_COLOR, SkinnedMaterialInput,
    SkinnedMaterialSpec, SkinnedMesh, socket_world_affine,
};
use crate::anim::math::{Quat, conjugate, mul as quat_mul, normalize as quat_norm, rotate as quat_rotate};
use crate::anim::pose::{Local, Pose, Skeleton};
use crate::anim::skin::skin_matrices;
use crate::anim::tree::report::HANDS_TREE;
use crate::anim::tree::{ClipLibrary, TreeDef, load_tree};
use crate::draw::pick_from;
use crate::frame::{Affine, Mat4, Placement, ToEngine, rotator_axes};
use crate::loadout::{LoadoutSlot, PlayLoadout, WeaponFamily};
use crate::material::{
    MaterialLibrary, SkinnedMaterialGpuResolved, SkinnedMaterialResolved, cap_gpu_texture_mips,
    decode_gpu_texture_capped, decode_texture, extract_master_gun_params_with_masks,
};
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
    pub native_anim_sets: usize,
    pub native_sequences: usize,
    pub has_phaselock_lift: bool,
    pub has_phaselock_fail: bool,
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
    pub master_gun_sections: usize,
    pub masks_textures: usize,
    pub pattern_textures: usize,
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

/// Decodes a `Texture2D` into native GPU-ready [`GpuTexture`] form (BC1/BC3 compressed blocks with zero CPU
/// decompression, or RGBA8) either through `decode_gpu_texture_capped` (which automatically applies `DLC/Mancana`
/// Ultra HD `Remaster_*` overlays and multi-root DLC TFC discovery) or directly from `fallback_pkg`.
fn decode_gpu_texture_with_pkg_fallback(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<GpuTexture> {
    if is_stub_path(path) {
        return None;
    }
    if let Ok(tex) = decode_gpu_texture_capped(defs, scene, library, path, max_mip_dim) {
        return Some(tex);
    }
    let pkg = fallback_pkg?;
    let short = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<i32> = None;
    let mut exact: Option<i32> = None;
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
        if exp_path.eq_ignore_ascii_case(short) {
            exact = Some(exp);
            break;
        }
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
            leaf_fallback = Some(exp);
        }
    }
    let exp = exact.or(leaf_fallback)?;
    let tex = read_texture_for_gpu(pkg, exp, 4, &NoArrayTypes, &scene.assets.tfc_root).ok()?;
    let capped = match max_mip_dim.filter(|&d| d > 0) {
        Some(cap) => cap_gpu_texture_mips(tex, cap),
        None => tex,
    };
    Some(capped)
}

/// Picks the first decodable non-stub native GPU [`GpuTexture`] from `candidates`.
fn pick_decoded_gpu_texture(
    candidates: &[crate::draw::DiffuseCandidate],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<GpuTexture> {
    let non_stub: Vec<_> = candidates.iter().filter(|c| !c.stub && !is_stub_path(&c.path)).cloned().collect();
    if non_stub.is_empty() {
        return None;
    }
    let mut failed: Vec<String> = Vec::new();
    loop {
        let pick = pick_from(&non_stub, &|p| !failed.iter().any(|f| f == p))?;
        let path = pick.path.clone();
        if let Some(tex) = decode_gpu_texture_with_pkg_fallback(
            defs,
            scene,
            library,
            &path,
            fallback_pkg,
            max_mip_dim,
        ) {
            return Some(tex);
        }
        failed.push(path);
    }
}

fn detail_channel_for_family(family: WeaponFamily) -> u32 {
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

/// Extracts optional specular intensity and power scalar overrides from a resolved `MIC` scalar list
/// (`p_SpecularIntensity` / `p_SpecIntensity` / `p_SpecScale` and `p_SpecPower` / `p_SpecularPower` / `p_Gloss`;
/// **UNVERIFIED** host approximation).
fn extract_specular_scalars(scalars: &[(String, f32)]) -> (Option<f32>, Option<f32>) {
    let find = |keys: &[&str], lo: f32, hi: f32| -> Option<f32> {
        for &key in keys {
            if let Some((_, v)) = scalars
                .iter()
                .rev()
                .find(|(n, _)| n.eq_ignore_ascii_case(key))
                && v.is_finite()
                && *v >= 0.0
            {
                return Some(v.clamp(lo, hi));
            }
        }
        None
    };
    let intensity = find(
        &["p_specularintensity", "p_specintensity", "p_specscale", "p_specstrength"],
        0.0,
        2.0,
    );
    let power = find(&["p_specpower", "p_specularpower", "p_gloss"], 2.0, 128.0);
    (intensity, power)
}

/// Pure helper assembling a live GPU [`SkinnedMaterialSpec`] from a resolved [`SkinnedMaterialResolved`] and its
/// decoded texture slots, wiring `Master_Gun` GPU parameters (`p_WeapClassSelect` static component mask with
/// `weapon_family` fallback for `detail_channel`), `p_Masks`, `p_Pattern`, `p_Decal`, `P_SimpleReflect`, installed
/// texture address modes, tangent-space normal maps, calibrated specular/Fresnel/rim parameters, and safe emissive
/// clamping (**UNVERIFIED**).
pub fn compose_skinned_material_spec(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_full(
        resolved,
        weapon_family,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        resolved.decal_texture.clone(),
        resolved.reflect_texture.clone(),
    )
}

/// Full [`compose_skinned_material_spec`] accepting explicit decoded `decal` (`p_Decal`) and `reflect`
/// (`P_SimpleReflect`) textures (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_skinned_material_spec_full(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_inner(
        resolved,
        weapon_family,
        false,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Composes a live GPU [`SkinnedMaterialSpec`] for a non-weapon gear material (`Master_ShieldGrenade`,
/// `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), enabling [`MasterGunGpuParams`] when present without
/// requiring a [`WeaponFamily`] (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_gear_material_spec_full(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_inner(
        resolved,
        None,
        true,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_skinned_material_spec_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    let master_gun = if let Some(fam) = weapon_family {
        resolved.master_gun_params.map(|mut mg| {
            // Honour decoded `p_WeapClassSelect` static component mask (0/1/2); fall back to family table only if absent.
            if mg.detail_channel >= 3 {
                mg.detail_channel = detail_channel_for_family(fam);
            }
            mg.sanitized()
        })
    } else if allow_non_weapon_master_gun {
        resolved.master_gun_params.map(MasterGunGpuParams::sanitized)
    } else {
        None
    };

    let diffuse_tint = if master_gun.is_some() {
        // Live GPU Master_Gun shader folds manufacturer colours from MasterGunGpuParams.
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

    let base = SkinnedMaterialInput {
        diffuse,
        normal,
        emissive,
        diffuse_tint,
        emissive_color,
        color_fallback,
        alpha_clip: resolved.alpha_clip,
    };

    let (spec_intensity_override, spec_power_override) = extract_specular_scalars(&resolved.scalars);
    if let Some(mut mg) = master_gun {
        // Metallic gun receivers/barrels and painted BL2 gear gleam cleanly with Fresnel + Blinn-Phong driven by MIC params.
        let spec_intensity = spec_intensity_override.unwrap_or(DEFAULT_WEAPON_SPECULAR_INTENSITY);
        let spec_power = spec_power_override.unwrap_or(mg.spec_power);
        mg.spec_power = spec_power;
        let metallic = (0.45 + 0.40 * mg.reflect_color_scale).clamp(0.0, 1.0);
        base.with_masks(masks)
            .with_pattern(pattern)
            .with_decal(decal)
            .with_reflect(reflect)
            .with_pattern_address(resolved.pattern_address)
            .with_decal_address(resolved.decal_address)
            .with_master_gun(Some(mg))
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(metallic)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else if weapon_family.is_some() || allow_non_weapon_master_gun {
        // Non-Master_Gun weapon sections (scopes, sights, rail housings) and non-MIC gear (Relics): crisp sheen.
        let spec_intensity = spec_intensity_override.unwrap_or(0.40);
        let spec_power = spec_power_override.unwrap_or(34.0);
        base.into_spec()
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(0.50)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else {
        // Maya's Siren arms/gloves and organic NPC meshes: soft satin specular (never plastic) + BL2 comic rim.
        base.into_spec()
            .with_ink_strength(DEFAULT_SKINNED_INK_STRENGTH)
            .with_specular_intensity(DEFAULT_SKINNED_SPECULAR_INTENSITY)
            .with_specular_power(DEFAULT_SKINNED_SPECULAR_POWER)
            .with_metallic(0.0)
            .with_rim_strength(DEFAULT_SKINNED_RIM_STRENGTH)
    }
}

/// Composes a live GPU [`SkinnedMaterialSpec`] using native GPU-ready [`GpuTexture`] slots (preserving raw
/// BC1/BC3 blocks from base or `DLC/Mancana` Ultra HD textures with zero CPU decompression; **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_skinned_material_spec_gpu(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_gpu_inner(
        resolved,
        weapon_family,
        false,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Composes a live GPU [`SkinnedMaterialSpec`] for a non-weapon gear material (`Master_ShieldGrenade`,
/// `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.) using native GPU-ready [`GpuTexture`] slots (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_gear_material_spec_gpu(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_gpu_inner(
        resolved,
        None,
        true,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_skinned_material_spec_gpu_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    let master_gun = if let Some(fam) = weapon_family {
        resolved.master_gun_params.map(|mut mg| {
            // Honour decoded `p_WeapClassSelect` static component mask (0/1/2); fall back to family table only if absent.
            if mg.detail_channel >= 3 {
                mg.detail_channel = detail_channel_for_family(fam);
            }
            mg.sanitized()
        })
    } else if allow_non_weapon_master_gun {
        resolved.master_gun_params.map(MasterGunGpuParams::sanitized)
    } else {
        None
    };

    let diffuse_tint = if master_gun.is_some() {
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

    let base_spec = SkinnedMaterialInput {
        diffuse: None,
        normal: None,
        emissive: None,
        diffuse_tint,
        emissive_color,
        color_fallback,
        alpha_clip: resolved.alpha_clip,
    }
    .into_spec()
    .with_gpu_diffuse(diffuse)
    .with_gpu_normal(normal)
    .with_gpu_emissive(emissive);

    let (spec_intensity_override, spec_power_override) = extract_specular_scalars(&resolved.scalars);
    if let Some(mut mg) = master_gun {
        let spec_intensity = spec_intensity_override.unwrap_or(DEFAULT_WEAPON_SPECULAR_INTENSITY);
        let spec_power = spec_power_override.unwrap_or(mg.spec_power);
        mg.spec_power = spec_power;
        let metallic = (0.45 + 0.40 * mg.reflect_color_scale).clamp(0.0, 1.0);
        base_spec
            .with_gpu_masks(masks)
            .with_gpu_pattern(pattern)
            .with_gpu_decal(decal)
            .with_gpu_reflect(reflect)
            .with_pattern_address(resolved.pattern_address)
            .with_decal_address(resolved.decal_address)
            .with_master_gun(Some(mg))
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(metallic)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else if weapon_family.is_some() || allow_non_weapon_master_gun {
        let spec_intensity = spec_intensity_override.unwrap_or(0.40);
        let spec_power = spec_power_override.unwrap_or(34.0);
        base_spec
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(0.50)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else {
        base_spec
            .with_ink_strength(DEFAULT_SKINNED_INK_STRENGTH)
            .with_specular_intensity(DEFAULT_SKINNED_SPECULAR_INTENSITY)
            .with_specular_power(DEFAULT_SKINNED_SPECULAR_POWER)
            .with_metallic(0.0)
            .with_rim_strength(DEFAULT_SKINNED_RIM_STRENGTH)
    }
}

/// Applies per-part `MaterialVectorParameterValues` overrides (walked in `WEAPON_ALL_PARTS` order, later part
/// wins, case-insensitive) onto `resolved.vectors` and re-extracts `resolved.master_gun_params` so elemental
/// `p_EmissiveColor` and other part-level vector parameters flow into `MasterGunGpuParams`
/// (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 1, **UNVERIFIED**).
pub fn apply_part_vector_overrides(
    resolved: &mut SkinnedMaterialResolved,
    overrides: &[(String, [f32; 4])],
) {
    if overrides.is_empty() {
        return;
    }
    let mut changed = false;
    for (name, value) in overrides {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("None")
            || !value.iter().all(|c| c.is_finite())
        {
            continue;
        }
        if let Some(existing) = resolved
            .vectors
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case(trimmed))
        {
            existing.1 = *value;
        } else {
            resolved.vectors.push((trimmed.to_string(), *value));
        }
        changed = true;
    }
    if changed {
        resolved.master_gun_params = extract_master_gun_params_with_masks(
            resolved.base.as_deref(),
            &resolved.named_textures,
            &resolved.scalars,
            &resolved.vectors,
            &resolved.static_component_masks,
            resolved.emissive_color,
        );
    }
}

/// Returns whether section `section_index` of an assembled Gestalt weapon should receive the weapon's rolled
/// `Master_Gun` skin material (`slot.skin_material_path`) instead of keeping `mesh_material_path` (**UNVERIFIED**).
///
/// Section 0, null/`"None"` slots, and secondary sections whose default mesh material is itself a `Master_Gun`
/// body/part material (such as `GestaltDef_Pistol`'s section 1) receive the rolled skin; non-`Master_Gun` sections
/// (glass, scope lenses, holographic reticles) keep their own material.
pub fn should_apply_weapon_skin_to_section(
    section_index: usize,
    mesh_material_path: &str,
    mesh_material_is_master_gun: bool,
) -> bool {
    section_index == 0
        || mesh_material_path.is_empty()
        || mesh_material_path.eq_ignore_ascii_case("None")
        || mesh_material_is_master_gun
}

/// Builds a live GPU [`SkinnedMaterialSpec`] for one material path, strictly excluding `Common_Textures.Stub.*`,
/// applying optional per-part `MaterialVectorParameterValues` overrides, resolving native GPU `BC1/BC3` textures
/// (with automatic `DLC/Mancana` Ultra HD `Remaster_*` overlay via
/// [`MaterialLibrary::resolve_skinned_material_gpu_with_mip_cap`]), and passing full `Master_Gun` GPU shader
/// parameters + `p_Masks` + `p_Pattern` + `p_Decal` + `P_SimpleReflect` + `p_Diffuse` detail atlas + normal map
/// directly to `SkinnedMesh::new_with_specs` (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec(
    mat_path: &str,
    weapon_family: Option<WeaponFamily>,
    part_vector_overrides: &[(String, [f32; 4])],
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    if mat_path.is_empty() || mat_path.eq_ignore_ascii_case("None") {
        return SkinnedMaterialSpec::flat(fallback_color);
    }
    let max_mip_dim = library.max_decode_mip_dim();
    let mut resolved =
        library.resolve_skinned_material_gpu_with_mip_cap(defs, space, scene, mat_path, max_mip_dim);
    apply_part_vector_overrides(&mut resolved.material, part_vector_overrides);
    build_skinned_material_spec_gpu_from_resolved_inner(
        &resolved,
        weapon_family,
        false,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    )
}

/// Builds a live GPU [`SkinnedMaterialSpec`] from an already-resolved native-GPU non-weapon gear material
/// (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), keeping BC1/BC3 textures native
/// with zero CPU decompression and enabling [`MasterGunGpuParams`] without gating on [`WeaponFamily`]
/// (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn build_gear_skinned_material_spec_gpu_from_resolved(
    resolved: &SkinnedMaterialGpuResolved,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    build_skinned_material_spec_gpu_from_resolved_inner(
        resolved,
        None,
        true,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec_gpu_from_resolved_inner(
    gpu_resolved: &SkinnedMaterialGpuResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    let resolved = &gpu_resolved.material;
    let is_live_master_gun =
        (weapon_family.is_some() || allow_non_weapon_master_gun) && resolved.master_gun_params.is_some();

    let diffuse = if is_live_master_gun {
        resolved
            .named_texture("p_diffuse")
            .and_then(|p| {
                decode_gpu_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg, max_mip_dim)
            })
            .or_else(|| {
                pick_decoded_gpu_texture(
                    &resolved.diffuse,
                    defs,
                    scene,
                    library,
                    fallback_pkg,
                    max_mip_dim,
                )
            })
    } else {
        pick_decoded_gpu_texture(
            &resolved.diffuse,
            defs,
            scene,
            library,
            fallback_pkg,
            max_mip_dim,
        )
    };

    let normal = gpu_resolved
        .normal_texture
        .clone()
        .or_else(|| {
            pick_decoded_gpu_texture(
                &resolved.normal,
                defs,
                scene,
                library,
                fallback_pkg,
                max_mip_dim,
            )
        })
        .or_else(|| {
            for key in [
                "p_normalscopesemissive",
                "p_normal",
                "p_normalmap",
                "p_nrm",
                "p_detailnormal",
                "normal",
            ] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        });
    let emissive = pick_decoded_gpu_texture(
        &resolved.emissive,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    );

    let masks = if is_live_master_gun {
        gpu_resolved.masks_texture.clone().or_else(|| {
            for key in ["p_masks", "masks", "p_mask", "mask_map"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let pattern = if is_live_master_gun {
        gpu_resolved.pattern_texture.clone().or_else(|| {
            for key in ["p_pattern", "p_camo", "p_patterntex", "pattern", "camo"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let decal = if is_live_master_gun {
        gpu_resolved.decal_texture.clone().or_else(|| {
            for key in ["p_decal", "decal"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let reflect = if is_live_master_gun {
        gpu_resolved.reflect_texture.clone().or_else(|| {
            for key in ["p_simplereflect", "simplereflect"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    compose_skinned_material_spec_gpu_inner(
        resolved,
        weapon_family,
        allow_non_weapon_master_gun,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Builds a live GPU [`SkinnedMaterialSpec`] from an already-resolved non-weapon gear material
/// (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), enabling [`MasterGunGpuParams`]
/// when present without gating on [`WeaponFamily`] (**UNVERIFIED**).
pub fn build_gear_skinned_material_spec_from_resolved(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    build_skinned_material_spec_from_resolved_inner(
        resolved,
        None,
        true,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec_from_resolved_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    let is_live_master_gun =
        (weapon_family.is_some() || allow_non_weapon_master_gun) && resolved.master_gun_params.is_some();

    let diffuse = if is_live_master_gun {
        resolved
            .named_texture("p_diffuse")
            .and_then(|p| decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg))
            .or_else(|| pick_decoded_texture(&resolved.diffuse, defs, scene, library, fallback_pkg))
    } else {
        pick_decoded_texture(&resolved.diffuse, defs, scene, library, fallback_pkg)
    };

    let normal = resolved
        .normal_texture
        .clone()
        .or_else(|| pick_decoded_texture(&resolved.normal, defs, scene, library, fallback_pkg))
        .or_else(|| {
            for key in [
                "p_normalscopesemissive",
                "p_normal",
                "p_normalmap",
                "p_nrm",
                "p_detailnormal",
                "normal",
            ] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        });
    let emissive = pick_decoded_texture(&resolved.emissive, defs, scene, library, fallback_pkg);

    let masks = if is_live_master_gun {
        resolved.masks_texture.clone().or_else(|| {
            for key in ["p_masks", "masks", "p_mask", "mask_map"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let pattern = if is_live_master_gun {
        resolved.pattern_texture.clone().or_else(|| {
            for key in ["p_pattern", "p_camo", "p_patterntex", "pattern", "camo"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let decal = if is_live_master_gun {
        resolved.decal_texture.clone().or_else(|| {
            for key in ["p_decal", "decal"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let reflect = if is_live_master_gun {
        resolved.reflect_texture.clone().or_else(|| {
            for key in ["p_simplereflect", "simplereflect"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    compose_skinned_material_spec_inner(
        resolved,
        weapon_family,
        allow_non_weapon_master_gun,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Resolves per-section native GPU [`SkinnedMaterialSpec`]s for Maya's first-person arms mesh (`Hands_Siren`),
/// preserving raw GPU `BC1/BC3` textures with automatic `DLC/Mancana` Ultra HD `Remaster_*` upgrade and direct
/// fallback to `GD_Siren_Streaming_SF.upk` when available (**UNVERIFIED**).
pub fn resolve_arms_material_specs(
    cooked: &Path,
    material_paths: &[String],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    siren_pkg: Option<&Package>,
) -> Vec<SkinnedMaterialSpec> {
    let owned_pkg = if siren_pkg.is_none() {
        ow_core::install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE)
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| Package::load(&p).ok())
    } else {
        None
    };
    let pkg = siren_pkg.or(owned_pkg.as_deref());
    let max_mip_dim = library.max_decode_mip_dim();

    if material_paths.is_empty() {
        return vec![SkinnedMaterialSpec::flat(SKIN_COLOR)];
    }
    let mut out = Vec::with_capacity(material_paths.len());
    for mat_path in material_paths {
        let mut spec = build_skinned_material_spec(
            mat_path,
            None,
            &[],
            SKIN_COLOR,
            defs,
            space,
            scene,
            library,
            pkg,
        );
        // Direct Siren hands texture fallback when `Mati_Siren_Hands` wasn't indexed in DefStore yet
        // (checks `DLC/Mancana` `Remaster_Char_Siren.Texture.SirenHands_*` first, then `GD_Siren_Streaming_SF.upk`).
        if spec.gpu_diffuse.is_none()
            && spec.base.diffuse.is_none()
            && mat_path.to_ascii_lowercase().contains("siren_hands")
        {
            spec = spec.with_gpu_diffuse(decode_gpu_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Dif",
                pkg,
                max_mip_dim,
            ));
        }
        if spec.gpu_normal.is_none()
            && spec.base.normal.is_none()
            && mat_path.to_ascii_lowercase().contains("siren_hands")
        {
            spec = spec.with_gpu_normal(decode_gpu_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Nrm",
                pkg,
                max_mip_dim,
            ));
        }
        out.push(spec);
    }
    out
}

/// Resolves per-section [`SkinnedMaterialInput`]s for Maya's first-person arms mesh (`Hands_Siren`), using
/// [`resolve_arms_material_specs`] (with automatic `DLC/Mancana` Ultra HD `Remaster_*` upgrade and direct fallback
/// to `GD_Siren_Streaming_SF.upk`) so existing `ArmsLayer::with_materials` callers remain 100% compatible.
pub fn resolve_arms_materials(
    cooked: &Path,
    material_paths: &[String],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    siren_pkg: Option<&Package>,
) -> Vec<SkinnedMaterialInput> {
    resolve_arms_material_specs(cooked, material_paths, defs, space, scene, library, siren_pkg)
        .into_iter()
        .map(|spec| {
            let mut base = spec.base;
            if base.diffuse.is_none()
                && let Some(gpu) = spec.gpu_diffuse
            {
                base.diffuse = gpu.to_rgba().ok();
            }
            if base.normal.is_none()
                && let Some(gpu) = spec.gpu_normal
            {
                base.normal = gpu.to_rgba().ok();
            }
            if base.emissive.is_none()
                && let Some(gpu) = spec.gpu_emissive
            {
                base.emissive = gpu.to_rgba().ok();
            }
            base
        })
        .collect()
}

fn weapon_family_for_anim_set(set_path: &str) -> Option<WeaponFamily> {
    let lower = set_path.to_ascii_lowercase();
    if lower.ends_with("1st_person_pistol") {
        Some(WeaponFamily::Pistol)
    } else if lower.ends_with("1st_person_smg") {
        Some(WeaponFamily::Smg)
    } else if lower.ends_with("1st_person_assaultrifle") {
        Some(WeaponFamily::AssaultRifle)
    } else if lower.ends_with("1st_person_shotgun") {
        Some(WeaponFamily::Shotgun)
    } else if lower.ends_with("1st_person_sniperrifle") {
        Some(WeaponFamily::SniperRifle)
    } else if lower.ends_with("1st_person_rocketlauncher") {
        Some(WeaponFamily::Launcher)
    } else {
        None
    }
}

fn bind_first_named(
    set: &AnimSet,
    mesh: &SkeletalMesh,
    candidates: &[&str],
) -> Option<ow_assets::animation::BoundClip> {
    for &want in candidates {
        if let Some(idx) = set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(want))
            && let Ok(bound) = set.bind(idx, mesh)
        {
            return Some(bound);
        }
    }
    None
}

fn reload_candidates_for_family(family: WeaponFamily) -> &'static [&'static str] {
    // Ordered to match Maya's 4 starter rolled weapon manufacturers first, then common BL2 reload variants (UNVERIFIED).
    match family {
        WeaponFamily::Pistol => &[
            "Reload_Vladof",
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Hyperion",
            "Reload_Maliwan",
            "Reload_Torgue",
            "Reload_Tediore",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::Smg => &[
            "Reload_Dahl",
            "Reload_Maliwan",
            "Reload_Hyperion",
            "Reload_Tediore",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::AssaultRifle => &[
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Vladof",
            "Reload_Torgue",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::Shotgun => &[
            "Reload_Tediore",
            "Reload_Jakobs",
            "Reload_Hyperion",
            "Reload_Torgue",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::SniperRifle => &[
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Hyperion",
            "Reload_Maliwan",
            "Reload_Vladof",
            "Reload",
        ],
        WeaponFamily::Launcher => &[
            "Reload_Tediore",
            "Reload_Maliwan",
            "Reload_Torgue",
            "Reload_Vladof",
            "Reload_BanditMade",
            "Reload",
        ],
    }
}

/// Binds decoded native `.upk` `AnimSet`s (`ow_assets::anim_seq::load_siren_hands_anim_sets`) onto Maya's
/// `Hands_Siren` mesh for per-weapon-family `Idle`, `Draw` equip, `Fire` / `ADD_Fire_Recoil`, `Reload_*`,
/// `Phase_Lock_Lift`, and `Phase_Lock_Fail` playback (**UNVERIFIED** in the running game).
pub fn build_native_hands_clips(
    mesh: &SkeletalMesh,
    anim_sets: &[(String, AnimSet)],
) -> NativeHandsClips {
    let mut out = NativeHandsClips {
        anim_set_count: anim_sets.len(),
        sequence_count: anim_sets.iter().map(|(_, s)| s.sequences.len()).sum(),
        ..NativeHandsClips::default()
    };

    for (set_path, set) in anim_sets {
        let lower = set_path.to_ascii_lowercase();
        if lower.ends_with("1st_person_unarmed") {
            if out.unarmed_idle.is_none() {
                out.unarmed_idle = bind_first_named(set, mesh, &["Idle"]);
            }
            continue;
        }
        if lower.ends_with("siren_1st") {
            if out.phaselock_cast.is_none() {
                out.phaselock_cast = bind_first_named(set, mesh, &["Phase_Lock_Lift"]);
            }
            if out.phaselock_miss.is_none() {
                out.phaselock_miss = bind_first_named(set, mesh, &["Phase_Lock_Fail"]);
            }
            continue;
        }
        if let Some(family) = weapon_family_for_anim_set(set_path) {
            let idle = bind_first_named(set, mesh, &["Idle"]);
            let equip = bind_first_named(set, mesh, &["Draw", "PickUp_Equip"]);
            let fire = bind_first_named(set, mesh, &["ADD_Fire_Recoil", "ADD_Fire_Revolver_Recoil"])
                .map(NativeFireClip::Additive)
                .or_else(|| {
                    bind_first_named(set, mesh, &["Fire", "Fire_Pump"]).map(NativeFireClip::Full)
                });
            let reload = bind_first_named(set, mesh, reload_candidates_for_family(family)).or_else(|| {
                set.sequences
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.name.to_ascii_lowercase().starts_with("reload"))
                    .and_then(|(idx, _)| set.bind(idx, mesh).ok())
            });
            out.by_family.insert(
                family,
                NativeWeaponClips {
                    idle,
                    fire,
                    reload,
                    equip,
                },
            );
        }
    }
    out
}

/// Decodes Maya's native first-person arms (`Char_Siren.Hands_Siren`) directly from `GD_Siren_Streaming_SF.upk`
/// using `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`, binds native `.upk` `AnimSequence` clips via
/// `ow_assets::anim_seq::load_siren_hands_anim_sets` (falling back to procedural 2-bone IK only if native clip
/// loading fails), resolves diffuse + normal-map materials, and builds a textured [`ArmsLayer`] (**UNVERIFIED**).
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

    let loaded_native_clips = load_siren_hands_anim_sets(cooked)
        .ok()
        .map(|sets| build_native_hands_clips(&native.mesh, &sets))
        .filter(|clips| clips.idle_for(WeaponFamily::Pistol).is_some());

    let (arms, procedural_pose, native_anim_sets, native_sequences, has_phaselock_lift, has_phaselock_fail) =
        if let Some(native_clips) = loaded_native_clips {
            let set_n = native_clips.anim_set_count;
            let seq_n = native_clips.sequence_count;
            let has_pl = native_clips.phaselock_cast.is_some();
            let has_pl_fail = native_clips.phaselock_miss.is_some();
            println!(
                "arms: native AnimSequence clips loaded ({set_n} sets, {seq_n} sequences, Phase_Lock_Lift={has_pl}, Phase_Lock_Fail={has_pl_fail})"
            );
            let arms = Arms::from_native_clips(
                native.mesh,
                skeleton,
                tree,
                ClipLibrary::new(),
                native.normals,
                camera_bone,
                native_clips,
            )?;
            (arms, false, set_n, seq_n, has_pl, has_pl_fail)
        } else {
            let arms = Arms::from_native_procedural(
                native.mesh,
                skeleton,
                tree,
                ClipLibrary::new(),
                native.normals,
                camera_bone,
            )?;
            (arms, true, 0, 0, false, false)
        };

    let report = NativeArmsReport {
        source: format!("{SIREN_STREAMING_PACKAGE}:{SIREN_HANDS_PATH}"),
        bones: arms.skeleton.bone_count(),
        vertices: arms.mesh.vertices.len(),
        triangles: arms.mesh.triangle_count(),
        materials: materials.len(),
        diffuse_textures,
        normal_textures,
        procedural_pose,
        native_anim_sets,
        native_sequences,
        has_phaselock_lift,
        has_phaselock_fail,
    };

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
        ArmsAction::PhaselockMiss => {
            // Siren Phaselock fizzle: shorter left-hand raise and quick fizzle pull-back.
            let lift = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
            l_cam = [
                l_cam[0] + (28.0 - l_cam[0]) * lift,
                l_cam[1] + (-7.0 - l_cam[1]) * lift,
                l_cam[2] + (-7.5 - l_cam[2]) * lift,
            ];
            l_splay = 0.75 * lift;
            r_cam[2] -= 1.5 * lift;
        }
        ArmsAction::Equip => {
            let dip = (1.0 - p).clamp(0.0, 1.0);
            r_cam[2] -= 10.0 * dip;
            l_cam[2] -= 8.0 * dip;
            r_pitch = -0.30 * dip;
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

/// Fingerprint identifying one weapon's 3D Gestalt assembly so `LoadoutVisuals::sync_slots` only rebuilds slots
/// whose weapon actually changed when picking up, buying, or selling weapons (lane I2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponVisualKey {
    pub title: String,
    pub balance_path: Option<String>,
    pub gestalt_def_path: Option<String>,
    pub gestalt_fragments: Vec<String>,
    pub nongestalt_meshes: Vec<String>,
    pub skin_material_path: Option<String>,
}

impl WeaponVisualKey {
    pub fn from_slot(slot: &LoadoutSlot) -> Self {
        Self {
            title: slot.formatted_title(),
            balance_path: slot.balance_path.clone(),
            gestalt_def_path: slot.gestalt_def_path.clone(),
            gestalt_fragments: slot.gestalt_fragments.clone(),
            nongestalt_meshes: slot.nongestalt_meshes.clone(),
            skin_material_path: slot.skin_material_path.clone(),
        }
    }
}

/// One weapon slot's assembled 3D Gestalt mesh, live GPU material specs, skeleton, and lazily uploaded GPU
/// [`SkinnedMesh`].
pub struct WeaponVisualSlot {
    pub title: String,
    pub family: WeaponFamily,
    pub key: Option<WeaponVisualKey>,
    pub assembled: AssembledGestaltMesh,
    pub skeleton: Skeleton,
    pub bind_pose: Pose,
    pub bind_palette: Vec<Mat4>,
    pub materials: Vec<SkinnedMaterialSpec>,
    gpu: Option<SkinnedMesh>,
}

impl WeaponVisualSlot {
    /// Builds a CPU-side [`WeaponVisualSlot`] from an [`AssembledGestaltMesh`] and per-section material specs.
    pub fn from_assembled(
        title: impl Into<String>,
        family: WeaponFamily,
        assembled: AssembledGestaltMesh,
        materials: Vec<SkinnedMaterialSpec>,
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
            key: None,
            assembled,
            skeleton,
            bind_pose,
            bind_palette,
            materials,
            gpu: None,
        })
    }

    pub fn with_key(mut self, key: WeaponVisualKey) -> Self {
        self.key = Some(key);
        self
    }

    /// Uploads this weapon's mesh and full live GPU `Master_Gun` + normal-map material specs via
    /// [`SkinnedMesh::new_with_specs`].
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let gpu = SkinnedMesh::new_with_specs(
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
/// `+Z` up) onto a forward-pointing weapon bone (`+X` forward, `+Y` right, `+Z` up) for procedural IK fallback
/// (**UNVERIFIED**).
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

/// Local weapon-to-bone alignment for natively animated `R_Weapon_Bone` poses decoded from `GD_Siren_Streaming_SF.upk`,
/// where `R_Weapon_Bone` is already positioned at BL2's exact weapon grip origin (**UNVERIFIED**).
pub fn native_weapon_bone_alignment() -> Affine {
    Placement::new([0.0, 0.0, 0.0], Rotator::new(0, 16384, 0), 1.0, [1.0, 1.0, 1.0])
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

    /// Returns the assembled 3D weapon visual for equipped slot `index` (`0..4`), if loaded.
    pub fn slot(&self, index: usize) -> Option<&WeaponVisualSlot> {
        self.slots.get(index).and_then(Option::as_ref)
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

    /// Synchronizes `self.slots` to match `updated_slots` after a loot pickup, vendor purchase, or weapon sale
    /// (lane I2). Existing GPU-uploaded slots with matching [`WeaponVisualKey`] are reused with zero re-upload;
    /// newly acquired weapons are assembled via `builder` and uploaded to the GPU in place.
    pub fn sync_slots(
        &mut self,
        updated_slots: &[LoadoutSlot],
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        builder: &mut dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String>,
    ) {
        let mut old: Vec<Option<WeaponVisualSlot>> = std::mem::take(&mut self.slots);
        let mut next: Vec<Option<WeaponVisualSlot>> = Vec::with_capacity(updated_slots.len());
        for (idx, slot) in updated_slots.iter().enumerate() {
            let wanted_key = WeaponVisualKey::from_slot(slot);
            if let Some(pos) = old.iter().position(|entry| {
                entry
                    .as_ref()
                    .and_then(|v| v.key.as_ref())
                    .is_some_and(|k| k == &wanted_key)
            }) {
                next.push(old[pos].take());
                continue;
            }
            match builder(idx, slot) {
                Ok(mut visual) => {
                    visual.key = Some(wanted_key);
                    if visual.attach(device, queue, format).is_ok() {
                        next.push(Some(visual));
                    } else {
                        next.push(None);
                    }
                }
                Err(_) => next.push(None),
            }
        }
        self.slots = next;
        if self.active >= self.slots.len() {
            self.active = self.slots.len().saturating_sub(1);
        }
    }

    /// Computes the active weapon's world [`Affine`], preferring `arms_weapon_bone` (`R_Weapon_Bone`) when Maya's
    /// arms are present, else placing the gun directly in camera space with `feel_offset`.
    pub fn compute_weapon_world(
        &self,
        view: &ViewPose,
        arms_weapon_bone: Option<&Affine>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Option<Affine> {
        self.compute_weapon_world_aligned(view, arms_weapon_bone, false, feel_offset)
    }

    /// Computes the active weapon's world [`Affine`], selecting [`native_weapon_bone_alignment`] when Maya's arms are
    /// driven by native `.upk` `AnimSequence` clips (`native_arms = true`) or [`weapon_bone_local_alignment`] for
    /// procedural IK fallback (`native_arms = false`).
    pub fn compute_weapon_world_aligned(
        &self,
        view: &ViewPose,
        arms_weapon_bone: Option<&Affine>,
        native_arms: bool,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Option<Affine> {
        let family = self.active_family();
        if let Some(bone_world) = arms_weapon_bone {
            let align = if native_arms {
                native_weapon_bone_alignment()
            } else {
                weapon_bone_local_alignment(family)
            };
            let world = align.then(bone_world);
            return world.is_finite().then_some(world);
        }
        let align = weapon_bone_local_alignment(family);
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
        self.encode_with_arms_mode(
            device,
            queue,
            encoder,
            target,
            size,
            view,
            lighting,
            arms_weapon_bone,
            false,
            arms_depth,
            feel_offset,
        )
    }

    /// [`LoadoutVisuals::encode`] with explicit `native_arms` indicator so natively animated `R_Weapon_Bone` poses
    /// use zero-offset BL2 bone attachment ([`native_weapon_bone_alignment`]).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_arms_mode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: &ViewPose,
        lighting: &Lighting,
        arms_weapon_bone: Option<&Affine>,
        native_arms: bool,
        arms_depth: Option<&wgpu::TextureView>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Result<(), String> {
        let Some(weapon_world) =
            self.compute_weapon_world_aligned(view, arms_weapon_bone, native_arms, feel_offset)
        else {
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

/// Converts a decoded non-Gestalt weapon [`NativeSkeletalMesh`] (e.g. DLC / unique `NongestaltSkeletalMesh`
/// exports with `bIsGestaltMode == false`) into an [`AssembledGestaltMesh`], preserving every non-empty triangle
/// section, normal, material slot, and skeletal socket (aliasing any `*muzzle` socket onto `"Muzzle"` when no
/// exact `"Muzzle"` socket exists; **UNVERIFIED**).
pub fn native_skeletal_weapon_to_assembled(
    native: &NativeSkeletalMesh,
) -> Result<AssembledGestaltMesh, String> {
    let parts: Vec<GestaltPartInfo> = native
        .mesh
        .sections
        .iter()
        .filter(|s| s.triangle_count > 0)
        .map(|s| GestaltPartInfo::new("Mesh", s.material, s.first_index, s.triangle_count))
        .collect();
    if parts.is_empty() {
        return Err("non-Gestalt SkeletalMesh has no non-empty triangle sections".into());
    }
    let mut socket_mappings: Vec<GestaltSocketMapping> = native
        .sockets
        .iter()
        .map(|s| GestaltSocketMapping::new("Mesh", s.socket_name.clone(), s.socket_name.clone()))
        .collect();
    if !native
        .sockets
        .iter()
        .any(|s| s.socket_name.eq_ignore_ascii_case("Muzzle"))
        && let Some(m) = native
            .sockets
            .iter()
            .find(|s| s.socket_name.to_ascii_lowercase().ends_with("muzzle"))
    {
        socket_mappings.push(GestaltSocketMapping::new(
            "Mesh",
            "Muzzle",
            m.socket_name.clone(),
        ));
    }
    let def = DecodedGestaltDef::new(1, None, parts, Vec::new(), socket_mappings);
    filter_gestalt_mesh(native, &def, &["Mesh"])
        .map_err(|e| format!("converting non-Gestalt SkeletalMesh to AssembledGestaltMesh: {e}"))
}

fn load_cached_skeletal_mesh(
    mesh_path: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<String, String> {
    let cache_key = mesh_path.to_ascii_lowercase();
    if base_cache.contains_key(&cache_key) {
        return Ok(cache_key);
    }
    let parsed = ObjectPath::parse(mesh_path)
        .map_err(|e| format!("bad SkeletalMesh path {mesh_path}: {e}"))?;
    let mesh_obj = defs
        .find(space, &parsed)
        .map_err(|e| format!("resolving SkeletalMesh {mesh_path}: {e}"))?
        .ok_or_else(|| format!("SkeletalMesh {mesh_path} not found in installed packages"))?;
    let Origin::Export {
        package: m_pkg_id,
        index: m_idx,
    } = space.heap.get(mesh_obj).map_err(|e| e.to_string())?.origin
    else {
        return Err(format!("SkeletalMesh {mesh_path} is not a package export"));
    };
    let decoded = lod0_to_skeletal_mesh(defs.packages().get(m_pkg_id), m_idx)
        .map_err(|e| format!("decoding SkeletalMesh {mesh_path}: {e}"))?;
    base_cache.insert(cache_key.clone(), decoded);
    Ok(cache_key)
}

fn try_assemble_gestalt_slot(
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledGestaltMesh, String> {
    let Some(def_path) = slot.gestalt_def_path.as_deref() else {
        return Err("slot has no GestaltMesh definition path".into());
    };
    if slot.gestalt_fragments.is_empty() {
        return Err("slot has no gestalt fragment names".into());
    }
    let def_obj_path =
        ObjectPath::parse(def_path).map_err(|e| format!("bad GestaltMesh path {def_path}: {e}"))?;
    let def_obj = defs
        .find(space, &def_obj_path)
        .map_err(|e| format!("resolving {def_path}: {e}"))?
        .ok_or_else(|| format!("GestaltMesh {def_path} not found in installed packages"))?;
    let Origin::Export {
        package: def_pkg_id,
        index: def_idx,
    } = space.heap.get(def_obj).map_err(|e| e.to_string())?.origin
    else {
        return Err(format!("GestaltMesh {def_path} is not a package export"));
    };

    let frags: Vec<&str> = slot.gestalt_fragments.iter().map(String::as_str).collect();
    let def_pkg = defs.packages().get(def_pkg_id);
    match assemble_gestalt_weapon(def_pkg, def_idx, &frags) {
        Ok(a) => Ok(a),
        Err(GestaltMeshError::ExternalSkeletalMesh { path, .. }) => {
            let def = decode_gestalt_def(def_pkg, def_idx).map_err(|e| e.to_string())?;
            let cache_key = load_cached_skeletal_mesh(&path, defs, space, base_cache)?;
            let base = base_cache
                .get(&cache_key)
                .ok_or_else(|| format!("cached mesh {path} missing"))?;
            filter_gestalt_mesh(base, &def, &frags).map_err(|e| e.to_string())
        }
        Err(e) => Err(format!("assembling {def_path}: {e}")),
    }
}

fn try_assemble_nongestalt_slot(
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledGestaltMesh, String> {
    let mut last_err = String::from("slot has no non-Gestalt SkeletalMesh paths");
    for mesh_path in &slot.nongestalt_meshes {
        let trimmed = mesh_path.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
            continue;
        }
        match load_cached_skeletal_mesh(trimmed, defs, space, base_cache) {
            Ok(cache_key) => {
                if let Some(native) = base_cache.get(&cache_key) {
                    match native_skeletal_weapon_to_assembled(native) {
                        Ok(assembled) => return Ok(assembled),
                        Err(e) => last_err = e,
                    }
                }
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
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
    let assembled = match try_assemble_gestalt_slot(slot, defs, space, base_cache) {
        Ok(a) => a,
        Err(gestalt_err) if !slot.nongestalt_meshes.is_empty() => {
            try_assemble_nongestalt_slot(slot, defs, space, base_cache).map_err(|ng_err| {
                format!("{gestalt_err}; non-Gestalt fallback failed: {ng_err}")
            })?
        }
        Err(gestalt_err) => return Err(gestalt_err),
    };

    // Resolve per-section materials via native GPU BC1/BC3 + `DLC/Mancana` UHD remaster overlay:
    // apply `slot.skin_material_path` to section 0, any `"None"` slot, and any secondary section whose
    // default mesh material is itself a `Master_Gun` body/part material (while preserving glass,
    // scope-lens, and sight materials on non-`Master_Gun` sections). Decode the rolled skin once per slot.
    let skin_spec = slot.skin_material_path.as_deref().map(|skin_path| {
        build_skinned_material_spec(
            skin_path,
            Some(slot.weapon_type),
            &slot.part_vector_overrides,
            WEAPON_FALLBACK_COLOR,
            defs,
            space,
            scene,
            library,
            None,
        )
    });
    let max_mip_dim = library.max_decode_mip_dim();
    let mat_count = assembled.material_paths.len().max(1);
    let mut materials = Vec::with_capacity(mat_count);
    for m_idx in 0..mat_count {
        let mesh_mat = assembled.material_paths.get(m_idx).map(String::as_str).unwrap_or("None");
        let mat_spec = if let Some(skin) = skin_spec.as_ref() {
            if should_apply_weapon_skin_to_section(m_idx, mesh_mat, false) {
                skin.clone()
            } else {
                let lower = mesh_mat.to_ascii_lowercase();
                if lower.starts_with("common_gunmaterials.") || lower.contains("master_gun") {
                    skin.clone()
                } else {
                    let mut gpu_resolved = library.resolve_skinned_material_gpu_with_mip_cap(
                        defs,
                        space,
                        scene,
                        mesh_mat,
                        max_mip_dim,
                    );
                    let is_mg = gpu_resolved.material.master_gun_params.is_some()
                        || gpu_resolved
                            .material
                            .base
                            .as_deref()
                            .is_some_and(|b| b.to_ascii_lowercase().contains("master_gun"));
                    if should_apply_weapon_skin_to_section(m_idx, mesh_mat, is_mg) {
                        skin.clone()
                    } else {
                        apply_part_vector_overrides(
                            &mut gpu_resolved.material,
                            &slot.part_vector_overrides,
                        );
                        build_skinned_material_spec_gpu_from_resolved_inner(
                            &gpu_resolved,
                            Some(slot.weapon_type),
                            false,
                            WEAPON_FALLBACK_COLOR,
                            defs,
                            scene,
                            library,
                            None,
                            max_mip_dim,
                        )
                    }
                }
            }
        } else {
            build_skinned_material_spec(
                mesh_mat,
                Some(slot.weapon_type),
                &slot.part_vector_overrides,
                WEAPON_FALLBACK_COLOR,
                defs,
                space,
                scene,
                library,
                None,
            )
        };
        materials.push(mat_spec);
    }

    let diffuse_textures = materials
        .iter()
        .filter(|m| m.base.diffuse.is_some() || m.gpu_diffuse.is_some())
        .count();
    let normal_textures = materials
        .iter()
        .filter(|m| m.base.normal.is_some() || m.gpu_normal.is_some())
        .count();
    let master_gun_sections = materials
        .iter()
        .filter(|m| m.master_gun.is_some_and(|p| p.enabled))
        .count();
    let masks_textures = materials
        .iter()
        .filter(|m| m.masks.is_some() || m.gpu_masks.is_some())
        .count();
    let pattern_textures = materials
        .iter()
        .filter(|m| m.pattern.is_some() || m.gpu_pattern.is_some())
        .count();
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
        master_gun_sections,
        masks_textures,
        pattern_textures,
        has_muzzle_socket: assembled.socket("Muzzle").is_some(),
        note: if assembled.missing_fragments.is_empty() {
            None
        } else {
            Some(format!("missing fragments: {:?}", assembled.missing_fragments))
        },
    };
    let visual = WeaponVisualSlot::from_assembled(slot.formatted_title(), slot.weapon_type, assembled, materials)?
        .with_key(WeaponVisualKey::from_slot(slot));
    Ok((visual, report))
}

/// Assembles a single newly acquired [`LoadoutSlot`] (from chest loot or Marcus Munitions purchase) into a CPU-side
/// [`WeaponVisualSlot`] ready for [`WeaponVisualSlot::attach`] (lane I2; **UNVERIFIED**).
pub fn assemble_weapon_slot_visual(
    slot_index: usize,
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<(WeaponVisualSlot, WeaponVisualReport), String> {
    assemble_slot_visual(slot_index, slot, defs, space, scene, library, base_cache)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod w2_tests {
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
    use ow_assets::texture::GpuTexture;
    use ow_core::ParityMode;
    use ow_defs::identity::IdentityPolicy;

    use super::*;
    use crate::loadout::GestaltParts;
    use crate::scene::SceneAssets;
    use crate::weapon::WeaponStats;

    fn synthetic_nongestalt_native_mesh() -> NativeSkeletalMesh {
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([2.0, -35.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, -35.0, 8.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["None".to_string()],
            vec![SkeletalSocket::new(
                "Barrel_Muzzle",
                "Root",
                [0.0, -35.0, 4.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            )],
            [0.0, -17.5, 4.0],
            [2.0, 17.5, 4.0],
        )
    }

    #[test]
    fn nongestalt_weapon_fallback_assembles_when_gestalt_absent_or_missing() {
        let dir = std::env::temp_dir().join(format!(
            "ow-host-nongestalt-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let mut defs = DefStore::open(
            dir.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("empty DefStore");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("NonGestaltTest", SceneAssets::new(dir.clone()));
        let mut library = MaterialLibrary::default();

        let mesh_path = "DLC_Synth.Weapons.Skel_UniqueSmg";
        let mut base_cache = DetMap::new();
        base_cache.insert(
            mesh_path.to_ascii_lowercase(),
            synthetic_nongestalt_native_mesh(),
        );

        // Case 1: Pure non-Gestalt slot (`gestalt_def_path = None`, `nongestalt_meshes` populated).
        let mut gp_pure = GestaltParts::default();
        gp_pure.nongestalt_meshes = vec![mesh_path.to_string()];
        let slot_pure = LoadoutSlot::new(
            "Synthetic DLC SMG",
            "Hyperion",
            WeaponFamily::Smg,
            "Legendary",
            50,
            WeaponStats::new(100.0, 0.1, Some(1.5), Some(8000.0)),
            gp_pure,
        );
        let (vis1, rep1) = assemble_weapon_slot_visual(
            0,
            &slot_pure,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("pure non-Gestalt slot must assemble cleanly");
        assert_eq!(vis1.assembled.vertex_count, 3);
        assert_eq!(vis1.assembled.triangle_count, 1);
        assert!(
            rep1.has_muzzle_socket,
            "Barrel_Muzzle must alias onto Muzzle for non-Gestalt weapons"
        );
        assert_eq!(
            vis1.key.as_ref().map(|k| k.nongestalt_meshes.as_slice()),
            Some(&[mesh_path.to_string()][..])
        );

        // Case 2: Missing Gestalt definition falls back to non-Gestalt mesh cleanly.
        let mut gp_fallback = GestaltParts::default();
        gp_fallback.gestalt_def_path = Some("MissingPkg.MissingGestaltDef".to_string());
        gp_fallback.gestalt_fragments = vec!["Body_Missing".to_string()];
        gp_fallback.nongestalt_meshes = vec![mesh_path.to_string()];
        let slot_fallback = LoadoutSlot::new(
            "Fallback DLC SMG",
            "Maliwan",
            WeaponFamily::Smg,
            "Rare",
            50,
            WeaponStats::new(80.0, 0.1, Some(1.5), Some(8000.0)),
            gp_fallback,
        );
        let (vis2, rep2) = assemble_weapon_slot_visual(
            1,
            &slot_fallback,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("failed Gestalt must fall back to non-Gestalt mesh");
        assert_eq!(vis2.assembled.triangle_count, 1);
        assert!(rep2.has_muzzle_socket);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compose_skinned_material_spec_gpu_preserves_native_bc1_without_cpu_decode() {
        use ow_package::testkit::{PackageBuilder, words};

        let make_bc1 = |name: &str| -> GpuTexture {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_DXT1", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            // 1 inline 4x4 BC1 mip (8 bytes).
            payload.extend(words(&[1, 0, 8, 8, 0]));
            payload.extend_from_slice(&[0u8; 8]);
            payload.extend(words(&[4, 4]));
            b.add_export(class, name, payload);
            let pkg = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
            read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).unwrap()
        };

        let mut mg = MasterGunGpuParams::default();
        mg.enabled = true;
        mg.detail_channel = 3;
        let resolved = SkinnedMaterialResolved {
            base: Some("Common_Materials.Weapons.Master_Gun".to_string()),
            diffuse: Vec::new(),
            normal: Vec::new(),
            emissive: Vec::new(),
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            constant_color: None,
            alpha_clip: None,
            named_textures: DetMap::new(),
            scalars: Vec::new(),
            vectors: Vec::new(),
            static_component_masks: Vec::new(),
            normal_texture: None,
            masks_texture: None,
            pattern_texture: None,
            decal_texture: None,
            reflect_texture: None,
            pattern_address: [crate::material::TexAddressMode::Wrap; 2],
            decal_address: [crate::material::TexAddressMode::Clamp; 2],
            master_gun_params: Some(mg),
        };

        let spec = compose_skinned_material_spec_gpu(
            &resolved,
            Some(WeaponFamily::SniperRifle),
            WEAPON_FALLBACK_COLOR,
            Some(make_bc1("Remaster_Common_GunMaterials.Diff")),
            Some(make_bc1("Remaster_Common_GunMaterials.Nrm")),
            None,
            Some(make_bc1("Remaster_Common_GunMaterials.Msk")),
            Some(make_bc1("Remaster_Common_GunMaterials.Pat")),
            Some(make_bc1("Remaster_Common_GunMaterials.Dec")),
            Some(make_bc1("Remaster_Common_GunMaterials.Refl")),
        );
        assert!(matches!(spec.gpu_diffuse, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_normal, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_masks, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_pattern, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_decal, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_reflect, Some(GpuTexture::Compressed(_))));
        assert!(spec.base.diffuse.is_none());
        assert!(spec.base.normal.is_none());
        assert_eq!(spec.master_gun.unwrap().detail_channel, 2);
    }
}
