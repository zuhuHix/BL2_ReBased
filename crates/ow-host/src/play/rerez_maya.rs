//! 3rd-person Vault Hunter podium / New-U re-materialization skeletal renderer (`RerezMayaRenderer`),
//! multi-slot hero material resolution, grounded podium contact shadow, 4-slot co-op lobby
//! stand-in support, and smooth `Menumap` dolly camera controller (`MenumapCameraRig`).
//!
//! Extracted from `play.rs` without behaviour change, upgraded in lane WF2 to support all 6
//! Borderlands 2 Vault Hunters lazily on the live `Menumap` podium, extended in Wave C lane
//! WC-10 (Flaw #30) with per-material-slot hero diffuse/normal/mask binding, right-hand weapon
//! socket world-transform queries, grounded `Podium`-mode radial contact shadows, and smooth
//! cubic-eased `MenumapCameraRig` dolly transitions, and calibrated in Wave 5A lane P5-02B against
//! the 2026-12-13 `bl-sdk` running-game `menumap` ground truth (`docs/verification/WAVE_DE_REALGAME_PARITY.md`:
//! live `CameraActor_2` `Pitch = +11.25 deg / 2048 RU`, `Yaw = +112.5 deg / 20480 RU`,
//! `Roll = 0 deg`, `FOV = 90.0 deg` horizontal, `184.395 uu` horizontal distance,
//! `Z = stand_in.z + 7.994 uu`; primary `PlayerStandIn_2` `SkeletalMeshComponent.Translation =
//! [0, 0, -86.0]`, `DrawScale = 1.0`, `DrawScale3D = [1, 1, 1]`, `ExtraPlayerMeshOffset = [0, 0, 0]`,
//! `Idle_Inventory` `weight = 1.0`, `rate = 1.0`, plus secondary lobby stand-ins `PlayerStandIn_0/1/3`;
//! non-captured sub-views `CharacterSelect`/`SelectClassCloseUp`/`Options`/`ContinueStart`/`Lobby`,
//! contact shadow, and multi-slot renderer remain `UNVERIFIED`; AI-assisted (Antigravity / Gemini 4 Neon)).

use ow_assets::skeletal_lods::{
    LoadedVaultHunterPodiumMesh, PlayerSkinPaintParams, SKELETAL_MESH_PROPERTY_OFFSET,
    SkeletalSocket, composite_player_skin_paint, parse_player_skin_paint_params,
};
use ow_assets::texture::{GpuTexture, read_texture_for_gpu};
use ow_core::num::{round_half_even, trunc_i64_wrap_i32};
use wgpu::util::DeviceExt;

use crate::anim::gpu::{
    MasterGunGpuParams, SkinnedMaterialInput, bone_world_affine, socket_world_affine,
};
use crate::anim::pose::Pose;
use crate::render::{DEPTH_FORMAT, FRONT_FACE};
use crate::vfx::GroundShadowVisual;

use super::*;

// ------------------------------------------------------------------------------------------------
// Multi-slot hero material resolution & weapon socket helpers (WC-10; UNVERIFIED host presentation)
// ------------------------------------------------------------------------------------------------

/// Maximum uploaded texture dimension for per-slot podium hero textures (`UNVERIFIED` host choice).
const PODIUM_SLOT_MIP_CAP: u32 = 1024;

/// Semantic surface role inferred from a Vault Hunter body/head material slot path so multi-section
/// hero meshes never bleed material slot 0 onto distinct hair, eye/visor, emissive, or metal parts
/// (`UNVERIFIED` clean-room host classification).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HeroMaterialSlotKind {
    #[default]
    PrimaryBody,
    PrimaryHead,
    Hair,
    EyeOrVisor,
    EmissiveAccent,
    MetalOrGear,
    SecondarySurface,
}

/// Decoded per-material-slot textures and parameters for one section slot of a Vault Hunter body
/// or head skeletal mesh (`UNVERIFIED` host presentation).
#[derive(Debug, Clone, Default)]
pub(super) struct ResolvedHeroSlotMaterial {
    pub(super) material_path: String,
    pub(super) slot_kind: HeroMaterialSlotKind,
    pub(super) diffuse: Option<GpuTexture>,
    pub(super) normal: Option<GpuTexture>,
    pub(super) masks: Option<GpuTexture>,
    pub(super) emissive: Option<GpuTexture>,
    pub(super) emissive_color: Option<[f32; 3]>,
    pub(super) paint_params: Option<PlayerSkinPaintParams>,
    /// True when `diffuse` already includes CPU-composited `Master_Player` 3-zone skin paint
    /// (prevents double-compositing in the GPU `Master_Gun` path).
    pub(super) paint_already_baked: bool,
}

/// Returns the total material slot count required to cover every declared material and every
/// `SkinSection::material` index on `mesh` (always at least `1`).
pub(super) fn hero_material_slot_count(mesh: &ow_assets::skeletal::SkeletalMesh) -> usize {
    let max_section_mat = mesh
        .sections
        .iter()
        .map(|s| s.material.saturating_add(1))
        .max()
        .unwrap_or(0);
    max_section_mat.max(mesh.materials.len()).max(1)
}

/// Classifies one material slot path on a Vault Hunter body or head mesh into a semantic
/// [`HeroMaterialSlotKind`] (`UNVERIFIED` clean-room host classification).
pub(super) fn classify_hero_material_slot(
    material_path: &str,
    is_head_mesh: bool,
    slot_index: usize,
) -> HeroMaterialSlotKind {
    let trimmed = material_path.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty() || lower == "none" {
        return if is_head_mesh {
            HeroMaterialSlotKind::PrimaryHead
        } else {
            HeroMaterialSlotKind::PrimaryBody
        };
    }
    let leaf = lower.rsplit('.').next().unwrap_or(&lower);
    let has_token = |tok: &str| {
        leaf.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part == tok)
    };

    if leaf.contains("hair")
        || leaf.contains("beard")
        || leaf.contains("braid")
        || leaf.contains("ponytail")
        || leaf.contains("eyelash")
        || leaf.contains("eyebrow")
        || has_token("fur")
        || has_token("lash")
        || has_token("brow")
    {
        return HeroMaterialSlotKind::Hair;
    }
    if has_token("eye")
        || has_token("eyes")
        || leaf.contains("cornea")
        || leaf.contains("lens")
        || leaf.contains("visor")
        || leaf.contains("glass")
        || leaf.contains("goggle")
        || has_token("shades")
    {
        return HeroMaterialSlotKind::EyeOrVisor;
    }
    if leaf.contains("emissive")
        || leaf.contains("glow")
        || leaf.contains("holo")
        || leaf.contains("neon")
        || leaf.contains("tattoo")
        || has_token("led")
        || has_token("leds")
        || leaf.contains("display")
    {
        return HeroMaterialSlotKind::EmissiveAccent;
    }
    if leaf.contains("metal")
        || leaf.contains("robot")
        || leaf.contains("buckle")
        || leaf.contains("gauntlet")
        || has_token("mech")
        || has_token("gear")
        || has_token("plate")
        || has_token("tech")
    {
        return HeroMaterialSlotKind::MetalOrGear;
    }
    if leaf.contains("head") || leaf.contains("face") || has_token("skin") {
        return HeroMaterialSlotKind::PrimaryHead;
    }
    if leaf.contains("body") || leaf.contains("torso") || leaf.contains("suit") {
        return HeroMaterialSlotKind::PrimaryBody;
    }

    if slot_index == 0 {
        if is_head_mesh {
            HeroMaterialSlotKind::PrimaryHead
        } else {
            HeroMaterialSlotKind::PrimaryBody
        }
    } else {
        HeroMaterialSlotKind::SecondarySurface
    }
}

/// Converts decoded 3-zone `Master_Player` [`PlayerSkinPaintParams`] into GPU [`MasterGunGpuParams`]
/// configured for horizontal-split `p_Masks` sampling (`UNVERIFIED` host approximation).
#[allow(dead_code)]
pub(super) fn player_skin_params_to_master_gun(
    params: &PlayerSkinPaintParams,
    emissive: [f32; 3],
    spec_power: f32,
) -> MasterGunGpuParams {
    let sanitize_rgb = |c: [f32; 3]| -> [f32; 3] {
        [
            if c[0].is_finite() { c[0].clamp(0.0, 64.0) } else { 1.0 },
            if c[1].is_finite() { c[1].clamp(0.0, 64.0) } else { 1.0 },
            if c[2].is_finite() { c[2].clamp(0.0, 64.0) } else { 1.0 },
        ]
    };
    let sanitize_emis = |c: [f32; 3]| -> [f32; 3] {
        [
            if c[0].is_finite() { c[0].clamp(0.0, 64.0) } else { 0.0 },
            if c[1].is_finite() { c[1].clamp(0.0, 64.0) } else { 0.0 },
            if c[2].is_finite() { c[2].clamp(0.0, 64.0) } else { 0.0 },
        ]
    };
    let safe_hi = if params.highlights_intensity.is_finite() {
        params.highlights_intensity.clamp(0.0, 4.0)
    } else {
        2.0
    };
    let safe_sh = if params.shadows_intensity.is_finite() {
        params.shadows_intensity.clamp(0.0, 4.0)
    } else {
        2.0
    };
    let safe_sp = if spec_power.is_finite() {
        spec_power.clamp(2.0, 128.0)
    } else {
        24.0
    };
    MasterGunGpuParams {
        enabled: true,
        d_color: [1.0, 1.0, 1.0],
        midtone_a: sanitize_rgb(params.zone_a.midtone),
        hilight_a: sanitize_rgb(params.zone_a.hilight),
        shadow_a: sanitize_rgb(params.zone_a.shadow),
        midtone_b: sanitize_rgb(params.zone_b.midtone),
        hilight_b: sanitize_rgb(params.zone_b.hilight),
        shadow_b: sanitize_rgb(params.zone_b.shadow),
        midtone_c: sanitize_rgb(params.zone_c.midtone),
        hilight_c: sanitize_rgb(params.zone_c.hilight),
        shadow_c: sanitize_rgb(params.zone_c.shadow),
        highlights_intensity: safe_hi,
        shadows_intensity: safe_sh,
        reflect_channel_scale: [0.0, 0.0, 0.0],
        reflect_color_scale: 0.0,
        spec_power: safe_sp,
        detail_channel: 3,
        diffuse_scale: 1.0,
        emissive_color: sanitize_emis(emissive),
        ..MasterGunGpuParams::default()
    }
}

fn slot_material_path(native: &NativeSkeletalMesh, slot_index: usize) -> &str {
    native
        .material_paths
        .get(slot_index)
        .or_else(|| native.mesh.materials.get(slot_index))
        .map(String::as_str)
        .unwrap_or("")
}

fn slot_fallback_color(kind: HeroMaterialSlotKind, primary_fallback: [f32; 3]) -> [f32; 3] {
    match kind {
        HeroMaterialSlotKind::PrimaryBody | HeroMaterialSlotKind::PrimaryHead => primary_fallback,
        HeroMaterialSlotKind::Hair => [
            (primary_fallback[0] * 0.42).clamp(0.04, 0.95),
            (primary_fallback[1] * 0.46).clamp(0.04, 0.95),
            (primary_fallback[2] * 0.56).clamp(0.06, 0.95),
        ],
        HeroMaterialSlotKind::EyeOrVisor => [0.07, 0.11, 0.16],
        HeroMaterialSlotKind::EmissiveAccent => [0.12, 0.34, 0.48],
        HeroMaterialSlotKind::MetalOrGear => [0.24, 0.27, 0.31],
        HeroMaterialSlotKind::SecondarySurface => [
            (primary_fallback[0] * 0.68).clamp(0.06, 0.95),
            (primary_fallback[1] * 0.66).clamp(0.06, 0.95),
            (primary_fallback[2] * 0.64).clamp(0.06, 0.95),
        ],
    }
}

/// Builds per-material-slot [`SkinnedMaterialSpec`] entries covering every section of `native`,
/// binding each slot's resolved diffuse/normal/mask/emissive textures without bleeding slot 0
/// onto distinct secondary hair, eye/visor, emissive, or armor/metal slots (`UNVERIFIED` host
/// presentation).
#[allow(clippy::too_many_arguments)]
pub(super) fn build_hero_material_specs(
    native: &NativeSkeletalMesh,
    is_head_mesh: bool,
    primary_diffuse: Option<&GpuTexture>,
    primary_normal: Option<&GpuTexture>,
    secondary_mesh_diffuse: Option<&GpuTexture>,
    secondary_mesh_normal: Option<&GpuTexture>,
    slot_materials: &[ResolvedHeroSlotMaterial],
    fallback_color: [f32; 3],
    hologram: bool,
) -> Vec<SkinnedMaterialSpec> {
    let count = hero_material_slot_count(&native.mesh);
    let style = maya_renderer_style(hologram);
    let slot0_path = slot_material_path(native, 0).trim();

    (0..count)
        .map(|slot_idx| {
            let slot_mat = slot_materials.get(slot_idx);
            let mat_path = slot_mat
                .map(|m| m.material_path.as_str())
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| slot_material_path(native, slot_idx));
            let kind = slot_mat.map_or_else(
                || classify_hero_material_slot(mat_path, is_head_mesh, slot_idx),
                |m| m.slot_kind,
            );

            let trimmed = mat_path.trim();
            let same_as_slot0 = slot_idx == 0
                || trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("none")
                || (!slot0_path.is_empty() && trimmed.eq_ignore_ascii_case(slot0_path));
            let matches_primary_role = (is_head_mesh && kind == HeroMaterialSlotKind::PrimaryHead)
                || (!is_head_mesh && kind == HeroMaterialSlotKind::PrimaryBody);
            let matches_cross_role = (!is_head_mesh && kind == HeroMaterialSlotKind::PrimaryHead)
                || (is_head_mesh && kind == HeroMaterialSlotKind::PrimaryBody);

            let resolved_diffuse = slot_mat.and_then(|m| m.diffuse.clone()).or_else(|| {
                if same_as_slot0 || matches_primary_role {
                    primary_diffuse.cloned()
                } else if matches_cross_role {
                    secondary_mesh_diffuse.cloned()
                } else {
                    None
                }
            });
            let resolved_normal = slot_mat.and_then(|m| m.normal.clone()).or_else(|| {
                if same_as_slot0 || matches_primary_role {
                    primary_normal.cloned()
                } else if matches_cross_role {
                    secondary_mesh_normal.cloned()
                } else {
                    None
                }
            });
            let resolved_masks = slot_mat.and_then(|m| m.masks.clone());
            let resolved_emissive = slot_mat.and_then(|m| m.emissive.clone());

            let (ink_strength, specular_intensity, specular_power, metallic, rim_strength, emissive_color, color_fallback) =
                if hologram {
                    (
                        style.ink_strength,
                        style.specular_intensity,
                        style.specular_power,
                        style.metallic,
                        style.rim_strength,
                        style.emissive_color,
                        fallback_color,
                    )
                } else {
                    let slot_emis = slot_mat
                        .and_then(|m| m.emissive_color)
                        .map(|c| {
                            [
                                if c[0].is_finite() { c[0].clamp(0.0, 64.0) } else { 0.0 },
                                if c[1].is_finite() { c[1].clamp(0.0, 64.0) } else { 0.0 },
                                if c[2].is_finite() { c[2].clamp(0.0, 64.0) } else { 0.0 },
                            ]
                        })
                        .unwrap_or(style.emissive_color);
                    let fb = slot_fallback_color(kind, fallback_color);
                    match kind {
                        HeroMaterialSlotKind::PrimaryBody | HeroMaterialSlotKind::PrimaryHead => (
                            style.ink_strength,
                            style.specular_intensity,
                            style.specular_power,
                            style.metallic,
                            style.rim_strength,
                            slot_emis,
                            fb,
                        ),
                        HeroMaterialSlotKind::Hair => (
                            0.62,
                            0.24,
                            30.0,
                            0.02,
                            style.rim_strength,
                            slot_emis,
                            fb,
                        ),
                        HeroMaterialSlotKind::EyeOrVisor => (
                            0.32,
                            0.62,
                            64.0,
                            0.25,
                            0.18,
                            slot_emis,
                            fb,
                        ),
                        HeroMaterialSlotKind::EmissiveAccent => {
                            let accent_emis = if slot_emis.iter().any(|&v| v > 0.0) {
                                slot_emis
                            } else {
                                [0.18, 0.55, 0.75]
                            };
                            (0.25, 0.30, 32.0, 0.12, 0.14, accent_emis, fb)
                        }
                        HeroMaterialSlotKind::MetalOrGear => (
                            0.68,
                            0.44,
                            42.0,
                            0.58,
                            0.20,
                            slot_emis,
                            fb,
                        ),
                        HeroMaterialSlotKind::SecondarySurface => (
                            0.70,
                            0.20,
                            22.0,
                            0.10,
                            style.rim_strength,
                            slot_emis,
                            fb,
                        ),
                    }
                };

            let (master_gun, masks_horizontal_split) = if !hologram
                && resolved_masks.is_some()
                && let Some(slot_m) = slot_mat
                && !slot_m.paint_already_baked
                && let Some(ref params) = slot_m.paint_params
            {
                (
                    Some(player_skin_params_to_master_gun(
                        params,
                        emissive_color,
                        specular_power,
                    )),
                    true,
                )
            } else {
                (None, resolved_masks.is_some())
            };

            SkinnedMaterialSpec {
                base: SkinnedMaterialInput {
                    color_fallback,
                    emissive_color,
                    ..SkinnedMaterialInput::default()
                },
                gpu_diffuse: resolved_diffuse,
                gpu_normal: resolved_normal,
                gpu_emissive: resolved_emissive,
                gpu_masks: resolved_masks,
                masks_horizontal_split,
                master_gun,
                ink_strength,
                specular_intensity,
                specular_power,
                metallic,
                rim_strength,
                ..SkinnedMaterialSpec::default()
            }
        })
        .collect()
}

struct HeroMatiArrayTyper;

impl props::ArrayTyper for HeroMatiArrayTyper {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(props::ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(props::ElementType::Struct("ScalarParameterValue".into()))
        } else if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(props::ElementType::Struct("TextureParameterValue".into()))
        } else {
            None
        }
    }
}

fn hero_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn hero_discover_package(base: &Path, cooked: &Path, hints: &[&str]) -> Option<PathBuf> {
    for hint in hints {
        if let Ok(Some(found)) = ow_core::install::resolve(cooked, hint)
            && found.is_file()
        {
            return Some(found);
        }
    }
    for hint in hints {
        if hint.contains('/') {
            for root in [Some(base), base.parent(), base.parent().and_then(Path::parent)]
                .into_iter()
                .flatten()
            {
                if let Ok(Some(found)) = ow_core::install::resolve(root, hint)
                    && found.is_file()
                {
                    return Some(found);
                }
            }
            for root in [
                Some(cooked),
                cooked.parent(),
                cooked.parent().and_then(Path::parent),
            ]
            .into_iter()
            .flatten()
            {
                if let Ok(Some(found)) = ow_core::install::resolve(root, hint)
                    && found.is_file()
                {
                    return Some(found);
                }
            }
        }
    }
    let dlc_roots = ow_core::install::dlc_content_roots(cooked);
    for dlc_root in &dlc_roots {
        for hint in hints {
            let file_name = hint.rsplit('/').next().unwrap_or(hint);
            if let Ok(Some(found)) = ow_core::install::resolve_child(dlc_root, file_name)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    None
}

fn find_export_of_class_across_packages(
    pkgs: &[&Package],
    class_suffix: &str,
    target_path: &str,
) -> Option<(usize, i32)> {
    let trimmed = target_path.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed);
    for pass in 0..2 {
        for (pkg_idx, pkg) in pkgs.iter().enumerate() {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(obj) = pkg.object(exp) else { continue };
                if obj.class == 0 {
                    continue;
                }
                let Ok(cls) = pkg.path_of(obj.class) else { continue };
                if !cls.ends_with(class_suffix) {
                    continue;
                }
                let matched = if pass == 0 {
                    pkg.path_of(exp)
                        .is_ok_and(|p| p.eq_ignore_ascii_case(trimmed))
                } else {
                    pkg.path_of(exp)
                        .is_ok_and(|p| p.rsplit('.').next().unwrap_or(&p).eq_ignore_ascii_case(leaf))
                };
                if matched {
                    return Some((pkg_idx, exp));
                }
            }
        }
    }
    None
}

fn load_cached_gpu_texture(
    pkgs: &[&Package],
    cooked: &Path,
    tex_path: &str,
    cache: &mut BTreeMap<(usize, i32), Option<GpuTexture>>,
) -> Option<GpuTexture> {
    let key = find_export_of_class_across_packages(pkgs, "Texture2D", tex_path)?;
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    let decoded = read_texture_for_gpu(
        pkgs[key.0],
        key.1,
        SKELETAL_MESH_PROPERTY_OFFSET,
        &props::NoArrayTypes,
        cooked,
    )
    .ok();
    cache.insert(key, decoded.clone());
    decoded
}

fn parse_hero_mati_textures_and_emissive(
    pkg: &Package,
    entries: &[PropEntry],
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<[f32; 3]>,
) {
    let mut diffuse = None;
    let mut normal = None;
    let mut masks = None;
    let mut emissive = None;
    let mut emissive_color = None;

    for entry in entries {
        if entry.name.eq_ignore_ascii_case("TextureParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                let PropValue::Struct { fields, .. } = item else {
                    continue;
                };
                let Some(PropValue::Name(param_name)) = hero_struct_field(fields, "ParameterName")
                else {
                    continue;
                };
                let Some(PropValue::Object(obj_ref)) = hero_struct_field(fields, "ParameterValue")
                else {
                    continue;
                };
                if *obj_ref == 0 {
                    continue;
                }
                let Ok(tex_path) = pkg.path_of(*obj_ref) else {
                    continue;
                };
                let low = param_name.to_ascii_lowercase();
                if low == "p_diffuse" || low == "diffuse" || low == "diffusetexture" {
                    diffuse = Some(tex_path);
                } else if low == "p_normal" || low == "normal" || low == "normalmap" {
                    normal = Some(tex_path);
                } else if low == "p_masks" || low == "masks" || low == "mask" {
                    masks = Some(tex_path);
                } else if low == "p_emissive" || low == "emissive" || low == "emissivetexture" {
                    emissive = Some(tex_path);
                } else if diffuse.is_none()
                    && (low.contains("diffuse") || low.contains("basetexture"))
                {
                    diffuse = Some(tex_path);
                } else if normal.is_none() && low.contains("normal") {
                    normal = Some(tex_path);
                } else if masks.is_none() && low.contains("mask") {
                    masks = Some(tex_path);
                } else if emissive.is_none() && low.contains("emissive") {
                    emissive = Some(tex_path);
                }
            }
        } else if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                let PropValue::Struct { fields, .. } = item else {
                    continue;
                };
                let Some(PropValue::Name(param_name)) = hero_struct_field(fields, "ParameterName")
                else {
                    continue;
                };
                if !param_name.eq_ignore_ascii_case("p_EmissiveColor")
                    && !param_name.eq_ignore_ascii_case("EmissiveColor")
                {
                    continue;
                }
                if let Some(PropValue::Struct {
                    fields: cfields, ..
                }) = hero_struct_field(fields, "ParameterValue")
                {
                    let comp = |k: &str| match hero_struct_field(cfields, k) {
                        Some(PropValue::Float(v)) if v.is_finite() => Some(v.clamp(0.0, 64.0)),
                        _ => None,
                    };
                    if let (Some(r), Some(g), Some(b)) = (comp("R"), comp("G"), comp("B")) {
                        emissive_color = Some([r, g, b]);
                    }
                }
            }
        }
    }

    (diffuse, normal, masks, emissive, emissive_color)
}

fn resolve_slots_for_hero_mesh(
    pkgs: &[&Package],
    cooked: &Path,
    native: &NativeSkeletalMesh,
    is_head_mesh: bool,
    primary_diffuse: Option<&GpuTexture>,
    primary_normal: Option<&GpuTexture>,
    tex_cache: &mut BTreeMap<(usize, i32), Option<GpuTexture>>,
) -> Vec<ResolvedHeroSlotMaterial> {
    let count = hero_material_slot_count(&native.mesh);
    let mut slots = Vec::with_capacity(count);
    let mut needs_story_cast_diffuse = false;
    let mut needs_story_cast_normal = false;

    for slot_idx in 0..count {
        let mat_path = slot_material_path(native, slot_idx).to_string();
        let slot_kind = classify_hero_material_slot(&mat_path, is_head_mesh, slot_idx);
        let mut resolved = ResolvedHeroSlotMaterial {
            material_path: mat_path.clone(),
            slot_kind,
            ..ResolvedHeroSlotMaterial::default()
        };

        let mut decoded_from_mati = false;
        if let Some((pkg_idx, exp)) =
            find_export_of_class_across_packages(pkgs, "MaterialInstanceConstant", &mat_path)
            && let Ok(walked) = props::read_tagged(
                pkgs[pkg_idx],
                exp,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &HeroMatiArrayTyper,
            )
        {
            let (dif_p, nrm_p, msk_p, ems_p, ems_col) =
                parse_hero_mati_textures_and_emissive(pkgs[pkg_idx], &walked.entries);
            let paint_params = parse_player_skin_paint_params(&walked.entries);
            resolved.emissive_color = ems_col;
            resolved.paint_params = paint_params;
            if let Some(p) = dif_p.as_deref() {
                resolved.diffuse = load_cached_gpu_texture(pkgs, cooked, p, tex_cache);
            }
            if let Some(p) = nrm_p.as_deref() {
                resolved.normal = load_cached_gpu_texture(pkgs, cooked, p, tex_cache);
            }
            if let Some(p) = msk_p.as_deref() {
                resolved.masks = load_cached_gpu_texture(pkgs, cooked, p, tex_cache);
            }
            if let Some(p) = ems_p.as_deref() {
                resolved.emissive = load_cached_gpu_texture(pkgs, cooked, p, tex_cache);
            }
            decoded_from_mati = resolved.diffuse.is_some()
                || resolved.normal.is_some()
                || resolved.masks.is_some()
                || resolved.emissive.is_some();
        }

        // Preserve `load_vault_hunter_podium_mesh`'s already-composited `Master_Player` primary
        // diffuse/normal on slot 0 while keeping any per-slot masks/emissive decoded above (and
        // resolving slot 0 `p_Masks` from `Mati_Default_{Body,Head}` when present).
        if slot_idx == 0 {
            if let Some(primary) = primary_diffuse {
                resolved.diffuse = Some(primary.clone());
                resolved.paint_already_baked = true;
            }
            if resolved.normal.is_none() {
                resolved.normal = primary_normal.cloned();
            }
            if resolved.masks.is_none() {
                let skin_hint = if is_head_mesh { "head" } else { "body" };
                for &pkg in pkgs {
                    if let Some(skin_mati) =
                        ow_assets::skeletal_lods::extract_skin_mati_from_package(pkg, skin_hint)
                        && let Some(mask_p) = skin_mati.masks_path.as_deref()
                        && let Some(mask_gpu) = load_cached_gpu_texture(pkgs, cooked, mask_p, tex_cache)
                    {
                        resolved.masks = Some(mask_gpu);
                        break;
                    }
                }
            }
        } else if !resolved.paint_already_baked
            && let (Some(ref params), Some(mask_gpu), Some(diff_gpu)) = (
                resolved.paint_params,
                resolved.masks.as_ref(),
                resolved.diffuse.as_ref(),
            )
            && let (Ok(mut diff_rgba), Ok(mask_rgba)) =
                (diff_gpu.clone().to_rgba(), mask_gpu.clone().to_rgba())
        {
            composite_player_skin_paint(&mut diff_rgba, &mask_rgba, params);
            resolved.diffuse = Some(GpuTexture::Rgba(diff_rgba));
            resolved.paint_already_baked = true;
        }

        if slot_idx > 0 && !decoded_from_mati && !mat_path.trim().is_empty() && !mat_path.eq_ignore_ascii_case("none") {
            if resolved.diffuse.is_none() {
                needs_story_cast_diffuse = true;
            }
            if resolved.normal.is_none() {
                needs_story_cast_normal = true;
            }
        }

        slots.push(resolved);
    }

    // Secondary fallback for base `Material` exports (non-`MaterialInstanceConstant`) via
    // `ow_assets::story_cast`'s material-expression texture resolver.
    if !pkgs.is_empty() && needs_story_cast_diffuse {
        let fb_diffuses = ow_assets::story_cast::extract_material_diffuses_for_skeletal_mesh_from_packages(
            pkgs,
            native,
            &[],
            Some(cooked),
        );
        for (slot_idx, slot) in slots.iter_mut().enumerate().skip(1) {
            if slot.diffuse.is_none()
                && let Some(Some((w, h, rgba))) = fb_diffuses.get(slot_idx)
            {
                let label = format!("hero_slot_dif_{slot_idx}");
                slot.diffuse = crate::story_actors::rgba_to_gpu_texture(
                    &label,
                    *w,
                    *h,
                    rgba,
                    PODIUM_SLOT_MIP_CAP,
                );
            }
        }
    }
    if !pkgs.is_empty() && needs_story_cast_normal {
        let fb_normals = ow_assets::story_cast::extract_material_normals_for_skeletal_mesh_from_packages(
            pkgs,
            native,
            &[],
            Some(cooked),
        );
        for (slot_idx, slot) in slots.iter_mut().enumerate().skip(1) {
            if slot.normal.is_none()
                && let Some(Some((w, h, rgba))) = fb_normals.get(slot_idx)
            {
                let label = format!("hero_slot_nrm_{slot_idx}");
                slot.normal = crate::story_actors::rgba_to_gpu_texture(
                    &label,
                    *w,
                    *h,
                    rgba,
                    PODIUM_SLOT_MIP_CAP,
                );
            }
        }
    }

    slots
}

