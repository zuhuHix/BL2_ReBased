//! Owner: lane T1-GEAR-INSPECT (`lane/t1-3d-gear-and-vault-inspect`). Real 3D Borderlands 2
//! non-weapon gear visual loader for Shields, Grenade Mods, Class Mods, and Relics directly from
//! the player's installed `Startup.upk` (no shipped assets, `AGENTS.md` rule 11).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status (`AGENTS.md` rule 7)
//! Every gear mesh assembly, material-resolution, and fallback rule in this module is a clean-room
//! host approximation and remains **UNVERIFIED** in the running game (no live `bl-sdk` session was
//! run on this lane):
//! - Gestalt gear (`Shield`, `GrenadeMod`, `Relic`) decoding via `ow_assets::gestalt_mesh`
//!   (`decode_gestalt_def`, `filter_gestalt_mesh`) and `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`
//!   against installed `Startup.upk` exports (`GestaltDef_Shields`, `GestaltDef_Grenades`,
//!   `GestaltDef_Artifact`).
//! - Plain `SkeletalMesh` Class Mod decoding (`Item_ClassMods.Meshes.SirenClassmod01`) via
//!   `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Live GPU material resolution (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`)
//!   via `MaterialLibrary::resolve_skinned_material_gpu_with_mip_cap` and
//!   [`crate::viewmodel::build_gear_skinned_material_spec_gpu_from_resolved`].

use std::path::Path;
use std::sync::Arc;

use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltPartInfo, decode_gestalt_def, filter_gestalt_mesh,
};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_core::num::pow_f64;
use ow_core::{DetMap, ObjectPath};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::anim::gpu::{
    DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH, SkinnedMaterialInput, SkinnedMaterialSpec,
};
use crate::inventory::GearSlotKind;
use crate::loadout::WeaponFamily;
use crate::material::{
    MaterialLibrary, SkinnedMaterialGpuResolved, SkinnedMaterialResolved, cap_texture_asset_mips,
    decode_texture_capped,
};
use crate::scene::Scene;
use crate::viewmodel::{WeaponVisualSlot, build_gear_skinned_material_spec_gpu_from_resolved};

/// Alias matching the lane contract for assembled 3D weapon/gear visuals consumed by
/// `WeaponThumbRenderer` and `InspectWeaponPass`.
pub type AssembledWeaponVisual = WeaponVisualSlot;

// ---------------------------------------------------------------------------------------------------------------
// Verified `Startup.upk` Gear Asset Constants (UNVERIFIED runtime parity)
// ---------------------------------------------------------------------------------------------------------------

pub const STARTUP_PACKAGE: &str = "Startup.upk";

pub const SHIELD_GESTALT_DEF: &str = "Item_Shields.Gestalt.GestaltDef_Shields";
pub const SHIELD_GESTALT_MESH: &str = "Item_Shields.GestaltDef_Shields_GestaltSkeletalMesh";
pub const SHIELD_FALLBACK_MATERIAL: &str = "Item_Shields.DefaultMaterial.Mati_Shield";

pub const GRENADE_GESTALT_DEF: &str = "Weap_Grenades.GestaltDef_Grenades";
pub const GRENADE_GESTALT_MESH: &str = "Weap_Grenades.GestaltDef_Grenades_GestaltSkeletalMesh";
pub const GRENADE_FALLBACK_MATERIAL: &str = "Weap_Grenades.BaseMaterial.Mati_Grenades";

pub const SIREN_CLASSMOD_MESH: &str = "Item_ClassMods.Meshes.SirenClassmod01";
pub const SIREN_CLASSMOD_FALLBACK_MATERIAL: &str = "Item_ClassMods.Mat.Mati_ClassMod_Siren_Binder";

pub const ARTIFACT_GESTALT_DEF: &str = "Item_Artifacts.GestaltDef_Artifact";
pub const ARTIFACT_GESTALT_MESH: &str = "Item_Artifacts.GestaltDef_Artifact_GestaltSkeletalMesh";
pub const ARTIFACT_FALLBACK_MATERIAL: &str = "Item_Artifacts.Materials.Mat_ItemArtifact";
pub const ARTIFACT_COMP_TEXTURE: &str = "Item_Artifacts.Textures.ItemArtifacts_Comp";

// ---------------------------------------------------------------------------------------------------------------
// GearVisualSpec (Plain-data `Send + Clone + Eq + Ord` visual specification for non-weapon gear)
// ---------------------------------------------------------------------------------------------------------------

/// Plain-data visual recipe identifying the installed BL2 3D Gestalt mesh (or plain `SkeletalMesh`),
/// fragment names, and material instance for one non-weapon gear item (`Shield`, `GrenadeMod`,
/// `ClassMod`, or `Relic`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct GearVisualSpec {
    /// `GestaltSkeletalMeshDefinition` path for Gestalt gear (Shields, Grenade Mods, Relics).
    pub gestalt_def_path: Option<String>,
    /// Shared `GestaltSkeletalMesh` path backing `gestalt_def_path` (optional explicit lookup hint).
    pub gestalt_mesh_path: Option<String>,
    /// Ordered fragment names kept from `GestaltInfos[0].Parts`.
    pub gestalt_fragments: Vec<String>,
    /// Plain `SkeletalMesh` path for non-Gestalt gear (e.g. Siren Class Mods).
    pub skeletal_mesh_path: Option<String>,
    /// Primary `MaterialInstanceConstant` or `Material` path applied to the gear mesh.
    pub material_path: Option<String>,
}