/// Resolves per-material-slot diffuse, normal, mask, and emissive textures for a decoded
/// [`LoadedVaultHunterPodiumMesh`]'s body and optional head meshes from `cooked` (gracefully
/// degrading to empty/fallback slot records when `cooked` or optional DLC packages are absent;
/// `UNVERIFIED` host presentation).
pub(super) fn resolve_podium_slot_materials_from_cooked(
    cooked: &Path,
    podium: &LoadedVaultHunterPodiumMesh,
) -> (Vec<ResolvedHeroSlotMaterial>, Vec<ResolvedHeroSlotMaterial>) {
    let effective_cooked = ow_core::install::cooked_folder(cooked)
        .ok()
        .flatten()
        .unwrap_or_else(|| cooked.to_path_buf());

    let body_pkg = hero_discover_package(cooked, &effective_cooked, podium.spec.body_package_hints)
        .and_then(|p| Package::load(&p).ok());
    let head_pkg = hero_discover_package(cooked, &effective_cooked, podium.spec.head_package_hints)
        .and_then(|p| Package::load(&p).ok());
    let skin_pkg = hero_discover_package(cooked, &effective_cooked, podium.spec.skin_package_hints)
        .and_then(|p| Package::load(&p).ok());

    let mut body_pkgs: Vec<&Package> = Vec::with_capacity(3);
    if let Some(ref sp) = skin_pkg {
        body_pkgs.push(sp);
    }
    if let Some(ref bp) = body_pkg {
        body_pkgs.push(bp);
    }
    if let Some(ref hp) = head_pkg {
        body_pkgs.push(hp);
    }

    let mut tex_cache: BTreeMap<(usize, i32), Option<GpuTexture>> = BTreeMap::new();
    let body_slots = resolve_slots_for_hero_mesh(
        &body_pkgs,
        &effective_cooked,
        &podium.body_mesh,
        false,
        podium.body_diffuse.as_ref(),
        podium.body_normal.as_ref(),
        &mut tex_cache,
    );

    let head_slots = if let Some(ref head_native) = podium.head_mesh {
        let mut head_pkgs: Vec<&Package> = Vec::with_capacity(3);
        if let Some(ref sp) = skin_pkg {
            head_pkgs.push(sp);
        }
        if let Some(ref hp) = head_pkg {
            head_pkgs.push(hp);
        }
        if let Some(ref bp) = body_pkg {
            head_pkgs.push(bp);
        }
        let mut head_tex_cache: BTreeMap<(usize, i32), Option<GpuTexture>> = BTreeMap::new();
        resolve_slots_for_hero_mesh(
            &head_pkgs,
            &effective_cooked,
            head_native,
            true,
            podium.head_diffuse.as_ref(),
            podium.head_normal.as_ref(),
            &mut head_tex_cache,
        )
    } else {
        Vec::new()
    };

    (body_slots, head_slots)
}

/// Ordered candidate cooked `SkeletalMeshSocket` names for a Vault Hunter's right-hand weapon mount
/// (`UNVERIFIED` host attachment priority).
pub(super) const PODIUM_WEAPON_SOCKET_NAMES: &[&str] = &[
    "Weapon",
    "R_Weapon",
    "R_Weapon_Socket",
    "R_Weapon_Bone",
    "RightHandWeapon",
    "WeaponPoint",
    "R_Hand_Weapon",
];

/// Ordered candidate skeleton bone names for a Vault Hunter's right-hand weapon mount when no
/// explicit cooked `SkeletalMeshSocket` matches (`UNVERIFIED` host attachment fallback).
pub(super) const PODIUM_WEAPON_BONE_NAMES: &[&str] = &[
    "R_Weapon_Bone",
    "Weapon",
    "R_Weapon",
    "Weapon_Bone",
    "RightHand",
    "R_Hand",
    "Bip01_R_Hand",
];

fn sanitized_socket_placement(sock: &SkeletalSocket) -> Option<Placement> {
    if !sock.relative_location.iter().all(|c| c.is_finite()) {
        return None;
    }
    let scale = [
        if sock.relative_scale[0].is_finite() && sock.relative_scale[0].abs() > 1e-6 {
            sock.relative_scale[0]
        } else {
            1.0
        },
        if sock.relative_scale[1].is_finite() && sock.relative_scale[1].abs() > 1e-6 {
            sock.relative_scale[1]
        } else {
            1.0
        },
        if sock.relative_scale[2].is_finite() && sock.relative_scale[2].abs() > 1e-6 {
            sock.relative_scale[2]
        } else {
            1.0
        },
    ];
    Some(Placement::new(
        sock.relative_location,
        frame::normalize(sock.relative_rotation),
        1.0,
        scale,
    ))
}

/// Resolves the world-space [`Affine`] of the active hero skeleton's right-hand weapon socket
/// (`Weapon` socket / `R_Weapon_Bone` / `RightHand`) at `pose` and `world_placement` (`UNVERIFIED`
/// host attachment pose).
pub(super) fn resolve_hero_weapon_socket_affine(
    skeleton: &Skeleton,
    pose: &Pose,
    sockets: &[SkeletalSocket],
    world_placement: &Affine,
) -> Option<Affine> {
    if !world_placement.is_finite() {
        return None;
    }

    // Priority 1: explicit named right-hand weapon socket.
    for &wanted in PODIUM_WEAPON_SOCKET_NAMES {
        if let Some(sock) = sockets
            .iter()
            .find(|s| s.socket_name.eq_ignore_ascii_case(wanted))
            && let Some(rel) = sanitized_socket_placement(sock)
            && let Some(world) =
                socket_world_affine(skeleton, pose, world_placement, &sock.bone_name, &rel)
        {
            return Some(world);
        }
    }

    // Priority 2: any socket containing "weapon" on a right-hand bone (excluding left-hand sockets).
    for sock in sockets {
        let s_low = sock.socket_name.to_ascii_lowercase();
        let b_low = sock.bone_name.to_ascii_lowercase();
        if s_low.contains("weapon")
            && !s_low.contains("left")
            && !s_low.starts_with("l_")
            && !b_low.contains("left")
            && !b_low.starts_with("l_")
            && let Some(rel) = sanitized_socket_placement(sock)
            && let Some(world) =
                socket_world_affine(skeleton, pose, world_placement, &sock.bone_name, &rel)
        {
            return Some(world);
        }
    }

    // Priority 3: direct right-hand weapon / hand bone on the skeleton.
    for &bone_name in PODIUM_WEAPON_BONE_NAMES {
        if let Some(world) = bone_world_affine(skeleton, pose, world_placement, bone_name) {
            return Some(world);
        }
    }

    None
}

/// Resolves the world-space [`Affine`] of the hero's right-hand weapon socket with an optional
/// weapon-hold local offset (`weapon_local_offset.then(&socket_world)`, `UNVERIFIED` host
/// attachment pose).
#[allow(dead_code)]
pub(super) fn resolve_hero_weapon_socket_with_offset(
    skeleton: &Skeleton,
    pose: &Pose,
    sockets: &[SkeletalSocket],
    world_placement: &Affine,
    weapon_local_offset: Option<&Placement>,
) -> Option<Affine> {
    let socket_world =
        resolve_hero_weapon_socket_affine(skeleton, pose, sockets, world_placement)?;
    match weapon_local_offset {
        Some(local) => {
            let local_affine = local.affine()?;
            let composed = local_affine.then(&socket_world);
            composed.is_finite().then_some(composed)
        }
        None => Some(socket_world),
    }
}

/// Resolves the live world-space 4x4 column-major transform matrix (`Mat4::cols`) for attaching a
/// held podium weapon to the hero's right hand (`UNVERIFIED` host attachment pose).
#[allow(dead_code)]
pub(super) fn resolve_hero_weapon_socket_matrix(
    skeleton: &Skeleton,
    pose: &Pose,
    sockets: &[SkeletalSocket],
    world_placement: &Affine,
) -> Option<[[f32; 4]; 4]> {
    let affine = resolve_hero_weapon_socket_affine(skeleton, pose, sockets, world_placement)?;
    let mat = affine.to_engine();
    mat.is_finite().then_some(mat.cols)
}

fn mesh_bind_shadow_bounds(mesh: &ow_assets::skeletal::SkeletalMesh) -> ([f32; 2], f32) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for v in &mesh.vertices {
        if !v.position.iter().all(|c| c.is_finite()) {
            continue;
        }
        for k in 0..3 {
            lo[k] = lo[k].min(v.position[k]);
            hi[k] = hi[k].max(v.position[k]);
        }
    }
    let hx = if lo[0].is_finite() && hi[0].is_finite() && hi[0] > lo[0] {
        (hi[0] - lo[0]) * 0.5
    } else {
        PODIUM_SHADOW_DEFAULT_RADIUS_UU
    };
    let hy = if lo[1].is_finite() && hi[1].is_finite() && hi[1] > lo[1] {
        (hi[1] - lo[1]) * 0.5
    } else {
        PODIUM_SHADOW_DEFAULT_RADIUS_UU
    };
    let h = if lo[2].is_finite() && hi[2].is_finite() && hi[2] > lo[2] {
        (hi[2] - lo[2]).clamp(60.0, 260.0)
    } else {
        170.0
    };
    ([hx, hy], h)
}

// ------------------------------------------------------------------------------------------------
// Grounded Podium Contact Shadow (WC-10; UNVERIFIED host presentation)
// ------------------------------------------------------------------------------------------------

/// Small vertical lift (uu) above the Pandoran podium dirt so the radial contact shadow disc stays
/// free of Z-fighting on gently sloped terrain (`UNVERIFIED` host calibration).
pub(super) const PODIUM_SHADOW_Z_LIFT_UU: f32 = 1.25;
/// Minimum contact shadow semi-axis radius in UE3 uu (`UNVERIFIED` host calibration).
pub(super) const PODIUM_SHADOW_MIN_RADIUS_UU: f32 = 20.0;
/// Maximum contact shadow semi-axis radius in UE3 uu (`UNVERIFIED` host calibration).
pub(super) const PODIUM_SHADOW_MAX_RADIUS_UU: f32 = 64.0;
/// Default humanoid contact shadow radius in UE3 uu when mesh extents are unavailable (`UNVERIFIED`).
pub(super) const PODIUM_SHADOW_DEFAULT_RADIUS_UU: f32 = 28.0;
/// Peak center darkening opacity for the grounded podium contact shadow (`UNVERIFIED`).
pub(super) const PODIUM_SHADOW_DEFAULT_OPACITY: f32 = 0.62;
/// Warm dark Pandoran-dirt tint for the grounded podium contact shadow (`UNVERIFIED`).
pub(super) const PODIUM_SHADOW_COLOR_RGB: [f32; 3] = [0.015, 0.012, 0.010];

/// Soft radial contact shadow descriptor anchored directly beneath the active Vault Hunter's
/// grounded feet on the `Menumap` podium (`Podium` mode only; strictly suppressed in `Hologram`
/// ECHO/New-U mode; `UNVERIFIED` host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PodiumContactShadow {
    /// World-space center `[x, y, z]` of the shadow disc (`z = podium_ground_z + lift`).
    pub(super) center: [f32; 3],
    /// Grounded podium surface elevation `Z` matching the hero's boots (uu).
    pub(super) podium_ground_z: f32,
    /// Unit horizontal elongation axis `[dx, dy]` pointing away from the primary key light / sun.
    pub(super) dir_xy: [f32; 2],
    /// Semi-major radius along `dir_xy` in UE3 uu.
    pub(super) radius_major_uu: f32,
    /// Semi-minor radius perpendicular to `dir_xy` in UE3 uu.
    pub(super) radius_minor_uu: f32,
    /// Peak center opacity in `0.0..=0.85`.
    pub(super) opacity: f32,
    /// Linear RGB shadow darkening colour.
    pub(super) color_rgb: [f32; 3],
}

impl PodiumContactShadow {
    /// Builds a grounded contact shadow descriptor directly beneath `grounded_feet_pos` (boots Z),
    /// returning `None` if `grounded_feet_pos` contains any non-finite coordinate (`UNVERIFIED`).
    pub(super) fn for_podium_feet(
        grounded_feet_pos: [f32; 3],
        sun_direction: [f32; 3],
        half_extent_xy: [f32; 2],
        hero_height_uu: f32,
    ) -> Option<Self> {
        if !grounded_feet_pos.iter().all(|c| c.is_finite()) {
            return None;
        }
        let hx = if half_extent_xy[0].is_finite() && half_extent_xy[0] > 0.0 {
            half_extent_xy[0]
        } else {
            PODIUM_SHADOW_DEFAULT_RADIUS_UU
        };
        let hy = if half_extent_xy[1].is_finite() && half_extent_xy[1] > 0.0 {
            half_extent_xy[1]
        } else {
            PODIUM_SHADOW_DEFAULT_RADIUS_UU
        };
        let base_radius = ((hx + hy) * 0.55)
            .clamp(PODIUM_SHADOW_MIN_RADIUS_UU, PODIUM_SHADOW_MAX_RADIUS_UU * 0.72);
        let safe_height = if hero_height_uu.is_finite() && hero_height_uu > 0.0 {
            hero_height_uu.clamp(60.0, 260.0)
        } else {
            170.0
        };

        let sun_ok = sun_direction.iter().all(|c| c.is_finite());
        let (dx, dy, stretch_uu) = if sun_ok {
            let sx = f64::from(sun_direction[0]);
            let sy = f64::from(sun_direction[1]);
            let sz = f64::from(sun_direction[2]);
            let horiz = sqrt_f64(sx * sx + sy * sy);
            if horiz > 1e-6 && sz > 0.05 {
                let reach = (horiz / sz).min(1.4) as f32;
                let extra = (safe_height * reach * 0.14).clamp(0.0, 22.0);
                ((-sx / horiz) as f32, (-sy / horiz) as f32, extra)
            } else {
                (1.0f32, 0.0f32, 0.0f32)
            }
        } else {
            (1.0f32, 0.0f32, 0.0f32)
        };

        // Keep the dark contact core tightly anchored beneath the hero's boots while gently
        // elongating the outer penumbra away from the key light.
        let shift_uu = (stretch_uu * 0.35).min(10.0);
        let radius_major_uu =
            (base_radius + stretch_uu * 0.65).clamp(PODIUM_SHADOW_MIN_RADIUS_UU, PODIUM_SHADOW_MAX_RADIUS_UU);
        let radius_minor_uu =
            (base_radius * 0.92).clamp(PODIUM_SHADOW_MIN_RADIUS_UU, PODIUM_SHADOW_MAX_RADIUS_UU);
        let podium_ground_z = grounded_feet_pos[2];
        let center = [
            grounded_feet_pos[0] + dx * shift_uu,
            grounded_feet_pos[1] + dy * shift_uu,
            podium_ground_z + PODIUM_SHADOW_Z_LIFT_UU,
        ];
        if !center.iter().all(|c| c.is_finite()) {
            return None;
        }
        Some(Self {
            center,
            podium_ground_z,
            dir_xy: [dx, dy],
            radius_major_uu,
            radius_minor_uu,
            opacity: PODIUM_SHADOW_DEFAULT_OPACITY,
            color_rgb: PODIUM_SHADOW_COLOR_RGB,
        })
    }

    /// Builds a grounded contact shadow descriptor directly beneath `grounded_feet_pos` (boots Z),
    /// scaling hero footprint extents by `scale_xy` and `scale_z` (`DrawScale` * `DrawScale3D` *
    /// `SkeletalMeshComponent.Scale`), returning `None` if `grounded_feet_pos` contains any
    /// non-finite coordinate (`UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn for_podium_feet_scaled(
        grounded_feet_pos: [f32; 3],
        sun_direction: [f32; 3],
        half_extent_xy: [f32; 2],
        hero_height_uu: f32,
        scale_xy: [f32; 2],
        scale_z: f32,
    ) -> Option<Self> {
        let sx = if scale_xy[0].is_finite() && scale_xy[0] > 0.0 {
            scale_xy[0].clamp(0.25, 4.0)
        } else {
            1.0
        };
        let sy = if scale_xy[1].is_finite() && scale_xy[1] > 0.0 {
            scale_xy[1].clamp(0.25, 4.0)
        } else {
            1.0
        };
        let sz = if scale_z.is_finite() && scale_z > 0.0 {
            scale_z.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let scaled_xy = [
            if half_extent_xy[0].is_finite() && half_extent_xy[0] > 0.0 {
                half_extent_xy[0] * sx
            } else {
                PODIUM_SHADOW_DEFAULT_RADIUS_UU * sx
            },
            if half_extent_xy[1].is_finite() && half_extent_xy[1] > 0.0 {
                half_extent_xy[1] * sy
            } else {
                PODIUM_SHADOW_DEFAULT_RADIUS_UU * sy
            },
        ];
        let scaled_h = if hero_height_uu.is_finite() && hero_height_uu > 0.0 {
            hero_height_uu * sz
        } else {
            170.0 * sz
        };
        Self::for_podium_feet(grounded_feet_pos, sun_direction, scaled_xy, scaled_h)
    }

    /// Mode-gated helper: returns `Some(shadow)` in `Podium` mode (`hologram == false`) and
    /// strictly returns `None` in `Hologram` / ECHO-menu mode (`hologram == true`).
    #[allow(dead_code)]
    pub(super) fn for_draw_mode(
        hologram: bool,
        grounded_feet_pos: [f32; 3],
        sun_direction: [f32; 3],
        half_extent_xy: [f32; 2],
        hero_height_uu: f32,
    ) -> Option<Self> {
        if hologram {
            return None;
        }
        Self::for_podium_feet(grounded_feet_pos, sun_direction, half_extent_xy, hero_height_uu)
    }

    /// True when every coordinate, radius, and opacity is finite and physically positive.
    pub(super) fn is_valid(&self) -> bool {
        self.center.iter().all(|c| c.is_finite())
            && self.podium_ground_z.is_finite()
            && self.dir_xy.iter().all(|c| c.is_finite())
            && self.color_rgb.iter().all(|c| c.is_finite())
            && self.radius_major_uu.is_finite()
            && self.radius_major_uu > 0.0
            && self.radius_minor_uu.is_finite()
            && self.radius_minor_uu > 0.0
            && self.opacity.is_finite()
            && self.opacity > 0.0
            && self.opacity <= 0.85
    }

    /// Builds the four world-space horizontal quad vertices `[x, y, z, u, v]` (`u, v` in `[-1, 1]`)
    /// lying flat on `z = self.center[2]` directly under the Vault Hunter's boots.
    pub(super) fn quad_vertices(&self) -> [[f32; 5]; 4] {
        let len_sq = f64::from(self.dir_xy[0]) * f64::from(self.dir_xy[0])
            + f64::from(self.dir_xy[1]) * f64::from(self.dir_xy[1]);
        let (dx, dy) = if len_sq > 1e-8 && len_sq.is_finite() {
            let inv = 1.0 / sqrt_f64(len_sq);
            (f64::from(self.dir_xy[0]) * inv, f64::from(self.dir_xy[1]) * inv)
        } else {
            (1.0, 0.0)
        };
        let minor = [-dy, dx];
        let safe_maj = if self.radius_major_uu.is_finite() {
            self.radius_major_uu
        } else {
            PODIUM_SHADOW_DEFAULT_RADIUS_UU
        };
        let safe_min = if self.radius_minor_uu.is_finite() {
            self.radius_minor_uu
        } else {
            PODIUM_SHADOW_DEFAULT_RADIUS_UU
        };
        let r_maj = f64::from(safe_maj.clamp(PODIUM_SHADOW_MIN_RADIUS_UU, PODIUM_SHADOW_MAX_RADIUS_UU));
        let r_min = f64::from(safe_min.clamp(PODIUM_SHADOW_MIN_RADIUS_UU, PODIUM_SHADOW_MAX_RADIUS_UU));
        let cx = if self.center[0].is_finite() { f64::from(self.center[0]) } else { 0.0 };
        let cy = if self.center[1].is_finite() { f64::from(self.center[1]) } else { 0.0 };
        let cz = if self.center[2].is_finite() { self.center[2] } else { 0.0 };
        let corners = [(-1.0f64, -1.0f64), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        corners.map(|(u, v)| {
            [
                (cx + dx * (u * r_maj) + minor[0] * (v * r_min)) as f32,
                (cy + dy * (u * r_maj) + minor[1] * (v * r_min)) as f32,
                cz,
                u as f32,
                v as f32,
            ]
        })
    }

    /// Converts this podium contact shadow into a [`GroundShadowVisual`] compatible with
    /// [`crate::vfx::VfxRenderer`] (`UNVERIFIED` host presentation).
    #[allow(dead_code)]
    pub(super) fn to_ground_shadow_visual(&self) -> GroundShadowVisual {
        GroundShadowVisual {
            center: self.center,
            dir_xy: self.dir_xy,
            radius_major_uu: self.radius_major_uu,
            radius_minor_uu: self.radius_minor_uu,
            color_rgb: self.color_rgb,
            opacity: self.opacity,
        }
    }
}

const PODIUM_SHADOW_UNIFORM_BYTES: u64 = 80;
const PODIUM_SHADOW_VERTEX_BYTES: u64 = 20;

const PODIUM_SHADOW_SHADER: &str = r#"
struct ShadowUniform {
    view_proj: mat4x4<f32>,
    color_opacity: vec4<f32>,
};

@group(0) @binding(0) var<uniform> shadow: ShadowUniform;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_shadow(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = shadow.view_proj * vec4<f32>(v.position, 1.0);
    // Gentle reverse-Z camera-pull bias (matching VFX ground shadows) so the podium disc never
    // Z-fights with undulating Pandoran dirt while retaining Greater depth testing (UNVERIFIED).
    if (out.clip.w > 2.0) {
        out.clip.z = out.clip.z * (1.0 + min(0.018, 8.0 / out.clip.w));
    }
    out.uv = v.uv;
    return out;
}

@fragment
fn fs_shadow(in: VertexOut) -> @location(0) vec4<f32> {
    let r2 = dot(in.uv, in.uv);
    if (r2 >= 1.0) {
        discard;
    }
    let r = sqrt(r2);
    // Dual-layer radial contact shadow: crisp dark umbra beneath boots + silky penumbra feather
    // with zero visible quad edges (UNVERIFIED host calibration).
    let umbra = exp(-r2 * 5.5) * 0.62;
    let penumbra = (1.0 - smoothstep(0.16, 1.0, r)) * 0.56;
    let edge_fade = 1.0 - smoothstep(0.72, 1.0, r);
    let shape = clamp(umbra + penumbra, 0.0, 1.0) * edge_fade;
    let alpha = clamp(shape * shadow.color_opacity.w, 0.0, 0.85);
    if (alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(shadow.color_opacity.rgb, alpha);
}
"#;

/// Lazy, self-contained alpha-blended GPU render pass that draws the grounded radial contact shadow
/// quad beneath the Vault Hunter on the `Menumap` podium (`UNVERIFIED` host presentation).
pub(super) struct PodiumContactShadowPass {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
}

impl PodiumContactShadowPass {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("podium contact shadow shader"),
            source: wgpu::ShaderSource::Wgsl(PODIUM_SHADOW_SHADER.into()),
        });
        let bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("podium contact shadow uniform layout"),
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
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("podium contact shadow uniform"),
            size: PODIUM_SHADOW_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("podium contact shadow bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("podium contact shadow pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let alpha_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("podium contact shadow pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: PODIUM_SHADOW_VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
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
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(alpha_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("podium contact shadow vertices"),
            size: 4 * PODIUM_SHADOW_VERTEX_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let indices: [u16; 6] = [0, 1, 2, 0, 2, 3];
        let mut idx_bytes = Vec::with_capacity(indices.len() * 2);
        for idx in indices {
            idx_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("podium contact shadow indices"),
            contents: &idx_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });

        Self {
            format,
            pipeline,
            uniform_buffer,
            bind_group,
            vertex_buffer,
            index_buffer,
        }
    }

    fn upload(&self, queue: &wgpu::Queue, vp: &Mat4, shadow: &PodiumContactShadow) {
        if !shadow.is_valid() || !vp.cols.iter().flatten().all(|v| v.is_finite()) {
            return;
        }
        let mut u_bytes = Vec::with_capacity(PODIUM_SHADOW_UNIFORM_BYTES as usize);
        for col in &vp.cols {
            for &v in col {
                u_bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        for v in [
            shadow.color_rgb[0].clamp(0.0, 1.0),
            shadow.color_rgb[1].clamp(0.0, 1.0),
            shadow.color_rgb[2].clamp(0.0, 1.0),
            shadow.opacity.clamp(0.0, 0.85),
        ] {
            u_bytes.extend_from_slice(&v.to_le_bytes());
        }
        debug_assert_eq!(u_bytes.len(), PODIUM_SHADOW_UNIFORM_BYTES as usize);
        queue.write_buffer(&self.uniform_buffer, 0, &u_bytes);

        let verts = shadow.quad_vertices();
        let mut v_bytes = Vec::with_capacity((4 * PODIUM_SHADOW_VERTEX_BYTES) as usize);
        for vert in &verts {
            for &c in vert {
                v_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        debug_assert_eq!(v_bytes.len(), (4 * PODIUM_SHADOW_VERTEX_BYTES) as usize);
        queue.write_buffer(&self.vertex_buffer, 0, &v_bytes);
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..6, 0, 0..1);
    }
}

// ------------------------------------------------------------------------------------------------
// Smooth Menumap Dolly Camera Transitions (`MenumapCameraRig`, WC-10 / P5-02B)
// ------------------------------------------------------------------------------------------------

/// Confirmed in running `Borderlands2.exe` (`bl-sdk` 2026-12-13 `menumap` capture,
/// `docs/verification/WAVE_DE_REALGAME_PARITY.md`): live `CameraActor_2` upward pitch
/// (`+11.25 deg` = `2048` UE3 rotator units).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_PITCH_RU: i32 = 2048;
/// Confirmed in running `Borderlands2.exe` (`bl-sdk` 2026-12-13 `menumap` capture):
/// live `CameraActor_2` yaw (`+112.5 deg` = `20480` UE3 rotator units).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_YAW_RU: i32 = 20480;
/// Confirmed in running `Borderlands2.exe` (`bl-sdk` 2026-12-13 `menumap` capture):
/// live `CameraActor_2` roll (`0.0 deg` = `0` UE3 rotator units).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_ROLL_RU: i32 = 0;
/// Confirmed live `CameraActor_2` upward pitch in degrees (`2048 * 360 / 65536 = 11.25 deg`).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_PITCH_DEG: f64 = 11.25;
/// Confirmed live `CameraActor_2` yaw in degrees (`20480 * 360 / 65536 = 112.5 deg`).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_YAW_DEG: f64 = 112.5;
/// Confirmed live `CameraActor_2` horizontal FOV in degrees (`90.0 deg`; `58.7155 deg` vertical
/// at 16:9).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_FOV_DEG: f64 = 90.0;
/// Confirmed live `CameraActor_2` horizontal distance from `PlayerStandIn_2` in UE3 uu
/// (post-Matinee pullback from static ~114 uu pre-Matinee `Menumap.upk` placement).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU: f64 = 184.395;
/// Confirmed live `CameraActor_2` vertical offset above `PlayerStandIn_2.Location.Z` in UE3 uu
/// (`+7.994 uu`).
#[allow(dead_code)]
pub(super) const MENUMAP_LIVE_CAMERA_Z_OFFSET_UU: f64 = 7.994;

/// Default smooth cubic ease-out dolly transition duration between `Menumap` front-end views
/// (`UNVERIFIED` host cinematic camera calibration).
#[allow(dead_code)]
pub(super) const MENUMAP_DOLLY_DURATION_SECS: f32 = 0.55;
/// Maximum idle handheld camera breathing translation radius in UE3 uu (`UNVERIFIED`).
#[allow(dead_code)]
pub(super) const MENUMAP_SWAY_MAX_UU: f32 = 0.60;
/// Maximum idle handheld camera breathing angular sway in degrees (`UNVERIFIED`).
#[allow(dead_code)]
pub(super) const MENUMAP_SWAY_MAX_DEG: f32 = 0.15;
/// Idle delay (seconds) before `WillowSeqAct_InterpMenu_0` begins its automatic 360° orbital pan
/// around `InterpActor_0` (`IdleTime = 20.0` in `Menumap.upk`).
pub(super) const MENUMAP_ORBIT_IDLE_DELAY_SECS: f64 = 20.0;
/// Automatic orbit angular velocity (deg/s) matching `WillowSeqAct_InterpMenu_0` (`AutoPlayRate = 0.5`
/// over 30 s -> 60 s full 360° revolution = `6.0 deg/s`; `UNVERIFIED` live).
pub(super) const MENUMAP_ORBIT_AUTO_DEG_PER_SEC: f64 = 6.0;
/// Maximum clamped pitch offset (degrees) during idle or manual `Menumap` orbital camera pan.
pub(super) const MENUMAP_ORBIT_PITCH_MAX_DEG: f64 = 7.0;

const MENUMAP_FOV_MIN_DEG: f64 = 25.0;
const MENUMAP_FOV_MAX_DEG: f64 = 120.0;
const MENUMAP_DEFAULT_FOV_DEG: f64 = MENUMAP_LIVE_CAMERA_FOV_DEG;
const MENUMAP_SWAY_CLOCK_WRAP_SECS: f64 = 10_000.0;
const MENUMAP_SWAY_MAX_STEP_SECS: f64 = 10.0;
const MENUMAP_ROTATOR_UNITS_PER_DEG: f64 = 65536.0 / 360.0;

/// Front-end `Menumap` camera framing destinations driven by [`MenumapCameraRig`].
///
/// Verification status (`AGENTS.md` rule 7):
/// - [`MenumapCameraView::TitleMain`]: live-confirmed in running `Borderlands2.exe` (`bl-sdk`
///   2026-12-13 `menumap` capture: `CameraActor_2` `Pitch = +11.25 deg / 2048 RU`,
///   `Yaw = +112.5 deg / 20480 RU`, `Roll = 0 deg`, `FOV = 90.0 deg` horizontal, `184.395 uu`
///   horizontal distance from `PlayerStandIn_2`, `Z = stand_in.z + 7.994 uu`).
/// - [`MenumapCameraView::CharacterSelect`], [`MenumapCameraView::SelectClassCloseUp`],
///   [`MenumapCameraView::Options`], [`MenumapCameraView::ContinueStart`], and
///   [`MenumapCameraView::Lobby`]: **`UNVERIFIED`** host presets (not captured in the 2026-12-13
///   real-game probe).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(super) enum MenumapCameraView {
    /// Default Main / Title Menu framing honoring live BL2 `CameraActor_2` (`+11.25 deg` pitch,
    /// `+112.5 deg` yaw, `90.0 deg` horizontal FOV, `184.395 uu` horiz distance).
    #[default]
    TitleMain,
    /// Select Character carousel framing pulled slightly closer with subtle heroic orbit
    /// (`UNVERIFIED` — not captured in real BL2).
    CharacterSelect,
    /// Close-up inspection framing highlighting the selected Vault Hunter's face & upper armor
    /// (`UNVERIFIED` — not captured in real BL2).
    SelectClassCloseUp,
    /// Options screen framing panning gently right with slightly wider FOV beside the UI list
    /// (`UNVERIFIED` — not captured in real BL2).
    Options,
    /// Continue / New Game push-in dolly framing toward the hero before entering live play
    /// (`UNVERIFIED` — not captured in real BL2).
    ContinueStart,
    /// Co-op lobby wide framing covering primary `PlayerStandIn_2` plus secondary lobby stand-ins
    /// `PlayerStandIn_0/1/3` (`UNVERIFIED` — not captured in real BL2).
    Lobby,
}

impl MenumapCameraView {
    #[allow(dead_code)]
    pub(super) const ALL: [MenumapCameraView; 6] = [
        MenumapCameraView::TitleMain,
        MenumapCameraView::CharacterSelect,
        MenumapCameraView::SelectClassCloseUp,
        MenumapCameraView::Options,
        MenumapCameraView::ContinueStart,
        MenumapCameraView::Lobby,
    ];

    /// True iff this view's framing parameters are confirmed in the running original game.
    #[allow(dead_code)]
    pub(super) const fn is_realgame_confirmed(self) -> bool {
        matches!(self, MenumapCameraView::TitleMain)
    }

    /// Maps a [`FrontEndPage`] (plus whether the user is in a close-up class inspection) to its
    /// corresponding [`MenumapCameraView`].
    #[allow(dead_code)]
    pub(super) const fn from_front_end_page(page: FrontEndPage, class_close_up: bool) -> Self {
        Self::from_front_end_state(page, class_close_up, false)
    }

    /// Maps a [`FrontEndPage`], close-up class inspection flag, and co-op lobby flag to its
    /// corresponding [`MenumapCameraView`].
    #[allow(dead_code)]
    pub(super) const fn from_front_end_state(
        page: FrontEndPage,
        class_close_up: bool,
        lobby_open: bool,
    ) -> Self {
        if lobby_open {
            return MenumapCameraView::Lobby;
        }
        match page {
            FrontEndPage::Main => MenumapCameraView::TitleMain,
            FrontEndPage::SelectCharacter => {
                if class_close_up {
                    MenumapCameraView::SelectClassCloseUp
                } else {
                    MenumapCameraView::CharacterSelect
                }
            }
            FrontEndPage::Options => MenumapCameraView::Options,
            FrontEndPage::NetworkOptions
            | FrontEndPage::Extras
            | FrontEndPage::Mods => MenumapCameraView::TitleMain,
        }
    }
}

/// Sanitized internal double-precision camera anchor `(eye, target, fov_deg, rotation)` used as
/// endpoints for [`MenumapCameraRig`] interpolation.
///
/// When `rotation` is `Some(rot)`, [`Self::resolved_rotation`] preserves that exact UE3 `Rotator`
/// (such as real BL2's live `CameraActor_2` `+11.25 deg / 2048 RU` pitch and `+112.5 deg / 20480 RU`
/// yaw) instead of flattening the camera onto a chest look-at line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MenumapCameraAnchor {
    pub(super) eye: [f64; 3],
    pub(super) target: [f64; 3],
    pub(super) fov_deg: f64,
    pub(super) rotation: Option<Rotator>,
}

impl MenumapCameraAnchor {
    #[allow(dead_code)]
    pub(super) fn new(eye: [f32; 3], target: [f32; 3], fov_deg: f32) -> Self {
        Self::from_f64_with_rotation(
            [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])],
            [
                f64::from(target[0]),
                f64::from(target[1]),
                f64::from(target[2]),
            ],
            None,
            f64::from(fov_deg),
        )
    }

    #[allow(dead_code)]
    pub(super) fn with_rotation(
        eye: [f32; 3],
        target: [f32; 3],
        rotation: Rotator,
        fov_deg: f32,
    ) -> Self {
        Self::from_f64_with_rotation(
            [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])],
            [
                f64::from(target[0]),
                f64::from(target[1]),
                f64::from(target[2]),
            ],
            Some(frame::normalize(rotation)),
            f64::from(fov_deg),
        )
    }

    #[allow(dead_code)]
    fn from_f64(eye: [f64; 3], target: [f64; 3], fov_deg: f64) -> Self {
        Self::from_f64_with_rotation(eye, target, None, fov_deg)
    }

    fn from_f64_with_rotation(
        eye: [f64; 3],
        target: [f64; 3],
        rotation: Option<Rotator>,
        fov_deg: f64,
    ) -> Self {
        let safe_v3 = |v: [f64; 3], fb: [f64; 3]| -> [f64; 3] {
            [
                if v[0].is_finite() { v[0] } else { fb[0] },
                if v[1].is_finite() { v[1] } else { fb[1] },
                if v[2].is_finite() { v[2] } else { fb[2] },
            ]
        };
        let safe_eye = safe_v3(eye, [-MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU, 0.0, 94.0]);
        let mut safe_target = safe_v3(target, [0.0, 0.0, 92.0]);
        let dx = safe_target[0] - safe_eye[0];
        let dy = safe_target[1] - safe_eye[1];
        let dz = safe_target[2] - safe_eye[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() || dist_sq < 1e-6 {
            safe_target = [safe_eye[0] + 100.0, safe_eye[1], safe_eye[2]];
        }
        let safe_fov = if fov_deg.is_finite() {
            fov_deg.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG)
        } else {
            MENUMAP_DEFAULT_FOV_DEG
        };
        Self {
            eye: safe_eye,
            target: safe_target,
            fov_deg: safe_fov,
            rotation: rotation.map(frame::normalize),
        }
    }

    pub(super) fn resolved_rotation(&self) -> Rotator {
        self.rotation
            .map(frame::normalize)
            .unwrap_or_else(|| menumap_look_rotator(self.eye, self.target))
    }

    fn lerp(a: Self, b: Self, t: f64) -> Self {
        let u = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
        let inv = 1.0 - u;
        let rot = if a.rotation.is_some() || b.rotation.is_some() {
            Some(menumap_lerp_rotator_shortest(
                a.resolved_rotation(),
                b.resolved_rotation(),
                u,
            ))
        } else {
            None
        };
        Self::from_f64_with_rotation(
            [
                a.eye[0] * inv + b.eye[0] * u,
                a.eye[1] * inv + b.eye[1] * u,
                a.eye[2] * inv + b.eye[2] * u,
            ],
            [
                a.target[0] * inv + b.target[0] * u,
                a.target[1] * inv + b.target[1] * u,
                a.target[2] * inv + b.target[2] * u,
            ],
            rot,
            a.fov_deg * inv + b.fov_deg * u,
        )
    }
}

/// Finite, NaN-safe evaluated camera pose returned by [`MenumapCameraRig`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MenumapCameraPose {
    pub(super) eye: [f32; 3],
    pub(super) target: [f32; 3],
    pub(super) fov_deg: f32,
    pub(super) rotation: Rotator,
}

impl MenumapCameraPose {
    #[allow(dead_code)]
    pub(super) fn is_finite(&self) -> bool {
        self.eye.iter().all(|c| c.is_finite())
            && self.target.iter().all(|c| c.is_finite())
            && self.fov_deg.is_finite()
            && self.fov_deg >= MENUMAP_FOV_MIN_DEG as f32
            && self.fov_deg <= MENUMAP_FOV_MAX_DEG as f32
    }

    #[allow(dead_code)]
    pub(super) fn pitch_deg(&self) -> f64 {
        f64::from(frame::normalize_axis(self.rotation.pitch)) / MENUMAP_ROTATOR_UNITS_PER_DEG
    }

    #[allow(dead_code)]
    pub(super) fn yaw_deg(&self) -> f64 {
        f64::from(frame::normalize_axis(self.rotation.yaw)) / MENUMAP_ROTATOR_UNITS_PER_DEG
    }

    #[allow(dead_code)]
    pub(super) fn roll_deg(&self) -> f64 {
        f64::from(frame::normalize_axis(self.rotation.roll)) / MENUMAP_ROTATOR_UNITS_PER_DEG
    }

    /// Converts this rig pose into a [`ViewPose`] ready for `PlayWorld` / `PlayDrawer`.
    #[allow(dead_code)]
    pub(super) fn to_view_pose(&self) -> ViewPose {
        ViewPose {
            eye: self.eye,
            rotation: self.rotation,
            fly: false,
        }
    }
}

/// Ease-out cubic curve `1 - (1 - t)^3` clamped safely to `0.0..=1.0` (returns `1.0` on non-finite
/// input; `UNVERIFIED` host camera interpolation curve).
pub(super) fn menumap_ease_out_cubic(t: f64) -> f64 {
    if !t.is_finite() {
        return 1.0;
    }
    let u = t.clamp(0.0, 1.0);
    let inv = 1.0 - u;
    1.0 - inv * inv * inv
}

fn menumap_deg_to_rotator_units(deg: f64) -> i32 {
    if !deg.is_finite() {
        return 0;
    }
    trunc_i64_wrap_i32(round_half_even(deg * MENUMAP_ROTATOR_UNITS_PER_DEG))
}

fn menumap_lerp_rotator_shortest(a: Rotator, b: Rotator, t: f64) -> Rotator {
    let u = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    let na = frame::normalize(a);
    let nb = frame::normalize(b);
    let dp = f64::from(frame::normalize_axis(nb.pitch.wrapping_sub(na.pitch)));
    let dy = f64::from(frame::normalize_axis(nb.yaw.wrapping_sub(na.yaw)));
    let dr = f64::from(frame::normalize_axis(nb.roll.wrapping_sub(na.roll)));
    frame::normalize(Rotator::new(
        na.pitch
            .wrapping_add(trunc_i64_wrap_i32(round_half_even(dp * u))),
        na.yaw
            .wrapping_add(trunc_i64_wrap_i32(round_half_even(dy * u))),
        na.roll
            .wrapping_add(trunc_i64_wrap_i32(round_half_even(dr * u))),
    ))
}

fn menumap_look_rotator(eye: [f64; 3], target: [f64; 3]) -> Rotator {
    let dx = target[0] - eye[0];
    let dy = target[1] - eye[1];
    let dz = target[2] - eye[2];
    let horiz = sqrt_f64(dx * dx + dy * dy);
    if !horiz.is_finite() || (horiz <= 1e-8 && dz.abs() <= 1e-8) {
        return Rotator::default();
    }
    let yaw_deg = atan2_f64(dy, dx) * (180.0 / std::f64::consts::PI);
    let pitch_deg = atan2_f64(dz, horiz) * (180.0 / std::f64::consts::PI);
    frame::normalize(Rotator::new(
        menumap_deg_to_rotator_units(pitch_deg),
        menumap_deg_to_rotator_units(yaw_deg),
        0,
    ))
}

fn menumap_target_along_rotator(eye: [f64; 3], rot: Rotator, horiz_dist: f64) -> [f64; 3] {
    let fwd = rotator_axes(rot)[0];
    let safe_horiz = if horiz_dist.is_finite() && horiz_dist > 1.0 {
        horiz_dist
    } else {
        MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU
    };
    let fwd_horiz = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
    let ray_dist = if fwd_horiz.is_finite() && fwd_horiz > 0.25 {
        safe_horiz / fwd_horiz
    } else {
        safe_horiz
    };
    [
        eye[0] + fwd[0] * ray_dist,
        eye[1] + fwd[1] * ray_dist,
        eye[2] + fwd[2] * ray_dist,
    ]
}

fn build_parametric_menumap_presets_with_lobby(
    base_eye_in: [f64; 3],
    stand_in_feet_in: [f64; 3],
    base_fov_in: f64,
    base_rot_override: Option<Rotator>,
    lobby_stand_ins: &[crate::pause_movie::MenuStandInSlot],
) -> BTreeMap<MenumapCameraView, MenumapCameraAnchor> {
    let safe_v3 = |v: [f64; 3], fb: [f64; 3]| -> [f64; 3] {
        [
            if v[0].is_finite() { v[0] } else { fb[0] },
            if v[1].is_finite() { v[1] } else { fb[1] },
            if v[2].is_finite() { v[2] } else { fb[2] },
        ]
    };
    let feet = safe_v3(stand_in_feet_in, [0.0, 0.0, 0.0]);
    let stand_in_actor_z = feet[2] + f64::from(MAYA_STANDIN_MESH_OFFSET_Z);
    let mut base_eye = safe_v3(
        base_eye_in,
        [
            feet[0] - MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
            feet[1],
            stand_in_actor_z + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
        ],
    );
    let base_fov = if base_fov_in.is_finite() {
        base_fov_in.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG)
    } else {
        MENUMAP_DEFAULT_FOV_DEG
    };

    let chest_target = [feet[0], feet[1], feet[2] + 92.0];
    let mut rel_x = base_eye[0] - chest_target[0];
    let mut rel_y = base_eye[1] - chest_target[1];
    let mut rel_z = base_eye[2] - chest_target[2];
    let horiz = sqrt_f64(rel_x * rel_x + rel_y * rel_y);
    if !horiz.is_finite() || horiz < 12.0 {
        rel_x = -MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU;
        rel_y = 0.0;
        rel_z = (stand_in_actor_z + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU) - chest_target[2];
        base_eye = [
            chest_target[0] + rel_x,
            chest_target[1] + rel_y,
            chest_target[2] + rel_z,
        ];
    }
    let eff_horiz = sqrt_f64(rel_x * rel_x + rel_y * rel_y).max(1.0);
    // Horizontal camera forward (eye -> hero) and horizontal right in UE3 (+X fwd, +Y right, +Z up).
    let fwd_x = -rel_x / eff_horiz;
    let fwd_y = -rel_y / eff_horiz;
    let right_x = -fwd_y;
    let right_y = fwd_x;

    // Live-confirmed `TitleMain` orientation: preserve the caller/stage camera rotator verbatim
    // (real BL2 `CameraActor_2`: `Pitch = +11.25 deg / 2048 RU`, `Yaw = +112.5 deg / 20480 RU`,
    // `Roll = 0`), or default to the confirmed `+11.25 deg` upward framing pitch along the yaw
    // facing the primary stand-in when no explicit rotation was supplied.
    let title_rot = match base_rot_override {
        Some(rot) => frame::normalize(rot),
        None => {
            let yaw_deg = atan2_f64(fwd_y, fwd_x) * (180.0 / std::f64::consts::PI);
            frame::normalize(Rotator::new(
                MENUMAP_LIVE_CAMERA_PITCH_RU,
                menumap_deg_to_rotator_units(yaw_deg),
                MENUMAP_LIVE_CAMERA_ROLL_RU,
            ))
        }
    };
    let title_target = menumap_target_along_rotator(base_eye, title_rot, eff_horiz);

    let orbit_eye = |scale: f64, yaw_deg: f64, z_bias: f64, lateral_right: f64| -> [f64; 3] {
        let rad = yaw_deg * (std::f64::consts::PI / 180.0);
        let (s, c) = (sin_f64(rad), cos_f64(rad));
        let ox = (rel_x * c - rel_y * s) * scale;
        let oy = (rel_x * s + rel_y * c) * scale;
        let oz = rel_z * scale + z_bias;
        [
            chest_target[0] + ox + right_x * lateral_right,
            chest_target[1] + oy + right_y * lateral_right,
            chest_target[2] + oz,
        ]
    };

    let mut presets = BTreeMap::new();
    // 1. TitleMain: LIVE-CONFIRMED 2026-12-13 real-game BL2 `CameraActor_2` framing.
    presets.insert(
        MenumapCameraView::TitleMain,
        MenumapCameraAnchor::from_f64_with_rotation(base_eye, title_target, Some(title_rot), base_fov),
    );

    // 2. CharacterSelect: UNVERIFIED host sub-view (closer orbit, slight pitch leveling).
    let char_eye = orbit_eye(0.86, 8.0, -4.0, 0.0);
    let char_rot = frame::normalize(Rotator::new(
        title_rot
            .pitch
            .wrapping_sub(menumap_deg_to_rotator_units(3.5)),
        title_rot
            .yaw
            .wrapping_add(menumap_deg_to_rotator_units(8.0)),
        title_rot.roll,
    ));
    let char_target = menumap_target_along_rotator(char_eye, char_rot, eff_horiz * 0.86);
    presets.insert(
        MenumapCameraView::CharacterSelect,
        MenumapCameraAnchor::from_f64_with_rotation(
            char_eye,
            char_target,
            Some(char_rot),
            base_fov - 4.0,
        ),
    );

    // 3. SelectClassCloseUp: UNVERIFIED host sub-view (portrait inspection of face & upper torso).
    let closeup_eye = orbit_eye(0.62, -6.0, 26.0, 0.0);
    let closeup_target = [feet[0], feet[1], feet[2] + 126.0];
    let closeup_rot = menumap_look_rotator(closeup_eye, closeup_target);
    presets.insert(
        MenumapCameraView::SelectClassCloseUp,
        MenumapCameraAnchor::from_f64_with_rotation(
            closeup_eye,
            closeup_target,
            Some(closeup_rot),
            base_fov - 16.0,
        ),
    );

    // 4. Options: UNVERIFIED host sub-view (gentle right pan & wider FOV keeping upward pitch).
    let options_eye = orbit_eye(1.08, 0.0, 2.0, 18.0);
    let options_rot = frame::normalize(Rotator::new(
        title_rot.pitch,
        title_rot
            .yaw
            .wrapping_add(menumap_deg_to_rotator_units(2.5)),
        title_rot.roll,
    ));
    let options_target = menumap_target_along_rotator(options_eye, options_rot, eff_horiz * 1.08);
    presets.insert(
        MenumapCameraView::Options,
        MenumapCameraAnchor::from_f64_with_rotation(
            options_eye,
            options_target,
            Some(options_rot),
            base_fov + 4.0,
        ),
    );

    // 5. ContinueStart: UNVERIFIED host sub-view (push-in dolly toward hero before live load).
    let cont_eye = orbit_eye(0.54, 0.0, 10.0, 0.0);
    let cont_target = [feet[0], feet[1], feet[2] + 104.0];
    let cont_rot = menumap_look_rotator(cont_eye, cont_target);
    presets.insert(
        MenumapCameraView::ContinueStart,
        MenumapCameraAnchor::from_f64_with_rotation(
            cont_eye,
            cont_target,
            Some(cont_rot),
            base_fov - 12.0,
        ),
    );

    // 6. Lobby: UNVERIFIED host sub-view (pulled-back wide framing covering primary + secondary
    //    4-slot co-op stand-ins `PlayerStandIn_0/1/2/3`).
    let lobby_eye = orbit_eye(1.28, -10.0, 18.0, -20.0);
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut valid_slots = 0usize;
    for slot in lobby_stand_ins.iter().take(MENUMAP_LOBBY_MAX_SLOTS) {
        if !slot.location.iter().all(|c| c.is_finite()) {
            continue;
        }
        let sdx = slot.location[0] - feet[0];
        let sdy = slot.location[1] - feet[1];
        let dist = sqrt_f64(sdx * sdx + sdy * sdy);
        if dist.is_finite() && dist <= 2500.0 {
            sum_x += slot.location[0];
            sum_y += slot.location[1];
            valid_slots += 1;
        }
    }
    let lobby_pitch = title_rot
        .pitch
        .wrapping_sub(menumap_deg_to_rotator_units(2.0));
    let lobby_rot = if valid_slots >= 2 {
        let cx = sum_x / (valid_slots as f64);
        let cy = sum_y / (valid_slots as f64);
        let ldx = cx - lobby_eye[0];
        let ldy = cy - lobby_eye[1];
        let lhoriz = sqrt_f64(ldx * ldx + ldy * ldy);
        if lhoriz.is_finite() && lhoriz > 1.0 {
            let yaw_deg = atan2_f64(ldy, ldx) * (180.0 / std::f64::consts::PI);
            frame::normalize(Rotator::new(
                lobby_pitch,
                menumap_deg_to_rotator_units(yaw_deg),
                title_rot.roll,
            ))
        } else {
            frame::normalize(Rotator::new(
                lobby_pitch,
                title_rot
                    .yaw
                    .wrapping_sub(menumap_deg_to_rotator_units(10.0)),
                title_rot.roll,
            ))
        }
    } else {
        frame::normalize(Rotator::new(
            lobby_pitch,
            title_rot
                .yaw
                .wrapping_sub(menumap_deg_to_rotator_units(10.0)),
            title_rot.roll,
        ))
    };
    let lobby_target = menumap_target_along_rotator(lobby_eye, lobby_rot, eff_horiz * 1.28);
    presets.insert(
        MenumapCameraView::Lobby,
        MenumapCameraAnchor::from_f64_with_rotation(
            lobby_eye,
            lobby_target,
            Some(lobby_rot),
            base_fov + 6.0,
        ),
    );

    presets
}

/// Self-contained smooth `Menumap` front-end dolly camera controller supporting cubic-eased
/// transitions (`~0.55 s`) across [`MenumapCameraView`] presets and bounded idle handheld
/// breathing sway (`<= 0.60 uu`, `<= 0.15 deg`).
///
/// `TitleMain` honors the live-confirmed 2026-12-13 real-game BL2 `CameraActor_2` pose
/// (`Pitch = +11.25 deg / 2048 RU`, `Yaw = +112.5 deg / 20480 RU`, `Roll = 0 deg`,
/// `FOV = 90.0 deg` horizontal, `184.395 uu` horizontal distance, `Z = stand_in.z + 7.994 uu`);
/// all non-captured sub-views (`CharacterSelect`, `SelectClassCloseUp`, `Options`,
/// `ContinueStart`, `Lobby`), cubic dolly timing, and breathing sway remain **`UNVERIFIED`**.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(super) struct MenumapCameraRig {
    presets: BTreeMap<MenumapCameraView, MenumapCameraAnchor>,
    active_view: MenumapCameraView,
    start_anchor: MenumapCameraAnchor,
    target_anchor: MenumapCameraAnchor,
    transition_elapsed_s: f64,
    transition_duration_s: f64,
    idle_time_s: f64,
    sway_enabled: bool,
    orbit_pivot: [f64; 3],
    auto_orbit_enabled: bool,
    idle_orbit_elapsed_s: f64,
    manual_orbit_yaw_deg: f64,
    manual_orbit_pitch_deg: f64,
}