impl GearVisualSpec {
    /// True when this spec names a Gestalt definition with at least one fragment.
    pub fn is_gestalt(&self) -> bool {
        self.gestalt_def_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            && !self.gestalt_fragments.is_empty()
    }

    /// True when this spec names a plain `SkeletalMesh`.
    pub fn is_skeletal(&self) -> bool {
        self.skeletal_mesh_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
    }

    /// True when this spec carries either a Gestalt recipe or a plain `SkeletalMesh` path.
    pub fn has_3d_asset(&self) -> bool {
        self.is_gestalt() || self.is_skeletal()
    }

    /// Returns a verified `Startup.upk` fallback material path for the gear category represented by this spec.
    pub fn fallback_material_path(&self) -> Option<&'static str> {
        if let Some(def) = self.gestalt_def_path.as_deref() {
            let lower = def.to_ascii_lowercase();
            if lower.contains("shield") {
                return Some(SHIELD_FALLBACK_MATERIAL);
            }
            if lower.contains("grenade") {
                return Some(GRENADE_FALLBACK_MATERIAL);
            }
            if lower.contains("artifact") {
                return Some(ARTIFACT_FALLBACK_MATERIAL);
            }
        }
        if let Some(mesh) = self.skeletal_mesh_path.as_deref()
            && mesh.to_ascii_lowercase().contains("classmod")
        {
            return Some(SIREN_CLASSMOD_FALLBACK_MATERIAL);
        }
        None
    }

    /// Starter equipped **Anshin Adaptive Shield** (`Startup.upk`).
    pub fn starter_anshin_shield() -> Self {
        Self {
            gestalt_def_path: Some(SHIELD_GESTALT_DEF.to_string()),
            gestalt_mesh_path: Some(SHIELD_GESTALT_MESH.to_string()),
            gestalt_fragments: vec![
                "Shield_Body_Anshin".to_string(),
                "Shield_Battery_Anshin".to_string(),
                "Shield_Capacitor_Anshin".to_string(),
                "Shield_Accessory_Anshin".to_string(),
            ],
            skeletal_mesh_path: None,
            material_path: Some("Item_Shields.Materials.Mati_ShieldAnshinUncommon".to_string()),
        }
    }

    /// Starter backpack **Pangolin Turtle Shield** (`Startup.upk`).
    pub fn starter_pangolin_shield() -> Self {
        Self {
            gestalt_def_path: Some(SHIELD_GESTALT_DEF.to_string()),
            gestalt_mesh_path: Some(SHIELD_GESTALT_MESH.to_string()),
            gestalt_fragments: vec![
                "Shield_Body_Pangolin".to_string(),
                "Shield_Battery_Pangolin".to_string(),
                "Shield_Capacitor_Pangolin".to_string(),
                "Shield_Accessory01_Pangolin".to_string(),
            ],
            skeletal_mesh_path: None,
            material_path: Some("Item_Shields.Materials.Mati_ShieldPangolinRare".to_string()),
        }
    }

    /// Starter equipped **Lobbed Shock Burst Grenade** (`Startup.upk`).
    pub fn starter_maliwan_grenade() -> Self {
        Self {
            gestalt_def_path: Some(GRENADE_GESTALT_DEF.to_string()),
            gestalt_mesh_path: Some(GRENADE_GESTALT_MESH.to_string()),
            gestalt_fragments: vec![
                "Grenade_Maliwan".to_string(),
                "Grenade_Area_Affect".to_string(),
            ],
            skeletal_mesh_path: None,
            material_path: Some("Weap_Grenades.Materials.Mati_GrenadeMaliwanUncommon".to_string()),
        }
    }

    /// Starter backpack **Longbow MIRV Grenade** (`Startup.upk`).
    pub fn starter_torgue_grenade() -> Self {
        Self {
            gestalt_def_path: Some(GRENADE_GESTALT_DEF.to_string()),
            gestalt_mesh_path: Some(GRENADE_GESTALT_MESH.to_string()),
            gestalt_fragments: vec![
                "Grenade_Torgue".to_string(),
                "Grenade_Longbow".to_string(),
                "Grenade_Mirv".to_string(),
            ],
            skeletal_mesh_path: None,
            material_path: Some("Weap_Grenades.Materials.Mati_GrenadeTorgueRare".to_string()),
        }
    }

    /// Starter equipped **Chrono Binder Class Mod** (`Startup.upk`).
    pub fn starter_siren_class_mod() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(SIREN_CLASSMOD_MESH.to_string()),
            material_path: Some(SIREN_CLASSMOD_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Starter equipped **Proficiency Relic** (`Startup.upk`).
    pub fn starter_proficiency_relic() -> Self {
        Self {
            gestalt_def_path: Some(ARTIFACT_GESTALT_DEF.to_string()),
            gestalt_mesh_path: Some(ARTIFACT_GESTALT_MESH.to_string()),
            gestalt_fragments: vec![
                "Type_ActionSkill".to_string(),
                "Ring_Double".to_string(),
            ],
            skeletal_mesh_path: None,
            material_path: Some(ARTIFACT_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Builds a sensible real-3D [`GearVisualSpec`] for any generated or vendor [`crate::inventory::GearItem`]
    /// from its `slot`, `manufacturer`, and `rarity_name` so every gear item renders with a real BL2 mesh
    /// from `Startup.upk` (**UNVERIFIED** host mapping).
    pub fn default_for_gear(slot: GearSlotKind, manufacturer: &str, rarity_name: &str) -> Self {
        let maker = manufacturer.trim().to_ascii_lowercase();
        let rarity_suffix = normalize_gear_rarity_suffix(rarity_name);
        match slot {
            GearSlotKind::Shield => {
                let (brand_tag, acc_frag) = match maker.as_str() {
                    "pangolin" => ("Pangolin", "Shield_Accessory01_Pangolin"),
                    "dahl" => ("Dahl", "Shield_Accessory_Dahl"),
                    "hyperion" => ("Hyperion", "Shield_Accessory_Hyperion"),
                    "maliwan" => ("Maliwan", "Shield_Accessory_Maliwan"),
                    "tediore" => ("Tediore", "Shield_Accessory_Tediore"),
                    "torgue" => ("Torgue", "Shield_Accessory_Torgue"),
                    "vladof" => ("Vladof", "Shield_Accessory_Vladof"),
                    "bandit" => ("Bandit", "Shield_Accessory_Bandit"),
                    _ => ("Anshin", "Shield_Accessory_Anshin"),
                };
                Self {
                    gestalt_def_path: Some(SHIELD_GESTALT_DEF.to_string()),
                    gestalt_mesh_path: Some(SHIELD_GESTALT_MESH.to_string()),
                    gestalt_fragments: vec![
                        format!("Shield_Body_{brand_tag}"),
                        format!("Shield_Battery_{brand_tag}"),
                        format!("Shield_Capacitor_{brand_tag}"),
                        acc_frag.to_string(),
                    ],
                    skeletal_mesh_path: None,
                    material_path: Some(format!(
                        "Item_Shields.Materials.Mati_Shield{brand_tag}{rarity_suffix}"
                    )),
                }
            }
            GearSlotKind::GrenadeMod => {
                let (brand_tag, payload_frags): (&str, &[&str]) = match maker.as_str() {
                    "torgue" => ("Torgue", &["Grenade_Torgue", "Grenade_Longbow", "Grenade_Mirv"]),
                    "hyperion" => ("Hyperion", &["Grenade_Hyperion", "Grenade_Singularity"]),
                    "vladof" => ("Vladof", &["Grenade_Vladof", "Grenade_Area_Affect"]),
                    "dahl" => ("Dahl", &["Grenade_Dahl", "Grenade_BouncingBetty"]),
                    "tediore" => ("Tediore", &["Grenade_Tediore", "Grenade_Homing"]),
                    "bandit" => ("Bandit", &["Grenade_Bandit", "Grenade_Mirv"]),
                    _ => ("Maliwan", &["Grenade_Maliwan", "Grenade_Area_Affect"]),
                };
                Self {
                    gestalt_def_path: Some(GRENADE_GESTALT_DEF.to_string()),
                    gestalt_mesh_path: Some(GRENADE_GESTALT_MESH.to_string()),
                    gestalt_fragments: payload_frags.iter().map(|s| (*s).to_string()).collect(),
                    skeletal_mesh_path: None,
                    material_path: Some(format!(
                        "Weap_Grenades.Materials.Mati_Grenade{brand_tag}{rarity_suffix}"
                    )),
                }
            }
            GearSlotKind::ClassMod => Self::starter_siren_class_mod(),
            GearSlotKind::Relic => Self::starter_proficiency_relic(),
        }
    }
}

fn normalize_gear_rarity_suffix(rarity_name: &str) -> &'static str {
    let norm = rarity_name
        .trim()
        .strip_prefix("RARITY_")
        .unwrap_or(rarity_name.trim());
    match norm.to_ascii_lowercase().as_str() {
        "common" | "white" => "Common",
        "uncommon" | "green" => "Uncommon",
        "rare" | "blue" => "Rare",
        "epic" | "veryrare" | "very_rare" | "purple" | "e-tech" | "etech" | "e_tech" | "magenta" => {
            "VeryRare"
        }
        "legendary" | "orange" | "legendaryplus" | "pearlescent" | "pearl" | "seraph" => "Rare",
        _ => "Uncommon",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Diagnostics & Assembly Helpers
// ---------------------------------------------------------------------------------------------------------------

fn srgb_to_linear_rgb(srgb: [f32; 3]) -> [f32; 3] {
    let conv = |c: f32| -> f32 {
        if !c.is_finite() {
            return 0.25;
        }
        pow_f64(f64::from(c.clamp(0.0, 1.0)), 2.2) as f32
    };
    [conv(srgb[0]), conv(srgb[1]), conv(srgb[2])]
}

fn fallback_linear_color(rarity_color: [f32; 3]) -> [f32; 3] {
    let lin = srgb_to_linear_rgb(rarity_color);
    // Keep untextured fallback tasteful brushed gunmetal tinted softly by rarity.
    [
        (0.14 + 0.36 * lin[0]).clamp(0.05, 0.90),
        (0.15 + 0.36 * lin[1]).clamp(0.05, 0.90),
        (0.17 + 0.36 * lin[2]).clamp(0.05, 0.90),
    ]
}

fn find_export_in_package(pkg: &Package, path: &str, class_suffix: &str) -> Option<i32> {
    let short = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<i32> = None;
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
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        if exp_path.eq_ignore_ascii_case(short) {
            return Some(exp);
        }
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
            leaf_fallback = Some(exp);
        }
    }
    leaf_fallback
}

/// Converts a plain [`NativeSkeletalMesh`] (such as `Item_ClassMods.Meshes.SirenClassmod01`) into an
/// [`AssembledGestaltMesh`] keeping every section, material slot, vertex, normal, and bone intact.
pub fn native_skeletal_to_assembled(native: &NativeSkeletalMesh) -> Result<AssembledGestaltMesh, String> {
    let parts: Vec<GestaltPartInfo> = native
        .mesh
        .sections
        .iter()
        .filter(|s| s.triangle_count > 0)
        .map(|s| GestaltPartInfo::new("Mesh", s.material, s.first_index, s.triangle_count))
        .collect();
    if parts.is_empty() {
        return Err("plain SkeletalMesh has no non-empty triangle sections".into());
    }
    let def = DecodedGestaltDef::new(1, None, parts, Vec::new(), Vec::new());
    filter_gestalt_mesh(native, &def, &["Mesh"])
        .map_err(|e| format!("converting plain SkeletalMesh to AssembledGestaltMesh: {e}"))
}

fn load_native_mesh_cached(
    mesh_path: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    fallback_pkg: Option<&Package>,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<NativeSkeletalMesh, String> {
    let cache_key = mesh_path.to_ascii_lowercase();
    if let Some(cached) = base_cache.get(&cache_key) {
        return Ok(cached.clone());
    }

    let decoded = if let Ok(obj_path) = ObjectPath::parse(mesh_path)
        && let Ok(Some(handle)) = defs.find(space, &obj_path)
        && let Ok(obj) = space.heap.get(handle)
        && let Origin::Export { package, index } = obj.origin
    {
        lod0_to_skeletal_mesh(defs.packages().get(package), index)
            .map_err(|e| format!("decoding SkeletalMesh {mesh_path}: {e}"))?
    } else if let Some(pkg) = fallback_pkg
        && let Some(exp) = find_export_in_package(pkg, mesh_path, "SkeletalMesh")
    {
        lod0_to_skeletal_mesh(pkg, exp)
            .map_err(|e| format!("decoding SkeletalMesh {mesh_path} from {STARTUP_PACKAGE}: {e}"))?
    } else {
        return Err(format!(
            "SkeletalMesh {mesh_path} not found in installed packages"
        ));
    };

    base_cache.insert(cache_key, decoded.clone());
    Ok(decoded)
}

fn assemble_gestalt_gear_mesh(
    spec: &GearVisualSpec,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    fallback_pkg: Option<&Package>,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledGestaltMesh, String> {
    let def_path = spec
        .gestalt_def_path
        .as_deref()
        .ok_or_else(|| "gear spec has no gestalt_def_path".to_string())?;
    if spec.gestalt_fragments.is_empty() {
        return Err("gear spec has no gestalt_fragments".into());
    }

    let (def, same_pkg_ref) = if let Ok(obj_path) = ObjectPath::parse(def_path)
        && let Ok(Some(handle)) = defs.find(space, &obj_path)
        && let Ok(obj) = space.heap.get(handle)
        && let Origin::Export { package, index } = obj.origin
    {
        let pkg = defs.packages().get(package);
        let decoded = decode_gestalt_def(pkg, index)
            .map_err(|e| format!("decoding GestaltDef {def_path}: {e}"))?;
        let same_ref = (decoded.skeletal_mesh_ref > 0).then_some((package, decoded.skeletal_mesh_ref));
        (decoded, same_ref)
    } else if let Some(pkg) = fallback_pkg
        && let Some(exp) = find_export_in_package(pkg, def_path, "GestaltSkeletalMeshDefinition")
    {
        let decoded = decode_gestalt_def(pkg, exp)
            .map_err(|e| format!("decoding GestaltDef {def_path} from {STARTUP_PACKAGE}: {e}"))?;
        (decoded, None)
    } else {
        return Err(format!(
            "GestaltSkeletalMeshDefinition {def_path} not found in installed packages"
        ));
    };

    let base_mesh_key = def
        .skeletal_mesh_path
        .as_deref()
        .or(spec.gestalt_mesh_path.as_deref())
        .unwrap_or(def_path);
    let cache_key = base_mesh_key.to_ascii_lowercase();

    if !base_cache.contains_key(&cache_key) {
        let base_decoded = if let Some((pkg_id, mesh_exp)) = same_pkg_ref {
            lod0_to_skeletal_mesh(defs.packages().get(pkg_id), mesh_exp)
                .map_err(|e| format!("decoding GestaltSkeletalMesh {base_mesh_key}: {e}"))?
        } else if let Some(mesh_path) = def
            .skeletal_mesh_path
            .as_deref()
            .or(spec.gestalt_mesh_path.as_deref())
        {
            load_native_mesh_cached(mesh_path, defs, space, fallback_pkg, base_cache)?
        } else if def.skeletal_mesh_ref > 0
            && let Some(pkg) = fallback_pkg
        {
            lod0_to_skeletal_mesh(pkg, def.skeletal_mesh_ref)
                .map_err(|e| format!("decoding GestaltSkeletalMesh {base_mesh_key} from {STARTUP_PACKAGE}: {e}"))?
        } else {
            return Err(format!(
                "GestaltDef {def_path} has no resolvable GestaltSkeletalMesh"
            ));
        };
        base_cache.insert(cache_key.clone(), base_decoded);
    }

    let base = base_cache
        .get(&cache_key)
        .ok_or_else(|| format!("cached Gestalt base mesh {base_mesh_key} missing"))?;
    let frags: Vec<&str> = spec.gestalt_fragments.iter().map(String::as_str).collect();
    match filter_gestalt_mesh(base, &def, &frags) {
        Ok(assembled) => Ok(assembled),
        Err(first_err) => {
            // If a vendor/generated manufacturer fragment wasn't present in Startup.upk, fall back cleanly
            // to the first available body/type fragment in `def.parts` rather than failing the whole thumbnail!
            let fallback_frags: Vec<&str> = def
                .parts
                .first()
                .map(|p| vec![p.fragment_name.as_str()])
                .unwrap_or_default();
            if fallback_frags.is_empty() {
                Err(format!("filtering Gestalt gear {def_path}: {first_err}"))
            } else {
                filter_gestalt_mesh(base, &def, &fallback_frags)
                    .map_err(|e| format!("filtering Gestalt gear {def_path}: {first_err} (fallback: {e})"))
            }
        }
    }
}

fn resolved_gpu_has_usable_shading(resolved: &SkinnedMaterialGpuResolved) -> bool {
    resolved.material.master_gun_params.is_some()
        || !resolved.material.diffuse.is_empty()
        || resolved.normal_texture.is_some()
        || resolved.masks_texture.is_some()
        || resolved.material.constant_color.is_some()
        || !resolved.material.emissive.is_empty()
        || !resolved.material.vectors.is_empty()
}

fn is_artifact_material(mat_path: &str, resolved: &SkinnedMaterialResolved) -> bool {
    mat_path.to_ascii_lowercase().contains("item_artifacts")
        || resolved
            .base
            .as_deref()
            .is_some_and(|b| b.to_ascii_lowercase().contains("mat_itemartifact"))
}

fn decode_artifact_comp_texture(
    cooked: &Path,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<ow_assets::texture::TextureAsset> {
    let cap = max_mip_dim.filter(|&d| d > 0);
    if let Ok(tex) = decode_texture_capped(defs, scene, library, ARTIFACT_COMP_TEXTURE, cap) {
        return Some(tex);
    }
    if let Ok(obj_path) = ObjectPath::parse(ARTIFACT_COMP_TEXTURE)
        && let Ok(Some(handle)) = defs.find(space, &obj_path)
        && let Ok(obj) = space.heap.get(handle)
        && let Origin::Export { package, index } = obj.origin
        && let Ok(tex) = read_texture(
            defs.packages().get(package),
            index,
            4,
            &NoArrayTypes,
            &scene.assets.tfc_root,
        )
    {
        return Some(match cap {
            Some(c) => cap_texture_asset_mips(tex, c),
            None => tex,
        });
    }
    let owned_pkg = if fallback_pkg.is_none() {
        ow_core::install::resolve_or_join(cooked, STARTUP_PACKAGE)
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| Package::load(&p).ok())
    } else {
        None
    };
    let pkg = fallback_pkg.or(owned_pkg.as_deref())?;
    let exp = find_export_in_package(pkg, ARTIFACT_COMP_TEXTURE, "Texture2D")?;
    let tex = read_texture(pkg, exp, 4, &NoArrayTypes, &scene.assets.tfc_root).ok()?;
    Some(match cap {
        Some(c) => cap_texture_asset_mips(tex, c),
        None => tex,
    })
}

/// Splits `Item_Artifacts.Textures.ItemArtifacts_Comp` (channel-packed: `R` = surface tone/AO, `G` = crystal
/// rune lines, `B` = orbital ring pulse accents) into a sleek dark Eridian metallic diffuse texture and a
/// monochrome rune/ring emissive mask texture so Relics never render with raw RGB mask colors (**UNVERIFIED**).
fn split_artifact_comp_textures(
    comp: &ow_assets::texture::TextureAsset,
) -> (ow_assets::texture::TextureAsset, ow_assets::texture::TextureAsset) {
    let is_valid_mip = |mip: &ow_assets::texture::TextureMip| -> bool {
        mip.width > 0
            && mip.height > 0
            && (mip.width as usize)
                .checked_mul(mip.height as usize)
                .and_then(|px| px.checked_mul(4))
                == Some(mip.rgba.len())
    };
    let mut diffuse_tex = comp.clone();
    diffuse_tex.mips.retain(is_valid_mip);
    let mut emissive_tex = diffuse_tex.clone();
    for mip in &mut diffuse_tex.mips {
        for px in mip.rgba.chunks_exact_mut(4) {
            let shade = f32::from(px[0]) / 255.0;
            px[0] = ((0.14 + 0.34 * shade) * 255.0).clamp(0.0, 255.0) as u8;
            px[1] = ((0.17 + 0.38 * shade) * 255.0).clamp(0.0, 255.0) as u8;
            px[2] = ((0.22 + 0.44 * shade) * 255.0).clamp(0.0, 255.0) as u8;
            px[3] = 255;
        }
    }
    for mip in &mut emissive_tex.mips {
        for px in mip.rgba.chunks_exact_mut(4) {
            let rune = px[1];
            let ring = px[2];
            let mask = rune.max(ring);
            px[0] = mask;
            px[1] = mask;
            px[2] = mask;
            px[3] = 255;
        }
    }
    (diffuse_tex, emissive_tex)
}

fn build_artifact_material_spec(
    cooked: &Path,
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    // Cooked `Item_Artifacts.Materials.Mat_ItemArtifact` strips its TextureSample expression nodes in Startup.upk,
    // leaving `p_EmissiveColor` ([0.077, 0.232, 1.0, 3.0]) and channel-packed `ItemArtifacts_Comp`.
    let comp_tex = decode_artifact_comp_texture(cooked, defs, space, scene, library, fallback_pkg, max_mip_dim);
    let (diffuse, emissive) = match comp_tex.as_ref() {
        Some(tex) => {
            let (d, e) = split_artifact_comp_textures(tex);
            (Some(d), Some(e))
        }
        None => (None, None),
    };
    let emissive_vec = resolved
        .vectors
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("p_emissivecolor"))
        .map(|(_, v)| [v[0], v[1], v[2]])
        .filter(|c| c.iter().all(|x| x.is_finite() && *x >= 0.0) && c.iter().any(|&x| x > 0.01))
        .unwrap_or([0.08, 0.24, 1.0]);
    // Authentic dark Eridian metallic alloy base with glowing electric cyan-blue runes & orbital ring accents.
    let base_alloy = [
        (0.10 + 0.14 * fallback_color[0]).clamp(0.06, 0.35),
        (0.12 + 0.14 * fallback_color[1]).clamp(0.07, 0.35),
        (0.16 + 0.16 * fallback_color[2]).clamp(0.10, 0.42),
    ];
    let emissive_color = [
        (emissive_vec[0] * 1.40).clamp(0.0, 1.6),
        (emissive_vec[1] * 1.65).clamp(0.0, 1.6),
        (emissive_vec[2] * 1.45).clamp(0.0, 1.8),
    ];
    SkinnedMaterialInput {
        diffuse: None,
        normal: None,
        emissive: None,
        diffuse_tint: [0.95, 0.98, 1.0],
        emissive_color,
        color_fallback: base_alloy,
        alpha_clip: None,
    }
    .into_spec()
    .with_gpu_diffuse(diffuse.map(GpuTexture::Rgba))
    .with_gpu_emissive(emissive.map(GpuTexture::Rgba))
    .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
    .with_specular_intensity(0.58)
    .with_specular_power(42.0)
    .with_metallic(0.72)
    .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
}

#[allow(clippy::too_many_arguments)]
fn resolve_gear_material_spec(
    cooked: &Path,
    primary_path: Option<&str>,
    fallback_path: Option<&str>,
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    let try_resolve = |path: &str,
                       defs: &mut DefStore,
                       space: &mut ObjectSpace,
                       library: &mut MaterialLibrary|
     -> Option<SkinnedMaterialSpec> {
        let trimmed = path.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
            return None;
        }
        let resolved = library.resolve_skinned_material_gpu_with_mip_cap(
            defs,
            space,
            scene,
            trimmed,
            max_mip_dim,
        );
        if is_artifact_material(trimmed, &resolved.material)
            && resolved.material.diffuse.is_empty()
            && resolved.material.master_gun_params.is_none()
        {
            return Some(build_artifact_material_spec(
                cooked,
                &resolved.material,
                fallback_color,
                defs,
                space,
                scene,
                library,
                fallback_pkg,
                max_mip_dim,
            ));
        }
        if !resolved_gpu_has_usable_shading(&resolved) {
            return None;
        }
        Some(build_gear_skinned_material_spec_gpu_from_resolved(
            &resolved,
            fallback_color,
            defs,
            scene,
            library,
            fallback_pkg,
            max_mip_dim,
        ))
    };

    if let Some(p) = primary_path
        && let Some(spec) = try_resolve(p, defs, space, library)
    {
        return spec;
    }
    if let Some(fb) = fallback_path
        && primary_path.is_none_or(|p| !p.eq_ignore_ascii_case(fb))
        && let Some(spec) = try_resolve(fb, defs, space, library)
    {
        return spec;
    }
    SkinnedMaterialSpec::flat(fallback_color)
}

fn is_overridable_gear_mesh_material(mesh_mat: &str) -> bool {
    let lower = mesh_mat.to_ascii_lowercase();
    lower.is_empty()
        || lower == "none"
        || lower.contains("master_shieldgrenade")
        || lower.contains("master_classmod")
        || lower.contains("mati_shield")
        || lower.contains("mati_grenade")
        || lower.contains("mati_classmod")
        || lower.contains("mat_itemartifact")
}

/// Assembles a real 3D Borderlands 2 gear visual (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`) directly
/// from the player's installed `Startup.upk`, resolving `Master_ShieldGrenade`, `Master_ClassMod_02`, and
/// `Mat_ItemArtifact` via [`MaterialLibrary::resolve_skinned_material_with_mip_cap`] (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn assemble_gear_visual(
    cooked: &Path,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    spec: &GearVisualSpec,
    rarity_color: [f32; 3],
    max_mip_dim: Option<u32>,
) -> Result<AssembledWeaponVisual, String> {
    let mut local_cache = DetMap::new();
    assemble_gear_visual_with_cache(
        cooked,
        defs,
        space,
        scene,
        library,
        spec,
        rarity_color,
        max_mip_dim,
        None,
        &mut local_cache,
    )
}

/// Cached variant of [`assemble_gear_visual`] reusing decoded base Gestalt `NativeSkeletalMesh`es and an
/// optional pre-opened `Startup.upk` (`prewarmed_startup`) across multiple shields, grenades, class mods,
/// and relics without re-reading disk (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn assemble_gear_visual_with_cache(
    cooked: &Path,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    spec: &GearVisualSpec,
    rarity_color: [f32; 3],
    max_mip_dim: Option<u32>,
    prewarmed_startup: Option<&Package>,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledWeaponVisual, String> {
    if !spec.has_3d_asset() {
        return Err("GearVisualSpec specifies neither Gestalt parts nor a SkeletalMesh path".into());
    }

    // Reuse caller's pre-opened `Startup.upk` when available; only load from disk if both `DefStore`
    // and `prewarmed_startup` cannot resolve a path.
    let mut startup_pkg: Option<Arc<Package>> = None;
    let load_startup = || -> Option<Arc<Package>> {
        ow_core::install::resolve_or_join(cooked, STARTUP_PACKAGE)
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| Package::load(&p).ok())
    };

    let assembled = if spec.is_gestalt() {
        match assemble_gestalt_gear_mesh(spec, defs, space, prewarmed_startup, base_cache) {
            Ok(a) => a,
            Err(first_err) if prewarmed_startup.is_some() => return Err(first_err),
            Err(_) => {
                startup_pkg = load_startup();
                assemble_gestalt_gear_mesh(spec, defs, space, startup_pkg.as_deref(), base_cache)?
            }
        }
    } else {
        let mesh_path = spec
            .skeletal_mesh_path
            .as_deref()
            .ok_or_else(|| "gear spec has no skeletal_mesh_path".to_string())?;
        let native = match load_native_mesh_cached(mesh_path, defs, space, prewarmed_startup, base_cache) {
            Ok(n) => n,
            Err(first_err) if prewarmed_startup.is_some() => return Err(first_err),
            Err(_) => {
                startup_pkg = load_startup();
                load_native_mesh_cached(mesh_path, defs, space, startup_pkg.as_deref(), base_cache)?
            }
        };
        native_skeletal_to_assembled(&native)?
    };

    let effective_startup = prewarmed_startup.or(startup_pkg.as_deref());
    let prev_cap = library.set_max_decode_mip_dim(max_mip_dim);
    let fallback_col = fallback_linear_color(rarity_color);
    let fallback_mat = spec.fallback_material_path();

    let primary_spec = spec.material_path.as_deref().map(|mat_path| {
        resolve_gear_material_spec(
            cooked,
            Some(mat_path),
            fallback_mat,
            fallback_col,
            defs,
            space,
            scene,
            library,
            effective_startup,
            max_mip_dim,
        )
    });

    let mat_count = assembled.material_paths.len().max(1);
    let mut materials = Vec::with_capacity(mat_count);
    for m_idx in 0..mat_count {
        let mesh_mat = assembled
            .material_paths
            .get(m_idx)
            .map(String::as_str)
            .unwrap_or("None");
        let mat_spec = if let Some(primary) = primary_spec.as_ref() {
            if m_idx == 0 || is_overridable_gear_mesh_material(mesh_mat) {
                primary.clone()
            } else {
                resolve_gear_material_spec(
                    cooked,
                    Some(mesh_mat),
                    fallback_mat,
                    fallback_col,
                    defs,
                    space,
                    scene,
                    library,
                    effective_startup,
                    max_mip_dim,
                )
            }
        } else {
            resolve_gear_material_spec(
                cooked,
                Some(mesh_mat),
                fallback_mat,
                fallback_col,
                defs,
                space,
                scene,
                library,
                effective_startup,
                max_mip_dim,
            )
        };
        materials.push(mat_spec);
    }
    library.set_max_decode_mip_dim(prev_cap);

    let title = spec
        .material_path
        .as_deref()
        .or(spec.skeletal_mesh_path.as_deref())
        .or(spec.gestalt_def_path.as_deref())
        .unwrap_or("Gear");

    WeaponVisualSlot::from_assembled(title, WeaponFamily::Pistol, assembled, materials)
}