#[allow(dead_code)]
impl MenumapCameraRig {
    /// Constructs a rig parametrically from a package-extracted [`MenuStageLayout`] starting at
    /// [`MenumapCameraView::TitleMain`], preserving live `CameraActor_2`'s confirmed `+11.25 deg`
    /// (`2048 RU`) pitch, `+112.5 deg` (`20480 RU`) yaw, `90.0 deg` horizontal FOV, and applying
    /// the confirmed `184.395 uu` / `+7.994 uu` Matinee pullback when the stage camera sits at its
    /// closer pre-Matinee rest distance (`< 160 uu`).
    pub(super) fn from_stage(stage: &MenuStageLayout) -> Self {
        let safe_v3 = |v: [f64; 3], fb: [f64; 3]| -> [f64; 3] {
            [
                if v[0].is_finite() { v[0] } else { fb[0] },
                if v[1].is_finite() { v[1] } else { fb[1] },
                if v[2].is_finite() { v[2] } else { fb[2] },
            ]
        };
        let stand_in_raw = safe_v3(
            stage.primary_stand_in.location,
            [0.0, 0.0, f64::from(MAYA_STANDIN_MESH_OFFSET_Z)],
        );
        let stand_in_feet = [
            stand_in_raw[0],
            stand_in_raw[1],
            stand_in_raw[2] - f64::from(MAYA_STANDIN_MESH_OFFSET_Z),
        ];
        let mut base_eye = safe_v3(
            stage.camera.location,
            [
                stand_in_raw[0] - MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
                stand_in_raw[1],
                stand_in_raw[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
            ],
        );
        let mut base_fov = if stage.camera.fov_deg.is_finite() {
            stage
                .camera
                .fov_deg
                .clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG)
        } else {
            MENUMAP_LIVE_CAMERA_FOV_DEG
        };
        let dx = base_eye[0] - stand_in_raw[0];
        let dy = base_eye[1] - stand_in_raw[1];
        let horiz = sqrt_f64(dx * dx + dy * dy);
        let applied_matinee_pullback = horiz.is_finite() && horiz > 1.0 && horiz < 160.0;
        if applied_matinee_pullback {
            let pull_x = dx / horiz;
            let pull_y = dy / horiz;
            base_eye = [
                stand_in_raw[0] + pull_x * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
                stand_in_raw[1] + pull_y * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
                stand_in_raw[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
            ];
            base_fov = MENUMAP_LIVE_CAMERA_FOV_DEG;
        }

        let stage_rot = frame::normalize(stage.camera.rotation);
        let to_x = stand_in_raw[0] - base_eye[0];
        let to_y = stand_in_raw[1] - base_eye[1];
        let to_horiz = sqrt_f64(to_x * to_x + to_y * to_y);
        let fwd = rotator_axes(stage_rot)[0];
        let fwd_horiz = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
        let horiz_facing_dot = if to_horiz > 1e-6 && fwd_horiz > 1e-6 {
            (fwd[0] * to_x + fwd[1] * to_y) / (fwd_horiz * to_horiz)
        } else {
            0.0
        };
        let is_fallback_cam = stage.camera.name.eq_ignore_ascii_case("FallbackMenuCamera");
        let base_rot = if !is_fallback_cam && horiz_facing_dot > 0.25 {
            if applied_matinee_pullback && stage_rot.pitch == 0 {
                frame::normalize(Rotator::new(
                    MENUMAP_LIVE_CAMERA_PITCH_RU,
                    stage_rot.yaw,
                    stage_rot.roll,
                ))
            } else {
                stage_rot
            }
        } else if to_horiz > 1e-6 {
            let yaw_deg = atan2_f64(to_y, to_x) * (180.0 / std::f64::consts::PI);
            frame::normalize(Rotator::new(
                MENUMAP_LIVE_CAMERA_PITCH_RU,
                menumap_deg_to_rotator_units(yaw_deg),
                MENUMAP_LIVE_CAMERA_ROLL_RU,
            ))
        } else {
            frame::normalize(Rotator::new(
                MENUMAP_LIVE_CAMERA_PITCH_RU,
                MENUMAP_LIVE_CAMERA_YAW_RU,
                MENUMAP_LIVE_CAMERA_ROLL_RU,
            ))
        };

        let presets = build_parametric_menumap_presets_with_lobby(
            base_eye,
            stand_in_feet,
            base_fov,
            Some(base_rot),
            &stage.stand_ins,
        );
        let mut rig = Self::with_presets(presets, MenumapCameraView::TitleMain);
        // `InterpActor_0` sits ~43.8 uu above `PlayerStandIn_2.Location.Z` (`24316.6` vs `24272.8`).
        rig.orbit_pivot = [stand_in_raw[0], stand_in_raw[1], stand_in_raw[2] + 43.8];
        rig.auto_orbit_enabled = true;
        rig
    }

    /// Constructs a rig parametrically from a base camera eye, grounded podium feet position, and
    /// horizontal FOV (degrees), starting at [`MenumapCameraView::TitleMain`] with the confirmed
    /// real BL2 `+11.25 deg` (`2048 RU`) upward framing pitch.
    pub(super) fn from_anchor(
        base_eye: [f32; 3],
        stand_in_feet: [f32; 3],
        base_fov_deg: f32,
    ) -> Self {
        let presets = build_parametric_menumap_presets_with_lobby(
            [
                f64::from(base_eye[0]),
                f64::from(base_eye[1]),
                f64::from(base_eye[2]),
            ],
            [
                f64::from(stand_in_feet[0]),
                f64::from(stand_in_feet[1]),
                f64::from(stand_in_feet[2]),
            ],
            f64::from(base_fov_deg),
            None,
            &[],
        );
        Self::with_presets(presets, MenumapCameraView::TitleMain)
    }

    /// Constructs a rig parametrically from a base camera eye, grounded podium feet position,
    /// explicit UE3 camera `Rotator`, and horizontal FOV (degrees), starting at
    /// [`MenumapCameraView::TitleMain`].
    pub(super) fn from_anchor_with_rotation(
        base_eye: [f32; 3],
        stand_in_feet: [f32; 3],
        base_rotation: Rotator,
        base_fov_deg: f32,
    ) -> Self {
        let presets = build_parametric_menumap_presets_with_lobby(
            [
                f64::from(base_eye[0]),
                f64::from(base_eye[1]),
                f64::from(base_eye[2]),
            ],
            [
                f64::from(stand_in_feet[0]),
                f64::from(stand_in_feet[1]),
                f64::from(stand_in_feet[2]),
            ],
            f64::from(base_fov_deg),
            Some(base_rotation),
            &[],
        );
        Self::with_presets(presets, MenumapCameraView::TitleMain)
    }

    /// Constructs a rig from caller-supplied [`BTreeMap`] view presets starting settled at
    /// `initial`. Any missing view falls back cleanly to the `initial` or default anchor.
    pub(super) fn with_presets(
        mut presets: BTreeMap<MenumapCameraView, MenumapCameraAnchor>,
        initial: MenumapCameraView,
    ) -> Self {
        let fallback = presets
            .get(&initial)
            .copied()
            .or_else(|| presets.values().next().copied())
            .unwrap_or_else(|| {
                let eye = [-MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU, 0.0, 94.0];
                let rot = frame::normalize(Rotator::new(
                    MENUMAP_LIVE_CAMERA_PITCH_RU,
                    0,
                    MENUMAP_LIVE_CAMERA_ROLL_RU,
                ));
                let target = menumap_target_along_rotator(eye, rot, MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU);
                MenumapCameraAnchor::from_f64_with_rotation(
                    eye,
                    target,
                    Some(rot),
                    MENUMAP_LIVE_CAMERA_FOV_DEG,
                )
            });
        for view in MenumapCameraView::ALL {
            presets.entry(view).or_insert(fallback);
        }
        let initial_anchor = presets[&initial];
        let duration = f64::from(MENUMAP_DOLLY_DURATION_SECS);
        let pivot = initial_anchor.target;
        Self {
            presets,
            active_view: initial,
            start_anchor: initial_anchor,
            target_anchor: initial_anchor,
            transition_elapsed_s: duration,
            transition_duration_s: duration,
            idle_time_s: 0.0,
            sway_enabled: true,
            orbit_pivot: pivot,
            auto_orbit_enabled: false,
            idle_orbit_elapsed_s: 0.0,
            manual_orbit_yaw_deg: 0.0,
            manual_orbit_pitch_deg: 0.0,
        }
    }

    /// Enables or disables automatic 360° idle orbital motion after `MENUMAP_ORBIT_IDLE_DELAY_SECS`.
    pub(super) fn set_auto_orbit_enabled(&mut self, enabled: bool) {
        self.auto_orbit_enabled = enabled;
    }

    /// Applies bounded manual orbital camera deltas (`delta_yaw_deg` wraps across `360°`;
    /// `delta_pitch_deg` clamps strictly into `[-7.0°, +7.0°]`) and resets the 20 s idle orbit
    /// delay cleanly (`WillowSeqAct_InterpMenu_0` manual inspect).
    pub(super) fn apply_manual_orbit(&mut self, delta_yaw_deg: f32, delta_pitch_deg: f32) {
        if delta_yaw_deg.is_finite() {
            let next_yaw = (self.manual_orbit_yaw_deg + f64::from(delta_yaw_deg)).rem_euclid(360.0);
            self.manual_orbit_yaw_deg = if next_yaw.is_finite() { next_yaw } else { 0.0 };
        }
        if delta_pitch_deg.is_finite() {
            self.manual_orbit_pitch_deg = (self.manual_orbit_pitch_deg
                + f64::from(delta_pitch_deg))
            .clamp(-MENUMAP_ORBIT_PITCH_MAX_DEG, MENUMAP_ORBIT_PITCH_MAX_DEG);
        }
        self.idle_orbit_elapsed_s = 0.0;
    }

    /// Resets manual and idle orbital camera offsets cleanly back to `TitleMain`.
    #[allow(dead_code)]
    pub(super) fn reset_orbit(&mut self) {
        self.manual_orbit_yaw_deg = 0.0;
        self.manual_orbit_pitch_deg = 0.0;
        self.idle_orbit_elapsed_s = 0.0;
    }

    /// Current effective orbital yaw offset (degrees) combining idle + manual orbit.
    #[allow(dead_code)]
    pub(super) fn orbit_yaw_deg(&self) -> f64 {
        let auto = self.auto_orbit_yaw_deg();
        (auto + self.manual_orbit_yaw_deg).rem_euclid(360.0)
    }

    fn auto_orbit_yaw_deg(&self) -> f64 {
        if !self.sway_enabled || !matches!(self.active_view, MenumapCameraView::TitleMain) {
            return 0.0;
        }
        let excess = self.idle_orbit_elapsed_s - MENUMAP_ORBIT_IDLE_DELAY_SECS;
        if !excess.is_finite() || excess <= 0.0 {
            return 0.0;
        }
        // Smooth 2.0 s quadratic ramp-in into continuous 360° orbit (`AutoPlayRate = 0.5`, 6 deg/s).
        let ramp = if excess < 2.0 {
            0.5 * excess * excess / 2.0
        } else {
            1.0 + (excess - 2.0)
        };
        (ramp * MENUMAP_ORBIT_AUTO_DEG_PER_SEC).rem_euclid(360.0)
    }

    /// Enables or disables subtle idle handheld breathing sway (builder style).
    pub(super) fn with_breathing_sway(mut self, enabled: bool) -> Self {
        self.sway_enabled = enabled;
        self
    }

    /// Enables or disables subtle idle handheld breathing sway.
    pub(super) fn set_breathing_sway(&mut self, enabled: bool) {
        self.sway_enabled = enabled;
    }

    /// Overrides the transition duration in seconds (`0.0` snaps immediately; non-finite/negative
    /// values clamp to `0.0`).
    pub(super) fn set_transition_duration(&mut self, duration_secs: f32) {
        let dur = if duration_secs.is_finite() && duration_secs > 0.0 {
            f64::from(duration_secs).min(30.0)
        } else {
            0.0
        };
        let was_done = !self.is_transitioning();
        self.transition_duration_s = dur;
        if was_done || dur == 0.0 {
            self.transition_elapsed_s = dur;
        } else {
            self.transition_elapsed_s = self.transition_elapsed_s.min(dur);
        }
    }

    pub(super) fn transition_duration(&self) -> f32 {
        self.transition_duration_s as f32
    }

    /// Replaces the preset anchor for `view` (if `view` is currently active, updates target
    /// smoothly).
    pub(super) fn set_preset(
        &mut self,
        view: MenumapCameraView,
        eye: [f32; 3],
        target: [f32; 3],
        fov_deg: f32,
    ) {
        let anchor = MenumapCameraAnchor::new(eye, target, fov_deg);
        self.presets.insert(view, anchor);
        if self.active_view == view {
            self.target_anchor = anchor;
        }
    }

    /// Replaces the preset anchor for `view` with an explicit UE3 `Rotator` override.
    pub(super) fn set_preset_with_rotation(
        &mut self,
        view: MenumapCameraView,
        eye: [f32; 3],
        target: [f32; 3],
        rotation: Rotator,
        fov_deg: f32,
    ) {
        let anchor = MenumapCameraAnchor::with_rotation(eye, target, rotation, fov_deg);
        self.presets.insert(view, anchor);
        if self.active_view == view {
            self.target_anchor = anchor;
        }
    }

    pub(super) fn preset(&self, view: MenumapCameraView) -> MenumapCameraAnchor {
        self.presets
            .get(&view)
            .copied()
            .unwrap_or(self.target_anchor)
    }

    pub(super) fn active_view(&self) -> MenumapCameraView {
        self.active_view
    }

    /// Begins a smooth ease-out cubic dolly transition to `view` from the rig's current unswayed
    /// pose (no-op if `view` is already active). Resets manual/idle 360° orbit whenever leaving
    /// `TitleMain` so `Options` / `SelectCharacter` never inherit a tilted Main Menu orbit.
    pub(super) fn set_view(&mut self, view: MenumapCameraView) {
        if self.active_view == view {
            return;
        }
        if view != MenumapCameraView::TitleMain {
            self.reset_orbit();
        }
        let current = self.current_base_anchor();
        let next_target = self.preset(view);
        self.active_view = view;
        self.start_anchor = current;
        self.target_anchor = next_target;
        self.transition_elapsed_s = 0.0;
    }

    /// Snaps immediately to `view` with zero transition lag.
    pub(super) fn snap_to_view(&mut self, view: MenumapCameraView) {
        if view != MenumapCameraView::TitleMain {
            self.reset_orbit();
        }
        let anchor = self.preset(view);
        self.active_view = view;
        self.start_anchor = anchor;
        self.target_anchor = anchor;
        self.transition_elapsed_s = self.transition_duration_s;
    }

    /// True while a dolly transition is still in progress (`raw_progress < 1.0`).
    pub(super) fn is_transitioning(&self) -> bool {
        self.transition_duration_s > 0.0 && self.transition_elapsed_s < self.transition_duration_s
    }

    /// Normalized linear transition progress `u` in `0.0..=1.0`.
    pub(super) fn raw_progress(&self) -> f32 {
        if self.transition_duration_s <= 0.0 {
            return 1.0;
        }
        let u = (self.transition_elapsed_s / self.transition_duration_s).clamp(0.0, 1.0);
        if u.is_finite() { u as f32 } else { 1.0 }
    }

    /// Cubic ease-out transition progress `1 - (1 - u)^3` in `0.0..=1.0`.
    pub(super) fn eased_progress(&self) -> f32 {
        menumap_ease_out_cubic(f64::from(self.raw_progress())) as f32
    }

    fn current_base_anchor(&self) -> MenumapCameraAnchor {
        if !self.is_transitioning() {
            return self.target_anchor;
        }
        let eased = menumap_ease_out_cubic(self.transition_elapsed_s / self.transition_duration_s);
        MenumapCameraAnchor::lerp(self.start_anchor, self.target_anchor, eased)
    }

    /// Advances the dolly transition and wrapped idle breathing clock by `dt_secs`, guaranteeing
    /// finite, NaN-safe output on zero, negative, NaN, or arbitrarily huge `dt_secs`.
    pub(super) fn advance(&mut self, dt_secs: f32) -> MenumapCameraPose {
        let dt_f64 = if dt_secs.is_finite() && dt_secs > 0.0 {
            f64::from(dt_secs)
        } else {
            0.0
        };
        if self.transition_duration_s > 0.0 && dt_f64 > 0.0 {
            let next = self.transition_elapsed_s + dt_f64;
            self.transition_elapsed_s = if next.is_finite() {
                next.min(self.transition_duration_s)
            } else {
                self.transition_duration_s
            };
        } else if self.transition_duration_s <= 0.0 {
            self.transition_elapsed_s = 0.0;
        }
        if dt_f64 > 0.0 {
            let step = dt_f64.min(MENUMAP_SWAY_MAX_STEP_SECS);
            let next_idle = (self.idle_time_s + step).rem_euclid(MENUMAP_SWAY_CLOCK_WRAP_SECS);
            self.idle_time_s = if next_idle.is_finite() { next_idle } else { 0.0 };
            if self.active_view == MenumapCameraView::TitleMain {
                let orbit_period = 360.0 / MENUMAP_ORBIT_AUTO_DEG_PER_SEC;
                let ramp_end = MENUMAP_ORBIT_IDLE_DELAY_SECS + 2.0;
                let advanced = self.idle_orbit_elapsed_s + dt_f64.min(600.0);
                // Wrap post-ramp steady-state time around `ramp_end` (`22.0 s`) so `auto_orbit_yaw_deg`
                // stays exact across every 60 s revolution with zero ~6° ramp-reentry pop.
                let wrapped = if advanced <= ramp_end {
                    advanced
                } else {
                    ramp_end + (advanced - ramp_end).rem_euclid(orbit_period)
                };
                self.idle_orbit_elapsed_s = if wrapped.is_finite() { wrapped } else { 0.0 };
            }
        }
        self.pose()
    }

    /// Returns the exact interpolated base camera pose WITHOUT handheld breathing sway.
    pub(super) fn base_pose(&self) -> MenumapCameraPose {
        let a = self.current_base_anchor();
        let rot = a.resolved_rotation();
        MenumapCameraPose {
            eye: [a.eye[0] as f32, a.eye[1] as f32, a.eye[2] as f32],
            target: [a.target[0] as f32, a.target[1] as f32, a.target[2] as f32],
            fov_deg: a.fov_deg.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG) as f32,
            rotation: rot,
        }
    }

    /// Returns the live camera pose WITH subtle bounded idle handheld breathing sway
    /// (`<= 0.60 uu` translation, `<= 0.15 deg` angular sway when `sway_enabled` is true).
    pub(super) fn pose(&self) -> MenumapCameraPose {
        let a = self.current_base_anchor();
        let base_rot = a.resolved_rotation();
        let orbit_active = self.active_view == MenumapCameraView::TitleMain;
        let auto_yaw = if orbit_active && self.auto_orbit_enabled {
            self.auto_orbit_yaw_deg()
        } else {
            0.0
        };
        let manual_yaw = if orbit_active {
            self.manual_orbit_yaw_deg
        } else {
            0.0
        };
        let manual_pitch = if orbit_active {
            self.manual_orbit_pitch_deg
        } else {
            0.0
        };
        let total_yaw_deg = auto_yaw + manual_yaw;
        let auto_pitch = if auto_yaw.abs() > 1e-5 {
            sin_f64(auto_yaw.to_radians() * 2.0) * 3.5
        } else {
            0.0
        };
        let total_pitch_deg = (auto_pitch + manual_pitch)
            .clamp(-MENUMAP_ORBIT_PITCH_MAX_DEG, MENUMAP_ORBIT_PITCH_MAX_DEG);

        if total_yaw_deg.abs() > 1e-5 || total_pitch_deg.abs() > 1e-5 {
            let pivot = self.orbit_pivot;
            let rel_x = a.eye[0] - pivot[0];
            let rel_y = a.eye[1] - pivot[1];
            let rel_z = a.eye[2] - pivot[2];
            let rad = total_yaw_deg.to_radians();
            let (s, c) = (sin_f64(rad), cos_f64(rad));
            let rot_x = rel_x * c - rel_y * s;
            let rot_y = rel_x * s + rel_y * c;
            let pitch_z = sin_f64(total_pitch_deg.to_radians()) * 14.0;
            let eye = [
                (pivot[0] + rot_x) as f32,
                (pivot[1] + rot_y) as f32,
                (pivot[2] + rel_z + pitch_z) as f32,
            ];
            let rotation = frame::normalize(Rotator::new(
                base_rot
                    .pitch
                    .wrapping_add(menumap_deg_to_rotator_units(total_pitch_deg)),
                base_rot
                    .yaw
                    .wrapping_add(menumap_deg_to_rotator_units(total_yaw_deg)),
                base_rot.roll,
            ));
            let target = menumap_target_along_rotator(
                [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])],
                rotation,
                MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
            );
            return MenumapCameraPose {
                eye,
                target: [target[0] as f32, target[1] as f32, target[2] as f32],
                fov_deg: a.fov_deg.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG) as f32,
                rotation,
            };
        }

        if !self.sway_enabled {
            return MenumapCameraPose {
                eye: [a.eye[0] as f32, a.eye[1] as f32, a.eye[2] as f32],
                target: [a.target[0] as f32, a.target[1] as f32, a.target[2] as f32],
                fov_deg: a.fov_deg.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG) as f32,
                rotation: base_rot,
            };
        }
        let t = if self.idle_time_s.is_finite() {
            self.idle_time_s
        } else {
            0.0
        };
        let [_cam_fwd, cam_right, cam_up] = rotator_axes(base_rot);
        // Lissajous breathing strictly bounded inside `sqrt(0.48^2 + 0.36^2) = 0.60 uu`
        // (`MENUMAP_SWAY_MAX_UU`) and zero at `t = 0.0` so frame 0 has no sudden jump.
        let sway_right = sin_f64(t * 0.62) * 0.48;
        let sway_up = sin_f64(t * 0.97) * 0.36;
        let eye = [
            (a.eye[0] + cam_right[0] * sway_right + cam_up[0] * sway_up) as f32,
            (a.eye[1] + cam_right[1] * sway_right + cam_up[1] * sway_up) as f32,
            (a.eye[2] + cam_right[2] * sway_right + cam_up[2] * sway_up) as f32,
        ];
        // Subtle angular handheld drift strictly bounded to `<= 0.15 deg` (`MENUMAP_SWAY_MAX_DEG`).
        let sway_yaw_deg = sin_f64(t * 0.47) * f64::from(MENUMAP_SWAY_MAX_DEG);
        let sway_pitch_deg = sin_f64(t * 0.73) * (f64::from(MENUMAP_SWAY_MAX_DEG) * 0.65);
        let rotation = frame::normalize(Rotator::new(
            base_rot
                .pitch
                .wrapping_add(menumap_deg_to_rotator_units(sway_pitch_deg)),
            base_rot
                .yaw
                .wrapping_add(menumap_deg_to_rotator_units(sway_yaw_deg)),
            base_rot.roll,
        ));
        MenumapCameraPose {
            eye,
            target: [a.target[0] as f32, a.target[1] as f32, a.target[2] as f32],
            fov_deg: a.fov_deg.clamp(MENUMAP_FOV_MIN_DEG, MENUMAP_FOV_MAX_DEG) as f32,
            rotation,
        }
    }
}

// ------------------------------------------------------------------------------------------------
// 3rd-person Vault Hunter podium & New-U Re-Rez skeletal renderer
// ------------------------------------------------------------------------------------------------

/// Strictly lazy in-world 3rd-person Vault Hunter skeletal mesh + GPU buffers used for both
/// `RespawnStage::ReMaterializing` (`Player_ReRez`, hologram mode) and the live `Menumap`
/// Front-End 6-class podium (`!hologram`, animated in `Idle_Inventory`; Wave 2 + lane WF2 + WC-10,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub(super) struct LoadedRerezMaya {
    pub(super) body_skeleton: Skeleton,
    pub(super) body_palette: Vec<Mat4>,
    pub(super) body_gpu: SkinnedMesh,
    pub(super) head: Option<(Skeleton, Vec<Mat4>, SkinnedMesh)>,
    /// Bound `Idle_Inventory` (or fallback idle) clip for live podium & New-U Re-Rez hologram
    /// animation (`None` when no clip bound).
    pub(super) idle_clip: Option<ow_assets::animation::BoundClip>,
    /// Master-pose bone-name transfer map from `head` skeleton bones to `body_skeleton` bones.
    pub(super) head_master_map: Vec<Option<usize>>,
    /// Wall-clock start instant driving looping `Idle_Inventory` podium playback.
    pub(super) anim_origin: Instant,
    /// Latest evaluated model-space body pose for weapon socket transform queries.
    pub(super) body_pose: Pose,
    /// Decoded cooked `SkeletalMeshSocket`s on the body mesh (for right-hand weapon attachment).
    pub(super) body_sockets: Vec<SkeletalSocket>,
    /// Most recently prepared world placement transform of this hero (`None` before first prepare).
    pub(super) last_world_affine: Option<Affine>,
    /// Bind-pose horizontal half-extents `[hx, hy]` in UE3 uu for contact-shadow sizing.
    pub(super) shadow_half_xy: [f32; 2],
    /// Bind-pose vertical height in UE3 uu for contact-shadow sizing.
    pub(super) hero_height_uu: f32,
}

impl LoadedRerezMaya {
    /// Live-confirmed `Idle_Inventory` playback rate on `Menumap` `PlayerStandIn_2` (2026-12-13
    /// `bl-sdk` probe: `weight = 1.0`, `rate = 1.0`).
    pub(super) const IDLE_ANIM_RATE: f64 = 1.0;
    /// Live-confirmed `Idle_Inventory` blend weight on `Menumap` `PlayerStandIn_2` (2026-12-13
    /// `bl-sdk` probe: `weight = 1.0`, `rate = 1.0`).
    pub(super) const IDLE_ANIM_WEIGHT: f32 = 1.0;

    /// Advances the bound `Idle_Inventory` clip to `elapsed_secs` (looping at confirmed
    /// `rate = 1.0, weight = 1.0`) and refreshes the body and master-pose head skin palettes.
    /// No-op when no idle clip is bound (preserves precomputed bind-pose palettes).
    pub(super) fn update_pose_at(&mut self, elapsed_secs: f64) {
        self.update_pose_with_rate_and_weight(
            elapsed_secs,
            Self::IDLE_ANIM_RATE,
            Self::IDLE_ANIM_WEIGHT,
        );
    }

    /// Advances the bound `Idle_Inventory` clip to `elapsed_secs * rate` blended against bind
    /// pose by `weight` (`0.0..=1.0`), refreshing body and master-pose head skin palettes.
    /// Non-finite or negative inputs sanitize cleanly to finite defaults (`rate = 1.0`,
    /// `weight = 1.0`).
    pub(super) fn update_pose_with_rate_and_weight(
        &mut self,
        elapsed_secs: f64,
        rate: f64,
        weight: f32,
    ) {
        let Some(ref clip) = self.idle_clip else {
            return;
        };
        let safe_rate = if rate.is_finite() && rate >= 0.0 {
            rate.min(8.0)
        } else {
            Self::IDLE_ANIM_RATE
        };
        let safe_weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            Self::IDLE_ANIM_WEIGHT
        };
        let t = if elapsed_secs.is_finite() && elapsed_secs >= 0.0 {
            let scaled = elapsed_secs * safe_rate;
            if scaled.is_finite() { scaled } else { 0.0 }
        } else {
            0.0
        };
        let Ok(sampled_pose) = self
            .body_skeleton
            .sample(clip, t, crate::anim::pose::Wrap::Loop)
        else {
            return;
        };
        let body_pose = if safe_weight <= 0.0 {
            self.body_skeleton.bind_pose()
        } else if safe_weight >= 1.0 {
            sampled_pose
        } else {
            let w = f64::from(safe_weight);
            let inv = 1.0 - w;
            let bind = self.body_skeleton.bind_pose();
            let blended_locals: Vec<crate::anim::pose::Local> = bind
                .locals
                .iter()
                .zip(sampled_pose.locals.iter())
                .map(|(b, s)| {
                    let rot =
                        crate::anim::math::nlerp(b.rotation, s.rotation, w).unwrap_or(s.rotation);
                    let mut loc = *b;
                    loc.rotation = rot;
                    loc.translation = [
                        b.translation[0] * inv + s.translation[0] * w,
                        b.translation[1] * inv + s.translation[1] * w,
                        b.translation[2] * inv + s.translation[2] * w,
                    ];
                    loc
                })
                .collect();
            self.body_skeleton
                .pose_from_locals(blended_locals)
                .unwrap_or(sampled_pose)
        };
        self.body_palette.clear();
        self.body_palette.extend(
            skin_matrices(&self.body_skeleton, &body_pose)
                .iter()
                .map(Affine::to_engine),
        );
        if let Some((head_skel, head_palette, _)) = self.head.as_mut() {
            let head_pose = crate::inventory_scene::evaluate_master_pose(
                head_skel,
                &self.head_master_map,
                &body_pose,
            );
            head_palette.clear();
            head_palette.extend(
                skin_matrices(head_skel, &head_pose)
                    .iter()
                    .map(Affine::to_engine),
            );
        }
        self.body_pose = body_pose;
    }

    /// Computes the live world-space [`Affine`] of this hero's right-hand weapon socket
    /// (`Weapon` / `R_Weapon_Bone` / `RightHand`), or `None` if not yet positioned or no matching
    /// socket/bone exists (`UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn weapon_socket_affine(&self) -> Option<Affine> {
        let world = self.last_world_affine.as_ref()?;
        resolve_hero_weapon_socket_affine(
            &self.body_skeleton,
            &self.body_pose,
            &self.body_sockets,
            world,
        )
    }

    /// Computes the live world-space 4x4 column-major transform (`Mat4::cols`) of this hero's
    /// right-hand weapon socket (`Weapon` / `R_Weapon_Bone` / `RightHand`), or `None` if not yet
    /// positioned or no matching socket/bone exists (`UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn weapon_socket_transform(&self) -> Option<[[f32; 4]; 4]> {
        let affine = self.weapon_socket_affine()?;
        let mat = affine.to_engine();
        mat.is_finite().then_some(mat.cols)
    }
}

pub(super) enum RerezMayaState {
    Uninitialized,
    Ready(Box<LoadedRerezMaya>),
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActiveDrawTarget {
    Hologram,
    Podium(VaultHunterId),
    Lobby,
}

/// Material parameters for [`RerezMayaRenderer::load_with_style`] distinguishing the cyan
/// New-U Re-Rez hologram (`hologram == true`) from the natural BL2 cel-shaded `Menumap` Front-End
/// podium Vault Hunter (`hologram == false`; lane WE-POLISH / WF2; AI-assisted (Antigravity /
/// Gemini 4 Neon); **UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MayaRendererStyle {
    pub(super) emissive_color: [f32; 3],
    pub(super) ink_strength: f32,
    pub(super) specular_intensity: f32,
    pub(super) specular_power: f32,
    pub(super) metallic: f32,
    pub(super) rim_strength: f32,
}

/// Computes `(digistruct_cutoff_and_band, fresnel_rim, status_tint)` for the bottom-to-top
/// New-U `Player_ReRez` materialization sweep at `feet_z` over `hero_height_uu` for normalized
/// `progress` in `0.0..=1.0` (`14_real_rerez_at_station.png`, `14b_real_rerez_late.png`;
/// **UNVERIFIED** host approximation).
pub(super) fn rerez_digistruct_shader_params(
    feet_z: f32,
    hero_height_uu: f32,
    progress: f32,
) -> (Option<(f32, f32)>, [f32; 4], [f32; 4]) {
    let p = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let h = if hero_height_uu.is_finite() && hero_height_uu > 10.0 {
        hero_height_uu
    } else {
        172.0
    };
    let digi = if p >= 0.96 || !feet_z.is_finite() {
        None
    } else {
        let cutoff_z = feet_z + (0.16 + 0.96 * p) * h;
        let band_uu = (14.0 * (1.0 - 0.45 * p)).clamp(6.0, 16.0);
        Some((cutoff_z, band_uu))
    };
    let rim_strength = (0.48 * (1.0 - 0.65 * p)).clamp(0.08, 0.52);
    let tint_strength = (0.09 * (1.0 - 0.85 * p)).clamp(0.0, 0.10);
    (
        digi,
        [0.16, 0.48, 2.30, rim_strength],
        [0.10, 0.34, 1.45, tint_strength],
    )
}

pub(super) fn maya_renderer_style(hologram: bool) -> MayaRendererStyle {
    if hologram {
        // Keep Maya's materialized lower body solid, opaque, and ink-outlined like
        // `14_real_rerez_at_station.png` & `14b_real_rerez_late.png` (zero pale cyan ghost wash).
        MayaRendererStyle {
            emissive_color: [0.0, 0.015, 0.045],
            ink_strength: 0.72,
            specular_intensity: 0.24,
            specular_power: 26.0,
            metallic: 0.08,
            rim_strength: 0.48,
        }
    } else {
        MayaRendererStyle {
            emissive_color: [0.0, 0.0, 0.0],
            ink_strength: 0.72,
            specular_intensity: 0.22,
            specular_power: 24.0,
            metallic: 0.06,
            rim_strength: 0.42,
        }
    }
}

/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn_2.SkeletalMeshComponent.Translation = [0.0, 0.0, -86.0]`.
pub(super) const MAYA_STANDIN_MESH_OFFSET_Z: f32 = 86.0;
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn.DrawScale = 1.0` across all 4 `PlayerStandIn` actors (`PlayerStandIn_0..=3`).
#[allow(dead_code)]
pub(super) const MENUMAP_STANDIN_DEFAULT_DRAW_SCALE: f32 = 1.0;
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn.DrawScale3D = [1.0, 1.0, 1.0]` across all 4 `PlayerStandIn` actors.
#[allow(dead_code)]
pub(super) const MENUMAP_STANDIN_DEFAULT_DRAW_SCALE_3D: [f32; 3] = [1.0, 1.0, 1.0];
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn.ExtraPlayerMeshOffset = [0.0, 0.0, 0.0]` on Siren `PlayerStandIn_2`.
#[allow(dead_code)]
pub(super) const MENUMAP_STANDIN_DEFAULT_EXTRA_MESH_OFFSET: [f32; 3] = [0.0, 0.0, 0.0];
/// Confirmed `AnimNodeSequence` name active on `PlayerStandIn_2` (`weight = 1.0`, `rate = 1.0`).
#[allow(dead_code)]
pub(super) const MENUMAP_STANDIN_IDLE_ANIM_NAME: &str = "Idle_Inventory";
/// Confirmed maximum `PlayerStandIn` lobby slot count in `Menumap` (`PlayerStandIn_2` primary +
/// secondary `PlayerStandIn_0/1/3`).
pub(super) const MENUMAP_LOBBY_MAX_SLOTS: usize = 4;

const STANDIN_SCALE_MIN: f32 = 0.05;
const STANDIN_SCALE_MAX: f32 = 8.0;

fn sanitize_standin_scale(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.clamp(STANDIN_SCALE_MIN, STANDIN_SCALE_MAX)
    } else {
        1.0
    }
}

fn sanitize_standin_vec3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    [
        if v[0].is_finite() { v[0] } else { fallback[0] },
        if v[1].is_finite() { v[1] } else { fallback[1] },
        if v[2].is_finite() { v[2] } else { fallback[2] },
    ]
}

/// Complete UE3 `WillowGame.PlayerStandIn` actor + `SkeletalMeshComponent` placement parameters
/// composing `Location`, `Rotation`, `DrawScale`, `DrawScale3D`,
/// `SkeletalMeshComponent.Translation` (confirmed `[0, 0, -86.0]`), `ExtraPlayerMeshOffset`
/// (confirmed `[0, 0, 0]`), and `SkeletalMeshComponent.Scale` (confirmed `1.0`).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MenumapStandInTransform {
    pub(super) location: [f32; 3],
    pub(super) rotation: Rotator,
    pub(super) draw_scale: f32,
    pub(super) draw_scale_3d: [f32; 3],
    pub(super) mesh_translation: [f32; 3],
    pub(super) extra_player_mesh_offset: [f32; 3],
    pub(super) mesh_scale: f32,
}

#[allow(dead_code)]
impl MenumapStandInTransform {
    /// Builds a stand-in transform from actor `location` and `rotation` using the live-confirmed
    /// real BL2 `PlayerStandIn_2` defaults (`DrawScale = 1.0`, `DrawScale3D = [1, 1, 1]`,
    /// `mesh_translation = [0, 0, -86.0]`, `ExtraPlayerMeshOffset = [0, 0, 0]`, `mesh_scale = 1.0`).
    pub(super) fn from_location_rotation(location: [f32; 3], rotation: Rotator) -> Self {
        Self {
            location,
            rotation: frame::normalize(rotation),
            draw_scale: MENUMAP_STANDIN_DEFAULT_DRAW_SCALE,
            draw_scale_3d: MENUMAP_STANDIN_DEFAULT_DRAW_SCALE_3D,
            mesh_translation: [0.0, 0.0, -MAYA_STANDIN_MESH_OFFSET_Z],
            extra_player_mesh_offset: MENUMAP_STANDIN_DEFAULT_EXTRA_MESH_OFFSET,
            mesh_scale: 1.0,
        }
    }

    /// Builds a stand-in transform from a package-extracted [`crate::pause_movie::MenuStandInSlot`].
    pub(super) fn from_stage_slot(slot: &crate::pause_movie::MenuStandInSlot) -> Self {
        let loc = [
            slot.location[0] as f32,
            slot.location[1] as f32,
            slot.location[2] as f32,
        ];
        Self::from_location_rotation(loc, Rotator::new(0, frame::normalize_axis(slot.rotation.yaw), 0))
    }

    pub(super) fn with_draw_scale(mut self, draw_scale: f32, draw_scale_3d: [f32; 3]) -> Self {
        self.draw_scale = draw_scale;
        self.draw_scale_3d = draw_scale_3d;
        self
    }

    pub(super) fn with_extra_mesh_offset(mut self, offset: [f32; 3]) -> Self {
        self.extra_player_mesh_offset = offset;
        self
    }

    pub(super) fn with_mesh_translation(mut self, translation: [f32; 3]) -> Self {
        self.mesh_translation = translation;
        self
    }

    pub(super) fn with_mesh_scale(mut self, mesh_scale: f32) -> Self {
        self.mesh_scale = mesh_scale;
        self
    }

    /// Returns sanitized effective `(scale_xy, scale_z)` multipliers (`DrawScale * DrawScale3D *
    /// mesh_scale`).
    pub(super) fn effective_scale_xy_z(&self) -> ([f32; 2], f32) {
        let ds = sanitize_standin_scale(self.draw_scale);
        let ms = sanitize_standin_scale(self.mesh_scale);
        let sx = sanitize_standin_scale(self.draw_scale_3d[0]) * ds * ms;
        let sy = sanitize_standin_scale(self.draw_scale_3d[1]) * ds * ms;
        let sz = sanitize_standin_scale(self.draw_scale_3d[2]) * ds * ms;
        ([sx, sy], sz)
    }

    /// Composes the UE3 `SkeletalMeshComponent` world [`Affine`] (`component.then(&actor)`),
    /// returning `None` if `self.location` contains any non-finite coordinate.
    pub(super) fn world_affine(&self) -> Option<Affine> {
        if !self.location.iter().all(|c| c.is_finite()) {
            return None;
        }
        let draw_scale = sanitize_standin_scale(self.draw_scale);
        let draw_scale_3d = [
            sanitize_standin_scale(self.draw_scale_3d[0]),
            sanitize_standin_scale(self.draw_scale_3d[1]),
            sanitize_standin_scale(self.draw_scale_3d[2]),
        ];
        let mesh_scale = sanitize_standin_scale(self.mesh_scale);
        let mesh_t =
            sanitize_standin_vec3(self.mesh_translation, [0.0, 0.0, -MAYA_STANDIN_MESH_OFFSET_Z]);
        let extra =
            sanitize_standin_vec3(self.extra_player_mesh_offset, MENUMAP_STANDIN_DEFAULT_EXTRA_MESH_OFFSET);
        let combined_local = [
            mesh_t[0] + extra[0],
            mesh_t[1] + extra[1],
            mesh_t[2] + extra[2],
        ];
        let actor = Placement::new(
            self.location,
            frame::normalize(self.rotation),
            draw_scale,
            draw_scale_3d,
        );
        let component = Placement::new(
            combined_local,
            Rotator::default(),
            mesh_scale,
            [1.0, 1.0, 1.0],
        );
        let world = component.affine()?.then(&actor.affine()?);
        world.is_finite().then_some(world)
    }

    /// Computes the world-space grounded feet coordinates `[x, y, z]` produced by composing
    /// `mesh_translation` (`-86.0` Z) + `extra_player_mesh_offset` through the stand-in's
    /// `rotation`, `draw_scale`, and `draw_scale_3d`.
    pub(super) fn grounded_feet_pos(&self) -> Option<[f32; 3]> {
        let world = self.world_affine()?;
        let feet = [
            world.translation[0] as f32,
            world.translation[1] as f32,
            world.translation[2] as f32,
        ];
        feet.iter().all(|c| c.is_finite()).then_some(feet)
    }
}

/// One occupied `Menumap` podium / co-op lobby stand-in slot (`PlayerStandIn_2` primary plus up
/// to 3 secondary lobby stand-ins `PlayerStandIn_0/1/3`).
///
/// Primary `PlayerStandIn_2` placement/animation parameters (`-86.0` Z, `DrawScale = 1.0`,
/// `Idle_Inventory` `weight = 1.0`, `rate = 1.0`) and presence of secondary `PlayerStandIn_0/1/3`
/// actors are live-confirmed (2026-12-13); multi-slot party assignment order and phase stagger
/// are **`UNVERIFIED`** host choices.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MenumapLobbySlot {
    pub(super) slot_name: String,
    pub(super) is_primary: bool,
    pub(super) class: VaultHunterClass,
    pub(super) transform: MenumapStandInTransform,
    /// Looping `Idle_Inventory` phase offset in seconds (`0.0` for primary; `UNVERIFIED` stagger
    /// for secondary lobby slots).
    pub(super) idle_phase_offset_s: f64,
    /// `Idle_Inventory` playback rate (live-confirmed `1.0` on primary `PlayerStandIn_2`).
    pub(super) idle_anim_rate: f64,
    /// `Idle_Inventory` blend weight (live-confirmed `1.0` on primary `PlayerStandIn_2`).
    pub(super) idle_anim_weight: f32,
}

#[allow(dead_code)]
impl MenumapLobbySlot {
    /// Builds one lobby stand-in slot with live-confirmed `Idle_Inventory` `rate = 1.0, weight = 1.0`.
    pub(super) fn new(
        slot_name: impl Into<String>,
        is_primary: bool,
        class: VaultHunterClass,
        transform: MenumapStandInTransform,
        idle_phase_offset_s: f64,
    ) -> Self {
        Self {
            slot_name: slot_name.into(),
            is_primary,
            class,
            transform,
            idle_phase_offset_s: if idle_phase_offset_s.is_finite() && idle_phase_offset_s >= 0.0 {
                idle_phase_offset_s
            } else {
                0.0
            },
            idle_anim_rate: LoadedRerezMaya::IDLE_ANIM_RATE,
            idle_anim_weight: LoadedRerezMaya::IDLE_ANIM_WEIGHT,
        }
    }
}

/// Deterministic 1-to-4-slot `Menumap` podium & co-op lobby stand-in roster derived from
/// [`MenuStageLayout`] (`PlayerStandIn_2` primary + up to 3 secondary `PlayerStandIn_0/1/3`
/// slots; multi-slot co-op assignment order is `UNVERIFIED` host choice).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct MenumapLobbyStandIns {
    pub(super) slots: Vec<MenumapLobbySlot>,
}

#[allow(dead_code)]
impl MenumapLobbyStandIns {
    /// Assigns `primary_class` to `stage.primary_stand_in` (slot 0) and up to 3 additional
    /// `party_classes` to the non-primary stand-in slots in `stage.stand_ins`, sorted
    /// deterministically by ascending horizontal distance from `primary_stand_in` (tie-broken by
    /// slot name for N7 determinism).
    pub(super) fn from_stage(
        stage: &MenuStageLayout,
        primary_class: VaultHunterClass,
        party_classes: &[VaultHunterClass],
    ) -> Self {
        let mut slots = Vec::with_capacity(MENUMAP_LOBBY_MAX_SLOTS);
        let primary_transform = MenumapStandInTransform::from_stage_slot(&stage.primary_stand_in);
        slots.push(MenumapLobbySlot::new(
            stage.primary_stand_in.name.clone(),
            true,
            primary_class,
            primary_transform,
            0.0,
        ));

        let p_loc = stage.primary_stand_in.location;
        let mut secondary_candidates: Vec<(f64, &crate::pause_movie::MenuStandInSlot)> = stage
            .stand_ins
            .iter()
            .filter(|s| {
                !s.is_primary
                    && !s.name.eq_ignore_ascii_case(&stage.primary_stand_in.name)
                    && s.location.iter().all(|c| c.is_finite())
            })
            .map(|s| {
                let dx = s.location[0] - p_loc[0];
                let dy = s.location[1] - p_loc[1];
                let dz = s.location[2] - p_loc[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                (if d2.is_finite() { d2 } else { f64::MAX }, s)
            })
            .collect();
        secondary_candidates.sort_by(|(da, sa), (db, sb)| {
            da.total_cmp(db).then_with(|| sa.name.cmp(&sb.name))
        });

        // Subtle deterministic phase offsets (seconds) so secondary teammates do not breathe in
        // lockstep (`UNVERIFIED` host polish).
        const PHASE_STAGGER_S: [f64; 3] = [0.73, 1.49, 2.27];
        for (idx, (&class, (_, stage_slot))) in party_classes
            .iter()
            .zip(secondary_candidates.into_iter())
            .take(MENUMAP_LOBBY_MAX_SLOTS - 1)
            .enumerate()
        {
            slots.push(MenumapLobbySlot::new(
                stage_slot.name.clone(),
                false,
                class,
                MenumapStandInTransform::from_stage_slot(stage_slot),
                PHASE_STAGGER_S[idx],
            ));
        }

        Self { slots }
    }

    pub(super) fn primary(&self) -> Option<&MenumapLobbySlot> {
        self.slots.first()
    }

    pub(super) fn secondary(&self) -> &[MenumapLobbySlot] {
        if self.slots.len() > 1 {
            &self.slots[1..]
        } else {
            &[]
        }
    }

    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }
}

/// Converts a UE3 pawn capsule center (`Pawn.Location`, e.g. New-U re-rez) to grounded
/// world-space feet coordinates by subtracting Maya's 80 UU capsule half-height (`UNVERIFIED`
/// host stand-in; matches `ow-assets/src/movement/mover.rs:90`).
pub(super) fn maya_grounded_feet_pos(capsule_center: [f32; 3]) -> [f32; 3] {
    [capsule_center[0], capsule_center[1], capsule_center[2] - 80.0]
}

/// Converts a `Menumap` `PlayerStandIn` actor location to grounded 3rd-person Vault Hunter feet
/// coordinates using the live-confirmed `-86.0 UU` `SkeletalMeshComponent.Translation.Z` offset.
#[allow(dead_code)]
pub(super) fn maya_standin_feet_pos(stand_in_loc: [f32; 3]) -> [f32; 3] {
    [
        stand_in_loc[0],
        stand_in_loc[1],
        stand_in_loc[2] - MAYA_STANDIN_MESH_OFFSET_Z,
    ]
}

/// Computes grounded world-space Vault Hunter feet coordinates from a `Menumap` `PlayerStandIn`
/// taking `Rotation`, `DrawScale`, `DrawScale3D`, and `ExtraPlayerMeshOffset` into account
/// alongside the live-confirmed `[0.0, 0.0, -86.0]` `SkeletalMeshComponent.Translation`.
#[allow(dead_code)]
pub(super) fn maya_standin_feet_pos_with_transform(
    stand_in_loc: [f32; 3],
    rotation: Rotator,
    draw_scale: f32,
    draw_scale_3d: [f32; 3],
    extra_player_mesh_offset: [f32; 3],
) -> Option<[f32; 3]> {
    MenumapStandInTransform::from_location_rotation(stand_in_loc, rotation)
        .with_draw_scale(draw_scale, draw_scale_3d)
        .with_extra_mesh_offset(extra_player_mesh_offset)
        .grounded_feet_pos()
}

pub(super) struct RerezMayaRenderer {
    /// Hologram (`RespawnStage::ReMaterializing`) Maya state, preserved for 100% backwards
    /// compatibility with the New-U re-materialization path.
    pub(super) state: RerezMayaState,
    /// Lazy per-Vault-Hunter GPU mesh/texture cache for primary `Menumap` podium rendering
    /// (`!hologram`, slot 0).
    pub(super) podium_cache: BTreeMap<VaultHunterId, RerezMayaState>,
    /// Lazy per-slot GPU mesh/texture cache for secondary co-op lobby stand-ins (`slots 1..=3`,
    /// keyed by `(slot_index, VaultHunterId)` so duplicate classes in a 4-player lobby never share
    /// skinned vertex buffers).
    pub(super) lobby_secondary_cache: BTreeMap<(usize, VaultHunterId), RerezMayaState>,
    /// Active Vault Hunter class selected for `Menumap` podium mode (defaults to `Siren`).
    pub(super) active_class: VaultHunterClass,
    /// Which prepared cache slot [`Self::draw`] should submit for the current frame.
    pub(super) active_draw_target: Option<ActiveDrawTarget>,
    pub(super) ready_to_draw: bool,
    /// Active grounded podium contact shadow descriptor (`Some` strictly in `Podium`/`Lobby` mode;
    /// `None` in `Hologram` mode or when not prepared; `UNVERIFIED`).
    pub(super) active_contact_shadow: Option<PodiumContactShadow>,
    /// Lazy GPU contact-shadow quad pass created only on first `Podium`/`Lobby` draw (slot 0).
    pub(super) contact_shadow_gpu: Option<PodiumContactShadowPass>,
    /// Ordered prepared `(slot_index, VaultHunterId)` draws for multi-slot `Lobby` mode (`slot 0`
    /// lives in `podium_cache`; `slots 1..=3` live in `lobby_secondary_cache`).
    pub(super) active_lobby_draws: Vec<(usize, VaultHunterId)>,
    /// Prepared grounded radial contact shadows for all active lobby stand-in slots.
    pub(super) active_lobby_shadows: Vec<PodiumContactShadow>,
    /// Lazy GPU contact-shadow passes for secondary lobby stand-ins (`slots 1..=3`).
    pub(super) lobby_shadow_passes: Vec<PodiumContactShadowPass>,
    /// Number of secondary lobby shadow passes uploaded for the current frame.
    pub(super) active_secondary_shadow_count: usize,
    /// Lazy per-Vault-Hunter cooked 3rd-person weapon mesh held in the right-hand socket on
    /// `PlayerStandIn_2` (`Default__PlayerStandIn.bDisplayGear = True`; `UNVERIFIED` attachment).
    pub(super) podium_weapon_cache: BTreeMap<VaultHunterId, Option<LoadedPodiumWeapon>>,
    /// True when the active podium hero's held weapon was skinned and is ready to draw this frame.
    pub(super) podium_weapon_ready: bool,
}

/// Cooked 3rd-person BL2 weapon mesh skinned into `PlayerStandIn_2`'s right-hand weapon socket.
pub(super) struct LoadedPodiumWeapon {
    pub(super) gpu: SkinnedMesh,
    pub(super) bind_palette: Vec<Mat4>,
    /// True once the static `bind_palette` weapon has been compute-skinned into `last_socket_mat`
    /// so unchanged frames skip redundant GPU compute dispatches (`UNVERIFIED` host optimization).
    pub(super) wpn_skinned_once: bool,
    pub(super) last_socket_mat: Option<Mat4>,
}

/// Resolves the canonical Gestalt weapon definition export path in `Startup.upk` for each Vault
/// Hunter's podium display gear (`UNVERIFIED` default starter selection).
fn podium_weapon_gestalt_path(class: VaultHunterClass) -> &'static str {
    match class {
        VaultHunterClass::Siren => "Weap_SMG.GestaltDef_SMG",
        VaultHunterClass::Commando => "Weap_AssaultRifles.GestaltDef_AssaultRifle",
        VaultHunterClass::Gunzerker => "Weap_Pistol.GestaltDef_Pistol",
        VaultHunterClass::Assassin => "Weap_SniperRifles.GestaltDef_SniperRifle",
        VaultHunterClass::Mechromancer => "Weap_Shotguns.GestaltDef_Shotgun",
        VaultHunterClass::Psycho => "Weap_Pistol.GestaltDef_Pistol",
    }
}

/// Loads one coherent cooked 3rd-person BL2 weapon mesh (Body + Barrel + Grip + Stock/Sight) from
/// `Startup.upk` for `PlayerStandIn_2`'s right-hand weapon socket (`bDisplayGear = True`).
fn load_podium_weapon_from_cooked(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene_format: wgpu::TextureFormat,
    cooked: &Path,
    class: VaultHunterClass,
) -> Option<LoadedPodiumWeapon> {
    let startup_path = ow_core::install::resolve_or_join(cooked, "Startup.upk").ok()?;
    let pkg = ow_package::package::Package::load(&startup_path).ok()?;
    let gestalt_path = podium_weapon_gestalt_path(class);
    let def_exp = pkg.find_export(gestalt_path).ok().flatten()?;
    let def = ow_assets::gestalt_mesh::decode_gestalt_def(&pkg, def_exp).ok()?;
    // Pick one coherent fragment per major part group (body, barrel, grip, stock, sight) so the
    // weapon renders as a single crisp gun instead of overlapping every manufacturer variant.
    let mut picked: Vec<&str> = Vec::new();
    for prefix in ["Body", "Barrel", "Grip", "Stock", "Sight"] {
        if let Some(frag) = def
            .parts
            .iter()
            .find(|f| {
                let lo = f.fragment_name.to_ascii_lowercase();
                let pref = prefix.to_ascii_lowercase();
                (lo.starts_with(&pref) || lo.contains(&format!("_{pref}")))
                    && !lo.contains("none")
                    && (lo.contains("maliwan")
                        || lo.contains("dahl")
                        || lo.contains("hyperion")
                        || lo.contains("jakobs"))
            })
            .or_else(|| {
                def.parts.iter().find(|f| {
                    let lo = f.fragment_name.to_ascii_lowercase();
                    let pref = prefix.to_ascii_lowercase();
                    (lo.starts_with(&pref) || lo.contains(&format!("_{pref}")))
                        && !lo.contains("none")
                })
            })
            && !picked.contains(&frag.fragment_name.as_str())
        {
            picked.push(frag.fragment_name.as_str());
        }
    }
    if picked.is_empty() {
        for f in def.parts.iter().take(4) {
            picked.push(f.fragment_name.as_str());
        }
    }
    let assembled = ow_assets::gestalt_mesh::assemble_gestalt_weapon(&pkg, def_exp, &picked).ok()?;
    let skeleton = Skeleton::new(&assembled.mesh).ok()?;
    let bind_pose = skeleton.bind_pose();
    let bind_palette: Vec<Mat4> = skin_matrices(&skeleton, &bind_pose)
        .iter()
        .map(Affine::to_engine)
        .collect();
    let normals = if assembled.normals.len() == assembled.mesh.vertices.len() {
        assembled.normals.clone()
    } else {
        bind_normals(&assembled.mesh)
    };
    let slot_count = assembled
        .mesh
        .sections
        .iter()
        .map(|s| usize::from(s.material) + 1)
        .max()
        .unwrap_or(1)
        .max(assembled.material_paths.len());
    let mut specs = Vec::with_capacity(slot_count);
    for slot_idx in 0..slot_count {
        // Resolve the material's cooked diffuse texture from `Startup.upk` / TFC when present.
        let mat_path = assembled
            .material_paths
            .get(slot_idx)
            .map(String::as_str)
            .unwrap_or("");
        let mut gpu_diffuse = None;
        if !mat_path.is_empty()
            && let Ok(Some(mat_exp)) = pkg.find_export(mat_path)
            && let Ok(Some(tex_ref)) = find_diffuse_texture_ref_in_material(&pkg, mat_exp)
            && let Ok(tex) = ow_assets::texture::read_texture_for_gpu(
                &pkg,
                tex_ref,
                4,
                &ow_package::props::NoArrayTypes,
                cooked,
            )
        {
            gpu_diffuse = Some(tex);
        }
        let color_fallback = if gpu_diffuse.is_some() {
            [1.0, 1.0, 1.0]
        } else {
            // Gunmetal dark charcoal / Maliwan steel fallback when material uses Master_Gun.
            [0.14, 0.17, 0.21]
        };
        specs.push(SkinnedMaterialSpec {
            base: SkinnedMaterialInput {
                diffuse_tint: color_fallback,
                ..SkinnedMaterialInput::default()
            },
            gpu_diffuse,
            ..SkinnedMaterialSpec::default()
        });
    }
    let shared = Arc::new(SkinnedSharedPipelines::new(device, scene_format));
    let gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
        device,
        queue,
        shared,
        &assembled.mesh,
        Some(&normals),
        &specs,
        Some(PODIUM_SLOT_MIP_CAP),
    )
    .ok()?;
    Some(LoadedPodiumWeapon {
        gpu,
        bind_palette,
        wpn_skinned_once: false,
        last_socket_mat: None,
    })
}

/// Scans a cooked `MaterialInstanceConstant` / `Material` export's `TextureParameterValues` for a
/// diffuse texture reference (`p_Diffuse`, `Diffuse`, or first texture parameter).
fn find_diffuse_texture_ref_in_material(
    pkg: &ow_package::package::Package,
    mat_exp: i32,
) -> Result<Option<i32>, ow_package::package::PackageError> {
    let Ok(tagged) = ow_package::props::read_tagged(pkg, mat_exp, 4, &HeroMatiArrayTyper) else {
        return Ok(None);
    };
    let mut first_tex: Option<i32> = None;
    for entry in &tagged.entries {
        if entry.name.eq_ignore_ascii_case("TextureParameterValues")
            && let ow_package::props::PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let ow_package::props::PropValue::Struct { fields, .. } = item {
                    let mut pname = String::new();
                    let mut tref: i32 = 0;
                    for f in fields {
                        if f.name.eq_ignore_ascii_case("ParameterName")
                            && let ow_package::props::PropValue::Name(n) = &f.value
                        {
                            pname = n.clone();
                        } else if f.name.eq_ignore_ascii_case("ParameterValue")
                            && let ow_package::props::PropValue::Object(r) = &f.value
                        {
                            tref = *r;
                        }
                    }
                    if tref > 0 {
                        let lo = pname.to_ascii_lowercase();
                        if lo.contains("diffuse") || lo.contains("dif") {
                            return Ok(Some(tref));
                        }
                        if first_tex.is_none() {
                            first_tex = Some(tref);
                        }
                    }
                }
            }
        }
    }
    Ok(first_tex)
}

impl RerezMayaRenderer {
    pub(super) fn new() -> Self {
        Self {
            state: RerezMayaState::Uninitialized,
            podium_cache: BTreeMap::new(),
            lobby_secondary_cache: BTreeMap::new(),
            active_class: VaultHunterClass::Siren,
            active_draw_target: None,
            ready_to_draw: false,
            active_contact_shadow: None,
            contact_shadow_gpu: None,
            active_lobby_draws: Vec::new(),
            active_lobby_shadows: Vec::new(),
            lobby_shadow_passes: Vec::new(),
            active_secondary_shadow_count: 0,
            podium_weapon_cache: BTreeMap::new(),
            podium_weapon_ready: false,
        }
    }

    /// Selects the active Vault Hunter class for `Menumap` podium rendering (`!hologram`).
    /// Does not perform any disk or GPU work eagerly; the selected class is loaded lazily on the
    /// next [`Self::prepare_at_feet`] / [`Self::prepare_at_standin`] call.
    #[allow(dead_code)]
    pub(super) fn set_active_vault_hunter(&mut self, class: VaultHunterClass) {
        if self.active_class != class {
            self.active_class = class;
            if matches!(
                self.active_draw_target,
                Some(ActiveDrawTarget::Podium(_) | ActiveDrawTarget::Lobby)
            ) {
                self.ready_to_draw = false;
                self.active_draw_target = None;
                self.active_contact_shadow = None;
                self.active_lobby_draws.clear();
                self.active_lobby_shadows.clear();
                self.active_secondary_shadow_count = 0;
            }
        }
    }

    /// Returns the currently active Vault Hunter class for `Menumap` podium rendering (defaults to
    /// [`VaultHunterClass::Siren`]).
    #[allow(dead_code)]
    pub(super) fn active_vault_hunter(&self) -> VaultHunterClass {
        self.active_class
    }

    /// Returns the lazy podium cache entry for `class`, or `None` if `class` has not been
    /// requested yet.
    #[allow(dead_code)]
    pub(super) fn cached_podium_state(&self, class: VaultHunterClass) -> Option<&RerezMayaState> {
        self.podium_cache.get(&vault_hunter_to_asset_id(class))
    }

    /// Returns how many Vault Hunter classes currently have entries in the lazy podium cache.
    #[allow(dead_code)]
    pub(super) fn cached_podium_count(&self) -> usize {
        self.podium_cache.len()
    }

    /// Returns the number of prepared stand-in slots ready for the current frame (`1` in single
    /// `Podium` mode, `1..=4` in `Lobby` mode, `0` when not prepared or in `Hologram` mode).
    #[allow(dead_code)]
    pub(super) fn active_lobby_slot_count(&self) -> usize {
        if !self.ready_to_draw {
            return 0;
        }
        match self.active_draw_target {
            Some(ActiveDrawTarget::Podium(_)) => 1,
            Some(ActiveDrawTarget::Lobby) => self.active_lobby_draws.len(),
            Some(ActiveDrawTarget::Hologram) | None => 0,
        }
    }