// ---------------------------------------------------------------------------------------------------------------
// Unit & Real-Install Diagnostic Tests
// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_core::ParityMode;
    use ow_defs::identity::IdentityPolicy;

    use super::*;
    use crate::loadout::rarity_color_for_band;
    use crate::scene::SceneAssets;

    #[test]
    fn starter_and_default_gear_visual_specs_cover_all_slots_deterministically() {
        let specs = [
            GearVisualSpec::starter_anshin_shield(),
            GearVisualSpec::starter_pangolin_shield(),
            GearVisualSpec::starter_maliwan_grenade(),
            GearVisualSpec::starter_torgue_grenade(),
            GearVisualSpec::starter_siren_class_mod(),
            GearVisualSpec::starter_proficiency_relic(),
        ];
        for spec in &specs {
            assert!(spec.has_3d_asset(), "starter spec must carry a 3D asset: {spec:?}");
            assert!(spec.material_path.is_some(), "starter spec must carry a material_path");
            assert!(spec.fallback_material_path().is_some(), "starter spec must resolve a fallback material");
        }
        assert!(specs[4].is_skeletal() && !specs[4].is_gestalt());
        assert!(specs[0].is_gestalt() && !specs[0].is_skeletal());
        assert!(specs[5].is_gestalt() && !specs[5].is_skeletal());

        for kind in GearSlotKind::ALL {
            let def = GearVisualSpec::default_for_gear(kind, "Hyperion", "Rare");
            assert!(def.has_3d_asset(), "default spec for {kind:?} must carry a 3D asset");
        }
    }

    #[test]
    fn native_skeletal_to_assembled_preserves_sections_vertices_and_normals() {
        let verts = vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 10.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ];
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            verts,
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Item_ClassMods.Mat.Mati_ClassMod_Siren_Binder".to_string()],
        );
        let native = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["Item_ClassMods.Mat.Mati_ClassMod_Siren_Binder".to_string()],
            Vec::new(),
            [5.0, 5.0, 0.0],
            [5.0, 5.0, 1.0],
        );
        let assembled = native_skeletal_to_assembled(&native).expect("convert plain skeletal mesh");
        assert_eq!(assembled.vertex_count, 3);
        assert_eq!(assembled.triangle_count, 1);
        assert_eq!(assembled.mesh.sections.len(), 1);
        assert_eq!(assembled.normals.len(), 3);
    }

    #[test]
    fn split_artifact_comp_textures_filters_invalid_mips_and_splits_channels() {
        use ow_package::testkit::{PackageBuilder, words};

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_A8R8G8B8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        // 1x1 BGRA pixel -> RGBA [200, 120, 240, 255].
        payload.extend(words(&[1, 0, 4, 4, 0]));
        payload.extend_from_slice(&[240, 120, 200, 255]);
        payload.extend(words(&[1, 1]));
        let exp = b.add_export(class, "ItemArtifacts_Comp", payload);
        let pkg = Package::from_decoded(Default::default(), "synthetic".into(), b.build())
            .expect("synthetic texture package");
        let mut comp = read_texture(&pkg, exp, 4, &NoArrayTypes, Path::new(".")).expect("read_texture");
        assert_eq!(comp.mips.len(), 1);

        let mut zero_w = comp.mips[0].clone();
        zero_w.width = 0;
        zero_w.rgba.clear();
        let mut truncated = comp.mips[0].clone();
        truncated.width = 2;
        truncated.height = 2;
        // Claims 2x2 = 16 bytes, only 4 bytes present.
        comp.mips.insert(0, truncated);
        comp.mips.insert(0, zero_w);

        let (diff, emis) = split_artifact_comp_textures(&comp);
        assert_eq!(diff.mips.len(), 1, "only valid mip must survive");
        assert_eq!(emis.mips.len(), 1, "only valid mip must survive");
        assert_eq!(emis.mips[0].rgba, vec![240, 240, 240, 255]);
        assert_eq!(diff.mips[0].rgba[3], 255);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_assembles_all_6_starter_gear_visuals_from_startup_upk() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("find BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("GearVisualTest", SceneAssets::new(install.cooked.clone()));
        let mut library = MaterialLibrary::default();
        let mut base_cache = DetMap::new();

        let cases = [
            ("Anshin Adaptive Shield", GearVisualSpec::starter_anshin_shield(), "Uncommon"),
            ("Pangolin Turtle Shield", GearVisualSpec::starter_pangolin_shield(), "Rare"),
            ("Lobbed Shock Burst Grenade", GearVisualSpec::starter_maliwan_grenade(), "Uncommon"),
            ("Longbow MIRV Grenade", GearVisualSpec::starter_torgue_grenade(), "Rare"),
            ("Chrono Binder Class Mod", GearVisualSpec::starter_siren_class_mod(), "Rare"),
            ("Proficiency Relic", GearVisualSpec::starter_proficiency_relic(), "Uncommon"),
        ];

        for (label, spec, rarity) in cases {
            let visual = assemble_gear_visual_with_cache(
                &install.cooked,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &spec,
                rarity_color_for_band(rarity),
                Some(256),
                None,
                &mut base_cache,
            )
            .unwrap_or_else(|e| panic!("assemble {label} failed: {e}"));

            let mut mn = [f32::INFINITY; 3];
            let mut mx = [f32::NEG_INFINITY; 3];
            for v in &visual.assembled.mesh.vertices {
                for k in 0..3 {
                    mn[k] = mn[k].min(v.position[k]);
                    mx[k] = mx[k].max(v.position[k]);
                }
            }
            let ext = [mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]];
            let has_diff = visual
                .materials
                .iter()
                .any(|m| m.base.diffuse.is_some() || m.gpu_diffuse.is_some());
            let has_nrm = visual
                .materials
                .iter()
                .any(|m| m.base.normal.is_some() || m.gpu_normal.is_some());
            let has_mg = visual
                .materials
                .iter()
                .any(|m| m.master_gun.is_some_and(|p| p.enabled));
            let has_masks = visual
                .materials
                .iter()
                .any(|m| m.masks.is_some() || m.gpu_masks.is_some());
            let has_pat = visual
                .materials
                .iter()
                .any(|m| m.pattern.is_some() || m.gpu_pattern.is_some());
            eprintln!(
                "  [GEAR OK] {label}: verts={} tris={} secs={} mats={} diff={has_diff} nrm={has_nrm} mg={has_mg} masks={has_masks} pat={has_pat} aabb_ext=({}, {}, {}) missing_frags={:?}",
                visual.assembled.vertex_count,
                visual.assembled.triangle_count,
                visual.assembled.mesh.sections.len(),
                visual.materials.len(),
                ow_core::fmt::fmt_f(f64::from(ext[0]), 1),
                ow_core::fmt::fmt_f(f64::from(ext[1]), 1),
                ow_core::fmt::fmt_f(f64::from(ext[2]), 1),
                visual.assembled.missing_fragments,
            );
            assert!(visual.assembled.vertex_count > 20, "{label} too few verts");
            assert!(visual.assembled.triangle_count > 20, "{label} too few tris");
            assert!(
                visual.assembled.missing_fragments.is_empty(),
                "{label} had missing fragments: {:?}",
                visual.assembled.missing_fragments
            );
            assert!(
                has_diff || has_mg,
                "{label} must resolve a diffuse texture or MasterGunGpuParams"
            );
        }
    }
}