    /// Returns all active grounded podium contact shadows for the current frame (empty in
    /// `Hologram` mode; 1..=4 in `Lobby` mode; `UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn lobby_contact_shadows(&self) -> &[PodiumContactShadow] {
        if !self.ready_to_draw
            || !matches!(
                self.active_draw_target,
                Some(ActiveDrawTarget::Podium(_) | ActiveDrawTarget::Lobby)
            )
        {
            return &[];
        }
        &self.active_lobby_shadows
    }

    /// Returns the live world-space [`Affine`] of the active primary podium hero's right-hand
    /// weapon socket (`Weapon` / `R_Weapon_Bone` / `RightHand`), or `None` when not in
    /// `Podium`/`Lobby` mode or unavailable (`UNVERIFIED` host attachment pose).
    #[allow(dead_code)]
    pub(super) fn podium_weapon_socket_affine(&self) -> Option<Affine> {
        if !self.ready_to_draw {
            return None;
        }
        match self.active_draw_target {
            Some(ActiveDrawTarget::Podium(id)) => {
                let Some(RerezMayaState::Ready(loaded)) = self.podium_cache.get(&id) else {
                    return None;
                };
                loaded.weapon_socket_affine()
            }
            Some(ActiveDrawTarget::Lobby) => {
                let &(slot_idx, id) = self.active_lobby_draws.first()?;
                let state = if slot_idx == 0 {
                    self.podium_cache.get(&id)
                } else {
                    self.lobby_secondary_cache.get(&(slot_idx, id))
                };
                let Some(RerezMayaState::Ready(loaded)) = state else {
                    return None;
                };
                loaded.weapon_socket_affine()
            }
            Some(ActiveDrawTarget::Hologram) | None => None,
        }
    }

    /// Returns the live world-space 4x4 column-major transform (`Mat4::cols`) of the active
    /// `Menumap` podium hero's right-hand weapon socket (`Weapon` / `R_Weapon_Bone` / `RightHand`),
    /// or `None` when not in `Podium`/`Lobby` mode, not ready, or the skeleton carries no weapon
    /// socket (`UNVERIFIED` host attachment pose).
    pub(super) fn podium_weapon_socket_transform(&self) -> Option<[[f32; 4]; 4]> {
        let affine = self.podium_weapon_socket_affine()?;
        let mat = affine.to_engine();
        mat.is_finite().then_some(mat.cols)
    }

    /// Returns the live world-space 4x4 column-major transform (`Mat4::cols`) of lobby stand-in
    /// slot `slot_index` (`0..4`)'s right-hand weapon socket (`UNVERIFIED` host attachment pose).
    #[allow(dead_code)]
    pub(super) fn lobby_weapon_socket_transform(&self, slot_index: usize) -> Option<[[f32; 4]; 4]> {
        if !self.ready_to_draw {
            return None;
        }
        match self.active_draw_target {
            Some(ActiveDrawTarget::Podium(_)) if slot_index == 0 => {
                self.podium_weapon_socket_transform()
            }
            Some(ActiveDrawTarget::Lobby) => {
                let &(idx, id) = self
                    .active_lobby_draws
                    .iter()
                    .find(|(s, _)| *s == slot_index)?;
                let state = if idx == 0 {
                    self.podium_cache.get(&id)
                } else {
                    self.lobby_secondary_cache.get(&(idx, id))
                };
                let Some(RerezMayaState::Ready(loaded)) = state else {
                    return None;
                };
                loaded.weapon_socket_transform()
            }
            _ => None,
        }
    }

    /// Returns the active grounded podium contact shadow descriptor (`Some` strictly in
    /// `Podium`/`Lobby` mode while prepared, strictly `None` in `Hologram` mode; `UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn active_contact_shadow(&self) -> Option<PodiumContactShadow> {
        if !self.is_contact_shadow_visible() {
            return None;
        }
        self.active_contact_shadow
            .or_else(|| self.active_lobby_shadows.first().copied())
    }

    /// Returns the active podium contact shadow converted to [`GroundShadowVisual`] for optional
    /// external `VfxRenderer` submission (`None` in `Hologram` mode; `UNVERIFIED`).
    #[allow(dead_code)]
    pub(super) fn active_ground_shadow_visual(&self) -> Option<GroundShadowVisual> {
        self.active_contact_shadow()
            .map(|s| s.to_ground_shadow_visual())
    }

    /// True iff the grounded podium contact shadow is active for the current frame (strictly
    /// `true` only in prepared `Podium`/`Lobby` mode, strictly `false` in `Hologram` mode).
    #[allow(dead_code)]
    pub(super) fn is_contact_shadow_visible(&self) -> bool {
        self.ready_to_draw
            && matches!(
                self.active_draw_target,
                Some(ActiveDrawTarget::Podium(_) | ActiveDrawTarget::Lobby)
            )
            && (self.active_contact_shadow.is_some_and(|s| s.is_valid())
                || self.active_lobby_shadows.iter().any(PodiumContactShadow::is_valid))
    }

    /// CPU-side lazy podium asset loader with missing-DLC caching: returns the decoded
    /// [`LoadedVaultHunterPodiumMesh`] on success, or records [`RerezMayaState::Unavailable`] for
    /// `class` in [`Self::podium_cache`] without panicking when `cooked` is absent or the optional
    /// DLC package (`Tulip` / `Lilac`) is not installed.
    pub(super) fn load_podium_cpu_or_mark_unavailable(
        &mut self,
        class: VaultHunterClass,
        cooked: Option<&Path>,
    ) -> Result<LoadedVaultHunterPodiumMesh, String> {
        let id = vault_hunter_to_asset_id(class);
        let Some(dir) = cooked else {
            self.podium_cache.insert(id, RerezMayaState::Unavailable);
            return Err(format!("no cooked directory available for {class:?}"));
        };
        match ow_assets::skeletal_lods::load_vault_hunter_podium_mesh(dir, id) {
            Ok(loaded) => Ok(loaded),
            Err(err) => {
                self.podium_cache.insert(id, RerezMayaState::Unavailable);
                Err(err)
            }
        }
    }

    /// Uploads a CPU-decoded [`LoadedVaultHunterPodiumMesh`] (body + optional head + per-slot
    /// diffuse/normal/mask textures + `Idle_Inventory` clip) into GPU buffers with
    /// [`maya_renderer_style`].
    #[allow(dead_code)]
    pub(super) fn upload_podium_mesh(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        podium: LoadedVaultHunterPodiumMesh,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        Self::upload_podium_mesh_with_cooked(device, queue, scene_format, podium, None, hologram)
    }

    /// Uploads a CPU-decoded [`LoadedVaultHunterPodiumMesh`] into GPU buffers, resolving per-slot
    /// multi-section body & head diffuse/normal/mask/emissive textures from `cooked` when present
    /// so secondary slots (hair, eyes/visor, armor, emissive accents) never bleed material 0
    /// (`UNVERIFIED` host presentation).
    pub(super) fn upload_podium_mesh_with_cooked(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        podium: LoadedVaultHunterPodiumMesh,
        cooked: Option<&Path>,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        let body_skeleton = Skeleton::new(&podium.body_mesh.mesh)
            .map_err(|e| format!("building {:?} body skeleton: {e}", podium.id))?;
        let body_normals = bind_normals(&podium.body_mesh.mesh);
        let (shadow_half_xy, hero_height_uu) = mesh_bind_shadow_bounds(&podium.body_mesh.mesh);
        let body_sockets = podium.body_mesh.sockets.clone();

        let fallback_color = if hologram {
            crate::anim::gpu::SKIN_COLOR
        } else {
            let [r, g, b] = podium.spec.fallback_tint_rgb;
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
            ]
        };

        let (body_slot_mats, head_slot_mats) = match cooked {
            Some(dir) if !hologram => resolve_podium_slot_materials_from_cooked(dir, &podium),
            _ => (Vec::new(), Vec::new()),
        };

        let shared = Arc::new(SkinnedSharedPipelines::new(device, scene_format));
        let body_specs = build_hero_material_specs(
            &podium.body_mesh,
            false,
            podium.body_diffuse.as_ref(),
            podium.body_normal.as_ref(),
            podium.head_diffuse.as_ref(),
            podium.head_normal.as_ref(),
            &body_slot_mats,
            fallback_color,
            hologram,
        );
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &podium.body_mesh.mesh,
            Some(&body_normals),
            &body_specs,
            Some(PODIUM_SLOT_MIP_CAP),
        )
        .map_err(|e| format!("uploading {:?} body mesh: {e}", podium.id))?;

        let idle_clip = podium.idle_clip;
        let body_pose = if let Some(ref clip) = idle_clip {
            body_skeleton
                .sample(clip, 0.0, crate::anim::pose::Wrap::Loop)
                .unwrap_or_else(|_| body_skeleton.bind_pose())
        } else {
            body_skeleton.bind_pose()
        };
        let body_palette: Vec<Mat4> = skin_matrices(&body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();

        let mut head_master_map = Vec::new();
        let head_diffuse_ref = podium.head_diffuse.as_ref();
        let head_normal_ref = podium.head_normal.as_ref();
        let body_diffuse_ref = podium.body_diffuse.as_ref();
        let body_normal_ref = podium.body_normal.as_ref();
        let head = podium.head_mesh.and_then(|head_native| {
            let head_skel = Skeleton::new(&head_native.mesh).ok()?;
            let head_normals = bind_normals(&head_native.mesh);
            let head_specs = build_hero_material_specs(
                &head_native,
                true,
                head_diffuse_ref,
                head_normal_ref,
                body_diffuse_ref,
                body_normal_ref,
                &head_slot_mats,
                fallback_color,
                hologram,
            );
            let head_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                device,
                queue,
                shared,
                &head_native.mesh,
                Some(&head_normals),
                &head_specs,
                Some(PODIUM_SLOT_MIP_CAP),
            )
            .ok()?;
            let bone_map =
                crate::inventory_scene::build_master_pose_map(&body_skeleton, &head_skel);
            let head_pose =
                crate::inventory_scene::evaluate_master_pose(&head_skel, &bone_map, &body_pose);
            let head_palette: Vec<Mat4> = skin_matrices(&head_skel, &head_pose)
                .iter()
                .map(Affine::to_engine)
                .collect();
            head_master_map = bone_map;
            Some((head_skel, head_palette, head_gpu))
        });

        Ok(LoadedRerezMaya {
            body_skeleton,
            body_palette,
            body_gpu,
            head,
            idle_clip,
            head_master_map,
            anim_origin: Instant::now(),
            body_pose,
            body_sockets,
            last_world_affine: None,
            shadow_half_xy,
            hero_height_uu,
        })
    }

    /// Loads and uploads Vault Hunter `class`'s 3rd-person body + head mesh with either the cyan
    /// New-U hologram style (`hologram == true`) or natural BL2 cel-shaded podium style
    /// (`hologram == false`).
    pub(super) fn load_vault_hunter_with_style(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        cooked: &Path,
        class: VaultHunterClass,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        let id = vault_hunter_to_asset_id(class);
        let podium = ow_assets::skeletal_lods::load_vault_hunter_podium_mesh(cooked, id)?;
        Self::upload_podium_mesh_with_cooked(
            device,
            queue,
            scene_format,
            podium,
            Some(cooked),
            hologram,
        )
    }

    pub(super) fn load_with_style(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        cooked: &Path,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        Self::load_vault_hunter_with_style(
            device,
            queue,
            scene_format,
            cooked,
            VaultHunterClass::Siren,
            hologram,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        visual: Option<RerezMayaVisual>,
    ) {
        self.ready_to_draw = false;
        self.podium_weapon_ready = false;
        self.active_draw_target = None;
        self.active_contact_shadow = None;
        self.active_lobby_draws.clear();
        self.active_lobby_shadows.clear();
        self.active_secondary_shadow_count = 0;
        let Some(vis) = visual else {
            return;
        };
        if matches!(self.state, RerezMayaState::Uninitialized) {
            if let Some(dir) = cooked {
                // Load real textured Siren body & head (`hologram = false`) so the bottom-to-top
                // New-U digistruct sweep reveals authentic Maya below the glowing cyan scanline
                // (`14_real_rerez_at_station.png`, `14b_real_rerez_late.png`; UNVERIFIED).
                match Self::load_with_style(device, queue, scene_format, dir, false) {
                    Ok(loaded) => self.state = RerezMayaState::Ready(Box::new(loaded)),
                    Err(_) => self.state = RerezMayaState::Unavailable,
                }
            } else {
                self.state = RerezMayaState::Unavailable;
            }
        }
        let RerezMayaState::Ready(loaded) = &mut self.state else {
            return;
        };
        let _ = &loaded.body_skeleton;
        let yaw_ru = frame::normalize_axis(trunc_i64_wrap_i32(round_half_even(
            f64::from(vis.yaw_rad) * (65536.0 / std::f64::consts::TAU),
        )));
        // Maya's capsule half-height is 80 uu (`ow-assets/src/movement/mover.rs:90`); `Skel_SirenBody`
        // has feet at local Z = 0 facing +X.
        let feet_pos = maya_grounded_feet_pos(vis.location);
        let Some(world_affine) = Placement::new(
            feet_pos,
            Rotator::new(0, yaw_ru, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine() else {
            return;
        };
        loaded.last_world_affine = Some(world_affine);
        let world_mat = world_affine.to_engine();
        let elapsed = loaded.anim_origin.elapsed().as_secs_f64();
        loaded.update_pose_at(elapsed);
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        // Bottom-to-top New-U digistruct materialization sweep: early progress clips near boots
        // (`14_real_rerez_at_station.png`), late progress reveals full textured Maya wrapped in a
        // soft cyan Fresnel halo (`14b_real_rerez_late.png`; UNVERIFIED).
        let (digi_params, rim_vec, tint_vec) =
            rerez_digistruct_shader_params(feet_pos[2], loaded.hero_height_uu, vis.progress);
        loaded.body_gpu.set_foot_grounding(None);
        loaded.body_gpu.set_rerez_digistruct(digi_params);
        loaded.body_gpu.set_fresnel_rim(rim_vec);
        loaded.body_gpu.set_status_tint(tint_vec);
        let mut rerez_lighting = *lighting;
        rerez_lighting.sky_upper = [
            (rerez_lighting.sky_upper[0] * 0.65 + 0.08).min(1.4),
            (rerez_lighting.sky_upper[1] * 0.65 + 0.28).min(1.4),
            (rerez_lighting.sky_upper[2] * 0.65 + 0.52).min(1.4),
        ];
        loaded.body_gpu.set_view(queue, vp, &rerez_lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_foot_grounding(None);
            head_gpu.set_rerez_digistruct(digi_params);
            head_gpu.set_fresnel_rim(rim_vec);
            head_gpu.set_status_tint(tint_vec);
            head_gpu.set_view(queue, vp, &rerez_lighting);
        }
        self.active_draw_target = Some(ActiveDrawTarget::Hologram);
        self.ready_to_draw = true;
    }

    /// Skins the active Vault Hunter's 3rd-person body + head at a `PlayerStandIn` actor location
    /// `feet_pos` (subtracting the live-confirmed `86.0 UU` `SkeletalMeshComponent.Translation.Z`
    /// offset so boots ground cleanly on the Pandora dirt) facing `rotation.yaw` under natural
    /// scene `lighting`, animated in `Idle_Inventory` (`weight = 1.0`, `rate = 1.0`), used for
    /// the live `Menumap.upk` Front-End podium (`PlayerStandIn`; lane WE-INT / WE3 / WE-POLISH /
    /// WF2 / WC-10 / P5-02B; AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// In `Podium` mode (`!hologram`), also prepares the grounded soft radial contact-shadow pass
    /// beneath the hero's boots and enables near-boot grounded AO. In `Hologram` mode (`hologram`),
    /// the contact shadow is strictly suppressed.
    ///
    /// If an optional DLC class package (`Mechromancer` / `Tulip`, `Psycho` / `Lilac`) is not
    /// installed, caches [`RerezMayaState::Unavailable`] for that class and returns cleanly
    /// without panicking or failing the frame.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_at_feet(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        feet_pos: [f32; 3],
        rotation: Rotator,
        hologram: bool,
    ) {
        let standin = MenumapStandInTransform::from_location_rotation(
            feet_pos,
            Rotator::new(0, frame::normalize_axis(rotation.yaw), 0),
        );
        self.prepare_at_standin(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            cooked,
            &standin,
            hologram,
        );
    }

    /// Skins the active Vault Hunter's 3rd-person body + head at a full UE3
    /// [`MenumapStandInTransform`] (`Location`, `Rotation`, `DrawScale`, `DrawScale3D`,
    /// `SkeletalMeshComponent.Translation`, `ExtraPlayerMeshOffset`, `mesh_scale`), scaling the
    /// grounded radial contact shadow proportionally in `Podium` mode (`!hologram`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_at_standin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        standin: &MenumapStandInTransform,
        hologram: bool,
    ) {
        self.ready_to_draw = false;
        self.podium_weapon_ready = false;
        self.active_draw_target = None;
        self.active_contact_shadow = None;
        self.active_lobby_draws.clear();
        self.active_lobby_shadows.clear();
        self.active_secondary_shadow_count = 0;
        let Some(world_affine) = standin.world_affine() else {
            return;
        };
        let Some(grounded_pos) = standin.grounded_feet_pos() else {
            return;
        };
        let world_mat = world_affine.to_engine();

        if hologram {
            if matches!(self.state, RerezMayaState::Uninitialized) {
                if let Some(dir) = cooked {
                    match Self::load_with_style(device, queue, scene_format, dir, true) {
                        Ok(loaded) => self.state = RerezMayaState::Ready(Box::new(loaded)),
                        Err(_) => self.state = RerezMayaState::Unavailable,
                    }
                } else {
                    self.state = RerezMayaState::Unavailable;
                }
            }
            let RerezMayaState::Ready(loaded) = &mut self.state else {
                return;
            };
            loaded.last_world_affine = Some(world_affine);
            if loaded
                .body_gpu
                .skin(queue, encoder, &loaded.body_palette, &world_mat)
                .is_err()
            {
                return;
            }
            loaded.body_gpu.set_foot_grounding(None);
            loaded.body_gpu.set_view(queue, vp, lighting);
            if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
                && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
            {
                head_gpu.set_foot_grounding(None);
                head_gpu.set_view(queue, vp, lighting);
            }
            self.active_draw_target = Some(ActiveDrawTarget::Hologram);
            self.ready_to_draw = true;
            return;
        }

        let active_class = self.active_class;
        let active_id = vault_hunter_to_asset_id(active_class);
        if !self.podium_cache.contains_key(&active_id) {
            if let Ok(cpu_mesh) = self.load_podium_cpu_or_mark_unavailable(active_class, cooked) {
                match Self::upload_podium_mesh_with_cooked(
                    device,
                    queue,
                    scene_format,
                    cpu_mesh,
                    cooked,
                    false,
                ) {
                    Ok(loaded) => {
                        self.podium_cache
                            .insert(active_id, RerezMayaState::Ready(Box::new(loaded)));
                    }
                    Err(_) => {
                        self.podium_cache
                            .insert(active_id, RerezMayaState::Unavailable);
                    }
                }
            }
        }

        let Some(RerezMayaState::Ready(loaded)) = self.podium_cache.get_mut(&active_id) else {
            return;
        };
        loaded.last_world_affine = Some(world_affine);
        let elapsed_secs = loaded.anim_origin.elapsed().as_secs_f64();
        loaded.update_pose_with_rate_and_weight(
            elapsed_secs,
            LoadedRerezMaya::IDLE_ANIM_RATE,
            LoadedRerezMaya::IDLE_ANIM_WEIGHT,
        );
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        // Enable subtle near-boot grounded AO on the hero mesh + prepare grounded radial podium
        // contact shadow directly under the boots (UNVERIFIED host presentation).
        loaded.body_gpu.set_foot_grounding(Some(grounded_pos[2]));
        loaded.body_gpu.set_view(queue, vp, lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_foot_grounding(None);
            head_gpu.set_view(queue, vp, lighting);
        }

        let shadow_half_xy = loaded.shadow_half_xy;
        let hero_height_uu = loaded.hero_height_uu;
        let (scale_xy, scale_z) = standin.effective_scale_xy_z();
        let contact_shadow = PodiumContactShadow::for_podium_feet_scaled(
            grounded_pos,
            lighting.sun_direction,
            shadow_half_xy,
            hero_height_uu,
            scale_xy,
            scale_z,
        );
        if let Some(ref shadow) = contact_shadow {
            let needs_init = self
                .contact_shadow_gpu
                .as_ref()
                .is_none_or(|p| p.format != scene_format);
            if needs_init {
                self.contact_shadow_gpu = Some(PodiumContactShadowPass::new(device, scene_format));
            }
            if let Some(ref shadow_pass) = self.contact_shadow_gpu {
                shadow_pass.upload(queue, vp, shadow);
            }
            self.active_lobby_shadows.push(*shadow);
        }
        self.active_contact_shadow = contact_shadow;
        self.active_draw_target = Some(ActiveDrawTarget::Podium(active_id));
        self.ready_to_draw = true;

        // Wire `podium_weapon_socket_transform()` so the active Vault Hunter on `PlayerStandIn_2`
        // holds their equipped 3rd-person weapon (`Default__PlayerStandIn.bDisplayGear = True`).
        if let Some(socket_cols) = self.podium_weapon_socket_transform() {
            let base_socket_affine = self.podium_weapon_socket_affine();
            if !self.podium_weapon_cache.contains_key(&active_id) {
                let loaded_wpn = cooked.and_then(|dir| {
                    load_podium_weapon_from_cooked(device, queue, scene_format, dir, active_class)
                });
                self.podium_weapon_cache.insert(active_id, loaded_wpn);
            }
            if let Some(Some(wpn)) = self.podium_weapon_cache.get_mut(&active_id) {
                // Adjust 3rd-person Gestalt weapon local grip orientation so the receiver sits
                // naturally in Maya's relaxed right hand (barrel angled forward/downward clear of
                // her torso & leg instead of pointing vertically straight into her chest;
                // `UNVERIFIED` host 3rd-person grip calibration).
                let grip_adjust = Placement::new(
                    [-4.0, 4.5, -2.5],
                    Rotator::new(-10_500, 1_800, 0),
                    0.76,
                    [1.0, 1.0, 1.0],
                )
                .affine();
                let socket_affine = grip_adjust
                    .zip(base_socket_affine)
                    .map(|(g, sock)| g.then(&sock));
                let socket_mat = socket_affine
                    .filter(|a| a.is_finite())
                    .map(|a| a.to_engine())
                    .unwrap_or(Mat4 { cols: socket_cols });
                let socket_unchanged = wpn.wpn_skinned_once
                    && wpn.last_socket_mat.as_ref().is_some_and(|prev| {
                        prev.cols
                            .iter()
                            .flatten()
                            .zip(socket_mat.cols.iter().flatten())
                            .all(|(&a, &b)| (a - b).abs() <= 1e-5)
                    });
                let skinned_ok = if socket_unchanged {
                    true
                } else if wpn
                    .gpu
                    .skin(queue, encoder, &wpn.bind_palette, &socket_mat)
                    .is_ok()
                {
                    wpn.wpn_skinned_once = true;
                    wpn.last_socket_mat = Some(socket_mat);
                    true
                } else {
                    false
                };
                if skinned_ok {
                    wpn.gpu.set_foot_grounding(None);
                    wpn.gpu.set_view(queue, vp, lighting);
                    self.podium_weapon_ready = true;
                }
            }
        }
    }

    /// Skins up to [`MENUMAP_LOBBY_MAX_SLOTS`] (`4`) simultaneous Vault Hunter stand-ins
    /// (`PlayerStandIn_2` primary at index 0 + up to 3 secondary co-op lobby stand-ins
    /// `PlayerStandIn_0/1/3`), each with its own [`MenumapStandInTransform`], `Idle_Inventory`
    /// playback (`weight = 1.0`, `rate = 1.0`), grounded radial contact shadow, and weapon socket
    /// transform (`UNVERIFIED` multi-slot lobby renderer).
    #[allow(dead_code, clippy::too_many_arguments)]
    pub(super) fn prepare_lobby_standins(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        cooked: Option<&Path>,
        slots: &[MenumapLobbySlot],
    ) {
        self.ready_to_draw = false;
        self.podium_weapon_ready = false;
        self.active_draw_target = None;
        self.active_contact_shadow = None;
        self.active_lobby_draws.clear();
        self.active_lobby_shadows.clear();
        self.active_secondary_shadow_count = 0;

        if slots.is_empty() {
            return;
        }
        if let Some(first) = slots.first() {
            self.active_class = first.class;
        }

        let mut secondary_shadow_idx = 0usize;
        for (slot_idx, slot) in slots.iter().take(MENUMAP_LOBBY_MAX_SLOTS).enumerate() {
            let Some(world_affine) = slot.transform.world_affine() else {
                continue;
            };
            let Some(grounded_pos) = slot.transform.grounded_feet_pos() else {
                continue;
            };
            let world_mat = world_affine.to_engine();
            let id = vault_hunter_to_asset_id(slot.class);

            if slot_idx == 0 {
                if !self.podium_cache.contains_key(&id) {
                    if let Ok(cpu_mesh) =
                        self.load_podium_cpu_or_mark_unavailable(slot.class, cooked)
                    {
                        match Self::upload_podium_mesh_with_cooked(
                            device,
                            queue,
                            scene_format,
                            cpu_mesh,
                            cooked,
                            false,
                        ) {
                            Ok(loaded) => {
                                self.podium_cache
                                    .insert(id, RerezMayaState::Ready(Box::new(loaded)));
                            }
                            Err(_) => {
                                self.podium_cache.insert(id, RerezMayaState::Unavailable);
                            }
                        }
                    }
                }
            } else if !self.lobby_secondary_cache.contains_key(&(slot_idx, id)) {
                let loaded_state = match cooked {
                    Some(dir) => {
                        match ow_assets::skeletal_lods::load_vault_hunter_podium_mesh(dir, id) {
                            Ok(cpu_mesh) => match Self::upload_podium_mesh_with_cooked(
                                device,
                                queue,
                                scene_format,
                                cpu_mesh,
                                cooked,
                                false,
                            ) {
                                Ok(loaded) => RerezMayaState::Ready(Box::new(loaded)),
                                Err(_) => RerezMayaState::Unavailable,
                            },
                            Err(_) => RerezMayaState::Unavailable,
                        }
                    }
                    None => RerezMayaState::Unavailable,
                };
                self.lobby_secondary_cache
                    .insert((slot_idx, id), loaded_state);
            }

            let target_state = if slot_idx == 0 {
                self.podium_cache.get_mut(&id)
            } else {
                self.lobby_secondary_cache.get_mut(&(slot_idx, id))
            };
            let Some(RerezMayaState::Ready(loaded)) = target_state else {
                continue;
            };

            loaded.last_world_affine = Some(world_affine);
            let elapsed_secs = loaded.anim_origin.elapsed().as_secs_f64() + slot.idle_phase_offset_s;
            loaded.update_pose_with_rate_and_weight(
                elapsed_secs,
                slot.idle_anim_rate,
                slot.idle_anim_weight,
            );
            if loaded
                .body_gpu
                .skin(queue, encoder, &loaded.body_palette, &world_mat)
                .is_err()
            {
                continue;
            }
            loaded.body_gpu.set_foot_grounding(Some(grounded_pos[2]));
            loaded.body_gpu.set_view(queue, vp, lighting);
            if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
                && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
            {
                head_gpu.set_foot_grounding(None);
                head_gpu.set_view(queue, vp, lighting);
            }

            let (scale_xy, scale_z) = slot.transform.effective_scale_xy_z();
            let shadow = PodiumContactShadow::for_podium_feet_scaled(
                grounded_pos,
                lighting.sun_direction,
                loaded.shadow_half_xy,
                loaded.hero_height_uu,
                scale_xy,
                scale_z,
            );
            if let Some(s) = shadow {
                if slot_idx == 0 {
                    let needs_init = self
                        .contact_shadow_gpu
                        .as_ref()
                        .is_none_or(|p| p.format != scene_format);
                    if needs_init {
                        self.contact_shadow_gpu =
                            Some(PodiumContactShadowPass::new(device, scene_format));
                    }
                    if let Some(ref shadow_pass) = self.contact_shadow_gpu {
                        shadow_pass.upload(queue, vp, &s);
                    }
                    self.active_contact_shadow = Some(s);
                } else {
                    if secondary_shadow_idx >= self.lobby_shadow_passes.len() {
                        self.lobby_shadow_passes
                            .push(PodiumContactShadowPass::new(device, scene_format));
                    } else if self.lobby_shadow_passes[secondary_shadow_idx].format != scene_format
                    {
                        self.lobby_shadow_passes[secondary_shadow_idx] =
                            PodiumContactShadowPass::new(device, scene_format);
                    }
                    self.lobby_shadow_passes[secondary_shadow_idx].upload(queue, vp, &s);
                    secondary_shadow_idx += 1;
                }
                self.active_lobby_shadows.push(s);
            }
            self.active_lobby_draws.push((slot_idx, id));
        }

        self.active_secondary_shadow_count = secondary_shadow_idx;
        if !self.active_lobby_draws.is_empty() {
            if self.active_contact_shadow.is_none() {
                self.active_contact_shadow = self.active_lobby_shadows.first().copied();
            }
            self.active_draw_target = Some(ActiveDrawTarget::Lobby);
            self.ready_to_draw = true;
        }
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.ready_to_draw {
            return;
        }
        match self.active_draw_target {
            Some(ActiveDrawTarget::Hologram) => {
                if let RerezMayaState::Ready(loaded) = &self.state {
                    loaded.body_gpu.draw_in(pass);
                    if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                        head_gpu.draw_in(pass);
                    }
                }
            }
            Some(ActiveDrawTarget::Podium(id)) => {
                if let Some(RerezMayaState::Ready(loaded)) = self.podium_cache.get(&id) {
                    // Draw the grounded podium contact shadow BEFORE the hero body/head in Podium
                    // mode so the shadow darkens the Pandoran dirt cleanly beneath the boots while
                    // the hero mesh overwrites every boot/leg pixel on top (strictly disabled in
                    // Hologram mode).
                    if self.active_contact_shadow.is_some()
                        && let Some(ref shadow_pass) = self.contact_shadow_gpu
                    {
                        shadow_pass.draw(pass);
                    }
                    loaded.body_gpu.draw_in(pass);
                    if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                        head_gpu.draw_in(pass);
                    }
                    if self.podium_weapon_ready
                        && let Some(Some(wpn)) = self.podium_weapon_cache.get(&id)
                    {
                        wpn.gpu.draw_in(pass);
                    }
                }
            }
            Some(ActiveDrawTarget::Lobby) => {
                // Draw all grounded podium contact shadows first so every hero's boots render
                // cleanly over the darkened Pandoran dirt.
                if self.active_contact_shadow.is_some()
                    && let Some(ref shadow_pass) = self.contact_shadow_gpu
                {
                    shadow_pass.draw(pass);
                }
                for shadow_pass in self
                    .lobby_shadow_passes
                    .iter()
                    .take(self.active_secondary_shadow_count)
                {
                    shadow_pass.draw(pass);
                }
                for &(slot_idx, id) in &self.active_lobby_draws {
                    let state = if slot_idx == 0 {
                        self.podium_cache.get(&id)
                    } else {
                        self.lobby_secondary_cache.get(&(slot_idx, id))
                    };
                    if let Some(RerezMayaState::Ready(loaded)) = state {
                        loaded.body_gpu.draw_in(pass);
                        if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                            head_gpu.draw_in(pass);
                        }
                    }
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
    use ow_assets::skeletal_lods::PlayerSkinZoneRamp;

    use crate::pause_movie::{MenuCameraPose, MenuStandInSlot};

    use super::*;

    fn synth_gpu_rgba(label: &str, rgba: [u8; 4]) -> GpuTexture {
        let mut pixels = Vec::with_capacity(16);
        for _ in 0..4 {
            pixels.extend_from_slice(&rgba);
        }
        crate::story_actors::rgba_to_gpu_texture(label, 2, 2, &pixels, 64)
            .expect("synthetic 2x2 GpuTexture")
    }

    fn synth_multi_section_native_mesh(
        materials: Vec<String>,
        section_mat_indices: &[usize],
        bones: Vec<Bone>,
        sockets: Vec<SkeletalSocket>,
    ) -> NativeSkeletalMesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut sections = Vec::new();
        for (sec_i, &mat_idx) in section_mat_indices.iter().enumerate() {
            let base = vertices.len() as u32;
            let z = (sec_i as f32) * 10.0;
            for k in 0..3 {
                let p = [
                    if k == 1 { 10.0 } else { 0.0 },
                    if k == 2 { 10.0 } else { 0.0 },
                    z,
                ];
                vertices.push(SkinVertex::new(
                    p,
                    [0.25 * (k as f32), 0.5],
                    (base as usize) + k,
                    vec![Influence::new(0, 1.0)],
                ));
                indices.push(base + (k as u32));
            }
            sections.push(SkinSection::new(mat_idx, sec_i * 3, 1));
        }
        let normals = vec![[0.0, 0.0, 1.0]; vertices.len()];
        let mesh = SkeletalMesh::new(bones, vertices, indices, sections, materials.clone());
        NativeSkeletalMesh::new(mesh, normals, materials, sockets, [0.0; 3], [50.0, 50.0, 180.0])
    }

    fn synth_hero_skeleton_with_hand(include_weapon_bone: bool, hand_name: &str) -> Vec<Bone> {
        let mut bones = vec![
            Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
            Bone::new("Pelvis", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 90.0])),
            Bone::new("Spine", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 30.0])),
            Bone::new(hand_name, Some(2), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [18.0, 22.0, -6.0])),
        ];
        if include_weapon_bone {
            bones.push(Bone::new(
                "R_Weapon_Bone",
                Some(3),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [6.0, 2.0, -3.0]),
            ));
        }
        bones
    }

    #[test]
    fn default_renderer_starts_lazy_with_siren_active() {
        let renderer = RerezMayaRenderer::new();
        assert_eq!(renderer.active_vault_hunter(), VaultHunterClass::Siren);
        assert_eq!(renderer.cached_podium_count(), 0);
        assert!(!renderer.ready_to_draw);
        assert!(!renderer.is_contact_shadow_visible());
        assert!(renderer.active_contact_shadow().is_none());
        assert!(renderer.podium_weapon_socket_transform().is_none());
        assert!(matches!(renderer.state, RerezMayaState::Uninitialized));
        for class in VaultHunterClass::ALL {
            assert!(
                renderer.cached_podium_state(class).is_none(),
                "{class:?} must not be loaded eagerly"
            );
        }
    }

    #[test]
    fn switching_active_vault_hunter_covers_all_six_classes_and_invalidates_podium_ready_flag() {
        let mut renderer = RerezMayaRenderer::new();
        renderer.ready_to_draw = true;
        renderer.active_draw_target = Some(ActiveDrawTarget::Podium(VaultHunterId::Siren));

        // Setting the same class is a no-op and preserves draw readiness.
        renderer.set_active_vault_hunter(VaultHunterClass::Siren);
        assert!(renderer.ready_to_draw);

        for class in VaultHunterClass::ALL {
            renderer.ready_to_draw = true;
            renderer.active_draw_target = Some(ActiveDrawTarget::Podium(
                vault_hunter_to_asset_id(renderer.active_vault_hunter()),
            ));
            let prev = renderer.active_vault_hunter();
            renderer.set_active_vault_hunter(class);
            assert_eq!(renderer.active_vault_hunter(), class);
            if class != prev {
                assert!(!renderer.ready_to_draw);
                assert!(renderer.active_draw_target.is_none());
                assert!(renderer.active_contact_shadow.is_none());
            }
        }
        // Switching classes must not eagerly populate the GPU cache.
        assert_eq!(renderer.cached_podium_count(), 0);
    }

    #[test]
    fn missing_dlc_fallback_marks_only_missing_class_unavailable_without_panicking() {
        let dir = std::env::temp_dir().join(format!(
            "ow-wf2-rerez-missing-dlc-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();

        let mut renderer = RerezMayaRenderer::new();
        renderer.set_active_vault_hunter(VaultHunterClass::Mechromancer);
        let err_mechro = renderer
            .load_podium_cpu_or_mark_unavailable(VaultHunterClass::Mechromancer, Some(&cooked))
            .unwrap_err();
        assert!(err_mechro.contains("DLC"), "unexpected error: {err_mechro}");
        assert!(matches!(
            renderer.cached_podium_state(VaultHunterClass::Mechromancer),
            Some(RerezMayaState::Unavailable)
        ));
        assert_eq!(renderer.cached_podium_count(), 1);

        // Missing Psycho DLC also degrades cleanly without affecting base classes or hologram state.
        renderer.set_active_vault_hunter(VaultHunterClass::Psycho);
        let err_psycho = renderer
            .load_podium_cpu_or_mark_unavailable(VaultHunterClass::Psycho, Some(&cooked))
            .unwrap_err();
        assert!(err_psycho.contains("DLC"), "unexpected error: {err_psycho}");
        assert!(matches!(
            renderer.cached_podium_state(VaultHunterClass::Psycho),
            Some(RerezMayaState::Unavailable)
        ));
        assert_eq!(renderer.cached_podium_count(), 2);

        // Base classes remain uninitialized (not poisoned by missing DLCs), and hologram state is untouched.
        assert!(renderer.cached_podium_state(VaultHunterClass::Siren).is_none());
        assert!(renderer.cached_podium_state(VaultHunterClass::Commando).is_none());
        assert!(renderer.cached_podium_state(VaultHunterClass::Gunzerker).is_none());
        assert!(renderer.cached_podium_state(VaultHunterClass::Assassin).is_none());
        assert!(matches!(renderer.state, RerezMayaState::Uninitialized));

        // Missing cooked dir also falls back cleanly across all 6 Vault Hunter classes.
        for class in VaultHunterClass::ALL {
            let err_none = renderer
                .load_podium_cpu_or_mark_unavailable(class, None)
                .unwrap_err();
            assert!(err_none.contains("no cooked directory"));
            assert!(matches!(
                renderer.cached_podium_state(class),
                Some(RerezMayaState::Unavailable)
            ));
        }
        assert_eq!(renderer.cached_podium_count(), 6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hologram_and_podium_styles_and_feet_offsets_remain_backwards_compatible() {
        let holo = maya_renderer_style(true);
        assert_eq!(holo.emissive_color, [0.0, 0.015, 0.045]);
        assert!((holo.rim_strength - 0.48).abs() < 1e-6);

        let podium = maya_renderer_style(false);
        assert_eq!(podium.emissive_color, [0.0, 0.0, 0.0]);
        assert!((podium.rim_strength - 0.42).abs() < 1e-6);

        assert_eq!(maya_grounded_feet_pos([10.0, 20.0, 180.0]), [10.0, 20.0, 100.0]);
        assert_eq!(maya_standin_feet_pos([10.0, 20.0, 186.0]), [10.0, 20.0, 100.0]);
    }

    #[test]
    fn multi_slot_hero_material_specs_preserve_per_slot_textures_and_prevent_slot0_bleed() {
        let body_dif = synth_gpu_rgba("Synth.Body_Dif", [200, 60, 40, 255]);
        let body_nrm = synth_gpu_rgba("Synth.Body_Nrm", [128, 128, 255, 255]);
        let head_dif = synth_gpu_rgba("Synth.Head_Dif", [230, 190, 165, 255]);
        let head_nrm = synth_gpu_rgba("Synth.Head_Nrm", [120, 134, 255, 255]);
        let hair_dif = synth_gpu_rgba("Synth.Hair_Dif", [40, 90, 220, 255]);
        let hair_nrm = synth_gpu_rgba("Synth.Hair_Nrm", [140, 120, 250, 255]);
        let hair_msk = synth_gpu_rgba("Synth.Hair_Msk", [255, 0, 0, 255]);
        let visor_dif = synth_gpu_rgba("Synth.Visor_Dif", [20, 30, 40, 255]);
        let emissive_tex = synth_gpu_rgba("Synth.Emis", [10, 220, 255, 255]);

        // 4 declared materials + a section referencing index 4 to verify section-index coverage.
        let native = synth_multi_section_native_mesh(
            vec![
                "Synth.Mati_Default_Body".to_string(),
                "Synth.Mati_Hero_Hair".to_string(),
                "Synth.Mati_Hero_Visor".to_string(),
                "Synth.Mati_Armor_Metal".to_string(),
            ],
            &[0, 1, 2, 3, 4],
            synth_hero_skeleton_with_hand(true, "R_Hand"),
            Vec::new(),
        );
        assert_eq!(hero_material_slot_count(&native.mesh), 5);

        let paint_params = PlayerSkinPaintParams::new(
            PlayerSkinZoneRamp::new([0.05, 0.1, 0.25], [0.1, 0.3, 0.85], [0.4, 0.7, 1.0]),
            PlayerSkinZoneRamp::default(),
            PlayerSkinZoneRamp::default(),
            1.5,
            1.5,
        );
        let resolved_slots = vec![
            ResolvedHeroSlotMaterial {
                material_path: "Synth.Mati_Default_Body".to_string(),
                slot_kind: HeroMaterialSlotKind::PrimaryBody,
                diffuse: Some(body_dif.clone()),
                normal: Some(body_nrm.clone()),
                masks: Some(hair_msk.clone()),
                emissive: None,
                emissive_color: None,
                paint_params: Some(paint_params),
                paint_already_baked: true,
            },
            ResolvedHeroSlotMaterial {
                material_path: "Synth.Mati_Hero_Hair".to_string(),
                slot_kind: HeroMaterialSlotKind::Hair,
                diffuse: Some(hair_dif.clone()),
                normal: Some(hair_nrm.clone()),
                masks: Some(hair_msk.clone()),
                emissive: None,
                emissive_color: None,
                paint_params: Some(paint_params),
                paint_already_baked: false,
            },
            ResolvedHeroSlotMaterial {
                material_path: "Synth.Mati_Hero_Visor".to_string(),
                slot_kind: HeroMaterialSlotKind::EyeOrVisor,
                diffuse: Some(visor_dif.clone()),
                normal: None,
                masks: None,
                emissive: Some(emissive_tex.clone()),
                emissive_color: Some([0.1, 0.8, 1.0]),
                paint_params: None,
                paint_already_baked: false,
            },
            // Slot 3 (MetalOrGear) deliberately has NO per-slot diffuse: must NOT bleed slot 0!
            ResolvedHeroSlotMaterial {
                material_path: "Synth.Mati_Armor_Metal".to_string(),
                slot_kind: HeroMaterialSlotKind::MetalOrGear,
                ..ResolvedHeroSlotMaterial::default()
            },
        ];

        let specs = build_hero_material_specs(
            &native,
            false,
            Some(&body_dif),
            Some(&body_nrm),
            Some(&head_dif),
            Some(&head_nrm),
            &resolved_slots,
            [0.6, 0.5, 0.4],
            false,
        );
        assert_eq!(specs.len(), 5);

        // Slot 0 keeps body diffuse/normal/masks, and paint_already_baked=true prevents double Master_Gun paint.
        assert_eq!(specs[0].gpu_diffuse, Some(body_dif.clone()));
        assert_eq!(specs[0].gpu_normal, Some(body_nrm.clone()));
        assert_eq!(specs[0].gpu_masks, Some(hair_msk.clone()));
        assert!(specs[0].master_gun.is_none());

        // Slot 1 keeps its own distinct hair diffuse, normal, mask, and live Master_Gun paint (not body!).
        assert_eq!(specs[1].gpu_diffuse, Some(hair_dif));
        assert_ne!(specs[1].gpu_diffuse, Some(body_dif.clone()));
        assert_eq!(specs[1].gpu_normal, Some(hair_nrm));
        assert_eq!(specs[1].gpu_masks, Some(hair_msk));
        assert!(specs[1].masks_horizontal_split);
        assert!(specs[1].master_gun.is_some());

        // Slot 2 keeps its own visor diffuse, emissive map, emissive color, and glossy visor specular.
        assert_eq!(specs[2].gpu_diffuse, Some(visor_dif));
        assert_eq!(specs[2].gpu_emissive, Some(emissive_tex));
        assert_eq!(specs[2].base.emissive_color, [0.1, 0.8, 1.0]);
        assert!(specs[2].specular_power > 50.0);

        // Slot 3 (untextured MetalOrGear) MUST NOT bleed slot 0's body diffuse/normal!
        assert!(specs[3].gpu_diffuse.is_none(), "slot 3 metal must not reuse slot 0 body diffuse");
        assert!(specs[3].gpu_normal.is_none(), "slot 3 metal must not reuse slot 0 body normal");
        assert!(specs[3].metallic > 0.4, "slot 3 metal should carry metallic response");

        // Slot 4 (out-of-range section beyond mesh.materials) gets a valid spec without panicking.
        assert_eq!(specs[4].gpu_diffuse, Some(body_dif.clone()));

        // Cross-part anti-bleed: a head slot on a body mesh inherits head textures, not body textures.
        let cross_native = synth_multi_section_native_mesh(
            vec![
                "Synth.Mati_Default_Body".to_string(),
                "Synth.Mati_Default_Head".to_string(),
            ],
            &[0, 1],
            synth_hero_skeleton_with_hand(false, "R_Hand"),
            Vec::new(),
        );
        let cross_specs = build_hero_material_specs(
            &cross_native,
            false,
            Some(&body_dif),
            Some(&body_nrm),
            Some(&head_dif),
            Some(&head_nrm),
            &[],
            [0.6, 0.5, 0.4],
            false,
        );
        assert_eq!(cross_specs[0].gpu_diffuse, Some(body_dif));
        assert_eq!(cross_specs[1].gpu_diffuse, Some(head_dif));
        assert_eq!(cross_specs[1].gpu_normal, Some(head_nrm));

        // Hologram mode keeps materialized lower body solid opaque with subtle cobalt rim across every slot.
        let holo_specs = build_hero_material_specs(
            &native,
            false,
            None,
            None,
            None,
            None,
            &resolved_slots,
            crate::anim::gpu::SKIN_COLOR,
            true,
        );
        for spec in &holo_specs {
            assert_eq!(spec.base.emissive_color, [0.0, 0.015, 0.045]);
            assert!((spec.rim_strength - 0.48).abs() < 1e-6);
            assert!(spec.master_gun.is_none());
        }
    }

    #[test]
    fn podium_weapon_socket_transform_prefers_cooked_socket_and_falls_back_to_right_hand_bones() {
        let world_placement = Placement::new(
            [100.0, 200.0, 300.0],
            Rotator::new(0, 0, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine()
        .expect("finite placement");

        // 1. Cooked "Weapon" socket on R_Weapon_Bone takes priority and applies relative offset.
        let native_with_socket = synth_multi_section_native_mesh(
            vec!["Synth.Body".to_string()],
            &[0],
            synth_hero_skeleton_with_hand(true, "R_Hand"),
            vec![SkeletalSocket::new(
                "Weapon",
                "R_Weapon_Bone",
                [4.0, -2.0, 5.0],
                Rotator::new(0, 0, 0),
                [1.0, 1.0, 1.0],
            )],
        );
        let skel = Skeleton::new(&native_with_socket.mesh).expect("skeleton");
        let pose = skel.bind_pose();
        let mat_cols = resolve_hero_weapon_socket_matrix(
            &skel,
            &pose,
            &native_with_socket.sockets,
            &world_placement,
        )
        .expect("cooked Weapon socket transform");
        assert!(mat_cols.iter().flatten().all(|v| v.is_finite()));
        // Expected world translation: world(100,200,300) + Pelvis(0,0,90) + Spine(0,0,30) +
        // R_Hand(18,22,-6) + R_Weapon_Bone(6,2,-3) + socket(4,-2,5) = (128, 222, 416).
        assert!((mat_cols[3][0] - 128.0).abs() < 1e-3, "got {:?}", mat_cols[3]);
        assert!((mat_cols[3][1] - 222.0).abs() < 1e-3, "got {:?}", mat_cols[3]);
        assert!((mat_cols[3][2] - 416.0).abs() < 1e-3, "got {:?}", mat_cols[3]);
        assert!((mat_cols[3][3] - 1.0).abs() < 1e-6);

        // 2. Without cooked sockets, falls back cleanly to `R_Weapon_Bone`.
        let mat_bone =
            resolve_hero_weapon_socket_matrix(&skel, &pose, &[], &world_placement)
                .expect("R_Weapon_Bone fallback");
        assert!((mat_bone[3][0] - 124.0).abs() < 1e-3, "got {:?}", mat_bone[3]);
        assert!((mat_bone[3][1] - 224.0).abs() < 1e-3, "got {:?}", mat_bone[3]);
        assert!((mat_bone[3][2] - 411.0).abs() < 1e-3, "got {:?}", mat_bone[3]);

        // 3. Without `R_Weapon_Bone`, falls back cleanly to `RightHand`.
        let native_rh = synth_multi_section_native_mesh(
            vec!["Synth.Body".to_string()],
            &[0],
            synth_hero_skeleton_with_hand(false, "RightHand"),
            Vec::new(),
        );
        let skel_rh = Skeleton::new(&native_rh.mesh).expect("RightHand skeleton");
        let pose_rh = skel_rh.bind_pose();
        let mat_rh = resolve_hero_weapon_socket_matrix(&skel_rh, &pose_rh, &[], &world_placement)
            .expect("RightHand fallback");
        assert!((mat_rh[3][0] - 118.0).abs() < 1e-3, "got {:?}", mat_rh[3]);
        assert!((mat_rh[3][1] - 222.0).abs() < 1e-3, "got {:?}", mat_rh[3]);
        assert!((mat_rh[3][2] - 414.0).abs() < 1e-3, "got {:?}", mat_rh[3]);

        // 4. Skeleton lacking any weapon/right-hand bone returns None cleanly.
        let native_no_hand = synth_multi_section_native_mesh(
            vec!["Synth.Body".to_string()],
            &[0],
            vec![Bone::new(
                "Root",
                None,
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
            )],
            Vec::new(),
        );
        let skel_none = Skeleton::new(&native_no_hand.mesh).expect("root-only skeleton");
        assert!(
            resolve_hero_weapon_socket_matrix(
                &skel_none,
                &skel_none.bind_pose(),
                &[],
                &world_placement,
            )
            .is_none()
        );
    }

    #[test]
    fn podium_contact_shadow_is_active_and_grounded_in_podium_mode_and_suppressed_in_hologram() {
        let standin_loc = [1000.0, -500.0, 2086.0];
        let grounded = maya_standin_feet_pos(standin_loc);
        assert_eq!(grounded, [1000.0, -500.0, 2000.0]);

        // Strictly disabled in Hologram / ECHO-menu mode.
        assert!(
            PodiumContactShadow::for_draw_mode(
                true,
                grounded,
                [0.4, -0.3, 0.85],
                [24.0, 20.0],
                172.0,
            )
            .is_none(),
            "Hologram mode must suppress podium contact shadow"
        );

        // Strictly active and grounded at hero feet Z in Podium mode.
        let shadow = PodiumContactShadow::for_draw_mode(
            false,
            grounded,
            [0.4, -0.3, 0.85],
            [24.0, 20.0],
            172.0,
        )
        .expect("Podium mode must emit a grounded contact shadow");
        assert!(shadow.is_valid());
        assert_eq!(shadow.podium_ground_z, grounded[2]);
        assert!(
            (shadow.center[2] - (grounded[2] + PODIUM_SHADOW_Z_LIFT_UU)).abs() < 1e-5,
            "shadow Z {:?} must ground cleanly above feet Z {:?}",
            shadow.center[2],
            grounded[2]
        );
        assert!(shadow.radius_major_uu >= PODIUM_SHADOW_MIN_RADIUS_UU);
        assert!(shadow.radius_major_uu <= PODIUM_SHADOW_MAX_RADIUS_UU);
        assert!(shadow.radius_minor_uu >= PODIUM_SHADOW_MIN_RADIUS_UU);
        assert!(shadow.radius_minor_uu <= PODIUM_SHADOW_MAX_RADIUS_UU);

        // All 4 quad vertices stay grounded on `shadow.center[2]` and finite.
        let verts = shadow.quad_vertices();
        for v in &verts {
            assert!(v.iter().all(|c| c.is_finite()));
            assert!((v[2] - shadow.center[2]).abs() < 1e-5);
            assert!(v[3].abs() <= 1.0001 && v[4].abs() <= 1.0001);
        }

        // Conversion to `GroundShadowVisual` stays valid for `VfxRenderer`.
        let gsv = shadow.to_ground_shadow_visual();
        assert!(gsv.is_valid());
        assert_eq!(gsv.center, shadow.center);

        // Non-finite feet rejected cleanly; non-finite sun falls back to centered radial disc.
        assert!(
            PodiumContactShadow::for_draw_mode(
                false,
                [f32::NAN, 0.0, 100.0],
                [0.0, 0.0, 1.0],
                [24.0, 24.0],
                170.0,
            )
            .is_none()
        );
        let fallback_sun_shadow = PodiumContactShadow::for_draw_mode(
            false,
            grounded,
            [f32::NAN, f32::INFINITY, -1.0],
            [24.0, 24.0],
            170.0,
        )
        .expect("invalid sun must still emit centered contact disc");
        assert!(fallback_sun_shadow.is_valid());
        assert_eq!(fallback_sun_shadow.center[0], grounded[0]);
        assert_eq!(fallback_sun_shadow.center[1], grounded[1]);

        // Renderer visibility gate strictly requires `Podium` mode.
        let mut renderer = RerezMayaRenderer::new();
        renderer.ready_to_draw = true;
        renderer.active_contact_shadow = Some(shadow);
        renderer.active_draw_target = Some(ActiveDrawTarget::Hologram);
        assert!(!renderer.is_contact_shadow_visible());
        assert!(renderer.active_contact_shadow().is_none());

        renderer.active_draw_target = Some(ActiveDrawTarget::Podium(VaultHunterId::Siren));
        assert!(renderer.is_contact_shadow_visible());
        assert_eq!(renderer.active_contact_shadow(), Some(shadow));
        assert!(renderer.active_ground_shadow_visual().is_some());
    }

    #[test]
    fn menumap_camera_rig_smooth_cubic_dolly_transitions_and_sway_bounds() {
        let stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "SynthCam".to_string(),
                location: [1000.0, 500.0, 200.0],
                rotation: Rotator::new(0, 0, 0),
                fov_deg: 90.0,
            },
            primary_stand_in: MenuStandInSlot {
                name: "SynthStandIn".to_string(),
                is_primary: true,
                location: [1200.0, 500.0, 192.0],
                rotation: Rotator::new(0, 32768, 0),
            },
            stand_ins: Vec::new(),
        };

        let mut rig = MenumapCameraRig::from_stage(&stage).with_breathing_sway(false);
        assert_eq!(rig.active_view(), MenumapCameraView::TitleMain);
        assert!(!rig.is_transitioning());
        assert!((rig.transition_duration() - MENUMAP_DOLLY_DURATION_SECS).abs() < 1e-6);

        // All 5 presets are finite and mutually distinct.
        let mut seen_eyes: Vec<[f32; 3]> = Vec::new();
        for view in MenumapCameraView::ALL {
            let p = rig.preset(view);
            assert!(p.eye.iter().all(|c| c.is_finite()));
            assert!(p.target.iter().all(|c| c.is_finite()));
            assert!(p.fov_deg.is_finite());
            let eye_f32 = [p.eye[0] as f32, p.eye[1] as f32, p.eye[2] as f32];
            for prev in &seen_eyes {
                let d2 = (eye_f32[0] - prev[0]) * (eye_f32[0] - prev[0])
                    + (eye_f32[1] - prev[1]) * (eye_f32[1] - prev[1])
                    + (eye_f32[2] - prev[2]) * (eye_f32[2] - prev[2]);
                assert!(d2 > 1.0, "view {view:?} must have a distinct eye position");
            }
            seen_eyes.push(eye_f32);
        }

        // Start dolly transition: TitleMain -> SelectClassCloseUp.
        let start_pose = rig.base_pose();
        let target_anchor = rig.preset(MenumapCameraView::SelectClassCloseUp);
        rig.set_view(MenumapCameraView::SelectClassCloseUp);
        assert!(rig.is_transitioning());
        assert_eq!(rig.raw_progress(), 0.0);

        // t = 0: strictly at start pose.
        let p0 = rig.advance(0.0);
        assert_eq!(p0.eye, start_pose.eye);
        assert_eq!(p0.target, start_pose.target);
        assert!((p0.fov_deg - start_pose.fov_deg).abs() < 1e-5);

        // t = mid (0.5 * dur): strictly between start and target at ease-out cubic weight 0.875.
        let half_dt = MENUMAP_DOLLY_DURATION_SECS * 0.5;
        let p_mid = rig.advance(half_dt);
        assert!(rig.is_transitioning());
        assert!((rig.eased_progress() - 0.875).abs() < 1e-4, "got {:?}", rig.eased_progress());
        let expected_mid_fov =
            start_pose.fov_deg + ((target_anchor.fov_deg as f32) - start_pose.fov_deg) * 0.875;
        assert!(
            (p_mid.fov_deg - expected_mid_fov).abs() < 1e-3,
            "mid fov {:?} vs expected {:?}",
            p_mid.fov_deg,
            expected_mid_fov
        );
        let dist_start = sqrt_f64(
            f64::from(p_mid.eye[0] - start_pose.eye[0]) * f64::from(p_mid.eye[0] - start_pose.eye[0])
                + f64::from(p_mid.eye[1] - start_pose.eye[1])
                    * f64::from(p_mid.eye[1] - start_pose.eye[1])
                + f64::from(p_mid.eye[2] - start_pose.eye[2])
                    * f64::from(p_mid.eye[2] - start_pose.eye[2]),
        );
        let dist_end = sqrt_f64(
            (f64::from(p_mid.eye[0]) - target_anchor.eye[0])
                * (f64::from(p_mid.eye[0]) - target_anchor.eye[0])
                + (f64::from(p_mid.eye[1]) - target_anchor.eye[1])
                    * (f64::from(p_mid.eye[1]) - target_anchor.eye[1])
                + (f64::from(p_mid.eye[2]) - target_anchor.eye[2])
                    * (f64::from(p_mid.eye[2]) - target_anchor.eye[2]),
        );
        assert!(dist_start > 1.0 && dist_end > 1.0, "mid pose must lie strictly between endpoints");

        // t >= dur: settles cleanly on exact target pose.
        let p_end = rig.advance(MENUMAP_DOLLY_DURATION_SECS);
        assert!(!rig.is_transitioning());
        assert_eq!(rig.raw_progress(), 1.0);
        assert!((p_end.eye[0] - target_anchor.eye[0] as f32).abs() < 1e-4);
        assert!((p_end.eye[1] - target_anchor.eye[1] as f32).abs() < 1e-4);
        assert!((p_end.eye[2] - target_anchor.eye[2] as f32).abs() < 1e-4);
        assert!((p_end.target[0] - target_anchor.target[0] as f32).abs() < 1e-4);
        assert!((p_end.target[1] - target_anchor.target[1] as f32).abs() < 1e-4);
        assert!((p_end.target[2] - target_anchor.target[2] as f32).abs() < 1e-4);
        assert!((p_end.fov_deg - target_anchor.fov_deg as f32).abs() < 1e-4);

        // Mid-transition retargeting starts seamlessly without discontinuity.
        rig.set_view(MenumapCameraView::Options);
        let p_retarget_before = rig.advance(0.18);
        rig.set_view(MenumapCameraView::ContinueStart);
        let p_retarget_after = rig.pose();
        assert!((p_retarget_after.eye[0] - p_retarget_before.eye[0]).abs() < 1e-4);
        assert!((p_retarget_after.eye[1] - p_retarget_before.eye[1]).abs() < 1e-4);
        assert!((p_retarget_after.eye[2] - p_retarget_before.eye[2]).abs() < 1e-4);
        assert!((p_retarget_after.fov_deg - p_retarget_before.fov_deg).abs() < 1e-4);

        // Breathing sway stays strictly bounded (`<= 0.60 uu` and `<= 0.15 deg`) and non-zero.
        let mut sway_rig = MenumapCameraRig::from_anchor([0.0, 0.0, 100.0], [200.0, 0.0, 0.0], 90.0);
        let mut max_eye_delta = 0.0f64;
        let mut max_yaw_deg = 0.0f64;
        let mut max_pitch_deg = 0.0f64;
        for _ in 0..360 {
            let live = sway_rig.advance(0.16);
            let base = sway_rig.base_pose();
            assert!(live.is_finite());
            let d = sqrt_f64(
                f64::from(live.eye[0] - base.eye[0]) * f64::from(live.eye[0] - base.eye[0])
                    + f64::from(live.eye[1] - base.eye[1]) * f64::from(live.eye[1] - base.eye[1])
                    + f64::from(live.eye[2] - base.eye[2]) * f64::from(live.eye[2] - base.eye[2]),
            );
            if d > max_eye_delta {
                max_eye_delta = d;
            }
            let dyaw = f64::from(frame::normalize_axis(live.rotation.yaw.wrapping_sub(base.rotation.yaw)).abs())
                / MENUMAP_ROTATOR_UNITS_PER_DEG;
            let dpitch = f64::from(frame::normalize_axis(live.rotation.pitch.wrapping_sub(base.rotation.pitch)).abs())
                / MENUMAP_ROTATOR_UNITS_PER_DEG;
            if dyaw > max_yaw_deg {
                max_yaw_deg = dyaw;
            }
            if dpitch > max_pitch_deg {
                max_pitch_deg = dpitch;
            }
        }
        assert!(
            max_eye_delta > 0.15 && max_eye_delta <= f64::from(MENUMAP_SWAY_MAX_UU) + 1e-3,
            "breathing eye sway out of bounds: {:?}",
            max_eye_delta
        );
        assert!(
            max_yaw_deg > 0.05 && max_yaw_deg <= f64::from(MENUMAP_SWAY_MAX_DEG) + 0.01,
            "breathing yaw sway out of bounds: {:?}",
            max_yaw_deg
        );
        assert!(
            max_pitch_deg > 0.03 && max_pitch_deg <= f64::from(MENUMAP_SWAY_MAX_DEG) + 0.01,
            "breathing pitch sway out of bounds: {:?}",
            max_pitch_deg
        );

        // Extreme / hostile `dt` values never produce NaN or non-finite poses.
        for bad_dt in [
            0.0f32,
            -0.5,
            -1e12,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e30,
            f32::MAX,
        ] {
            let p = sway_rig.advance(bad_dt);
            assert!(p.is_finite(), "non-finite pose for dt={bad_dt:?}: {p:?}");
        }

        // FrontEndPage mapping sanity check.
        assert_eq!(
            MenumapCameraView::from_front_end_page(FrontEndPage::Main, false),
            MenumapCameraView::TitleMain
        );
        assert_eq!(
            MenumapCameraView::from_front_end_page(FrontEndPage::SelectCharacter, false),
            MenumapCameraView::CharacterSelect
        );
        assert_eq!(
            MenumapCameraView::from_front_end_page(FrontEndPage::SelectCharacter, true),
            MenumapCameraView::SelectClassCloseUp
        );
        assert_eq!(
            MenumapCameraView::from_front_end_page(FrontEndPage::Options, false),
            MenumapCameraView::Options
        );
    }

    #[test]
    fn all_six_vault_hunter_classes_build_distinct_multi_slot_specs_without_missing_dlc_panic() {
        let dir = std::env::temp_dir().join(format!(
            "ow-wc10-all6-slots-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();

        let body_dif = synth_gpu_rgba("Synth.All6_Body", [160, 120, 90, 255]);
        let head_dif = synth_gpu_rgba("Synth.All6_Head", [210, 175, 150, 255]);
        for class in VaultHunterClass::ALL {
            let id = vault_hunter_to_asset_id(class);
            let spec = ow_assets::skeletal_lods::vault_hunter_podium_spec(id);
            let [r, g, b] = spec.fallback_tint_rgb;
            let fb = [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0];

            // Multi-slot synthetic head mesh (face + hair + eyes) with empty package list (missing DLC / headless).
            let head_native = synth_multi_section_native_mesh(
                vec![
                    format!("Synth.{id:?}_Default_Head"),
                    format!("Synth.{id:?}_Hair"),
                    format!("Synth.{id:?}_Eye_Lens"),
                ],
                &[0, 1, 2],
                synth_hero_skeleton_with_hand(true, "R_Hand"),
                Vec::new(),
            );
            let mut cache = BTreeMap::new();
            let slots = resolve_slots_for_hero_mesh(
                &[],
                &cooked,
                &head_native,
                true,
                Some(&head_dif),
                None,
                &mut cache,
            );
            assert_eq!(slots.len(), 3, "{class:?} head slots");
            assert_eq!(slots[0].slot_kind, HeroMaterialSlotKind::PrimaryHead);
            assert_eq!(slots[1].slot_kind, HeroMaterialSlotKind::Hair);
            assert_eq!(slots[2].slot_kind, HeroMaterialSlotKind::EyeOrVisor);

            let specs = build_hero_material_specs(
                &head_native,
                true,
                Some(&head_dif),
                None,
                Some(&body_dif),
                None,
                &slots,
                fb,
                false,
            );
            assert_eq!(specs.len(), 3);
            assert_eq!(specs[0].gpu_diffuse, Some(head_dif.clone()));
            assert!(specs[1].gpu_diffuse.is_none(), "{class:?} hair must not bleed slot 0 head diffuse");
            assert!(specs[2].gpu_diffuse.is_none(), "{class:?} eye must not bleed slot 0 head diffuse");
            assert!(specs[2].specular_power > specs[0].specular_power);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn podium_weapon_socket_transform_tracks_animated_pose_and_world_yaw() {
        let native = synth_multi_section_native_mesh(
            vec!["Synth.Body".to_string()],
            &[0],
            synth_hero_skeleton_with_hand(true, "R_Hand"),
            vec![SkeletalSocket::new(
                "Weapon",
                "R_Weapon_Bone",
                [10.0, 0.0, 0.0],
                Rotator::new(0, 0, 0),
                [1.0, 1.0, 1.0],
            )],
        );
        let skel = Skeleton::new(&native.mesh).expect("skeleton");
        // Shift R_Weapon_Bone (index 4) forward +15 uu along local +X in an animated pose.
        let mut locals = skel.bind_pose().locals;
        locals[4].translation[0] += 15.0;
        let anim_pose = skel.pose_from_locals(locals).expect("animated pose");

        // Rotate podium hero +90 deg yaw (16384 RU): local +X maps to world +Y, local +Y maps to world -X.
        let rotated_world = Placement::new(
            [50.0, 100.0, 0.0],
            Rotator::new(0, 16384, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine()
        .expect("rotated placement");

        let mat_cols =
            resolve_hero_weapon_socket_matrix(&skel, &anim_pose, &native.sockets, &rotated_world)
                .expect("animated socket transform");
        assert!(mat_cols.iter().flatten().all(|v| v.is_finite()));
        // Local socket pos = (18 + 6 + 15 + 10, 22 + 2, 90 + 30 - 6 - 3) = (49, 24, 111).
        // Rotated +90 deg yaw around +Z: (x', y', z') = (-24, +49, 111), plus world (50, 100, 0) = (26, 149, 111).
        assert!((mat_cols[3][0] - 26.0).abs() < 1e-2, "got {:?}", mat_cols[3]);
        assert!((mat_cols[3][1] - 149.0).abs() < 1e-2, "got {:?}", mat_cols[3]);
        assert!((mat_cols[3][2] - 111.0).abs() < 1e-2, "got {:?}", mat_cols[3]);
    }

    #[test]
    fn menumap_camera_rig_title_main_matches_confirmed_realgame_pitch_yaw_fov_and_pullback() {
        // Synthetic stand-in origin with confirmed real BL2 relative offsets (184.395 uu horiz,
        // Z = stand_in.z + 7.994 uu, Pitch = +11.25 deg / 2048 RU, Yaw = +112.5 deg / 20480 RU,
        // Roll = 0, FOV = 90.0 deg horizontal).
        let stand_in_loc = [1000.0f64, 2000.0, 500.0];
        let yaw_rad = MENUMAP_LIVE_CAMERA_YAW_DEG * (std::f64::consts::PI / 180.0);
        // Camera sits behind the optical axis along -fwd_xy at confirmed 184.395 uu horiz distance.
        let live_eye = [
            stand_in_loc[0] - cos_f64(yaw_rad) * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
            stand_in_loc[1] - sin_f64(yaw_rad) * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
            stand_in_loc[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
        ];
        let live_rot = Rotator::new(
            MENUMAP_LIVE_CAMERA_PITCH_RU,
            MENUMAP_LIVE_CAMERA_YAW_RU,
            MENUMAP_LIVE_CAMERA_ROLL_RU,
        );
        let live_stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: live_eye,
                rotation: live_rot,
                fov_deg: MENUMAP_LIVE_CAMERA_FOV_DEG,
            },
            primary_stand_in: MenuStandInSlot {
                name: "PlayerStandIn_2".to_string(),
                is_primary: true,
                location: stand_in_loc,
                rotation: Rotator::new(0, -15328, 0),
            },
            stand_ins: Vec::new(),
        };

        let rig = MenumapCameraRig::from_stage(&live_stage).with_breathing_sway(false);
        let pose = rig.base_pose();
        assert!(pose.is_finite());
        assert_eq!(pose.rotation, live_rot, "TitleMain must preserve confirmed +11.25 deg pitch / +112.5 deg yaw");
        assert!((pose.pitch_deg() - 11.25).abs() < 1e-6, "got pitch_deg={}", pose.pitch_deg());
        assert!((pose.yaw_deg() - 112.5).abs() < 1e-6, "got yaw_deg={}", pose.yaw_deg());
        assert!(pose.roll_deg().abs() < 1e-6, "got roll_deg={}", pose.roll_deg());
        assert!((pose.fov_deg - 90.0).abs() < 1e-5, "got fov_deg={}", pose.fov_deg);

        // Even with breathing sway enabled, frame 0 (t = 0) matches exact confirmed pose with zero jump.
        let rig_sway = MenumapCameraRig::from_stage(&live_stage);
        let pose0 = rig_sway.pose();
        assert_eq!(pose0.rotation, live_rot);
        assert_eq!(pose0.eye, pose.eye);

        // Pre-Matinee close camera (~114 uu horiz, 55 deg static FOV) pulls back to confirmed
        // 184.395 uu horiz, stand_in.z + 7.994 uu, 90.0 deg FOV, preserving +11.25 deg pitch.
        let pre_matinee_eye = [
            stand_in_loc[0] - cos_f64(yaw_rad) * 114.0,
            stand_in_loc[1] - sin_f64(yaw_rad) * 114.0,
            stand_in_loc[2] + 22.0,
        ];
        let pre_stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: pre_matinee_eye,
                rotation: live_rot,
                fov_deg: 55.0,
            },
            ..live_stage.clone()
        };
        let pre_rig = MenumapCameraRig::from_stage(&pre_stage).with_breathing_sway(false);
        let pre_pose = pre_rig.base_pose();
        assert_eq!(pre_pose.rotation, live_rot);
        assert!((pre_pose.fov_deg - 90.0).abs() < 1e-5);
        let pdx = f64::from(pre_pose.eye[0]) - stand_in_loc[0];
        let pdy = f64::from(pre_pose.eye[1]) - stand_in_loc[1];
        let phoriz = sqrt_f64(pdx * pdx + pdy * pdy);
        assert!(
            (phoriz - MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU).abs() < 1e-2,
            "expected pullback horiz {MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU}, got {phoriz}"
        );
        assert!(
            (f64::from(pre_pose.eye[2]) - (stand_in_loc[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU)).abs()
                < 1e-2,
            "expected pullback Z {}, got {}",
            stand_in_loc[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
            pre_pose.eye[2]
        );

        // FallbackMenuCamera (flat synthesized fallback) and from_anchor both apply +11.25 deg pitch.
        let fb_stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "FallbackMenuCamera".to_string(),
                location: live_eye,
                rotation: Rotator::new(0, MENUMAP_LIVE_CAMERA_YAW_RU, 0),
                fov_deg: 90.0,
            },
            ..live_stage
        };
        let fb_pose = MenumapCameraRig::from_stage(&fb_stage)
            .with_breathing_sway(false)
            .base_pose();
        assert_eq!(fb_pose.rotation.pitch, MENUMAP_LIVE_CAMERA_PITCH_RU);

        let anchor_rig = MenumapCameraRig::from_anchor(
            [live_eye[0] as f32, live_eye[1] as f32, live_eye[2] as f32],
            [
                stand_in_loc[0] as f32,
                stand_in_loc[1] as f32,
                (stand_in_loc[2] - f64::from(MAYA_STANDIN_MESH_OFFSET_Z)) as f32,
            ],
            90.0,
        )
        .with_breathing_sway(false);
        assert_eq!(anchor_rig.base_pose().rotation.pitch, MENUMAP_LIVE_CAMERA_PITCH_RU);
        assert!((anchor_rig.base_pose().pitch_deg() - 11.25).abs() < 1e-6);

        let explicit_rig = MenumapCameraRig::from_anchor_with_rotation(
            [live_eye[0] as f32, live_eye[1] as f32, live_eye[2] as f32],
            [
                stand_in_loc[0] as f32,
                stand_in_loc[1] as f32,
                (stand_in_loc[2] - f64::from(MAYA_STANDIN_MESH_OFFSET_Z)) as f32,
            ],
            live_rot,
            90.0,
        )
        .with_breathing_sway(false);
        assert_eq!(explicit_rig.base_pose().rotation, live_rot);

        // Honest verification status: only TitleMain is confirmed in running BL2; all other
        // sub-views remain UNVERIFIED.
        assert!(MenumapCameraView::TitleMain.is_realgame_confirmed());
        for view in [
            MenumapCameraView::CharacterSelect,
            MenumapCameraView::SelectClassCloseUp,
            MenumapCameraView::Options,
            MenumapCameraView::ContinueStart,
            MenumapCameraView::Lobby,
        ] {
            assert!(!view.is_realgame_confirmed(), "{view:?} must stay marked UNVERIFIED");
        }
    }

    #[test]
    fn menumap_camera_rig_smooth_interpolation_across_all_views_lobby_wrap_and_nan_guards() {
        let primary = MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            is_primary: true,
            location: [500.0, 1000.0, 300.0],
            rotation: Rotator::new(0, -15328, 0),
        };
        let yaw_rad = MENUMAP_LIVE_CAMERA_YAW_DEG * (std::f64::consts::PI / 180.0);
        let live_rot = Rotator::new(
            MENUMAP_LIVE_CAMERA_PITCH_RU,
            MENUMAP_LIVE_CAMERA_YAW_RU,
            0,
        );
        let stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: [
                    primary.location[0] - cos_f64(yaw_rad) * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
                    primary.location[1] - sin_f64(yaw_rad) * MENUMAP_LIVE_CAMERA_HORIZ_DIST_UU,
                    primary.location[2] + MENUMAP_LIVE_CAMERA_Z_OFFSET_UU,
                ],
                rotation: live_rot,
                fov_deg: 90.0,
            },
            primary_stand_in: primary.clone(),
            stand_ins: vec![
                primary,
                MenuStandInSlot {
                    name: "PlayerStandIn_3".to_string(),
                    is_primary: false,
                    location: [590.0, 1215.0, 301.0],
                    rotation: Rotator::new(0, -12672, 0),
                },
                MenuStandInSlot {
                    name: "PlayerStandIn_1".to_string(),
                    is_primary: false,
                    location: [140.0, 1245.0, 329.0],
                    rotation: Rotator::new(0, -9664, 0),
                },
                MenuStandInSlot {
                    name: "PlayerStandIn_0".to_string(),
                    is_primary: false,
                    location: [35.0, 1500.0, 342.0],
                    rotation: Rotator::new(0, -16928, 0),
                },
            ],
        };

        let mut rig = MenumapCameraRig::from_stage(&stage).with_breathing_sway(false);
        let initial_title = rig.base_pose();
        assert_eq!(initial_title.rotation, live_rot);

        // Smoothly cycle across all 6 views and back to TitleMain.
        let tour = [
            MenumapCameraView::CharacterSelect,
            MenumapCameraView::SelectClassCloseUp,
            MenumapCameraView::Options,
            MenumapCameraView::ContinueStart,
            MenumapCameraView::Lobby,
            MenumapCameraView::TitleMain,
        ];
        for view in tour {
            let before = rig.pose();
            rig.set_view(view);
            assert!(rig.is_transitioning());
            // Zero discontinuity at t = 0.
            let at_zero = rig.advance(0.0);
            assert_eq!(at_zero.eye, before.eye);
            assert_eq!(at_zero.rotation, before.rotation);
            assert!((at_zero.fov_deg - before.fov_deg).abs() < 1e-5);

            // Smooth midpoint progress.
            let mid = rig.advance(MENUMAP_DOLLY_DURATION_SECS * 0.4);
            assert!(mid.is_finite());
            assert!(rig.is_transitioning());

            // Settles cleanly on target.
            let settled = rig.advance(MENUMAP_DOLLY_DURATION_SECS);
            assert!(settled.is_finite());
            assert!(!rig.is_transitioning());
        }
        // Returning to TitleMain restores exact real-game pitch, yaw, roll, and FOV.
        let final_title = rig.base_pose();
        assert_eq!(final_title.rotation, live_rot);
        assert!((final_title.fov_deg - 90.0).abs() < 1e-5);

        // Shortest-arc rotator interpolation across +/-180 deg yaw boundary (+170 -> -170 deg
        // crosses +/-180 deg at midpoint, never flipping through 0 deg).
        let yaw_pos_170 = menumap_deg_to_rotator_units(170.0);
        let yaw_neg_170 = menumap_deg_to_rotator_units(-170.0);
        rig.set_preset_with_rotation(
            MenumapCameraView::TitleMain,
            [0.0, 0.0, 100.0],
            [-100.0, 0.0, 100.0],
            Rotator::new(2048, yaw_pos_170, 0),
            90.0,
        );
        rig.set_preset_with_rotation(
            MenumapCameraView::Lobby,
            [0.0, 0.0, 100.0],
            [-100.0, 0.0, 100.0],
            Rotator::new(2048, yaw_neg_170, 0),
            96.0,
        );
        rig.snap_to_view(MenumapCameraView::TitleMain);
        rig.set_transition_duration(1.0);
        rig.set_view(MenumapCameraView::Lobby);
        // At u = 0.2063 -> eased = 1 - (1 - 0.2063)^3 ~= 0.5 -> yaw crosses +/-180 deg!
        let mid_wrap = rig.advance(0.2063);
        assert!(
            mid_wrap.yaw_deg().abs() > 170.0,
            "shortest-arc lerp across +/-180 must stay near +/-180 deg, got {} deg",
            mid_wrap.yaw_deg()
        );
        assert_eq!(mid_wrap.rotation.pitch, 2048);

        // Lobby flag mapping.
        assert_eq!(
            MenumapCameraView::from_front_end_state(FrontEndPage::Main, false, true),
            MenumapCameraView::Lobby
        );
        assert_eq!(
            MenumapCameraView::from_front_end_state(FrontEndPage::Options, false, true),
            MenumapCameraView::Lobby
        );
        assert_eq!(
            MenumapCameraView::from_front_end_state(FrontEndPage::Options, false, false),
            MenumapCameraView::Options
        );

        // Hostile NaN/Inf stage never panics and always yields finite poses across all views.
        let hostile_stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "BadCam".to_string(),
                location: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
                rotation: Rotator::new(i32::MAX, i32::MIN, 0),
                fov_deg: f64::NAN,
            },
            primary_stand_in: MenuStandInSlot {
                name: "BadStandIn".to_string(),
                is_primary: true,
                location: [f64::INFINITY, f64::NAN, 0.0],
                rotation: Rotator::default(),
            },
            stand_ins: vec![MenuStandInSlot {
                name: "BadSecondary".to_string(),
                is_primary: false,
                location: [f64::NAN, 0.0, 0.0],
                rotation: Rotator::default(),
            }],
        };
        let mut hostile_rig = MenumapCameraRig::from_stage(&hostile_stage);
        for view in MenumapCameraView::ALL {
            hostile_rig.set_view(view);
            assert!(hostile_rig.advance(0.25).is_finite());
            assert!(hostile_rig.advance(f32::NAN).is_finite());
            assert!(hostile_rig.advance(f32::INFINITY).is_finite());
            assert!(hostile_rig.advance(-5.0).is_finite());
        }
    }

    #[test]
    fn standin_transform_composes_feet_z_draw_scale_extra_offset_and_guards_non_finite() {
        // Default live-confirmed parameters: DrawScale = 1.0, DrawScale3D = [1, 1, 1],
        // SkeletalMeshComponent.Translation = [0, 0, -86.0], ExtraPlayerMeshOffset = [0, 0, 0].
        let base_loc = [250.0f32, -400.0, 686.0];
        let default_tf =
            MenumapStandInTransform::from_location_rotation(base_loc, Rotator::new(0, -15328, 0));
        assert_eq!(default_tf.draw_scale, 1.0);
        assert_eq!(default_tf.draw_scale_3d, [1.0, 1.0, 1.0]);
        assert_eq!(default_tf.mesh_translation, [0.0, 0.0, -86.0]);
        assert_eq!(default_tf.extra_player_mesh_offset, [0.0, 0.0, 0.0]);
        let feet = default_tf.grounded_feet_pos().expect("finite default feet");
        assert_eq!(feet, maya_standin_feet_pos(base_loc));
        assert_eq!(feet, [250.0, -400.0, 600.0]);

        // Composing non-unit DrawScale, DrawScale3D, ExtraPlayerMeshOffset, and +90 deg actor yaw:
        // local offset = [0,0,-86] + [10,-4,6] = [10,-4,-80].
        // actor rows for +90 deg yaw (16384 RU) with scale [1.25, 1.25, 1.0]:
        //   row0 (local +X) = [0, +1.25, 0]
        //   row1 (local +Y) = [-1.25, 0, 0]
        //   row2 (local +Z) = [0, 0, 1.0]
        // local * rows = [(-4)*(-1.25), 10*(1.25), (-80)*1.0] = [+5.0, +12.5, -80.0].
        let scaled_tf = MenumapStandInTransform::from_location_rotation(
            [100.0, 200.0, 500.0],
            Rotator::new(0, 16384, 0),
        )
        .with_draw_scale(1.25, [1.0, 1.0, 0.8])
        .with_extra_mesh_offset([10.0, -4.0, 6.0]);
        let scaled_feet = scaled_tf.grounded_feet_pos().expect("scaled feet");
        assert!((scaled_feet[0] - 105.0).abs() < 1e-3, "got {:?}", scaled_feet);
        assert!((scaled_feet[1] - 212.5).abs() < 1e-3, "got {:?}", scaled_feet);
        assert!((scaled_feet[2] - 420.0).abs() < 1e-3, "got {:?}", scaled_feet);

        let helper_feet = maya_standin_feet_pos_with_transform(
            [100.0, 200.0, 500.0],
            Rotator::new(0, 16384, 0),
            1.25,
            [1.0, 1.0, 0.8],
            [10.0, -4.0, 6.0],
        )
        .expect("helper scaled feet");
        assert_eq!(helper_feet, scaled_feet);

        // Non-finite actor location rejected cleanly.
        assert!(
            MenumapStandInTransform::from_location_rotation([f32::NAN, 0.0, 100.0], Rotator::default())
                .world_affine()
                .is_none()
        );
        // Hostile scale / extra offset sanitize cleanly without NaN or inversion.
        let hostile_tf = MenumapStandInTransform::from_location_rotation(base_loc, Rotator::default())
            .with_draw_scale(-3.0, [f32::NAN, 0.0, f32::INFINITY])
            .with_extra_mesh_offset([f32::NAN, f32::INFINITY, f32::NEG_INFINITY])
            .with_mesh_scale(0.0);
        let hostile_affine = hostile_tf.world_affine().expect("sanitized affine");
        assert!(hostile_affine.is_finite());
        assert!(hostile_affine.determinant() > 0.0);
        assert_eq!(hostile_tf.grounded_feet_pos(), Some([250.0, -400.0, 600.0]));
    }

    #[test]
    fn lobby_four_slot_roster_assigns_primary_and_secondary_standins_deterministically() {
        let primary = MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            is_primary: true,
            location: [1000.0, 1000.0, 586.0],
            rotation: Rotator::new(0, -15328, 0),
        };
        let stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: [1072.0, 830.0, 594.0],
                rotation: Rotator::new(2048, 20480, 0),
                fov_deg: 90.0,
            },
            primary_stand_in: primary.clone(),
            stand_ins: vec![
                MenuStandInSlot {
                    name: "PlayerStandIn_0".to_string(),
                    is_primary: false,
                    location: [540.0, 1500.0, 628.0], // farthest (~680 uu)
                    rotation: Rotator::new(0, -16928, 0),
                },
                primary,
                MenuStandInSlot {
                    name: "PlayerStandIn_1".to_string(),
                    is_primary: false,
                    location: [640.0, 1240.0, 616.0], // mid (~432 uu)
                    rotation: Rotator::new(0, -9664, 0),
                },
                MenuStandInSlot {
                    name: "PlayerStandIn_3".to_string(),
                    is_primary: false,
                    location: [1090.0, 1215.0, 587.0], // closest (~233 uu)
                    rotation: Rotator::new(0, -12672, 0),
                },
                MenuStandInSlot {
                    name: "PlayerStandIn_Bad".to_string(),
                    is_primary: false,
                    location: [f64::NAN, 0.0, 0.0],
                    rotation: Rotator::default(),
                },
            ],
        };

        // Solo session populates primary only with confirmed Idle_Inventory rate=1.0, weight=1.0.
        let solo = MenumapLobbyStandIns::from_stage(&stage, VaultHunterClass::Siren, &[]);
        assert_eq!(solo.len(), 1);
        let p = solo.primary().expect("primary slot");
        assert!(p.is_primary);
        assert_eq!(p.slot_name, "PlayerStandIn_2");
        assert_eq!(p.class, VaultHunterClass::Siren);
        assert_eq!(p.idle_phase_offset_s, 0.0);
        assert_eq!(p.idle_anim_rate, 1.0);
        assert_eq!(p.idle_anim_weight, 1.0);
        assert_eq!(p.transform.grounded_feet_pos(), Some([1000.0, 1000.0, 500.0]));
        assert!(solo.secondary().is_empty());

        // Full 4-player lobby (with duplicate classes + overflow 5th teammate cleanly capped at 4)
        // fills secondary stand-ins in ascending distance order: _3, _1, _0.
        let squad = MenumapLobbyStandIns::from_stage(
            &stage,
            VaultHunterClass::Siren,
            &[
                VaultHunterClass::Gunzerker,
                VaultHunterClass::Siren,
                VaultHunterClass::Assassin,
                VaultHunterClass::Psycho,
            ],
        );
        assert_eq!(squad.len(), MENUMAP_LOBBY_MAX_SLOTS);
        assert_eq!(squad.slots[0].slot_name, "PlayerStandIn_2");
        assert_eq!(squad.slots[1].slot_name, "PlayerStandIn_3");
        assert_eq!(squad.slots[2].slot_name, "PlayerStandIn_1");
        assert_eq!(squad.slots[3].slot_name, "PlayerStandIn_0");
        assert_eq!(squad.slots[1].class, VaultHunterClass::Gunzerker);
        assert_eq!(squad.slots[2].class, VaultHunterClass::Siren);
        assert_eq!(squad.slots[3].class, VaultHunterClass::Assassin);
        for slot in &squad.slots {
            assert_eq!(slot.idle_anim_rate, 1.0);
            assert_eq!(slot.idle_anim_weight, 1.0);
            let feet = slot.transform.grounded_feet_pos().expect("finite lobby feet");
            assert!(feet.iter().all(|c| c.is_finite()));
        }
        assert!(squad.slots[1].idle_phase_offset_s > 0.0);
        assert!(squad.slots[2].idle_phase_offset_s > squad.slots[1].idle_phase_offset_s);
        assert!(squad.slots[3].idle_phase_offset_s > squad.slots[2].idle_phase_offset_s);
    }

    #[test]
    fn podium_weapon_socket_sanitization_and_scaled_contact_shadow_stability() {
        let world_placement = Placement::new(
            [100.0, 200.0, 300.0],
            Rotator::new(0, 0, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine()
        .expect("finite placement");

        // Socket with degenerate [0, 0, 0] / NaN scale still resolves cleanly via 1.0 scale guard.
        let native_zero_scale = synth_multi_section_native_mesh(
            vec!["Synth.Body".to_string()],
            &[0],
            synth_hero_skeleton_with_hand(true, "R_Hand"),
            vec![SkeletalSocket::new(
                "Weapon",
                "R_Weapon_Bone",
                [4.0, -2.0, 5.0],
                Rotator::default(),
                [0.0, f32::NAN, -0.0],
            )],
        );
        let skel = Skeleton::new(&native_zero_scale.mesh).expect("skeleton");
        let pose = skel.bind_pose();
        let aff = resolve_hero_weapon_socket_affine(
            &skel,
            &pose,
            &native_zero_scale.sockets,
            &world_placement,
        )
        .expect("zero-scale socket sanitized cleanly");
        assert!(aff.is_finite());
        assert!((aff.translation[0] - 128.0).abs() < 1e-3);
        assert!((aff.translation[1] - 222.0).abs() < 1e-3);
        assert!((aff.translation[2] - 416.0).abs() < 1e-3);

        // Composing an additional weapon hold local offset shifts the attachment cleanly.
        let hold_offset = Placement::new([3.0, 1.0, -2.0], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let aff_offset = resolve_hero_weapon_socket_with_offset(
            &skel,
            &pose,
            &native_zero_scale.sockets,
            &world_placement,
            Some(&hold_offset),
        )
        .expect("weapon hold offset affine");
        assert!((aff_offset.translation[0] - 131.0).abs() < 1e-3);
        assert!((aff_offset.translation[1] - 223.0).abs() < 1e-3);
        assert!((aff_offset.translation[2] - 414.0).abs() < 1e-3);

        // Non-finite socket location is skipped cleanly and falls back to R_Weapon_Bone.
        let bad_sockets = vec![SkeletalSocket::new(
            "Weapon",
            "R_Weapon_Bone",
            [f32::NAN, 0.0, 0.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        )];
        let fallback_aff =
            resolve_hero_weapon_socket_affine(&skel, &pose, &bad_sockets, &world_placement)
                .expect("fallback to R_Weapon_Bone when socket has NaN location");
        assert!((fallback_aff.translation[0] - 124.0).abs() < 1e-3);
        assert!((fallback_aff.translation[1] - 224.0).abs() < 1e-3);
        assert!((fallback_aff.translation[2] - 411.0).abs() < 1e-3);

        // Scaled radial contact shadow respects DrawScale/DrawScale3D and clamps within safe bounds.
        let grounded = [1000.0, -500.0, 2000.0];
        let shadow_1x = PodiumContactShadow::for_podium_feet_scaled(
            grounded,
            [0.3, -0.4, 0.85],
            [24.0, 20.0],
            170.0,
            [1.0, 1.0],
            1.0,
        )
        .expect("1x shadow");
        let shadow_15x = PodiumContactShadow::for_podium_feet_scaled(
            grounded,
            [0.3, -0.4, 0.85],
            [24.0, 20.0],
            170.0,
            [1.5, 1.5],
            1.5,
        )
        .expect("1.5x shadow");
        assert!(shadow_15x.is_valid());
        assert!(shadow_15x.radius_major_uu > shadow_1x.radius_major_uu);
        assert!(shadow_15x.radius_minor_uu > shadow_1x.radius_minor_uu);
        assert!(shadow_15x.radius_major_uu <= PODIUM_SHADOW_MAX_RADIUS_UU);

        // Non-finite scale falls back cleanly to 1.0x without NaN.
        let shadow_bad_scale = PodiumContactShadow::for_podium_feet_scaled(
            grounded,
            [0.3, -0.4, 0.85],
            [24.0, 20.0],
            170.0,
            [f32::NAN, -2.0],
            f32::INFINITY,
        )
        .expect("sanitized scale shadow");
        assert_eq!(shadow_bad_scale, shadow_1x);

        // Malformed contact shadow quad_vertices still produces finite vertices.
        let broken = PodiumContactShadow {
            center: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            podium_ground_z: f32::NAN,
            dir_xy: [f32::NAN, 0.0],
            radius_major_uu: f32::NAN,
            radius_minor_uu: f32::INFINITY,
            opacity: 0.5,
            color_rgb: PODIUM_SHADOW_COLOR_RGB,
        };
        assert!(!broken.is_valid());
        for v in broken.quad_vertices() {
            assert!(v.iter().all(|c| c.is_finite()));
        }

        // Renderer Lobby target exposes lobby shadows & slot count while Hologram strictly hides them.
        let mut renderer = RerezMayaRenderer::new();
        renderer.ready_to_draw = true;
        renderer.active_contact_shadow = Some(shadow_1x);
        renderer.active_lobby_draws = vec![
            (0, VaultHunterId::Siren),
            (1, VaultHunterId::Gunzerker),
        ];
        renderer.active_lobby_shadows = vec![shadow_1x, shadow_15x];
        renderer.active_draw_target = Some(ActiveDrawTarget::Lobby);
        assert_eq!(renderer.active_lobby_slot_count(), 2);
        assert!(renderer.is_contact_shadow_visible());
        assert_eq!(renderer.lobby_contact_shadows().len(), 2);
        assert_eq!(renderer.active_contact_shadow(), Some(shadow_1x));

        renderer.active_draw_target = Some(ActiveDrawTarget::Hologram);
        assert_eq!(renderer.active_lobby_slot_count(), 0);
        assert!(!renderer.is_contact_shadow_visible());
        assert!(renderer.lobby_contact_shadows().is_empty());
        assert!(renderer.active_contact_shadow().is_none());
    }

    #[test]
    fn rerez_digistruct_shader_params_sweeps_bottom_to_top_and_clears_at_completion() {
        let (early_digi, early_rim, early_tint) = rerez_digistruct_shader_params(3400.0, 172.0, 0.15);
        let (late_digi, late_rim, late_tint) = rerez_digistruct_shader_params(3400.0, 172.0, 0.80);
        let (done_digi, _, done_tint) = rerez_digistruct_shader_params(3400.0, 172.0, 1.0);

        let (early_z, early_band) = early_digi.expect("early rerez must enable digistruct sweep");
        let (late_z, late_band) = late_digi.expect("late rerez must keep digistruct sweep");
        assert!(late_z > early_z, "cutoff Z must rise with progress ({early_z} -> {late_z})");
        assert!(early_band >= late_band && late_band > 0.0);
        assert!(early_rim[3] > late_rim[3]);
        assert!(early_tint[3] > late_tint[3]);
        assert!(done_digi.is_none(), "completed rerez must disable clip plane");
        assert!(done_tint[3] < early_tint[3]);
    }
}
