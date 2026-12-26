//! Owner: lane T1-GEAR-INSPECT (`lane/t1-3d-gear-and-vault-inspect`) + lane A4-ROLL-NONWEAPON-GEAR-BALANCES
//! (`lane/a4-roll-nonweapon-gear-balances`) + lane PP3-3D-AMMO-HEALTH-ERIDIUM-THUMBS
//! (`lane/pp3-3d-ammo-health-eridium-thumbs`) + lane WC-2 (`lane/wc-2-deployed-skills-3d-inspect`).
//! Real 3D Borderlands 2 non-weapon gear & pickup visual loader, package-driven non-weapon gear discovery &
//! rolling for Shields, Grenade Mods, Class Mods, Relics, and vendor/pickup StaticMeshes (Ammo Boxes,
//! Grenade Pickups, Health Vials, Eridium Bars/Containers) directly from the player's installed `.upk`
//! packages (`Startup.upk` fast path + opt-in `BaseAndDlc`, no shipped assets, `AGENTS.md` rule 11), plus
//! clean-room 3D multi-part deployed Action Skill render descriptors (`DeployedSkillKind`,
//! `DeployedSkillRenderPart`, `build_deployed_skill_render_parts`, and cooked UE3 asset lookup hints).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status (`AGENTS.md` rule 7)
//! Every gear rolling, stat-formatting, visual-extraction, mesh-assembly, material-resolution, and fallback
//! rule in this module is a clean-room host approximation and remains **UNVERIFIED** in the running game
//! (no live `bl-sdk` session was run on this lane):
//! - Non-weapon balance discovery (`GearRegistryScope`, `list_gear_balances`) and deterministic rolling
//!   (`roll_gear_balance`, `roll_starter_gear_loadout`) via `ow_items::registry::build_from_census`,
//!   `ow_items::merge::RollData`, `ow_items::roll::roll` (`ParityMode::Reference`), `ow_items::stats::item_stats`,
//!   `ow_items::stats::price_init`, `ow_items::value::part_value_total`, and `ow_items::cards::presentation_line`.
//! - Part-driven 3D `GearVisualSpec` extraction reading `GestaltMesh`, `bIsGestaltMode`,
//!   `GestaltModeSkeletalMeshName`, `AdditionalGestaltModeSkeletalMeshNames`, `NongestaltSkeletalMesh`,
//!   `GestaltModeMaterial`, and `Material` from each rolled part's owning `.upk` (falling back to the category's
//!   `Startup.upk` Gestalt def/mesh/material only when omitted by parts).
//! - Gestalt gear (`Shield`, `GrenadeMod`, `Relic`) decoding via `ow_assets::gestalt_mesh`
//!   (`decode_gestalt_def`, `filter_gestalt_mesh`) and `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`
//!   against installed `Startup.upk` exports (`GestaltDef_Shields`, `GestaltDef_Grenades`,
//!   `GestaltDef_Artifact`).
//! - Plain `SkeletalMesh` Class Mod decoding (`Item_ClassMods.Meshes.SirenClassmod01`) via
//!   `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Native `StaticMesh` pickup decoding (`Weap_AmmoPickups.Meshes.*`, `Prop_Pickups.Meshes.HealthVial`,
//!   `Prop_Pickups.Meshes.EridiumBar`, `Prop_Pickups.Meshes.EridiumContainer`) via `ow_assets::mesh::read_mesh`
//!   and 1-bone rigid conversion (`static_mesh_to_assembled`) for 3D vendor/inventory thumbnails.
//! - Live GPU material resolution (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`,
//!   `Mati_AmmoPickups`, `Mati_HealthVial`, `Eridium_Pickups_Bar`, `Eridium_Pickups_Canister`) via
//!   `MaterialLibrary::resolve_skinned_material_gpu_with_mip_cap` and
//!   [`crate::viewmodel::build_gear_skinned_material_spec_gpu_from_resolved`].
//! - Multi-part 3D deployed Action Skill procedural solid-part descriptors (`DeployedSkillKind`,
//!   `DeployedSkillRenderPart`, `DeployedSkillVisualOptions`, `build_deployed_skill_render_parts`,
//!   `build_deployed_skill_render_parts_with_options`, and `DeployedSkillAssetHint` lookup metadata for
//!   Sabre Turret, Zer0 Holographic Decoy, Deathtrap, off-hand Gunzerk silhouette, and Buzz Axe Rampage):
//!   clean-room host stand-in geometry & emissive/animation timings, **UNVERIFIED** in the running game.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltBounds, GestaltPartBounds, GestaltPartInfo,
    decode_gestalt_def, filter_gestalt_mesh,
};
use ow_assets::mesh::{MeshAsset, MeshLod, read_mesh};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::fmt::fmt_f;
use ow_core::num::{cos_f64, f32r, pow_f64, sin_f64, sqrt_f64};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_items::cards::{CURRENCIES, CardText, TextLine, fun_stats_markup, presentation_line};
use ow_items::merge::RollData;
use ow_items::registry::{
    CensusInput, Holder, ITEM_SLOTS, PathHolders, Pv, Registry, build_from_census, python_path_text,
};
use ow_items::roll::{RollCx, RollResult, RollWorld, Rolled, roll};
use ow_items::stats::{
    MAX_SLOTS_DEFAULT, SHIELD_POOL_BASE, SHIELD_STATS, Stacks, StatsData, item_stats, price_init, slot_grade,
    slot_value,
};
use ow_items::value::{part_value_total, sale_value_cap};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropId};
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};
use ow_package::schema::SchemaTyper;

use crate::anim::gpu::{
    DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH, SkinnedMaterialInput, SkinnedMaterialSpec,
};
pub use crate::inventory::{GearCardData, GearItem, GearSlotKind, GearStatRow, RolledStarterGear};
use crate::inventory::{
    card_round_ceil, card_round_half_up, make_starter_backup_grenade, make_starter_backup_shield,
    starter_siren_gear,
};
use crate::loadout::{WeaponFamily, normalize_card_element, normalize_rarity_name};
use crate::material::{
    MaterialLibrary, SkinnedMaterialGpuResolved, SkinnedMaterialResolved, cap_texture_asset_mips,
    decode_texture_capped,
};
use crate::frame::Mat4;
use crate::scene::Scene;
use crate::skill_effects::ActionSkillArchetype;
use crate::vendors::bl2_non_weapon_monetary_value;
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

pub const AMMO_PICKUP_PISTOL_MESH: &str = "Weap_AmmoPickups.Meshes.PistolPickup";
pub const AMMO_PICKUP_SMG_MESH: &str = "Weap_AmmoPickups.Meshes.SMGPickup";
pub const AMMO_PICKUP_ASSAULT_RIFLE_MESH: &str = "Weap_AmmoPickups.Meshes.AssaultRiflePickup";
pub const AMMO_PICKUP_SHOTGUN_MESH: &str = "Weap_AmmoPickups.Meshes.ShotgunPickup";
pub const AMMO_PICKUP_SNIPER_RIFLE_MESH: &str = "Weap_AmmoPickups.Meshes.SniperRiflePickup";
pub const AMMO_PICKUP_LAUNCHER_MESH: &str = "Weap_AmmoPickups.Meshes.RocketLauncherPickup";
pub const AMMO_PICKUP_GRENADE_MESH: &str = "Weap_AmmoPickups.Meshes.GrenadePickup";
pub const AMMO_PICKUP_FALLBACK_MATERIAL: &str = "Weap_AmmoPickups.Materials.Mati_AmmoPickups";
pub const AMMO_PICKUP_DIFFUSE_TEXTURE: &str = "Weap_AmmoPickups.Textures.AmmoPickups_Dif";

pub const HEALTH_VIAL_MESH: &str = "Prop_Pickups.Meshes.HealthVial";
pub const HEALTH_VIAL_FALLBACK_MATERIAL: &str = "Prop_Pickups.Materials.Mati_HealthVial";
pub const HEALTH_VIAL_DIFFUSE_TEXTURE: &str = "Prop_Pickups.Textures.HealthVial_Dif";

pub const ERIDIUM_BAR_MESH: &str = "Prop_Pickups.Meshes.EridiumBar";
pub const ERIDIUM_BAR_FALLBACK_MATERIAL: &str = "Prop_Pickups.Materials.Eridium_Pickups_Bar";
pub const ERIDIUM_CONTAINER_MESH: &str = "Prop_Pickups.Meshes.EridiumContainer";
pub const ERIDIUM_CONTAINER_FALLBACK_MATERIAL: &str = "Prop_Pickups.Materials.Eridium_Pickups_Canister";
pub const ERIDIUM_PICKUP_DIFFUSE_TEXTURE: &str = "Prop_Pickups.Textures.Eridium_Pickups";

pub const CASH_PICKUP_MESH: &str = "Prop_Pickups.Meshes.CashPickup";
pub const CASH_PICKUP_FALLBACK_MESH: &str = "Prop_Pickups.Meshes.Money_02";

fn normalize_mesh_path_tail(path: &str) -> &str {
    let trimmed = path.trim();
    trimmed.rsplit_once(':').map_or(trimmed, |(_, tail)| tail.trim())
}

fn is_known_static_mesh_path(path: &str) -> bool {
    let lower = normalize_mesh_path_tail(path).to_ascii_lowercase();
    lower.starts_with("weap_ammopickups.")
        || lower.starts_with("prop_pickups.")
        || lower.contains("ammopickup")
        || lower.contains("healthvial")
        || lower.contains("eridiumbar")
        || lower.contains("eridiumcontainer")
        || lower.contains("cashpickup")
        || lower.contains("money_02")
}

// ---------------------------------------------------------------------------------------------------------------
// GearVisualSpec (Plain-data `Send + Clone + Eq + Ord` visual specification for non-weapon gear)
// ---------------------------------------------------------------------------------------------------------------

/// Plain-data visual recipe identifying the installed BL2 3D Gestalt mesh, plain `SkeletalMesh`, or
/// `StaticMesh` pickup asset, fragment names, and material instance for one non-weapon gear or vendor
/// pickup item (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`, ammo box, grenade pickup, health vial, or Eridium).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct GearVisualSpec {
    /// `GestaltSkeletalMeshDefinition` path for Gestalt gear (Shields, Grenade Mods, Relics).
    pub gestalt_def_path: Option<String>,
    /// Shared `GestaltSkeletalMesh` path backing `gestalt_def_path` (optional explicit lookup hint).
    pub gestalt_mesh_path: Option<String>,
    /// Ordered fragment names kept from `GestaltInfos[0].Parts`.
    pub gestalt_fragments: Vec<String>,
    /// Plain `SkeletalMesh` path for non-Gestalt gear (e.g. Siren Class Mods) or `StaticMesh` pickup path
    /// (e.g. `Weap_AmmoPickups.Meshes.*`, `Prop_Pickups.Meshes.*`); assembly dispatches on the export's actual
    /// UE3 class (`Engine.SkeletalMesh` vs `Engine.StaticMesh` / `WiringMesh`).
    pub skeletal_mesh_path: Option<String>,
    /// Primary `MaterialInstanceConstant` or `Material` path applied to the gear mesh.
    pub material_path: Option<String>,
}

impl GearVisualSpec {
    /// True when this spec names a Gestalt definition with at least one non-empty fragment.
    pub fn is_gestalt(&self) -> bool {
        self.gestalt_def_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            && self
                .gestalt_fragments
                .iter()
                .any(|f| !f.trim().is_empty())
    }

    /// True when this spec names a known `StaticMesh` pickup asset (Ammo Box, Grenade Pickup, Health Vial,
    /// or Eridium Bar/Container; arbitrary `StaticMesh` paths stored in `skeletal_mesh_path` are also detected
    /// automatically by UE3 export class during assembly).
    pub fn is_static_mesh(&self) -> bool {
        !self.is_gestalt()
            && self
                .skeletal_mesh_path
                .as_deref()
                .is_some_and(is_known_static_mesh_path)
    }

    /// True when this spec names a plain `SkeletalMesh` (non-Gestalt and not a known `StaticMesh` pickup).
    pub fn is_skeletal(&self) -> bool {
        !self.is_gestalt()
            && !self.is_static_mesh()
            && self
                .skeletal_mesh_path
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty())
    }

    /// True when this spec carries a Gestalt recipe, a plain `SkeletalMesh` path, or a `StaticMesh` path.
    pub fn has_3d_asset(&self) -> bool {
        self.is_gestalt() || self.is_skeletal() || self.is_static_mesh()
    }

    /// Returns a `Startup.upk` fallback material path for the gear or pickup category represented by
    /// this spec (**UNVERIFIED**).
    pub fn fallback_material_path(&self) -> Option<&'static str> {
        if let Some(def) = self.gestalt_def_path.as_deref() {
            let lower = normalize_mesh_path_tail(def).to_ascii_lowercase();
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
        if let Some(mesh) = self.skeletal_mesh_path.as_deref() {
            let lower = normalize_mesh_path_tail(mesh).to_ascii_lowercase();
            if lower.contains("classmod") {
                return Some(SIREN_CLASSMOD_FALLBACK_MATERIAL);
            }
            if lower.starts_with("weap_ammopickups.") || lower.contains("ammopickup") {
                return Some(AMMO_PICKUP_FALLBACK_MATERIAL);
            }
            if lower.contains("healthvial") {
                return Some(HEALTH_VIAL_FALLBACK_MATERIAL);
            }
            if lower.contains("eridiumcontainer") {
                return Some(ERIDIUM_CONTAINER_FALLBACK_MATERIAL);
            }
            if lower.contains("eridiumbar") || lower.contains("eridium") {
                return Some(ERIDIUM_BAR_FALLBACK_MATERIAL);
            }
        }
        None
    }

    /// Real 3D BL2 Ammo Box or Grenade Pickup `StaticMesh` spec (`Startup.upk`, **UNVERIFIED** runtime parity).
    pub fn ammo_pickup(family: WeaponFamily, is_grenade: bool) -> Self {
        let mesh_path = if is_grenade {
            AMMO_PICKUP_GRENADE_MESH
        } else {
            match family {
                WeaponFamily::Pistol => AMMO_PICKUP_PISTOL_MESH,
                WeaponFamily::Smg => AMMO_PICKUP_SMG_MESH,
                WeaponFamily::AssaultRifle => AMMO_PICKUP_ASSAULT_RIFLE_MESH,
                WeaponFamily::Shotgun => AMMO_PICKUP_SHOTGUN_MESH,
                WeaponFamily::SniperRifle => AMMO_PICKUP_SNIPER_RIFLE_MESH,
                WeaponFamily::Launcher => AMMO_PICKUP_LAUNCHER_MESH,
            }
        };
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(mesh_path.to_string()),
            material_path: Some(AMMO_PICKUP_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Real 3D BL2 Health Vial `StaticMesh` spec (`Startup.upk`, **UNVERIFIED** runtime parity).
    pub fn health_vial() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(HEALTH_VIAL_MESH.to_string()),
            material_path: Some(HEALTH_VIAL_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Real 3D BL2 Eridium Bar `StaticMesh` spec (`Startup.upk`, **UNVERIFIED** runtime parity).
    pub fn eridium_bar() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(ERIDIUM_BAR_MESH.to_string()),
            material_path: Some(ERIDIUM_BAR_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Real 3D BL2 Eridium Container `StaticMesh` spec (`Startup.upk`, **UNVERIFIED** runtime parity).
    pub fn eridium_container() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(ERIDIUM_CONTAINER_MESH.to_string()),
            material_path: Some(ERIDIUM_CONTAINER_FALLBACK_MATERIAL.to_string()),
        }
    }

    /// Real 3D BL2 Cash Stack `StaticMesh` spec (`Startup.upk` `Prop_Pickups.Meshes.CashPickup`,
    /// with automatic fallback to `Prop_Pickups.Meshes.Money_02`; **UNVERIFIED** runtime parity).
    pub fn cash_pickup() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(CASH_PICKUP_MESH.to_string()),
            material_path: None,
        }
    }

    /// Fallback 3D BL2 Cash `StaticMesh` spec (`Startup.upk` `Prop_Pickups.Meshes.Money_02`;
    /// **UNVERIFIED** runtime parity).
    pub fn cash_pickup_fallback() -> Self {
        Self {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(CASH_PICKUP_FALLBACK_MESH.to_string()),
            material_path: None,
        }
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
            GearSlotKind::ClassMod => {
                // UNVERIFIED host mapping: preserve manufacturer/class/rarity tier on the visual
                // descriptor; `fallback_material_path()` still provides `Startup.upk` fallback when
                // a specific cooked material asset is absent.
                let (brand_tag, class_mesh, class_mat_tag) = match maker.as_str() {
                    "dahl" => ("Dahl", "Item_ClassMods.Meshes.SoldierClassmod01", "Soldier"),
                    "hyperion" => ("Hyperion", "Item_ClassMods.Meshes.AssassinClassmod01", "Assassin"),
                    "tediore" => ("Tediore", "Item_ClassMods.Meshes.MercenaryClassmod01", "Mercenary"),
                    "torgue" => ("Torgue", "Item_ClassMods.Meshes.MercenaryClassmod01", "Mercenary"),
                    "vladof" => ("Vladof", "Item_ClassMods.Meshes.SoldierClassmod01", "Soldier"),
                    "bandit" => ("Bandit", "Item_ClassMods.Meshes.PsychoClassmod01", "Psycho"),
                    "jakobs" => ("Jakobs", "Item_ClassMods.Meshes.AssassinClassmod01", "Assassin"),
                    "anshin" => ("Anshin", SIREN_CLASSMOD_MESH, "Siren"),
                    "pangolin" => ("Pangolin", "Item_ClassMods.Meshes.MechromancerClassmod01", "Mechromancer"),
                    "maliwan" => ("Maliwan", SIREN_CLASSMOD_MESH, "Siren"),
                    _ => ("Generic", SIREN_CLASSMOD_MESH, "Siren"),
                };
                Self {
                    gestalt_def_path: None,
                    gestalt_mesh_path: None,
                    gestalt_fragments: Vec::new(),
                    skeletal_mesh_path: Some(class_mesh.to_string()),
                    material_path: Some(format!(
                        "Item_ClassMods.Mat.Mati_ClassMod_{class_mat_tag}_{brand_tag}{rarity_suffix}"
                    )),
                }
            }
            GearSlotKind::Relic => {
                // UNVERIFIED host mapping: preserve manufacturer/archetype/rarity tier on the visual
                // descriptor; `fallback_material_path()` still provides `Startup.upk` fallback when
                // a specific cooked material asset is absent.
                let (brand_tag, type_frag, ring_frag) = match maker.as_str() {
                    "eridian" => ("Eridian", "Type_ActionSkill", "Ring_Double"),
                    "hyperion" => ("Hyperion", "Type_Aggression", "Ring_Single"),
                    "dahl" => ("Dahl", "Type_Allegiance", "Ring_Double"),
                    "maliwan" => ("Maliwan", "Type_Elemental", "Ring_Single"),
                    "torgue" => ("Torgue", "Type_Aggression", "Ring_Double"),
                    "vladof" => ("Vladof", "Type_Stockpile", "Ring_Single"),
                    "tediore" => ("Tediore", "Type_Proficiency", "Ring_Double"),
                    "pangolin" => ("Pangolin", "Type_Vitality", "Ring_Single"),
                    "anshin" => ("Anshin", "Type_Resistance", "Ring_Double"),
                    "bandit" => ("Bandit", "Type_Stockpile", "Ring_Double"),
                    "jakobs" => ("Jakobs", "Type_Allegiance", "Ring_Single"),
                    _ => ("Eridian", "Type_ActionSkill", "Ring_Double"),
                };
                Self {
                    gestalt_def_path: Some(ARTIFACT_GESTALT_DEF.to_string()),
                    gestalt_mesh_path: Some(ARTIFACT_GESTALT_MESH.to_string()),
                    gestalt_fragments: vec![type_frag.to_string(), ring_frag.to_string()],
                    skeletal_mesh_path: None,
                    material_path: Some(format!(
                        "Item_Artifacts.Materials.Mati_Artifact{brand_tag}{rarity_suffix}"
                    )),
                }
            }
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
        "legendary" | "orange" | "legendaryplus" => "Legendary",
        "pearlescent" | "pearl" | "cyan" => "Pearlescent",
        "seraph" | "pink" => "Seraph",
        "effervescent" | "rainbow" => "Effervescent",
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

fn is_static_mesh_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf == "StaticMesh" || leaf == "WiringMesh"
}

fn is_skeletal_mesh_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf == "SkeletalMesh"
}

fn find_mesh_export_in_package(pkg: &Package, path: &str, allow_static: bool) -> Option<(i32, bool)> {
    let short = normalize_mesh_path_tail(path);
    if short.is_empty() {
        return None;
    }
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<(i32, bool)> = None;
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        let is_static = if allow_static && is_static_mesh_class(&cls) {
            true
        } else if is_skeletal_mesh_class(&cls) {
            false
        } else {
            continue;
        };
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        if exp_path.eq_ignore_ascii_case(short) {
            return Some((exp, is_static));
        }
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
            leaf_fallback = Some((exp, is_static));
        }
    }
    leaf_fallback
}

/// Converts a plain [`NativeSkeletalMesh`] (such as `Item_ClassMods.Meshes.SirenClassmod01` or a 1-bone
/// converted `StaticMesh`) into an [`AssembledGestaltMesh`] keeping every section, material slot, vertex,
/// normal, bounds, and bone intact.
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
    let all_verts_finite = native
        .mesh
        .vertices
        .iter()
        .all(|v| v.position.iter().all(|c| c.is_finite()));
    if !all_verts_finite {
        return Err("plain SkeletalMesh contains non-finite vertex coordinates".into());
    }
    let part_bounds = if native.bounds_origin.iter().all(|c| c.is_finite())
        && native.bounds_extent.iter().all(|c| c.is_finite() && *c >= 0.0)
    {
        let ex = f64::from(native.bounds_extent[0]);
        let ey = f64::from(native.bounds_extent[1]);
        let ez = f64::from(native.bounds_extent[2]);
        let radius = sqrt_f64(ex * ex + ey * ey + ez * ez) as f32;
        if radius.is_finite() {
            vec![GestaltPartBounds::new(
                "Mesh",
                GestaltBounds::new(native.bounds_origin, native.bounds_extent, radius),
            )]
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let def = DecodedGestaltDef::new(1, None, parts, part_bounds, Vec::new());
    filter_gestalt_mesh(native, &def, &["Mesh"])
        .map_err(|e| format!("converting plain SkeletalMesh to AssembledGestaltMesh: {e}"))
}

fn sanitize_static_mesh_normal(normal: [f32; 3]) -> [f32; 3] {
    if !normal.iter().all(|c| c.is_finite()) {
        return [0.0, 0.0, 1.0];
    }
    let nx = f64::from(normal[0]);
    let ny = f64::from(normal[1]);
    let nz = f64::from(normal[2]);
    let len_sq = nx * nx + ny * ny + nz * nz;
    if !len_sq.is_finite() || len_sq <= 1e-8 {
        return [0.0, 0.0, 1.0];
    }
    let inv_len = 1.0 / sqrt_f64(len_sq);
    let out = [
        (nx * inv_len) as f32,
        (ny * inv_len) as f32,
        (nz * inv_len) as f32,
    ];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn static_mesh_lod_to_native_skeletal(lod: &MeshLod) -> Result<NativeSkeletalMesh, String> {
    if lod.vertices.is_empty() || lod.indices.is_empty() {
        return Err("StaticMesh LOD 0 has no vertices or indices".into());
    }
    if !lod.indices.len().is_multiple_of(3) {
        return Err(format!(
            "StaticMesh LOD 0 index count {} is not a multiple of 3",
            lod.indices.len()
        ));
    }
    let vert_count =
        u32::try_from(lod.vertices.len()).map_err(|_| "StaticMesh LOD 0 vertex count overflow".to_string())?;
    if let Some(&bad) = lod.indices.iter().find(|&&i| i >= vert_count) {
        return Err(format!(
            "StaticMesh LOD 0 index {bad} out of bounds for {vert_count} vertices"
        ));
    }

    let bones = vec![Bone::new("Root", None, BoneTransform::IDENTITY)];
    let mut vertices = Vec::with_capacity(lod.vertices.len());
    let mut normals = Vec::with_capacity(lod.vertices.len());
    let mut mn = [f64::INFINITY; 3];
    let mut mx = [f64::NEG_INFINITY; 3];

    for (idx, v) in lod.vertices.iter().enumerate() {
        if !v.position.iter().all(|c| c.is_finite()) {
            return Err(format!("StaticMesh LOD 0 vertex {idx} has non-finite position"));
        }
        for k in 0..3 {
            let p = f64::from(v.position[k]);
            mn[k] = mn[k].min(p);
            mx[k] = mx[k].max(p);
        }
        let uv0 = v
            .uvs
            .first()
            .copied()
            .filter(|uv| uv[0].is_finite() && uv[1].is_finite())
            .unwrap_or([0.0, 0.0]);
        let uv1 = v
            .uvs
            .get(1)
            .copied()
            .filter(|uv| uv[0].is_finite() && uv[1].is_finite())
            .unwrap_or(uv0);
        // Rigidly bind every static-mesh vertex with full weight (1.0 -> [255, 0, 0, 0]) to identity root bone 0.
        vertices.push(SkinVertex::new(v.position, uv0, idx, vec![Influence::new(0, 1.0)]).with_uv1(uv1));
        normals.push(sanitize_static_mesh_normal(v.normal));
    }

    let mut sections = Vec::new();
    let mut material_paths = Vec::new();
    if lod.sections.is_empty() {
        sections.push(SkinSection::new(0, 0, lod.indices.len() / 3));
        material_paths.push("None".to_string());
    } else {
        for (s_idx, sec) in lod.sections.iter().enumerate() {
            let first = sec.first_index as usize;
            let tris = sec.face_count as usize;
            let end = tris
                .checked_mul(3)
                .and_then(|n| first.checked_add(n))
                .ok_or_else(|| format!("StaticMesh LOD 0 section {s_idx} index range overflow"))?;
            if end > lod.indices.len() {
                return Err(format!(
                    "StaticMesh LOD 0 section {s_idx} index span [{first}..{end}] exceeds index buffer ({})",
                    lod.indices.len()
                ));
            }
            if tris > 0 {
                let mat = if sec.material_path.trim().is_empty() {
                    "None".to_string()
                } else {
                    sec.material_path.clone()
                };
                sections.push(SkinSection::new(material_paths.len(), first, tris));
                material_paths.push(mat);
            }
        }
    }
    if sections.is_empty() {
        return Err("StaticMesh LOD 0 has no non-empty triangle sections".into());
    }

    let bounds_origin = [
        (0.5 * (mn[0] + mx[0])) as f32,
        (0.5 * (mn[1] + mx[1])) as f32,
        (0.5 * (mn[2] + mx[2])) as f32,
    ];
    let bounds_extent = [
        (0.5 * (mx[0] - mn[0])).max(0.0) as f32,
        (0.5 * (mx[1] - mn[1])).max(0.0) as f32,
        (0.5 * (mx[2] - mn[2])).max(0.0) as f32,
    ];
    if !bounds_origin.iter().all(|c| c.is_finite())
        || !bounds_extent.iter().all(|c| c.is_finite() && *c >= 0.0)
    {
        return Err("StaticMesh LOD 0 computed non-finite bounding box".into());
    }
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        lod.indices.clone(),
        sections,
        material_paths.clone(),
    );
    Ok(NativeSkeletalMesh::new(
        mesh,
        normals,
        material_paths,
        Vec::new(),
        bounds_origin,
        bounds_extent,
    ))
}

/// Converts a decoded native UE3 [`MeshAsset`] (`Engine.StaticMesh` / `WiringMesh`) LOD 0 into an
/// [`AssembledGestaltMesh`] with 1 rigid identity root bone (vertex weights `[255, 0, 0, 0]` to bone `0`),
/// validated finite positions/normals/UVs, and preserved section ranges and material paths (**UNVERIFIED**).
pub fn static_mesh_to_assembled(asset: &MeshAsset) -> Result<AssembledGestaltMesh, String> {
    let lod0 = asset
        .lods
        .first()
        .ok_or_else(|| format!("StaticMesh {} has no LOD 0", asset.path))?;
    let native = static_mesh_lod_to_native_skeletal(lod0)?;
    native_skeletal_to_assembled(&native)
}

fn decode_package_mesh_export(
    pkg: &Package,
    export_index: i32,
    mesh_path: &str,
    source_label: Option<&str>,
    allow_static: bool,
) -> Result<NativeSkeletalMesh, String> {
    let cls = pkg
        .object(export_index)
        .ok()
        .filter(|o| o.class != 0)
        .and_then(|o| pkg.path_of(o.class).ok())
        .unwrap_or_default();
    let suffix = source_label.map_or_else(String::new, |s| format!(" from {s}"));
    if is_static_mesh_class(&cls) {
        if !allow_static {
            return Err(format!(
                "expected SkeletalMesh for {mesh_path}{suffix}, found {cls}"
            ));
        }
        let asset = read_mesh(pkg, export_index, 4, &NoArrayTypes)
            .map_err(|e| format!("decoding StaticMesh {mesh_path}{suffix}: {e}"))?;
        let lod0 = asset
            .lods
            .first()
            .ok_or_else(|| format!("StaticMesh {mesh_path}{suffix} has no LOD 0"))?;
        static_mesh_lod_to_native_skeletal(lod0)
            .map_err(|e| format!("converting StaticMesh {mesh_path}{suffix}: {e}"))
    } else if is_skeletal_mesh_class(&cls) {
        lod0_to_skeletal_mesh(pkg, export_index)
            .map_err(|e| format!("decoding SkeletalMesh {mesh_path}{suffix}: {e}"))
    } else {
        let expected = if allow_static {
            "SkeletalMesh or StaticMesh"
        } else {
            "SkeletalMesh"
        };
        Err(format!(
            "expected {expected} for {mesh_path}{suffix}, found class `{cls}`"
        ))
    }
}

fn load_native_mesh_cached(
    mesh_path: &str,
    allow_static: bool,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    fallback_pkg: Option<&Package>,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<NativeSkeletalMesh, String> {
    let mesh_path = mesh_path.trim();
    if mesh_path.is_empty() {
        return Err("mesh_path is empty".into());
    }
    let cache_key = mesh_path.to_ascii_lowercase();
    if let Some(cached) = base_cache.get(&cache_key) {
        return Ok(cached.clone());
    }

    let decoded = if let Ok(obj_path) = ObjectPath::parse(mesh_path)
        && let Ok(Some(handle)) = defs.find(space, &obj_path)
        && let Ok(obj) = space.heap.get(handle)
        && let Origin::Export { package, index } = obj.origin
    {
        decode_package_mesh_export(
            defs.packages().get(package),
            index,
            mesh_path,
            None,
            allow_static,
        )?
    } else if let Some(pkg) = fallback_pkg
        && let Some((exp, _is_static)) = find_mesh_export_in_package(pkg, mesh_path, allow_static)
    {
        decode_package_mesh_export(pkg, exp, mesh_path, Some(STARTUP_PACKAGE), allow_static)?
    } else {
        let kind = if allow_static {
            "SkeletalMesh or StaticMesh"
        } else {
            "SkeletalMesh"
        };
        return Err(format!("{kind} {mesh_path} not found in installed packages"));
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
            load_native_mesh_cached(mesh_path, false, defs, space, fallback_pkg, base_cache)?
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
    let frags: Vec<&str> = spec
        .gestalt_fragments
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
        .collect();
    if frags.is_empty() {
        return Err(format!("Gestalt gear {def_path} has no valid gestalt_fragments"));
    }
    match filter_gestalt_mesh(base, &def, &frags) {
        Ok(assembled) => Ok(assembled),
        Err(first_err) => {
            // 1. Keep any requested fragments that actually exist in `def.parts` with non-zero
            //    triangles so a single missing accessory/manufacturer part never drops valid body parts.
            let matched_frags: Vec<&str> = frags
                .iter()
                .copied()
                .filter(|req| {
                    def.parts.iter().any(|p| {
                        p.num_primitives > 0 && p.fragment_name.eq_ignore_ascii_case(req)
                    })
                })
                .collect();
            if !matched_frags.is_empty()
                && let Ok(assembled) = filter_gestalt_mesh(base, &def, &matched_frags)
            {
                return Ok(assembled);
            }

            // 2. If none of the requested fragments matched (e.g. vendor/DLC manufacturer tag absent
            //    from Startup.upk), fall back cleanly to the first non-empty body/core part in `def.parts`.
            let mut candidates: Vec<&str> = def
                .parts
                .iter()
                .filter(|p| {
                    p.num_primitives > 0 && p.fragment_name.to_ascii_lowercase().contains("body")
                })
                .map(|p| p.fragment_name.as_str())
                .collect();
            for p in &def.parts {
                if p.num_primitives > 0
                    && !candidates
                        .iter()
                        .any(|c| c.eq_ignore_ascii_case(&p.fragment_name))
                {
                    candidates.push(p.fragment_name.as_str());
                }
            }
            for cand in candidates {
                if let Ok(assembled) = filter_gestalt_mesh(base, &def, &[cand]) {
                    return Ok(assembled);
                }
            }
            Err(format!(
                "filtering Gestalt gear {def_path}: {first_err} (no non-empty fallback part matched)"
            ))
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
fn try_resolve_single_gear_material(
    cooked: &Path,
    path: &str,
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<SkinnedMaterialSpec> {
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
    if let Some(p) = primary_path
        && let Some(spec) = try_resolve_single_gear_material(
            cooked,
            p,
            fallback_color,
            defs,
            space,
            scene,
            library,
            fallback_pkg,
            max_mip_dim,
        )
    {
        return spec;
    }
    if let Some(fb) = fallback_path
        && primary_path.is_none_or(|p| !p.eq_ignore_ascii_case(fb))
        && let Some(spec) = try_resolve_single_gear_material(
            cooked,
            fb,
            fallback_color,
            defs,
            space,
            scene,
            library,
            fallback_pkg,
            max_mip_dim,
        )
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
        return Err(
            "GearVisualSpec specifies neither Gestalt parts nor a SkeletalMesh/StaticMesh path".into(),
        );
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
        let load_non_gestalt =
            |path: &str,
             defs: &mut DefStore,
             space: &mut ObjectSpace,
             startup_pkg: &mut Option<Arc<Package>>,
             base_cache: &mut DetMap<String, NativeSkeletalMesh>|
             -> Result<NativeSkeletalMesh, String> {
                match load_native_mesh_cached(path, true, defs, space, prewarmed_startup, base_cache) {
                    Ok(n) => Ok(n),
                    Err(first_err) if prewarmed_startup.is_some() => Err(first_err),
                    Err(_) => {
                        if startup_pkg.is_none() {
                            *startup_pkg = load_startup();
                        }
                        load_native_mesh_cached(path, true, defs, space, startup_pkg.as_deref(), base_cache)
                    }
                }
            };
        let is_non_siren_classmod_mesh = {
            let lower = normalize_mesh_path_tail(mesh_path).to_ascii_lowercase();
            lower.starts_with("item_classmods.meshes.")
                && !mesh_path.eq_ignore_ascii_case(SIREN_CLASSMOD_MESH)
        };
        let native = match load_non_gestalt(mesh_path, defs, space, &mut startup_pkg, base_cache) {
            Ok(n) => n,
            Err(primary_err) if mesh_path.eq_ignore_ascii_case(CASH_PICKUP_MESH) => {
                load_non_gestalt(CASH_PICKUP_FALLBACK_MESH, defs, space, &mut startup_pkg, base_cache)
                    .map_err(|_| primary_err)?
            }
            Err(primary_err) if is_non_siren_classmod_mesh => {
                load_non_gestalt(SIREN_CLASSMOD_MESH, defs, space, &mut startup_pkg, base_cache)
                    .map_err(|_| primary_err)?
            }
            Err(err) => return Err(err),
        };
        native_skeletal_to_assembled(&native)?
    };

    let effective_startup = prewarmed_startup.or(startup_pkg.as_deref());
    let prev_cap = library.set_max_decode_mip_dim(max_mip_dim);
    let fallback_col = fallback_linear_color(rarity_color);
    let fallback_mat = spec.fallback_material_path();

    let primary_spec = spec.material_path.as_deref().and_then(|mat_path| {
        try_resolve_single_gear_material(
            cooked,
            mat_path,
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
// Package-Driven Non-Weapon Gear Discovery & Rolling (Lane A4-ROLL-NONWEAPON-GEAR-BALANCES)
// ---------------------------------------------------------------------------------------------------------------

/// Record cited by `NotYet` / diagnostic notes for offline non-weapon gear rolls.
const GEAR_ROLL_RECORD: &str = "lane A4-ROLL-NONWEAPON-GEAR-BALANCES (ow-host::gear_visuals)";

/// UE3 cooked package magic tag (`0x9E2A83C1`, little-endian `[0xC1, 0x83, 0x2A, 0x9E]`; matches
/// `ow_container::chunks::PACKAGE_TAG`).
const UE3_PACKAGE_MAGIC_LE: [u8; 4] = [0xC1, 0x83, 0x2A, 0x9E];

/// Default deterministic seed for [`roll_starter_gear_loadout`] (host choice, **UNVERIFIED**).
pub const DEFAULT_GEAR_SEED: u64 = 0x5349_5245_4E47;

/// Default item level for starter non-weapon gear rolls (Sanctuary arrival level 8; host choice, **UNVERIFIED**).
pub const DEFAULT_GEAR_LEVEL: u32 = 8;

/// Grenade attribute package prefix (`tools/grenade_mod.py`).
const GRENADE_ATTR_PREFIX: &str = "D_Attributes.GrenadeMod.";
const GRENADE_FUSE_ATTR: &str = "D_Attributes.GrenadeMod.FuseTime";
const GRENADE_RADIUS_ATTR: &str = "D_Attributes.GrenadeMod.BlastRadius";
const GRENADE_DAMAGE_ATTR: &str = "D_Attributes.GrenadeMod.GrenadeDamage";
const GRENADE_CHILDREN_ATTR: &str = "D_Attributes.GrenadeMod.NumberOfChildProjectiles";
const PROJECTILE_LEVEL_ATTR: &str = "D_Attributes.Projectile.ProjectileLevel";
const PART_PRICE_TOTAL_PROP: &str = "MonetaryValueModifierTotal";
const LEVEL_PROPERTY: &str = "ExpLevel";

/// Scope of installed `.upk` packages scanned by non-weapon gear discovery (mirrors
/// [`crate::loadout::WeaponRegistryScope`] without modifying `loadout.rs`; host scope selector, **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GearRegistryScope {
    /// Fast path: `Startup.upk` only (or `.upk` files directly inside a synthetic test folder), keeping Sanctuary
    /// startup time fast.
    #[default]
    BaseStartupOnly,
    /// Full Base + DLC scan: `Startup.upk` plus installed `DLC/*/{Compat,Lic}/Content/**/*.upk` packages with valid
    /// UE3 package magic (skipping non-UPK / invalid-magic files such as `Mancana_Textures_Meta.upk`).
    BaseAndDlc,
}

/// One discovered non-weapon gear balance entry returned by [`list_gear_balances`] (host catalog entry, **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearCatalogEntry {
    pub balance_path: String,
    pub kind: GearSlotKind,
    pub source_package: PathBuf,
}

/// Minimal offline `AttrWorld` backed by an empty `ObjectSpace`, used when rolling non-weapon gear in
/// `ParityMode::Reference` (Reference rolls read tag streams from `RollData`).
struct GearRollAttrWorld {
    space: ObjectSpace,
    slots: GlobalSlots,
}

impl GearRollAttrWorld {
    fn new() -> Self {
        Self {
            space: ObjectSpace::new(),
            slots: GlobalSlots::default(),
        }
    }
}

impl AttrWorld for GearRollAttrWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, None)
    }

    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        Err(NotYet::layer_absent("engine globals during offline gear roll", "ow-world", GEAR_ROLL_RECORD).into())
    }

    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }

    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }

    fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
        Err(
            NotYet::layer_absent("attribute change notification during offline gear roll", "ow-world", GEAR_ROLL_RECORD)
                .into(),
        )
    }

    fn rng(&mut self, s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Err(NotYet::layer_absent(format!("random source for {s:?}"), "ow-world", GEAR_ROLL_RECORD).into())
    }
}

/// Bounded LRU cache of loaded [`Package`]s keyed by file path for multi-package gear part property reads.
struct GearPackageCache {
    entries: Vec<(PathBuf, Arc<Package>)>,
    capacity: usize,
}

impl GearPackageCache {
    fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity.min(64)),
            capacity: capacity.max(1),
        }
    }

    fn insert(&mut self, path: PathBuf, pkg: Arc<Package>) {
        if let Some(pos) = self.entries.iter().position(|(p, _)| p == &path) {
            self.entries.remove(pos);
        }
        self.entries.insert(0, (path, pkg));
        if self.entries.len() > self.capacity {
            self.entries.truncate(self.capacity);
        }
    }

    fn get_or_load(&mut self, path: &Path) -> Option<Arc<Package>> {
        if let Some(pos) = self.entries.iter().position(|(p, _)| p == path) {
            let entry = self.entries.remove(pos);
            let pkg = Arc::clone(&entry.1);
            self.entries.insert(0, entry);
            return Some(pkg);
        }
        let pkg = Package::load(path).ok()?;
        self.insert(path.to_path_buf(), Arc::clone(&pkg));
        Some(pkg)
    }
}

fn mix_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn gear_roll_seed(base_seed: u64, slot_index: usize, attempt: usize) -> u32 {
    let mixed = mix_u64(
        base_seed
            ^ ((slot_index as u64).wrapping_mul(0x517C_C1B7_2722_0A95))
            ^ ((attempt as u64).wrapping_mul(0x2545_F491_4F6C_DD1D)),
    );
    (mixed as u32) | 1
}

fn short_obj_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn clean_frag_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn push_unique_str(out: &mut Vec<String>, candidate: Option<String>) {
    if let Some(val) = candidate
        && !out.iter().any(|existing| existing.eq_ignore_ascii_case(&val))
    {
        out.push(val);
    }
}

fn is_none_part_placeholder(path: &str) -> bool {
    short_obj_name(path).to_ascii_lowercase().ends_with("_none")
}

fn resolve_gear_cooked_and_content_root(path: &Path) -> (PathBuf, PathBuf) {
    if let Ok(Some(cooked)) = ow_core::install::cooked_folder(path) {
        let content = ow_core::install::content_root(path).unwrap_or_else(|_| path.to_path_buf());
        return (cooked, content);
    }
    if ow_core::install::ends_with(path, "WillowGame/CookedPCConsole")
        && let Some(content) = path.parent().and_then(Path::parent)
    {
        return (path.to_path_buf(), content.to_path_buf());
    }
    let content = ow_core::install::content_root(path).unwrap_or_else(|_| path.to_path_buf());
    (path.to_path_buf(), content)
}

fn is_upk_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("upk"))
}

fn has_valid_upk_magic(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == UE3_PACKAGE_MAGIC_LE
}

fn is_non_gear_dlc_package_name(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return true;
    };
    let lower = stem.to_ascii_lowercase();
    lower.starts_with("guidcache") || lower.starts_with("cd_")
}

fn collect_valid_gear_upks_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<(String, PathBuf, bool)> = entries
        .flatten()
        .map(|e| {
            let p = e.path();
            let key = e.file_name().to_string_lossy().to_ascii_lowercase();
            // DirEntry::file_type uses lstat so symlinked directories are not traversed recursively.
            let is_real_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (key, p, is_real_dir)
        })
        .collect();
    children.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    for (_, p, is_real_dir) in children {
        if is_real_dir {
            collect_valid_gear_upks_recursive(&p, out);
        } else if is_upk_file(&p) && !is_non_gear_dlc_package_name(&p) && has_valid_upk_magic(&p) {
            out.push(p);
        }
    }
}

/// Discovers installed non-weapon gear `.upk` packages under `cooked_or_install` for `scope`, skipping non-UPK
/// and invalid-magic files cleanly (host discovery helper, **UNVERIFIED**).
pub fn discover_gear_packages(cooked_or_install: &Path, scope: GearRegistryScope) -> Vec<PathBuf> {
    let (cooked, content_root) = resolve_gear_cooked_and_content_root(cooked_or_install);
    let mut files: Vec<PathBuf> = Vec::new();

    if let Ok(Some(startup)) = ow_core::install::resolve_child(&cooked, STARTUP_PACKAGE)
        && is_upk_file(&startup)
        && has_valid_upk_magic(&startup)
    {
        files.push(startup);
    } else if let Ok(entries) = std::fs::read_dir(&cooked) {
        let mut base_upks: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                if is_upk_file(&p) && has_valid_upk_magic(&p) {
                    let key = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    Some((key, p))
                } else {
                    None
                }
            })
            .collect();
        base_upks.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        files.extend(base_upks.into_iter().map(|(_, p)| p));
    }

    if scope == GearRegistryScope::BaseAndDlc
        && let Ok(Some(dlc_root)) = ow_core::install::resolve_child(&content_root, "DLC")
        && dlc_root.is_dir()
        && let Ok(dlc_entries) = std::fs::read_dir(&dlc_root)
    {
        let mut dlc_dirs: Vec<(String, PathBuf)> = dlc_entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    let key = e.file_name().to_string_lossy().to_ascii_lowercase();
                    Some((key, p))
                } else {
                    None
                }
            })
            .collect();
        dlc_dirs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        for (_, dlc_dir) in dlc_dirs {
            for branch in ["Compat", "Lic"] {
                if let Ok(Some(branch_dir)) = ow_core::install::resolve_child(&dlc_dir, branch)
                    && branch_dir.is_dir()
                    && let Ok(Some(content_dir)) = ow_core::install::resolve_child(&branch_dir, "Content")
                    && content_dir.is_dir()
                {
                    collect_valid_gear_upks_recursive(&content_dir, &mut files);
                }
            }
        }
    }

    files
}

fn is_gear_registry_class(class: &str) -> bool {
    let short = short_obj_name(class);
    matches!(
        short,
        "InventoryBalanceDefinition"
            | "ClassModBalanceDefinition"
            | "ItemBalanceDefinition"
            | "ShieldDefinition"
            | "GrenadeModDefinition"
            | "ClassModDefinition"
            | "CrossDLCClassModDefinition"
            | "ArtifactDefinition"
            | "ShieldPartDefinition"
            | "GrenadeModPartDefinition"
            | "ClassModPartDefinition"
            | "ArtifactPartDefinition"
            | "ItemPartDefinition"
            | "ItemPartListDefinition"
            | "ItemPartListCollectionDefinition"
            | "ItemNamePartDefinition"
            | "ManufacturerDefinition"
            | "GestaltSkeletalMeshDefinition"
    )
}

struct ScannedGearPackageExports {
    file: PathBuf,
    pkg: Option<Arc<Package>>,
    defaults: Vec<(String, String)>,
    exports: Vec<(String, String, i32)>,
    load_error: Option<String>,
}

fn scan_one_gear_package_exports(file: &Path, retain_if_gear: bool) -> ScannedGearPackageExports {
    let pkg = match Package::load(file) {
        Ok(p) => p,
        Err(e) => {
            return ScannedGearPackageExports {
                file: file.to_path_buf(),
                pkg: None,
                defaults: Vec::new(),
                exports: Vec::new(),
                load_error: Some(format!("ow-package: {e}")),
            };
        }
    };
    let mut defaults = Vec::new();
    let mut exports = Vec::new();
    let mut has_gear_exports = false;
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        let Ok(path) = pkg.path_of(export_i32) else {
            continue;
        };
        let class_ref = pkg.exports[idx - 1].class;
        let class = if class_ref == 0 {
            "Class".to_string()
        } else {
            pkg.path_of(class_ref).unwrap_or_default()
        };
        if path.split('.').any(|seg| seg.starts_with("Default__")) {
            defaults.push((path, class));
            continue;
        }
        if !has_gear_exports && is_gear_registry_class(&class) {
            has_gear_exports = true;
        }
        exports.push((path, class, export_i32));
    }
    ScannedGearPackageExports {
        file: file.to_path_buf(),
        pkg: if retain_if_gear && has_gear_exports { Some(pkg) } else { None },
        defaults,
        exports,
        load_error: None,
    }
}

fn build_gear_census_with_packages(
    cooked_or_install: &Path,
    scope: GearRegistryScope,
) -> (CensusInput, GearPackageCache, Vec<String>) {
    let (cooked, content_root) = resolve_gear_cooked_and_content_root(cooked_or_install);
    let files = discover_gear_packages(cooked_or_install, scope);
    let mut diagnostics = Vec::new();

    let census_root = match scope {
        GearRegistryScope::BaseStartupOnly => cooked,
        GearRegistryScope::BaseAndDlc => content_root,
    };
    let mut input = CensusInput::new(census_root);
    input.files = files.clone();

    let scanned: Vec<ScannedGearPackageExports> = if files.len() <= 2 {
        files.iter().map(|f| scan_one_gear_package_exports(f, true)).collect()
    } else {
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8)
            .min(files.len());
        let chunk_size = files.len().div_ceil(worker_count);
        let mut per_chunk: Vec<Vec<ScannedGearPackageExports>> = std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|f| scan_one_gear_package_exports(f, false))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        let mut flat = Vec::with_capacity(files.len());
        for chunk in per_chunk.drain(..) {
            flat.extend(chunk);
        }
        flat
    };

    let mut holders_by_path: DetMap<String, Vec<Holder>> = DetMap::new();
    let mut path_order: Vec<String> = Vec::new();
    let mut seen_paths: DetSet<String> = DetSet::new();
    let mut pkg_cache = GearPackageCache::new(24);

    for item in scanned {
        if let Some(msg) = item.load_error {
            diagnostics.push(format!("skipping {}: {msg}", item.file.display()));
            input.load_failures.push((item.file, msg));
            continue;
        }
        input.defaults.extend(item.defaults);
        for (path, class, export_i32) in item.exports {
            if seen_paths.insert(path.clone()) {
                path_order.push(path.clone());
            }
            holders_by_path
                .entry(path)
                .or_default()
                .push(Holder::new(item.file.clone(), class, export_i32));
        }
        if let Some(pkg) = item.pkg {
            pkg_cache.insert(item.file, pkg);
        }
    }

    input.paths = path_order
        .into_iter()
        .filter_map(|p| holders_by_path.remove(&p).map(|h| PathHolders::new(p, h)))
        .collect();

    (input, pkg_cache, diagnostics)
}

fn build_gear_holder_index(census_input: &CensusInput) -> DetMap<String, (PathBuf, i32)> {
    let mut holders: DetMap<String, (PathBuf, i32)> = DetMap::new();
    for entry in &census_input.paths {
        if let Some(first) = entry.holders.first() {
            let chosen = entry
                .holders
                .iter()
                .rev()
                .find(|h| h.file == first.file)
                .unwrap_or(first);
            holders
                .entry(entry.path.to_ascii_lowercase())
                .or_insert_with(|| (chosen.file.clone(), chosen.export));
        }
    }
    holders
}

fn lookup_gear_holder<'a>(
    holders: &'a DetMap<String, (PathBuf, i32)>,
    object_path: &str,
) -> Option<&'a (PathBuf, i32)> {
    let lower = object_path.to_ascii_lowercase();
    if let Some(hit) = holders.get(&lower) {
        return Some(hit);
    }
    if lower.contains(':') {
        let dotted = lower.replace(':', ".");
        if let Some(hit) = holders.get(&dotted) {
            return Some(hit);
        }
        if let Some((_, tail)) = lower.rsplit_once(':')
            && let Some(hit) = holders.get(tail)
        {
            return Some(hit);
        }
    }
    None
}

fn gear_slot_kind_from_registry_kind(kind: &str) -> Option<GearSlotKind> {
    match kind {
        "shield" => Some(GearSlotKind::Shield),
        "grenade_mod" => Some(GearSlotKind::GrenadeMod),
        "class_mod" => Some(GearSlotKind::ClassMod),
        "relic" => Some(GearSlotKind::Relic),
        _ => None,
    }
}

fn collect_gear_catalog_entries(
    reg: &Registry,
    holders: &DetMap<String, (PathBuf, i32)>,
) -> Vec<GearCatalogEntry> {
    let mut entries = Vec::new();
    if let Pv::Map(balances) = reg.tree().at("balances") {
        for (path, record) in balances {
            let Some(kind) = record
                .at("kind")
                .as_str()
                .and_then(gear_slot_kind_from_registry_kind)
            else {
                continue;
            };
            let source_package = lookup_gear_holder(holders, path)
                .map(|(file, _)| file.clone())
                .unwrap_or_default();
            entries.push(GearCatalogEntry {
                balance_path: path.clone(),
                kind,
                source_package,
            });
        }
    }
    entries.sort_by(|a, b| a.balance_path.cmp(&b.balance_path));
    entries
}

fn resolve_gear_balance_query<'a>(
    catalog: &'a [GearCatalogEntry],
    query: &str,
) -> Result<&'a GearCatalogEntry, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("gear balance query is empty".to_string());
    }
    if catalog.is_empty() {
        return Err(format!("no gear balances discovered; cannot match query {trimmed:?}"));
    }
    if let Some(exact) = catalog.iter().find(|e| e.balance_path == trimmed) {
        return Ok(exact);
    }
    if let Some(exact_ci) = catalog
        .iter()
        .find(|e| e.balance_path.eq_ignore_ascii_case(trimmed))
    {
        return Ok(exact_ci);
    }
    if let Some(short_ci) = catalog
        .iter()
        .find(|e| short_obj_name(&e.balance_path).eq_ignore_ascii_case(trimmed))
    {
        return Ok(short_ci);
    }
    let needle = trimmed.to_ascii_lowercase();
    let matches: Vec<&GearCatalogEntry> = catalog
        .iter()
        .filter(|e| e.balance_path.to_ascii_lowercase().contains(&needle))
        .collect();
    match matches.as_slice() {
        [] => Err(format!(
            "no gear balance matched query {trimmed:?} (searched {} balances)",
            catalog.len()
        )),
        [single] => Ok(*single),
        many => Ok(many[0]),
    }
}

fn gear_balance_snapshot(level: i32) -> Result<BalanceSnapshot, ow_items::ItemError> {
    Ok(BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0)?,
        PlayerCount::SINGLE,
        ExpLevel::new(level.clamp(1, 80)),
        GameStage(level.clamp(1, 80)),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )?)
}

fn gear_part_visual_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("AdditionalGestaltModeSkeletalMeshNames=NameProperty\n");
    typer
}

/// Walks the rolled `ItemPartDefinition`s and inventory definition to extract a real 3D [`GearVisualSpec`]
/// (`GestaltMesh`, `GestaltModeSkeletalMeshName`, `AdditionalGestaltModeSkeletalMeshNames`,
/// `NongestaltSkeletalMesh`, `GestaltModeMaterial`, `Material`), falling back to the category's verified
/// `Startup.upk` Gestalt def/mesh/material only when omitted by parts (**UNVERIFIED**).
fn extract_gear_visual_spec(
    kind: GearSlotKind,
    rolled: &Rolled,
    maker: &str,
    rarity_name: &str,
    data: &RollData,
    holders: &DetMap<String, (PathBuf, i32)>,
    packages: &mut GearPackageCache,
) -> GearVisualSpec {
    let typer = gear_part_visual_typer();
    let mut gestalt_def_path: Option<String> = None;
    let mut gestalt_fragments: Vec<String> = Vec::new();
    let mut skeletal_mesh_path: Option<String> = None;
    let mut material_slot_path: Option<String> = None;
    let mut any_part_material_path: Option<String> = None;
    let mut def_material_path: Option<String> = None;

    // 1. Definition-level GestaltMesh / SkeletalMesh / Material hints.
    if !rolled.definition.is_empty() {
        if let Some(def_props) = data.get(&rolled.definition) {
            if let Some(g) = def_props
                .at("GestaltMesh")
                .as_str()
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                gestalt_def_path = Some(g.to_string());
            }
            if let Some(sk) = def_props
                .at("SkeletalMesh")
                .as_str()
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                skeletal_mesh_path = Some(sk.to_string());
            }
            if let Some(m) = def_props
                .at("GestaltModeMaterial")
                .as_str()
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
                .or_else(|| {
                    def_props
                        .at("Material")
                        .as_str()
                        .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
                })
            {
                def_material_path = Some(m.to_string());
            }
        }
        if (gestalt_def_path.is_none() || skeletal_mesh_path.is_none())
            && let Some((file, export_idx)) = lookup_gear_holder(holders, &rolled.definition)
            && let Some(pkg) = packages.get_or_load(file)
            && let Ok(tagged) = props::read_tagged(&pkg, *export_idx, 4, &typer)
        {
            for entry in &tagged.entries {
                match (entry.name.as_str(), &entry.value) {
                    ("GestaltMesh", PropValue::Object(r)) if *r != 0 && gestalt_def_path.is_none() => {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            gestalt_def_path = Some(path);
                        }
                    }
                    ("SkeletalMesh", PropValue::Object(r)) if *r != 0 && skeletal_mesh_path.is_none() => {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            skeletal_mesh_path = Some(path);
                        }
                    }
                    ("GestaltModeMaterial" | "Material", PropValue::Object(r))
                        if *r != 0 && def_material_path.is_none() =>
                    {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            def_material_path = Some(path);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // 2. Walk rolled parts in canonical ITEM_SLOTS order (Alpha..Theta, Material).
    for slot_name in ITEM_SLOTS {
        let Some(pick) = rolled.slots.iter().find(|s| s.slot == slot_name) else {
            continue;
        };
        let part_path = pick.part.as_str();
        if part_path.is_empty() || is_none_part_placeholder(part_path) {
            continue;
        }

        let mut is_gestalt_mode: Option<bool> = None;
        let mut gestalt_name: Option<String> = None;
        let mut nongestalt_path: Option<String> = None;
        let mut additional_indexed: Vec<(i32, String)> = Vec::new();
        let mut gestalt_mode_material: Option<String> = None;
        let mut fallback_material: Option<String> = None;

        let mut read_from_pkg = false;
        if let Some((file, export_idx)) = lookup_gear_holder(holders, part_path)
            && let Some(pkg) = packages.get_or_load(file)
            && let Ok(tagged) = props::read_tagged(&pkg, *export_idx, 4, &typer)
        {
            read_from_pkg = true;
            for entry in &tagged.entries {
                match (entry.name.as_str(), &entry.value) {
                    ("bIsGestaltMode", PropValue::Bool(b)) => is_gestalt_mode = Some(*b),
                    ("GestaltModeSkeletalMeshName", PropValue::Name(n) | PropValue::Str(n)) => {
                        gestalt_name = clean_frag_name(n);
                    }
                    ("NongestaltSkeletalMesh" | "SkeletalMesh", PropValue::Object(r)) if *r != 0 => {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                            && !is_none_part_placeholder(&path)
                        {
                            nongestalt_path = Some(path);
                        }
                    }
                    ("AdditionalGestaltModeSkeletalMeshNames", PropValue::Name(n) | PropValue::Str(n)) => {
                        if let Some(cleaned) = clean_frag_name(n) {
                            additional_indexed.push((entry.index, cleaned));
                        }
                    }
                    ("AdditionalGestaltModeSkeletalMeshNames", PropValue::Array(items)) => {
                        for (sub_i, item) in items.iter().enumerate() {
                            if let PropValue::Name(n) | PropValue::Str(n) = item
                                && let Some(cleaned) = clean_frag_name(n)
                            {
                                additional_indexed.push((i32::try_from(sub_i).unwrap_or(i32::MAX), cleaned));
                            }
                        }
                    }
                    ("GestaltModeMaterial", PropValue::Object(r)) if *r != 0 => {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            gestalt_mode_material = Some(path);
                        }
                    }
                    ("Material", PropValue::Object(r)) if *r != 0 => {
                        if let Ok(path) = pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            fallback_material = Some(path);
                        }
                    }
                    _ => {}
                }
            }
        }

        if !read_from_pkg && let Some(p) = data.get(part_path) {
            is_gestalt_mode = match p.at("bIsGestaltMode") {
                Pv::Bool(b) => Some(*b),
                Pv::Int(i) => Some(*i != 0),
                _ => None,
            };
            gestalt_name = p
                .at("GestaltModeSkeletalMeshName")
                .as_str()
                .and_then(clean_frag_name);
            nongestalt_path = p
                .at("NongestaltSkeletalMesh")
                .as_str()
                .or_else(|| p.at("SkeletalMesh").as_str())
                .filter(|s| !s.is_empty() && !is_none_part_placeholder(s))
                .map(str::to_string);
            let statics = p.statics("AdditionalGestaltModeSkeletalMeshNames");
            if !statics.is_empty() {
                for (i, entry) in statics.iter().enumerate() {
                    if let Some(cleaned) = entry.as_str().and_then(clean_frag_name) {
                        additional_indexed.push((i32::try_from(i).unwrap_or(i32::MAX), cleaned));
                    }
                }
            } else {
                for (i, entry) in p.at("AdditionalGestaltModeSkeletalMeshNames").items().iter().enumerate() {
                    if let Some(cleaned) = entry.as_str().and_then(clean_frag_name) {
                        additional_indexed.push((i32::try_from(i).unwrap_or(i32::MAX), cleaned));
                    }
                }
            }
            gestalt_mode_material = p
                .at("GestaltModeMaterial")
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            fallback_material = p
                .at("Material")
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }

        let use_nongestalt = match is_gestalt_mode {
            Some(false) => true,
            Some(true) => false,
            None => gestalt_name.is_none() && nongestalt_path.is_some(),
        };

        if use_nongestalt {
            if let Some(ng) = nongestalt_path {
                if skeletal_mesh_path.is_none() {
                    skeletal_mesh_path = Some(ng);
                }
            }
        } else {
            if let Some(primary) = gestalt_name {
                push_unique_str(&mut gestalt_fragments, Some(primary));
            }
            additional_indexed.sort_by_key(|(idx, _)| *idx);
            for (_, extra) in additional_indexed {
                push_unique_str(&mut gestalt_fragments, Some(extra));
            }
        }

        let picked_mat = if use_nongestalt {
            fallback_material.or(gestalt_mode_material)
        } else {
            gestalt_mode_material.or(fallback_material)
        };
        if let Some(mat) = picked_mat {
            if slot_name == "Material" {
                material_slot_path = Some(mat);
            } else {
                any_part_material_path = Some(mat);
            }
        }
    }

    let chosen_material = material_slot_path
        .or(any_part_material_path)
        .or(def_material_path);
    let default_spec = GearVisualSpec::default_for_gear(kind, maker, rarity_name);

    // 3. Assemble final GearVisualSpec with category-safe fallbacks only for omitted fields.
    match kind {
        GearSlotKind::ClassMod => {
            if !gestalt_fragments.is_empty() && gestalt_def_path.is_some() && skeletal_mesh_path.is_none() {
                GearVisualSpec {
                    gestalt_def_path,
                    gestalt_mesh_path: None,
                    gestalt_fragments,
                    skeletal_mesh_path: None,
                    material_path: chosen_material.or(default_spec.material_path),
                }
            } else {
                let def_class_mesh = class_mod_fallback_mesh_for_def(&rolled.definition, data)
                    .map(str::to_string);
                GearVisualSpec {
                    gestalt_def_path: None,
                    gestalt_mesh_path: None,
                    gestalt_fragments: Vec::new(),
                    skeletal_mesh_path: skeletal_mesh_path
                        .or(def_class_mesh)
                        .or(default_spec.skeletal_mesh_path),
                    material_path: chosen_material.or(default_spec.material_path),
                }
            }
        }
        GearSlotKind::Shield | GearSlotKind::GrenadeMod | GearSlotKind::Relic => {
            if gestalt_fragments.is_empty() && skeletal_mesh_path.is_some() {
                GearVisualSpec {
                    gestalt_def_path: None,
                    gestalt_mesh_path: None,
                    gestalt_fragments: Vec::new(),
                    skeletal_mesh_path,
                    material_path: chosen_material.or(default_spec.material_path),
                }
            } else {
                let (def_path, frags) = if gestalt_fragments.is_empty() {
                    (default_spec.gestalt_def_path, default_spec.gestalt_fragments)
                } else {
                    (gestalt_def_path.or(default_spec.gestalt_def_path), gestalt_fragments)
                };
                let mesh_hint = def_path.as_deref().and_then(|d| {
                    if d.eq_ignore_ascii_case(SHIELD_GESTALT_DEF) {
                        Some(SHIELD_GESTALT_MESH.to_string())
                    } else if d.eq_ignore_ascii_case(GRENADE_GESTALT_DEF) {
                        Some(GRENADE_GESTALT_MESH.to_string())
                    } else if d.eq_ignore_ascii_case(ARTIFACT_GESTALT_DEF) {
                        Some(ARTIFACT_GESTALT_MESH.to_string())
                    } else {
                        None
                    }
                });
                GearVisualSpec {
                    gestalt_def_path: def_path,
                    gestalt_mesh_path: mesh_hint,
                    gestalt_fragments: frags,
                    skeletal_mesh_path: None,
                    material_path: chosen_material.or(default_spec.material_path),
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Non-Weapon Gear Stat, Title, Monetary Value & Card Text Decoding (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

fn clean_gear_manufacturer_name(kind: GearSlotKind, data: &RollData, path: Option<&str>, def_path: &str) -> String {
    let from_path = |p: &str| -> Option<String> {
        if let Some(props) = data.get(p)
            && let Some(name) = props.at("ManufacturerName").as_str()
            && !name.trim().is_empty()
        {
            return Some(name.trim().to_string());
        }
        let tail = short_obj_name(p);
        for prefix in ["Manufacturer_", "Mfg_", "MFG_"] {
            if let Some(rest) = tail.strip_prefix(prefix)
                && !rest.is_empty()
            {
                return Some(rest.to_string());
            }
        }
        (!tail.is_empty()).then(|| tail.to_string())
    };

    if let Some(p) = path.filter(|s| !s.trim().is_empty())
        && let Some(name) = from_path(p)
    {
        return name;
    }
    if let Some(def_props) = data.get(def_path)
        && let Some(ov) = def_props.at("ManufacturerOverride").as_str().filter(|s| !s.is_empty())
        && let Some(name) = from_path(ov)
    {
        return name;
    }
    if kind == GearSlotKind::Relic {
        return "Eridian".to_string();
    }
    "Unknown".to_string()
}

fn rarity_name_from_rolled(rolled: &Rolled) -> String {
    if rolled.rarity.band.is_some() {
        let norm = normalize_rarity_name(rolled.rarity.band.as_deref());
        if !norm.eq_ignore_ascii_case("Unknown") && !norm.is_empty() {
            return norm;
        }
    }
    // UNVERIFIED host fallback when `GD_Globals.General.Globals.RarityLevelColors` is absent (e.g. synthetic fixtures).
    match rolled.rarity.level {
        i64::MIN..=1 => "Common".to_string(),
        2 => "Uncommon".to_string(),
        3 => "Rare".to_string(),
        4 => "Epic".to_string(),
        5..=10 => "Legendary".to_string(),
        501 => "Seraph".to_string(),
        _ => "Legendary".to_string(),
    }
}

fn build_gear_title(kind: GearSlotKind, data: &RollData, rolled: &Rolled) -> String {
    let part_text = |p: Option<&str>| -> Option<String> {
        let p = p.filter(|s| !s.is_empty())?;
        data.get(p)
            .and_then(|d| d.at("PartName").as_str().map(str::trim).map(str::to_string))
            .filter(|s| !s.is_empty())
    };
    let prefix = part_text(rolled.prefix.as_deref());
    let title = part_text(rolled.title.as_deref());
    let def_item_name = data
        .get(&rolled.definition)
        .and_then(|d| d.at("ItemName").as_str().map(str::trim).map(str::to_string))
        .filter(|s| !s.is_empty());

    let mut pieces: Vec<String> = Vec::new();
    if let Some(p) = prefix {
        pieces.push(p);
    }
    if let Some(t) = title {
        if !pieces.iter().any(|existing| existing.eq_ignore_ascii_case(&t)) {
            pieces.push(t);
        }
    }
    if let Some(item_name) = def_item_name {
        let joined_lower = pieces.join(" ").to_ascii_lowercase();
        if pieces.is_empty()
            || (!joined_lower.contains(&item_name.to_ascii_lowercase())
                && matches!(kind, GearSlotKind::ClassMod | GearSlotKind::Relic))
        {
            pieces.push(item_name);
        }
    }
    if !pieces.is_empty() {
        return pieces.join(" ");
    }
    if !rolled.definition.is_empty() {
        return short_obj_name(&rolled.definition).replace('_', " ");
    }
    if !rolled.balance.is_empty() {
        return short_obj_name(&rolled.balance).replace('_', " ");
    }
    kind.label().to_string()
}

fn collect_init_attributes(stats: &StatsData<'_>, init: &Pv, depth: u32, out: &mut Vec<String>) {
    if depth > 64 || !matches!(init, Pv::Map(_)) {
        return;
    }
    if let Some(a) = init.at("BaseValueAttribute").as_str().filter(|s| !s.is_empty())
        && !out.iter().any(|existing| existing == a)
    {
        out.push(a.to_string());
    }
    if let Some(d) = init.at("InitializationDefinition").as_str().filter(|s| !s.is_empty())
        && let Ok(Some(props)) = stats.optional(d)
    {
        let formula = props.at("ValueFormula");
        for key in ["Multiplier", "Level", "Power", "Offset"] {
            collect_init_attributes(stats, formula.at(key), depth + 1, out);
        }
        let clamp = props.at("RangeRestriction");
        for key in ["MinValue", "MaxValue"] {
            collect_init_attributes(stats, clamp.at(key), depth + 1, out);
        }
    }
}

fn attribute_object_property(stats: &StatsData<'_>, attribute: &str) -> Option<String> {
    let chain = stats
        .optional(attribute)
        .ok()
        .flatten()
        .map(|p| p.at("ValueResolverChain").items().to_vec())
        .unwrap_or_default();
    let resolvers: Vec<String> = if !chain.is_empty() {
        chain.iter().filter_map(|r| r.as_str().map(str::to_string)).collect()
    } else {
        stats
            .data()
            .below_of_class(attribute, "")
            .into_iter()
            .filter(|p| stats.data().class_of(p).contains("ValueResolver"))
            .collect()
    };
    for r in resolvers {
        if stats
            .data()
            .class_of(&r)
            .ends_with("ObjectPropertyAttributeValueResolver")
            && let Ok(Some(props)) = stats.optional(&r)
            && let Some(prop_name) = props.at("PropertyName").as_str()
        {
            return Some(prop_name.to_string());
        }
    }
    None
}

fn evaluate_init_at_level(stats: &StatsData<'_>, init: &Pv, level: i64, extra_known: &[(String, f64)]) -> Option<f64> {
    if !matches!(init, Pv::Map(_)) {
        return if init.truthy() { init.number() } else { Some(0.0) };
    }
    let mut attrs = Vec::new();
    collect_init_attributes(stats, init, 0, &mut attrs);
    let mut known: Vec<(String, f64)> = extra_known.to_vec();
    for attr in attrs {
        if known.iter().any(|(k, _)| k == &attr) {
            continue;
        }
        let val = if attr == PROJECTILE_LEVEL_ATTR
            || attribute_object_property(stats, &attr).as_deref() == Some(LEVEL_PROPERTY)
        {
            Some(level as f64)
        } else {
            stats
                .resolver_constant(&attr)
                .ok()
                .flatten()
                .and_then(|c| c.number())
        };
        if let Some(v) = val {
            known.push((attr, v));
        }
    }
    stats.data().attribute_value(init, &known).ok().flatten()
}

fn evaluate_item_monetary_value(
    kind: GearSlotKind,
    stats: &StatsData<'_>,
    rolled: &Rolled,
    rarity_name: &str,
    level: u32,
) -> i32 {
    let base_cost = match kind {
        GearSlotKind::Shield => 28.0,
        GearSlotKind::GrenadeMod => 25.0,
        GearSlotKind::ClassMod => 30.0,
        GearSlotKind::Relic => 32.0,
    };

    let part_refs: Vec<&str> = rolled.slots.iter().map(|s| s.part.as_str()).collect();
    let mut sources: Vec<&str> = part_refs.clone();
    if let Some(p) = rolled.prefix.as_deref() {
        sources.push(p);
    }
    if let Some(t) = rolled.title.as_deref() {
        sources.push(t);
    }
    let computed_part_total = rolled
        .value_total
        .or_else(|| part_value_total(stats.data(), &rolled.definition, &sources))
        .map(f64::from);

    if let Ok(def_props) = stats.props(&rolled.definition) {
        let init = def_props.at("MonetaryValue");
        if matches!(init, Pv::Map(_)) {
            let mut attrs = Vec::new();
            collect_init_attributes(stats, init, 0, &mut attrs);
            let mut known: Vec<(String, f64)> = Vec::new();
            let part_total_val = computed_part_total.filter(|v| *v > 0.0).unwrap_or(1.0);
            for attr in attrs {
                let prop = attribute_object_property(stats, &attr);
                if prop.as_deref() == Some(LEVEL_PROPERTY) {
                    known.push((attr, f64::from(level)));
                } else if prop.as_deref() == Some(PART_PRICE_TOTAL_PROP)
                    || attr == ow_items::stats::PART_PRICE_TOTAL
                {
                    known.push((attr, part_total_val));
                }
            }
            let mut unresolved = DetSet::new();
            if let Ok(Some(raw)) = price_init(stats, init, &known, &mut unresolved, 0)
                && raw.is_finite()
                && raw > 0.0
            {
                let currency = def_props.at("FormOfCurrency").as_str().filter(|s| !s.is_empty());
                let cap = sale_value_cap(Some(currency.unwrap_or("CURRENCY_Credits")), &CURRENCIES);
                let capped = (raw.trunc() as i64).min(cap).clamp(1, i64::from(i32::MAX));
                return capped as i32;
            }
        }
    }

    if let Some(pt) = computed_part_total.filter(|v| v.is_finite() && *v > 0.0) {
        return bl2_non_weapon_monetary_value(level as i32, base_cost, pt);
    }

    // UNVERIFIED host fallback curve when neither `MonetaryValue` nor `MonetaryValueMod` resolves.
    let rarity_mult = match rarity_name.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => 1.6,
        "rare" | "blue" => 2.4,
        "epic" | "veryrare" | "very_rare" | "purple" => 3.4,
        "legendary" | "orange" | "seraph" | "pearlescent" => 5.0,
        _ => 1.0,
    };
    bl2_non_weapon_monetary_value(level as i32, base_cost, rarity_mult)
}

#[derive(Default)]
struct EvaluatedGearEffects {
    external: Stacks,
    internal: Stacks,
    /// `(slot_name, attribute, modifier_type, amount, is_external, is_skill)` for activated slots.
    activated_effects: Vec<(String, String, String, f64, bool, bool)>,
    /// Activated slot names with computed grades.
    activated_slots: Vec<(String, f64)>,
    /// External effect tuples `(attribute, modifier_type, amount)` in evaluation order.
    external_rows: Vec<(String, String, f64)>,
}

/// Evaluates `ExternalAttributeEffects`, `AttributeSlotUpgrades`, and `AttributeSlotEffects` (both external and
/// internal, plus skill-run slots) tolerantly so a single unresolved runtime attribute never aborts a rolled item's
/// card (reuses `ow_items::stats::slot_grade`, `slot_value`, and `Stacks`; **UNVERIFIED**).
fn evaluate_gear_effects_tolerant(stats: &StatsData<'_>, rolled: &Rolled, level: i64) -> EvaluatedGearEffects {
    let mut out = EvaluatedGearEffects::default();
    let Ok(def_props) = stats.props(&rolled.definition) else {
        return out;
    };

    let mut holders: Vec<Pv> = vec![(*def_props).clone()];
    for slot in &rolled.slots {
        if !slot.part.is_empty()
            && let Ok(p) = stats.props(&slot.part)
        {
            holders.push((*p).clone());
        }
    }
    for name in [rolled.prefix.as_deref(), rolled.title.as_deref()].into_iter().flatten() {
        if !name.is_empty()
            && let Ok(p) = stats.props(name)
        {
            holders.push((*p).clone());
        }
    }

    for holder in &holders {
        for effect in holder.at("ExternalAttributeEffects").items() {
            let attr = effect.at("AttributeToModify").as_str().unwrap_or("");
            if attr.is_empty() {
                continue;
            }
            let kind = effect
                .at("ModifierType")
                .as_str()
                .filter(|k| !k.is_empty())
                .unwrap_or("MT_Scale");
            if let Some(amount) = evaluate_init_at_level(stats, effect.at("BaseModifierValue"), level, &[])
                && amount.is_finite()
            {
                out.external.add(attr, kind, amount);
                out.external_rows.push((attr.to_string(), kind.to_string(), amount));
            }
        }
    }

    let base_grade = match def_props.get("AttributeSlotBaseGrade") {
        Some(g) if g.truthy() => evaluate_init_at_level(stats, g, level, &[]).unwrap_or(1.0),
        _ => 1.0,
    };
    let limit = match def_props.get("AttributeSlotMaxActivated") {
        Some(Pv::Int(n)) if (1..=19).contains(n) => *n as usize,
        _ => MAX_SLOTS_DEFAULT as usize,
    };

    let mut increases: DetMap<String, f64> = DetMap::new();
    let mut active: Vec<String> = Vec::new();
    for holder in &holders {
        for upgrade in holder.at("AttributeSlotUpgrades").items() {
            let name = upgrade.at("SlotName").as_str().unwrap_or("").to_string();
            if name.is_empty() || name.eq_ignore_ascii_case("None") {
                continue;
            }
            let inc = upgrade.at("GradeIncrease").number().unwrap_or(0.0);
            *increases.entry(name.clone()).or_insert(0.0) += inc;
            if upgrade.at("bActivateSlot").truthy() && !active.contains(&name) && active.len() < limit {
                active.push(name);
            }
        }
    }

    for effect in def_props.at("AttributeSlotEffects").items() {
        let name = effect.at("SlotName").as_str().unwrap_or("").to_string();
        if !active.contains(&name) {
            continue;
        }
        let grade = slot_grade(Some(base_grade), increases.get(&name).copied().unwrap_or(0.0), effect);
        if !out.activated_slots.iter().any(|(n, _)| n == &name) {
            out.activated_slots.push((name.clone(), grade));
        }
        let attr = effect.at("AttributeToModify").as_str().unwrap_or("");
        if attr.is_empty() {
            continue;
        }
        let kind = effect
            .at("ModifierType")
            .as_str()
            .filter(|k| !k.is_empty())
            .unwrap_or("MT_Scale");
        let is_ext = effect.at("bExternalSlot").truthy();
        let is_skill = effect.at("bRunEffectsAsSkill").truthy();
        let Some(base_mod) = evaluate_init_at_level(stats, effect.at("BaseModifierValue"), level, &[]) else {
            continue;
        };
        let Some(per_grade) = evaluate_init_at_level(stats, effect.at("PerGradeUpgrade"), level, &[]) else {
            continue;
        };
        let amount = slot_value(grade, base_mod, per_grade);
        if !amount.is_finite() {
            continue;
        }
        if is_ext && !is_skill {
            out.external.add(attr, kind, amount);
        } else if !is_ext {
            out.internal.add(attr, kind, amount);
        }
        out.activated_effects.push((
            name,
            attr.to_string(),
            kind.to_string(),
            amount,
            is_ext,
            is_skill,
        ));
    }

    out
}

fn extract_item_card_text_lines(stats: &StatsData<'_>, rolled: &Rolled) -> Vec<TextLine> {
    let mut sources: Vec<&str> = Vec::new();
    for p in [
        Some(rolled.balance.as_str()),
        Some(rolled.definition.as_str()),
        rolled.prefix.as_deref(),
        rolled.title.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(rolled.slots.iter().map(|s| s.part.as_str()))
    {
        if !p.is_empty() && !sources.contains(&p) {
            sources.push(p);
        }
    }

    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<TextLine> = Vec::new();
    let card_text = CardText::default();

    for src in sources {
        let Ok(Some(props)) = stats.optional(src) else {
            continue;
        };
        for key in ["CustomPresentations", "ItemCardPresentations", "UIStatModifiers"] {
            for entry in props.at(key).items() {
                let Some(path) = entry.as_str().filter(|p| !p.is_empty()) else {
                    continue;
                };
                if let Ok(Some(line)) = presentation_line(stats, path, &card_text)
                    && !line.text.is_empty()
                {
                    let is_red_flavor = ["R", "G", "B"].iter().zip(card_text.red).all(|(k, v)| {
                        line.source_color
                            .get(k)
                            .is_some_and(|c| c.number() == Some(f64::from(v)))
                    });
                    let is_text_only = is_red_flavor
                        || stats
                            .optional(path)
                            .ok()
                            .flatten()
                            .is_some_and(|p| p.at("bDontDisplayNumber").truthy());
                    if is_text_only && !seen.iter().any(|s| s.eq_ignore_ascii_case(&line.text)) {
                        seen.push(line.text.clone());
                        out.push(line);
                    }
                }
            }
        }
    }
    out
}

fn humanize_identifier(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .strip_prefix("Skill_")
        .or_else(|| trimmed.strip_prefix("Attr_"))
        .or_else(|| trimmed.strip_prefix("Att_"))
        .or_else(|| trimmed.strip_prefix("Weapon"))
        .unwrap_or(trimmed);
    let mut out = String::with_capacity(base.len() + 8);
    let mut prev_lower = false;
    for ch in base.chars() {
        if ch == '_' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(ch);
        prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    let s = out.trim();
    if s.is_empty() {
        "Bonus".to_string()
    } else {
        s.to_string()
    }
}

fn friendly_attribute_label(attr_path: &str) -> (String, String, bool, Option<bool>) {
    let leaf = short_obj_name(attr_path);
    let lower = attr_path.to_ascii_lowercase();
    if lower.contains("healthmaxvalue") || lower.contains("maxhealth") {
        return ("maxhealth".into(), "Max Health".into(), false, Some(true));
    }
    if lower.contains("healthonidleregenerationrate") || lower.contains("healthregen") {
        return ("healthregen".into(), "Health Regen".into(), false, Some(true));
    }
    if lower.contains("shieldmaxvalue") {
        return ("capacity".into(), "Shield Capacity".into(), false, Some(true));
    }
    if lower.contains("shieldonidleregenerationrate") {
        return ("rechargerate".into(), "Recharge Rate".into(), false, Some(true));
    }
    if lower.contains("shieldonidleregenerationdelay") {
        return ("rechargedelay".into(), "Recharge Delay".into(), false, Some(false));
    }
    if lower.contains("skillcooldown") || lower.contains("cooldownrate") || lower.contains("actionskill") {
        return ("cooldownrate".into(), "Cooldown Rate".into(), true, Some(true));
    }
    if lower.contains("weapondamage") {
        return ("weapondamage".into(), "Gun Damage".into(), true, Some(true));
    }
    if lower.contains("weaponfirerate") || lower.contains("fireinterval") {
        return ("firerate".into(), "Fire Rate".into(), true, Some(true));
    }
    if lower.contains("weaponreload") || lower.contains("reloadspeed") {
        return ("reloadspeed".into(), "Reload Speed".into(), true, Some(true));
    }
    if lower.contains("weaponclipsize") || lower.contains("magazinesize") {
        return ("magazinesize".into(), "Magazine Size".into(), true, Some(true));
    }
    if lower.contains("weaponaccuracy") || lower.contains("spread") {
        return ("accuracy".into(), "Gun Accuracy".into(), true, Some(true));
    }
    if lower.contains("criticalhit") {
        return ("critdamage".into(), "Critical Damage".into(), true, Some(true));
    }
    if lower.contains("meleedamage") {
        return ("meleedamage".into(), "Melee Damage".into(), true, Some(true));
    }
    if lower.contains("grenadedamage") {
        return ("grenadedamage".into(), "Grenade Damage".into(), true, Some(true));
    }
    if lower.contains("elementaleffect") || lower.contains("statuseffect") {
        return ("elemental".into(), "Elemental Chance".into(), true, Some(true));
    }
    if lower.contains("damage_type_fire") || lower.contains("incendiary") || lower.contains("burn") {
        return ("firedamage".into(), "Incendiary Bonus".into(), true, Some(true));
    }
    if lower.contains("shock") {
        return ("shockdamage".into(), "Shock Bonus".into(), true, Some(true));
    }
    if lower.contains("corrosive") {
        return ("corrosivedamage".into(), "Corrosive Bonus".into(), true, Some(true));
    }
    if lower.contains("explosive") {
        return ("explosivedamage".into(), "Explosive Bonus".into(), true, Some(true));
    }
    if lower.contains("fightforyourlife") || lower.contains("ffyl") || lower.contains("injured") {
        return ("ffyl".into(), "FFYL Time".into(), true, Some(true));
    }
    if lower.contains("resistance") || lower.contains("damagetaken") {
        return ("resistance".into(), "Damage Resistance".into(), true, Some(true));
    }
    if lower.contains("ammo") {
        return ("maxammo".into(), "Max Ammo".into(), true, Some(true));
    }
    if lower.contains("experience") || lower.contains("xp") {
        return ("xpbonus".into(), "Combat XP".into(), true, Some(true));
    }
    let label = humanize_identifier(leaf);
    let key: String = label
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (if key.is_empty() { "bonus".into() } else { key }, label, false, Some(true))
}

fn format_modifier_stat_row(
    attr_path: &str,
    mod_kind: &str,
    amount: f64,
    label_override: Option<&str>,
) -> Option<GearStatRow> {
    if !amount.is_finite() || amount.abs() < 1e-6 {
        return None;
    }
    let (key, default_label, default_pct, hib) = friendly_attribute_label(attr_path);
    let label = label_override.unwrap_or(&default_label).to_string();
    let is_scale = mod_kind == "MT_Scale" || (default_pct && amount.abs() <= 2.5);
    if is_scale {
        let pct = card_round_half_up((amount * 100.0) as f32, 1);
        if pct.abs() < 0.05 {
            return None;
        }
        let sign = if pct >= 0.0 { "+" } else { "" };
        let display = if (pct - pct.round()).abs() < 1e-3 {
            format!("{sign}{}%", fmt_f(f64::from(pct.round()), 0))
        } else {
            format!("{sign}{}%", fmt_f(f64::from(pct), 1))
        };
        Some(GearStatRow::new(key, label, pct, display, 1, hib))
    } else {
        let val = amount as f32;
        if !val.is_finite() {
            return None;
        }
        let is_int_like = val.abs() >= 10.0 || (val - val.round()).abs() < 1e-3;
        if is_int_like {
            let r = val.round();
            let sign = if r >= 0.0 { "+" } else { "" };
            Some(GearStatRow::new(
                key,
                label,
                r,
                format!("{sign}{}", fmt_f(f64::from(r), 0)),
                0,
                hib,
            ))
        } else {
            let r = card_round_half_up(val, 1);
            let sign = if r >= 0.0 { "+" } else { "" };
            Some(GearStatRow::new(
                key,
                label,
                r,
                format!("{sign}{}", fmt_f(f64::from(r), 1)),
                1,
                hib,
            ))
        }
    }
}

fn build_shield_stats_and_element(
    stats: &StatsData<'_>,
    rolled: &Rolled,
    eval: &EvaluatedGearEffects,
    rarity_name: &str,
    level: u32,
) -> (Vec<GearStatRow>, Option<String>) {
    let part_refs: Vec<&str> = rolled.slots.iter().map(|s| s.part.as_str()).collect();
    let name_refs: Vec<&str> = [rolled.prefix.as_deref(), rolled.title.as_deref()]
        .into_iter()
        .flatten()
        .collect();

    // Primary path: exact `ow_items::stats::item_stats` (`prepare_stock_shield.py` rules).
    let (mut cap, mut rate, mut delay) =
        if let Ok(strict) = item_stats(stats, &rolled.definition, &part_refs, &name_refs, rolled.level) {
            let vals = strict.shield();
            (
                vals.first().map(|(_, v)| *v).unwrap_or(0.0),
                vals.get(1).map(|(_, v)| *v).unwrap_or(0.0),
                vals.get(2).map(|(_, v)| *v).unwrap_or(0.0),
            )
        } else {
            let fold_stat = |idx: usize| -> f64 {
                SHIELD_STATS
                    .get(idx)
                    .map(|(_, attr)| eval.external.fold(attr, f64::from(SHIELD_POOL_BASE), false))
                    .unwrap_or(0.0)
            };
            (fold_stat(0), fold_stat(1), fold_stat(2))
        };

    // UNVERIFIED fallback when a synthetic/enemy shield balance lacks ShieldPool external effects.
    let rarity_mult = match rarity_name.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => 1.12,
        "rare" | "blue" => 1.24,
        "epic" | "veryrare" | "very_rare" | "purple" => 1.38,
        "legendary" | "orange" | "seraph" | "pearlescent" => 1.55,
        _ => 1.0,
    };
    if !cap.is_finite() || cap <= 0.0 {
        cap = (120.0 + f64::from(level) * 24.0) * rarity_mult;
    }
    if !rate.is_finite() || rate <= 0.0 {
        rate = (20.0 + f64::from(level) * 3.8) * rarity_mult;
    }
    if !delay.is_finite() || delay <= 0.0 {
        delay = (3.4 - (rarity_mult - 1.0) * 1.2).max(1.2);
    }

    let cap_r = card_round_ceil(cap as f32);
    let rate_r = card_round_ceil(rate as f32);
    let delay_r = card_round_half_up(delay as f32, 1);

    let mut rows = vec![
        GearStatRow::new(
            "capacity",
            "Capacity",
            cap_r,
            fmt_f(f64::from(cap_r), 0),
            0,
            Some(true),
        ),
        GearStatRow::new(
            "rechargerate",
            "Recharge Rate",
            rate_r,
            fmt_f(f64::from(rate_r), 0),
            0,
            Some(true),
        ),
        GearStatRow::new(
            "rechargedelay",
            "Recharge Delay",
            delay_r,
            fmt_f(f64::from(delay_r), 1),
            1,
            Some(false),
        ),
    ];

    // Add up to 2 extra shield stats (e.g. Max Health, Amp Damage, Amp Shot Drain, Nova/Spike/Roid Damage).
    for (attr, bucket) in &eval.external.0 {
        if rows.len() >= 5 {
            break;
        }
        if SHIELD_STATS.iter().any(|(_, a)| a == attr) {
            continue;
        }
        let val = eval.external.fold(attr, 0.0, false);
        let amount = if val.abs() > 1e-6 {
            val
        } else if bucket.scale.abs() > 1e-6 {
            bucket.scale
        } else {
            continue;
        };
        let mod_kind = if val.abs() > 1e-6 { "MT_PostAdd" } else { "MT_Scale" };
        if let Some(row) = format_modifier_stat_row(attr, mod_kind, amount, None)
            && !rows.iter().any(|r| r.key == row.key)
        {
            rows.push(row);
        }
    }

    // Detect elemental immunity / nova / spike element from definition or part names (`UNVERIFIED` hint).
    let element = detect_gear_element(rolled, &eval.activated_slots);
    (rows, element)
}

fn evaluate_grenade_projectile_damage(stats: &StatsData<'_>, rolled: &Rolled, level: i64) -> Option<f64> {
    let def_props = stats.props(&rolled.definition).ok()?;
    let proj_path = def_props
        .at("DefaultProjectileDefinition")
        .as_str()
        .filter(|s| !s.is_empty())?;
    let proj_props = stats.props(proj_path).ok()?;
    let dmg_init = proj_props.at("Damage");
    if !matches!(dmg_init, Pv::Map(_)) {
        return None;
    }
    evaluate_init_at_level(stats, dmg_init, level, &[(PROJECTILE_LEVEL_ATTR.to_string(), level as f64)])
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn build_grenade_stats_and_element(
    stats: &StatsData<'_>,
    rolled: &Rolled,
    eval: &EvaluatedGearEffects,
    rarity_name: &str,
    level: u32,
) -> (Vec<GearStatRow>, Option<String>, Option<String>) {
    let rarity_mult = match rarity_name.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => 1.12,
        "rare" | "blue" => 1.25,
        "epic" | "veryrare" | "very_rare" | "purple" => 1.40,
        "legendary" | "orange" | "seraph" | "pearlescent" => 1.60,
        _ => 1.0,
    };

    // 1. Grenade Damage: projectile base damage (or UNVERIFIED fallback curve) folded with `GrenadeDamage` stack.
    let base_proj_dmg = evaluate_grenade_projectile_damage(stats, rolled, rolled.level)
        .unwrap_or_else(|| 63.28 * pow_f64(1.13, f64::from(level.saturating_sub(1))) * rarity_mult);
    let mut dmg = eval.internal.fold(GRENADE_DAMAGE_ATTR, f32r(base_proj_dmg), false);
    if !dmg.is_finite() || dmg <= 0.0 {
        dmg = base_proj_dmg;
    }

    // 2. Child count (`NumberOfChildProjectiles` slot, e.g. MIRV).
    let child_raw = eval.internal.fold(GRENADE_CHILDREN_ATTR, 0.0, false);
    let children = if child_raw.is_finite() && child_raw > 1.5 {
        Some(child_raw.round() as u32)
    } else {
        None
    };

    // 3. Blast Radius: base `Grenade_DefaultFrag` 500 uu (`WEAPON_PROJECTILES.md` §14, UNVERIFIED) + BlastRadius slot.
    let radius_raw = eval.internal.fold(GRENADE_RADIUS_ATTR, 500.0, false);
    let radius = if radius_raw.is_finite() && radius_raw >= 100.0 {
        radius_raw
    } else {
        420.0
    };

    // 4. Fuse Time: `FuseTime` slot (base 0 + PreAdd; `tools/grenade_mod.py`), falling back to 1.8 s default frag fuse.
    let fuse_slot = eval.internal.fold(GRENADE_FUSE_ATTR, 0.0, false);
    let fuse = if fuse_slot.is_finite() && fuse_slot > 0.05 {
        fuse_slot
    } else if fuse_slot.is_finite()
        && eval
            .activated_slots
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("FuseTime"))
    {
        fuse_slot.max(0.0)
    } else {
        1.8
    };

    let dmg_r = card_round_ceil(dmg as f32);
    let dmg_display = match children {
        Some(n) => format!("{}x{n}", fmt_f(f64::from(dmg_r), 0)),
        None => fmt_f(f64::from(dmg_r), 0),
    };
    let radius_r = card_round_ceil(radius as f32);
    let fuse_r = card_round_half_up(fuse as f32, 1);

    let mut rows = vec![
        GearStatRow::new("damage", "Grenade Damage", dmg_r, dmg_display, 0, Some(true)),
        GearStatRow::new(
            "blastradius",
            "Blast Radius",
            radius_r,
            fmt_f(f64::from(radius_r), 0),
            0,
            Some(true),
        ),
        GearStatRow::new(
            "fusetime",
            "Fuse Time",
            fuse_r,
            fmt_f(f64::from(fuse_r), 1),
            1,
            Some(false),
        ),
    ];

    // Optional extra grenade attribute row (e.g. GrenadeModStatusEffectDamage).
    for (attr, _) in &eval.internal.0 {
        if rows.len() >= 5 {
            break;
        }
        if matches!(
            attr.as_str(),
            GRENADE_DAMAGE_ATTR | GRENADE_RADIUS_ATTR | GRENADE_FUSE_ATTR | GRENADE_CHILDREN_ATTR
        ) || !attr.starts_with(GRENADE_ATTR_PREFIX)
        {
            continue;
        }
        let v = eval.internal.fold(attr, 0.0, false);
        if v.is_finite() && v > 0.5 && attr.to_ascii_lowercase().contains("statuseffectdamage") {
            let r = card_round_ceil(v as f32);
            rows.push(GearStatRow::new(
                "statusdps",
                "Elemental Damage / sec.",
                r,
                fmt_f(f64::from(r), 0),
                0,
                Some(true),
            ));
        }
    }

    let element = detect_gear_element(rolled, &eval.activated_slots);
    let delivery_note = infer_grenade_delivery_summary(rolled, element.as_deref(), children);
    (rows, element, delivery_note)
}

fn detect_gear_element(rolled: &Rolled, activated_slots: &[(String, f64)]) -> Option<String> {
    for (slot_name, _) in activated_slots {
        let lower = slot_name.to_ascii_lowercase();
        if lower == "isincendiary" || lower == "isfire" {
            return Some("fire".to_string());
        }
        if lower == "isshock" {
            return Some("shock".to_string());
        }
        if lower == "iscorrosive" {
            return Some("corrosive".to_string());
        }
        if lower == "isslag" {
            return Some("slag".to_string());
        }
        if lower == "isexplosive" {
            return Some("explosive".to_string());
        }
    }
    for s in &rolled.slots {
        let leaf = short_obj_name(&s.part).to_ascii_lowercase();
        if leaf.contains("incend") || leaf.contains("fire") || leaf.contains("flame") {
            return Some("fire".to_string());
        }
        if leaf.contains("shock") || leaf.contains("tesla") {
            return Some("shock".to_string());
        }
        if leaf.contains("corros") || leaf.contains("acid") {
            return Some("corrosive".to_string());
        }
        if leaf.contains("slag") {
            return Some("slag".to_string());
        }
        if leaf.contains("explos") {
            return Some("explosive".to_string());
        }
    }
    normalize_card_element(short_obj_name(&rolled.definition))
}

fn infer_grenade_delivery_summary(rolled: &Rolled, element: Option<&str>, children: Option<u32>) -> Option<String> {
    let mut parts_text: Vec<String> = Vec::new();
    for s in &rolled.slots {
        let leaf = short_obj_name(&s.part).to_ascii_lowercase();
        let delivery = if leaf.contains("longbow") {
            Some("Longbow")
        } else if leaf.contains("homing") {
            Some("Homing")
        } else if leaf.contains("sticky") {
            Some("Sticky")
        } else if leaf.contains("rubberized") {
            Some("Rubberized")
        } else if leaf.contains("lobbed") {
            Some("Lobbed")
        } else {
            None
        };
        if let Some(d) = delivery
            && !parts_text.iter().any(|x| x == d)
        {
            parts_text.push(d.to_string());
        }
        let payload = if leaf.contains("mirv") {
            Some("MIRV")
        } else if leaf.contains("singularity") {
            Some("Singularity")
        } else if leaf.contains("transfusion") {
            Some("Transfusion")
        } else if leaf.contains("bouncing") || leaf.contains("betty") {
            Some("Bouncing Betty")
        } else if leaf.contains("tesla") {
            Some("Tesla")
        } else if leaf.contains("areaeffect") || leaf.contains("area_affect") || leaf.contains("aoe") {
            Some("Area of Effect")
        } else {
            None
        };
        if let Some(p) = payload
            && !parts_text.iter().any(|x| x == p)
        {
            parts_text.push(p.to_string());
        }
    }
    if let Some(elem) = element {
        let pretty = match elem {
            "fire" => "Incendiary",
            "shock" => "Shock",
            "corrosive" => "Corrosive",
            "slag" => "Slag",
            "explosive" => "Explosive",
            other => other,
        };
        parts_text.push(pretty.to_string());
    }
    if let Some(n) = children {
        parts_text.push(format!("{n} child grenades"));
    }
    (!parts_text.is_empty()).then(|| parts_text.join(" • "))
}

fn build_class_mod_stats(
    stats: &StatsData<'_>,
    rolled: &Rolled,
    eval: &EvaluatedGearEffects,
    rarity_name: &str,
    level: u32,
) -> Vec<GearStatRow> {
    let mut rows: Vec<GearStatRow> = Vec::new();
    let mut skill_rows: Vec<GearStatRow> = Vec::new();

    let is_skill_rank_attr = |attr_lower: &str, slot_lower: &str, mod_kind: &str, is_skill_flag: bool| -> bool {
        if attr_lower.contains("cooldown") || attr_lower.contains("duration") {
            return false;
        }
        if attr_lower.contains("skillgrade") || attr_lower.contains("skill_grade") {
            return true;
        }
        mod_kind != "MT_Scale" && (is_skill_flag || slot_lower.starts_with("skill"))
    };

    // 1. Folded external passive effects (team cooldown, SMG damage, shield capacity, etc.) first so
    //    multi-part / multi-slot external modifiers are always rendered from their combined folded total.
    for (attr, bucket) in &eval.external.0 {
        let lower_attr = attr.to_ascii_lowercase();
        let folded = eval.external.fold(attr, 0.0, false);
        if !folded.is_finite() {
            continue;
        }
        if is_skill_rank_attr(
            &lower_attr,
            "",
            if bucket.scale.abs() > 1e-6 { "MT_Scale" } else { "MT_PostAdd" },
            false,
        ) {
            let bonus = folded.round() as f32;
            if bonus.is_finite() && bonus.abs() >= 1.0 {
                let skill_label = skill_label_from_attr(stats, attr, short_obj_name(attr));
                let key: String = skill_label
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                if !skill_rows.iter().any(|r| r.key == key) {
                    let sign = if bonus >= 0.0 { "+" } else { "" };
                    skill_rows.push(GearStatRow::new(
                        key,
                        format!("{skill_label} Skill"),
                        bonus,
                        format!("{sign}{}", fmt_f(f64::from(bonus), 0)),
                        0,
                        Some(true),
                    ));
                }
            }
            continue;
        }
        let (mod_kind, amount) = if bucket.scale.is_finite() && bucket.scale.abs() > 1e-6 {
            ("MT_Scale", bucket.scale)
        } else if folded.abs() > 1e-6 {
            ("MT_PostAdd", folded)
        } else {
            continue;
        };
        if let Some(row) = format_modifier_stat_row(attr, mod_kind, amount, None)
            && !rows.iter().any(|r| r.key == row.key)
        {
            rows.push(row);
        }
    }

    // 2. Skill bonuses & non-external activated slot effects from `AttributeSlotEffects`
    //    (skipping `is_ext && !is_skill` entries already folded above).
    for (slot_name, attr, mod_kind, amount, is_ext, is_skill) in &eval.activated_effects {
        let lower_attr = attr.to_ascii_lowercase();
        let lower_slot = slot_name.to_ascii_lowercase();
        if is_skill_rank_attr(&lower_attr, &lower_slot, mod_kind, *is_skill) && amount.abs() >= 0.5 {
            let bonus = amount.round() as f32;
            if bonus.is_finite() && bonus.abs() >= 1.0 {
                // Prefer SkillDefinition name from the attribute path or slot name.
                let skill_label = skill_label_from_attr(stats, attr, slot_name);
                let key: String = skill_label
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                if !skill_rows.iter().any(|r| r.key == key) {
                    let sign = if bonus >= 0.0 { "+" } else { "" };
                    skill_rows.push(GearStatRow::new(
                        key,
                        format!("{skill_label} Skill"),
                        bonus,
                        format!("{sign}{}", fmt_f(f64::from(bonus), 0)),
                        0,
                        Some(true),
                    ));
                }
            }
        } else if !(*is_ext && !*is_skill)
            && let Some(row) = format_modifier_stat_row(attr, mod_kind, *amount, None)
            && !rows.iter().any(|r| r.key == row.key)
        {
            rows.push(row);
        }
    }

    // Put passives first (up to 2) followed by up to 3 skill bonuses (max 5 card rows).
    rows.truncate(2);
    for sr in skill_rows {
        if rows.len() >= 5 {
            break;
        }
        rows.push(sr);
    }

    // UNVERIFIED host fallback if a synthetic or runtime-only Class Mod resolved zero effects.
    if rows.is_empty() {
        let pct = (8.0 + f32::from(level.min(80) as u16) * 0.6)
            * match rarity_name.to_ascii_lowercase().as_str() {
                "uncommon" | "green" => 1.15,
                "rare" | "blue" => 1.30,
                "epic" | "veryrare" | "very_rare" | "purple" => 1.45,
                "legendary" | "orange" => 1.65,
                _ => 1.0,
            };
        let r = card_round_half_up(pct, 1);
        let title_hint = short_obj_name(&rolled.definition);
        rows.push(GearStatRow::new(
            "classmodbonus",
            format!("{} Bonus", humanize_identifier(title_hint)),
            r,
            format!("+{}%", fmt_f(f64::from(r), 1)),
            1,
            Some(true),
        ));
    }

    rows
}

fn skill_label_from_attr(stats: &StatsData<'_>, attr_path: &str, fallback_slot: &str) -> String {
    if let Ok(Some(props)) = stats.optional(attr_path) {
        if let Some(name) = props.at("SkillName").as_str().filter(|s| !s.trim().is_empty()) {
            return name.trim().to_string();
        }
        if let Some(skill_obj) = props
            .at("SkillDefinition")
            .as_str()
            .or_else(|| props.at("Skill").as_str())
            .filter(|s| !s.is_empty())
        {
            if let Ok(Some(sp)) = stats.optional(skill_obj)
                && let Some(sname) = sp.at("SkillName").as_str().filter(|s| !s.trim().is_empty())
            {
                return sname.trim().to_string();
            }
            return humanize_identifier(short_obj_name(skill_obj));
        }
    }
    let leaf = short_obj_name(attr_path);
    let cleaned = leaf
        .strip_prefix("SkillGrade_")
        .or_else(|| leaf.strip_prefix("Skill_"))
        .unwrap_or(leaf);
    if !cleaned.is_empty() && !cleaned.eq_ignore_ascii_case("SkillGrade") {
        humanize_identifier(cleaned)
    } else {
        humanize_identifier(fallback_slot)
    }
}

fn build_relic_stats(
    rolled: &Rolled,
    eval: &EvaluatedGearEffects,
    rarity_name: &str,
    level: u32,
) -> Vec<GearStatRow> {
    let mut rows: Vec<GearStatRow> = Vec::new();

    // Folded external effects first so multiple external slots / ExternalAttributeEffects targeting
    // the same attribute emit their combined total rather than a single un-summed slot.
    for (attr, bucket) in &eval.external.0 {
        if rows.len() >= 5 {
            break;
        }
        let (mod_kind, amount) = if bucket.scale.is_finite() && bucket.scale.abs() > 1e-6 {
            ("MT_Scale", bucket.scale)
        } else {
            let v = eval.external.fold(attr, 0.0, false);
            if v.is_finite() && v.abs() > 1e-6 {
                ("MT_PostAdd", v)
            } else {
                continue;
            }
        };
        if let Some(row) = format_modifier_stat_row(attr, mod_kind, amount, None)
            && !rows.iter().any(|r| r.key == row.key)
        {
            rows.push(row);
        }
    }

    for (_slot_name, attr, mod_kind, amount, is_ext, is_skill) in &eval.activated_effects {
        if rows.len() >= 5 {
            break;
        }
        if *is_ext && !*is_skill {
            continue;
        }
        if let Some(row) = format_modifier_stat_row(attr, mod_kind, *amount, None)
            && !rows.iter().any(|r| r.key == row.key)
        {
            rows.push(row);
        }
    }

    // UNVERIFIED host fallback if a synthetic or runtime-only Relic resolved zero effects.
    if rows.is_empty() {
        let pct = (10.0 + f32::from(level.min(80) as u16) * 0.45)
            * match rarity_name.to_ascii_lowercase().as_str() {
                "uncommon" | "green" => 1.15,
                "rare" | "blue" => 1.30,
                "epic" | "veryrare" | "very_rare" | "purple" => 1.45,
                "legendary" | "orange" => 1.60,
                _ => 1.0,
            };
        let r = card_round_half_up(pct, 1);
        let def_label = humanize_identifier(
            short_obj_name(&rolled.definition)
                .strip_prefix("A_")
                .or_else(|| short_obj_name(&rolled.definition).strip_prefix("Artifact_"))
                .unwrap_or_else(|| short_obj_name(&rolled.definition)),
        );
        rows.push(GearStatRow::new(
            "relicbonus",
            format!("{def_label} Bonus"),
            r,
            format!("+{}%", fmt_f(f64::from(r), 1)),
            1,
            Some(true),
        ));
    }

    rows
}

fn build_gear_card_from_rolled(
    kind: GearSlotKind,
    rolled: Rolled,
    data: &RollData,
    holders: &DetMap<String, (PathBuf, i32)>,
    packages: &mut GearPackageCache,
) -> GearCardData {
    let stats_data = StatsData::new(data);
    let level = u32::try_from(rolled.level.clamp(1, 80)).unwrap_or(1);
    let maker = clean_gear_manufacturer_name(kind, data, rolled.manufacturer.as_deref(), &rolled.definition);
    let rarity_name = rarity_name_from_rolled(&rolled);
    let title = build_gear_title(kind, data, &rolled);
    let monetary_value = evaluate_item_monetary_value(kind, &stats_data, &rolled, &rarity_name, level);
    let eval = evaluate_gear_effects_tolerant(&stats_data, &rolled, rolled.level);
    let mut text_lines = extract_item_card_text_lines(&stats_data, &rolled);

    let (stats_rows, element) = match kind {
        GearSlotKind::Shield => build_shield_stats_and_element(&stats_data, &rolled, &eval, &rarity_name, level),
        GearSlotKind::GrenadeMod => {
            let (rows, elem, delivery) =
                build_grenade_stats_and_element(&stats_data, &rolled, &eval, &rarity_name, level);
            if text_lines.is_empty()
                && let Some(summary) = delivery
            {
                let mut plain_text = Vec::new();
                plain_text.push(summary);
                let flavor_text = plain_text.join("; ");
                let visual = extract_gear_visual_spec(kind, &rolled, &maker, &rarity_name, data, holders, packages);
                let grade_index = rolled.grade.map_or(0, |g| i32::try_from(g).unwrap_or(i32::MAX));
                return GearItem::new(
                    0,
                    kind,
                    title,
                    maker,
                    rarity_name,
                    level,
                    monetary_value,
                    rows,
                    Some(flavor_text),
                )
                .with_visual(visual)
                .with_element(elem)
                .with_balance_path(Some(rolled.balance))
                .with_definition_path(Some(rolled.definition))
                .with_grade_index(grade_index);
            }
            (rows, elem)
        }
        GearSlotKind::ClassMod => (
            build_class_mod_stats(&stats_data, &rolled, &eval, &rarity_name, level),
            None,
        ),
        GearSlotKind::Relic => (
            build_relic_stats(&rolled, &eval, &rarity_name, level),
            detect_gear_element(&rolled, &eval.activated_slots),
        ),
    };

    let markup = fun_stats_markup(&text_lines);
    let flavor = if !text_lines.is_empty() {
        Some(
            text_lines
                .drain(..)
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("; "),
        )
    } else {
        None
    };
    let visual = extract_gear_visual_spec(kind, &rolled, &maker, &rarity_name, data, holders, packages);
    let grade_index = rolled.grade.map_or(0, |g| i32::try_from(g).unwrap_or(i32::MAX));

    GearItem::new(
        0,
        kind,
        title,
        maker,
        rarity_name,
        level,
        monetary_value,
        stats_rows,
        flavor,
    )
    .with_visual(visual)
    .with_element(element)
    .with_fun_stats_markup(markup)
    .with_balance_path(Some(rolled.balance))
    .with_definition_path(Some(rolled.definition))
    .with_grade_index(grade_index)
}

/// Lists all discovered non-weapon gear balances (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) and their
/// owning `.upk` package paths under `cooked_or_install` for `scope` (host catalog helper, **UNVERIFIED**).
pub fn list_gear_balances(
    cooked_or_install: &Path,
    scope: GearRegistryScope,
) -> Result<Vec<GearCatalogEntry>, String> {
    if !cooked_or_install.exists() {
        return Err(format!(
            "cooked/install path does not exist: {}",
            cooked_or_install.display()
        ));
    }
    let (census_input, _packages, _notes) = build_gear_census_with_packages(cooked_or_install, scope);
    if census_input.paths.is_empty() {
        return Ok(Vec::new());
    }
    let holders = build_gear_holder_index(&census_input);
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);
    Ok(collect_gear_catalog_entries(&reg, &holders))
}

/// Rolls any single non-weapon gear balance (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`) matching `query`
/// (exact balance path or case-insensitive short-name / substring match) at `level` (`1..=80`) and `seed`
/// from the packages discovered for `scope` (host rolling API, **UNVERIFIED** in the running game).
pub fn roll_gear_balance(
    cooked_or_install: &Path,
    scope: GearRegistryScope,
    query: &str,
    level: u32,
    seed: u64,
) -> Result<GearCardData, String> {
    if query.trim().is_empty() {
        return Err("gear balance query is empty".to_string());
    }
    if !cooked_or_install.exists() {
        return Err(format!(
            "cooked/install path does not exist: {}",
            cooked_or_install.display()
        ));
    }
    let (census_input, mut loaded_packages, _notes) = build_gear_census_with_packages(cooked_or_install, scope);
    if census_input.paths.is_empty() {
        return Err(format!(
            "no .upk gear exports found under {}",
            cooked_or_install.display()
        ));
    }
    let holders = build_gear_holder_index(&census_input);
    let data = RollData::new(&census_input).map_err(|e| format!("failed to initialize RollData: {e}"))?;
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);
    let catalog = collect_gear_catalog_entries(&reg, &holders);
    let entry = resolve_gear_balance_query(&catalog, query)?;

    let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(DEFAULT_GEAR_LEVEL as i32);
    let snap = gear_balance_snapshot(level_i32)
        .map_err(|e| format!("invalid balance snapshot for level {level_i32}: {e}"))?;
    let sys = AttributeSystem::standard().map_err(|e| format!("could not initialize AttributeSystem: {e}"))?;
    let mut attr_world = GearRollAttrWorld::new();
    let obj_path = ObjectPath::parse(&entry.balance_path)
        .map_err(|e| format!("invalid balance object path {}: {e}", entry.balance_path))?;

    let seed_u32 = gear_roll_seed(seed, entry.kind.index(), 0);
    let mut rng = CrtRand::new(seed_u32);
    let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
    let rolled = match roll(&reg, &obj_path, &mut cx) {
        Ok(RollResult::Item(item)) => *item,
        Ok(RollResult::NotRollable(nr)) => {
            return Err(format!(
                "gear balance {} is not rollable at level {level_i32}: {} ({})",
                entry.balance_path, nr.reason, nr.detail
            ));
        }
        Ok(other) => {
            return Err(format!(
                "gear balance {} returned unsupported roll outcome: {other:?}",
                entry.balance_path
            ));
        }
        Err(e) => {
            return Err(format!("rolling gear balance {} failed: {e}", entry.balance_path));
        }
    };

    let Some(rolled_kind) = gear_slot_kind_from_registry_kind(&rolled.kind) else {
        return Err(format!(
            "balance {} rolled non-gear kind {:?}",
            entry.balance_path, rolled.kind
        ));
    };

    Ok(build_gear_card_from_rolled(
        rolled_kind,
        rolled,
        &data,
        &holders,
        &mut loaded_packages,
    ))
}

fn balance_has_part_slots(record: &Pv) -> bool {
    record.at("variants").items().iter().any(|v| {
        matches!(v.at("slots"), Pv::Map(m) if !m.is_empty())
    })
}

fn class_mod_fallback_mesh_for_def(def_path: &str, data: &RollData) -> Option<&'static str> {
    let mut hint = def_path.to_ascii_lowercase();
    if let Some(props) = data.get(def_path)
        && let Some(req) = props.at("RequiredPlayerClass").as_str()
    {
        hint.push(' ');
        hint.push_str(&req.to_ascii_lowercase());
    }
    if hint.contains("siren") {
        Some(SIREN_CLASSMOD_MESH)
    } else if hint.contains("soldier") {
        Some("Item_ClassMods.Meshes.SoldierClassmod01")
    } else if hint.contains("assassin") {
        Some("Item_ClassMods.Meshes.AssassinClassmod01")
    } else if hint.contains("mercenary") {
        Some("Item_ClassMods.Meshes.MercenaryClassmod01")
    } else if hint.contains("mechromancer") {
        Some("Item_ClassMods.Meshes.MechromancerClassmod01")
    } else if hint.contains("psycho") {
        Some("Item_ClassMods.Meshes.PsychoClassmod01")
    } else {
        None
    }
}

fn is_siren_class_mod_definition(def_path: &str, data: &RollData) -> bool {
    if def_path.to_ascii_lowercase().contains("siren") {
        return true;
    }
    if let Some(props) = data.get(def_path)
        && let Some(req) = props.at("RequiredPlayerClass").as_str()
        && req.to_ascii_lowercase().contains("siren")
    {
        return true;
    }
    false
}

fn is_siren_class_mod_balance(path: &str, record: &Pv, data: &RollData) -> bool {
    if path.to_ascii_lowercase().contains("siren") {
        return true;
    }
    for def_pv in record
        .at("class_mod_definitions")
        .items()
        .iter()
        .chain(record.at("definitions").items())
    {
        if let Some(def_path) = def_pv.as_str()
            && is_siren_class_mod_definition(def_path, data)
        {
            return true;
        }
    }
    false
}

fn is_preferred_starter_gear_balance(kind: GearSlotKind, path: &str, record: &Pv, data: &RollData) -> bool {
    if !balance_has_part_slots(record) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("enemy")
        || lower.contains("mission")
        || lower.contains("test")
        || lower.contains("debug")
        || lower.contains("vehicle")
        || lower.contains("turret")
        || lower.contains("raid")
    {
        return false;
    }
    if kind == GearSlotKind::ClassMod {
        return is_siren_class_mod_balance(path, record, data);
    }
    true
}

/// Rolls Maya's complete starter non-weapon gear set (`1 Shield`, `1 Grenade Mod`, `1 Siren Class Mod`, `1 Relic`,
/// plus `2` spare backup backpack gear items: 1 spare Shield + 1 spare Grenade Mod) from installed packages using
/// the `Startup.upk` fast path (`GearRegistryScope::BaseStartupOnly`).
///
/// Falls back gracefully per category to the existing starter presets (`starter_siren_gear`,
/// `make_starter_backup_shield`, `make_starter_backup_grenade`) if packages are absent or a category cannot roll
/// at `level` (host starter-gear policy, **UNVERIFIED** in the running game).
pub fn roll_starter_gear_loadout(
    cooked_or_install: &Path,
    seed: u64,
    level: u32,
) -> (RolledStarterGear, Vec<String>) {
    let lvl = level.clamp(1, 80);
    let fallback = RolledStarterGear::fallback_starter(lvl);
    let mut notes: Vec<String> = Vec::new();

    if !cooked_or_install.exists() {
        notes.push(format!(
            "gear package path does not exist ({}); using fallback starter gear",
            cooked_or_install.display()
        ));
        return (fallback, notes);
    }

    let (census_input, mut loaded_packages, mut scan_notes) =
        build_gear_census_with_packages(cooked_or_install, GearRegistryScope::BaseStartupOnly);
    notes.append(&mut scan_notes);

    if census_input.paths.is_empty() {
        notes.push(format!(
            "no .upk gear exports found under {}; using fallback starter gear",
            cooked_or_install.display()
        ));
        return (fallback, notes);
    }

    let holders = build_gear_holder_index(&census_input);
    let Ok(data) = RollData::new(&census_input) else {
        notes.push("could not initialize RollData for gear rolling; using fallback starter gear".to_string());
        return (fallback, notes);
    };
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);

    let level_i32 = i32::try_from(lvl).unwrap_or(DEFAULT_GEAR_LEVEL as i32);
    let Ok(snap) = gear_balance_snapshot(level_i32) else {
        notes.push(format!(
            "invalid balance snapshot for level {level_i32}; using fallback starter gear"
        ));
        return (fallback, notes);
    };
    let Ok(sys) = AttributeSystem::standard() else {
        notes.push("could not initialize AttributeSystem for gear rolling; using fallback starter gear".to_string());
        return (fallback, notes);
    };

    // Group candidate balances per GearSlotKind, keeping preferred regular / Siren balances strictly
    // separate from fallbacks so non-Siren or enemy/mission balances are only tried if no preferred
    // balance rolls cleanly.
    let mut preferred_by_kind: DetMap<GearSlotKind, Vec<String>> = DetMap::new();
    let mut fallback_by_kind: DetMap<GearSlotKind, Vec<String>> = DetMap::new();
    if let Pv::Map(balances) = reg.tree().at("balances") {
        for (path, record) in balances {
            let Some(kind) = record
                .at("kind")
                .as_str()
                .and_then(gear_slot_kind_from_registry_kind)
            else {
                continue;
            };
            if is_preferred_starter_gear_balance(kind, path, record, &data) {
                preferred_by_kind.entry(kind).or_default().push(path.clone());
            } else if balance_has_part_slots(record) {
                fallback_by_kind.entry(kind).or_default().push(path.clone());
            }
        }
    }
    for kind in GearSlotKind::ALL {
        preferred_by_kind.entry(kind).or_default().sort();
        fallback_by_kind.entry(kind).or_default().sort();
    }

    let mut attr_world = GearRollAttrWorld::new();
    let mut roll_one_of_kind = |kind: GearSlotKind,
                                slot_salt: usize,
                                avoid_balance: Option<&str>|
     -> Option<GearCardData> {
        let preferred = preferred_by_kind.get(&kind).map(Vec::as_slice).unwrap_or(&[]);
        let fallback = fallback_by_kind.get(&kind).map(Vec::as_slice).unwrap_or(&[]);

        for (pass_idx, (candidates, require_siren_def)) in [
            (preferred, kind == GearSlotKind::ClassMod),
            (fallback, false),
        ]
        .into_iter()
        .enumerate()
        {
            if candidates.is_empty() {
                continue;
            }
            let start = (mix_u64(
                seed ^ ((slot_salt as u64).wrapping_mul(0x9E37_79B9)) ^ ((pass_idx as u64) << 32),
            ) as usize)
                % candidates.len();
            let max_attempts = candidates.len().min(24);
            for attempt in 0..max_attempts {
                let bal_path = &candidates[(start + attempt) % candidates.len()];
                if candidates.len() > 1
                    && attempt + 1 < max_attempts
                    && avoid_balance.is_some_and(|avoid| avoid.eq_ignore_ascii_case(bal_path))
                {
                    continue;
                }
                let Ok(obj_path) = ObjectPath::parse(bal_path) else {
                    continue;
                };
                let seed_u32 = gear_roll_seed(seed, slot_salt, attempt + pass_idx * 64);
                let mut rng = CrtRand::new(seed_u32);
                let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
                let mut cx =
                    RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
                let rolled = match roll(&reg, &obj_path, &mut cx) {
                    Ok(RollResult::Item(item))
                        if gear_slot_kind_from_registry_kind(&item.kind) == Some(kind) =>
                    {
                        *item
                    }
                    _ => continue,
                };
                if require_siren_def && !is_siren_class_mod_definition(&rolled.definition, &data) {
                    continue;
                }
                return Some(build_gear_card_from_rolled(
                    kind,
                    rolled,
                    &data,
                    &holders,
                    &mut loaded_packages,
                ));
            }
        }
        None
    };

    let mut dummy_id = 0u64;
    let starter_defaults = starter_siren_gear(lvl, &mut dummy_id);
    let equipped: [GearItem; 4] = std::array::from_fn(|idx| {
        let kind = GearSlotKind::ALL[idx];
        match roll_one_of_kind(kind, idx, None) {
            Some(rolled) => rolled,
            None => {
                notes.push(format!(
                    "no rollable {} balance found at level {lvl}; using fallback starter preset",
                    kind.label()
                ));
                let mut fb = starter_defaults[idx].clone();
                fb.id = 0;
                fb
            }
        }
    });

    let equipped_shield_bal = equipped[GearSlotKind::Shield.index()].balance_path.clone();
    let equipped_grenade_bal = equipped[GearSlotKind::GrenadeMod.index()].balance_path.clone();

    let spare_shield = match roll_one_of_kind(GearSlotKind::Shield, 4, equipped_shield_bal.as_deref()) {
        Some(rolled) => rolled,
        None => {
            notes.push(format!(
                "no rollable spare Shield found at level {lvl}; using fallback backup shield"
            ));
            make_starter_backup_shield(lvl, 0)
        }
    };
    let spare_grenade = match roll_one_of_kind(GearSlotKind::GrenadeMod, 5, equipped_grenade_bal.as_deref()) {
        Some(rolled) => rolled,
        None => {
            notes.push(format!(
                "no rollable spare Grenade Mod found at level {lvl}; using fallback backup grenade"
            ));
            make_starter_backup_grenade(lvl, 0)
        }
    };

    (
        RolledStarterGear::new(equipped, vec![spare_shield, spare_grenade]),
        notes,
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Multi-Part 3D Deployed Action-Skill Render Descriptors (Lane WC-2, UNVERIFIED clean-room stand-ins)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum aim elevation magnitude (radians, ~71.6 deg) applied to articulated deployed action-skill
/// heads, barrels, and props (`UNVERIFIED` host guardrail).
pub const DEPLOYED_SKILL_MAX_AIM_PITCH_RAD: f32 = 1.25;

/// Deployed or active Vault Hunter Action Skill visual archetype rendered in 3D world space
/// (`UNVERIFIED` clean-room host stand-in; lane WC-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeployedSkillKind {
    /// Axton (Commando) Sabre Turret: grounded tripod legs, armored pedestal, rotating twin-barrel
    /// head aimed by `yaw_rad`/`aim_pitch_rad`, muzzle-flash glow, and optional Phalanx Shield dome
    /// and shoulder rocket pods.
    SabreTurret,
    /// Zer0 (Assassin) Decepti0n Holographic Decoy: grounding hologram emitter disc + flickering
    /// cyan upright assassin silhouette with sweeping `sin_f64` scanline pulses.
    HolographicDecoy,
    /// Gaige (Mechromancer) Deathtrap companion: smoothly hovering robotic torso, oscillating
    /// thruster jets, articulated claw arms, and glowing crimson/amber optic eye.
    Deathtrap,
    /// Salvador (Gunzerker) off-hand Gunzerk compact solid firearm prop silhouette.
    OffHandGunzerk,
    /// Krieg (Psycho) Buzz Axe Rampage compact solid motorized buzz-axe prop with spinning sawblade.
    BuzzAxe,
}

impl DeployedSkillKind {
    /// Every deployed/active action-skill visual archetype handled by [`build_deployed_skill_render_parts`].
    pub const ALL: [Self; 5] = [
        Self::SabreTurret,
        Self::HolographicDecoy,
        Self::Deathtrap,
        Self::OffHandGunzerk,
        Self::BuzzAxe,
    ];

    /// Maps a combat [`ActionSkillArchetype`] into its corresponding 3D deployed-skill visual archetype
    /// (`None` for Maya's `Phaselock`, which renders through `vfx.rs`'s dedicated 3D Phaselock vortex).
    pub const fn from_action_skill_archetype(archetype: ActionSkillArchetype) -> Option<Self> {
        match archetype {
            ActionSkillArchetype::DeployTurret => Some(Self::SabreTurret),
            ActionSkillArchetype::StealthDecoy => Some(Self::HolographicDecoy),
            ActionSkillArchetype::SummonCompanion => Some(Self::Deathtrap),
            ActionSkillArchetype::DualWield => Some(Self::OffHandGunzerk),
            ActionSkillArchetype::MeleeRampage => Some(Self::BuzzAxe),
            ActionSkillArchetype::Phaselock => None,
        }
    }

    /// Human-readable label for diagnostics and HUD/scene debug tooling.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SabreTurret => "Sabre Turret",
            Self::HolographicDecoy => "Holographic Decoy",
            Self::Deathtrap => "Deathtrap",
            Self::OffHandGunzerk => "Off-Hand Gunzerk",
            Self::BuzzAxe => "Buzz Axe",
        }
    }

    /// Returns cooked UE3 package & skeletal/static mesh lookup hints for this action-skill archetype
    /// (`UNVERIFIED` candidates for future cooked-mesh loading; zero hardcoded export indices).
    pub const fn asset_hint(self) -> DeployedSkillAssetHint {
        deployed_skill_asset_hint(self)
    }
}

/// Cooked UE3 package & skeletal/static mesh lookup hints for one [`DeployedSkillKind`]
/// (**UNVERIFIED** — package names follow `ow_assets::skeletal_lods::vault_hunter_podium_spec` and
/// `ow_assets::skill_tree`; non-body skill mesh/material names remain unconfirmed candidates until
/// verified against an installed Borderlands 2 package set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeployedSkillAssetHint {
    pub kind: DeployedSkillKind,
    /// Installed `.upk` package candidates holding this Vault Hunter's streaming assets.
    pub package_hints: &'static [&'static str],
    /// Candidate UE3 `SkeletalMesh` export paths/leaf names for future cooked-mesh loading (`UNVERIFIED`).
    pub skeletal_mesh_hints: &'static [&'static str],
    /// Candidate UE3 `StaticMesh` export paths/leaf names for auxiliary parts (`UNVERIFIED`).
    pub static_mesh_hints: &'static [&'static str],
    /// Candidate UE3 `MaterialInstanceConstant` / `Material` hints (`UNVERIFIED`).
    pub material_hints: &'static [&'static str],
    /// True when this archetype lives in a DLC Vault Hunter streaming package (`Tulip` / `Lilac`).
    pub is_dlc: bool,
}

/// Returns cooked UE3 skeletal/static mesh asset hints for `kind` so future cooked-mesh loading
/// slots straight into `play/drawer.rs` (**UNVERIFIED** runtime parity; never ships game assets).
pub const fn deployed_skill_asset_hint(kind: DeployedSkillKind) -> DeployedSkillAssetHint {
    match kind {
        DeployedSkillKind::SabreTurret => DeployedSkillAssetHint {
            kind,
            package_hints: &["GD_Soldier_Streaming_SF.upk"],
            skeletal_mesh_hints: &[
                "Char_ScorpioTurret.Mesh.Skel_ScorpioTurret",
                "Skel_ScorpioTurret",
            ],
            static_mesh_hints: &[],
            material_hints: &["Char_ScorpioTurret.Materials.Mati_ScorpioTurret"],
            is_dlc: false,
        },
        DeployedSkillKind::HolographicDecoy => DeployedSkillAssetHint {
            kind,
            package_hints: &[
                "GD_Assassin_Streaming_SF.upk",
                "CD_Assassin_Head_Default_SF.upk",
            ],
            skeletal_mesh_hints: &[
                "Char_Assassin.Mesh.Skel_AssassinBody",
                "CD_Heads_Assassin_MainGame.Skel_Zero000",
            ],
            static_mesh_hints: &[],
            material_hints: &["Char_Assassin.Materials.Mat_HoloDecoy"],
            is_dlc: false,
        },
        DeployedSkillKind::Deathtrap => DeployedSkillAssetHint {
            kind,
            package_hints: &[
                "GD_Tulip_Mechro_Streaming_SF.upk",
                "DLC/Tulip/Compat/Content/GD_Tulip_Mechro_Streaming_SF.upk",
            ],
            skeletal_mesh_hints: &[
                "Tulip_Char_DeathTrap.Mesh.Skel_DeathTrap",
                "Skel_DeathTrap",
            ],
            static_mesh_hints: &[],
            material_hints: &["Tulip_Char_DeathTrap.Materials.Mati_DeathTrap"],
            is_dlc: true,
        },
        DeployedSkillKind::OffHandGunzerk => DeployedSkillAssetHint {
            kind,
            package_hints: &["GD_Mercenary_Streaming_SF.upk", STARTUP_PACKAGE],
            skeletal_mesh_hints: &["Char_Merc.Mesh.Char_MercBody"],
            static_mesh_hints: &[],
            material_hints: &[],
            is_dlc: false,
        },
        DeployedSkillKind::BuzzAxe => DeployedSkillAssetHint {
            kind,
            package_hints: &[
                "GD_Lilac_Psycho_Streaming_SF.upk",
                "DLC/Lilac/Compat/Content/GD_Lilac_Psycho_Streaming_SF.upk",
            ],
            skeletal_mesh_hints: &[
                "Lilac_Weap_BuzzAxe.Mesh.Skel_BuzzAxe",
                "Skel_BuzzAxe",
                "Lilac_Char_Psycho.Mesh.Skel_PsychoBody",
            ],
            static_mesh_hints: &["Lilac_Weap_BuzzAxe.Meshes.BuzzAxe_Blade"],
            material_hints: &["Lilac_Weap_BuzzAxe.Materials.Mati_BuzzAxe"],
            is_dlc: true,
        },
    }
}

/// Procedural 3D solid primitive shape used by [`DeployedSkillRenderPart`]
/// (**UNVERIFIED** clean-room host stand-in).
///
/// Every primitive occupies the canonical `[-1.0, 1.0]^3` local cube before [`DeployedSkillRenderPart::world_transform`]
/// scales by `half_extents`, rotates by `local_axes`, and translates to `world_center`:
/// - `Box`: solid oriented box covering `[-hx..hx, -hy..hy, -hz..hz]`.
/// - `Cylinder`: solid cylinder with axis along local `+Z`, radii `(hx, hy)`, half-height `hz`.
/// - `Sphere`: solid ellipsoid with semi-axes `(hx, hy, hz)`.
/// - `DomeShell`: translucent hemisphere/energy dome shell aligned around local `+Z` (e.g., Phalanx Shield).
/// - `Disc`: flat circular disc / emitter plate / sawblade lying in the local `XY` plane (normal `+Z`).
/// - `Cone`: tapered nozzle / jet plume / muzzle-flash cone aligned along local `+Z` (base at `-1`, apex at `+1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeployedSkillPrimitive {
    Box,
    Cylinder,
    Sphere,
    DomeShell,
    Disc,
    Cone,
}

/// Optional visual upgrades toggled on deployed action skills (e.g. Axton's Phalanx Shield dome and
/// Scorched Earth rocket pods; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeployedSkillVisualOptions {
    /// When `true` on [`DeployedSkillKind::SabreTurret`], adds a glowing translucent Phalanx Shield
    /// dome shell and grounded perimeter emitter ring around the turret.
    pub sabre_shield_dome: bool,
    /// When `true` on [`DeployedSkillKind::SabreTurret`], mounts twin articulated shoulder rocket pods
    /// flanking the rotating turret housing.
    pub sabre_rocket_pods: bool,
}

impl DeployedSkillVisualOptions {
    /// Sabre Turret preset with both Phalanx Shield dome and twin shoulder rocket pods enabled.
    pub const fn sabre_full_kit() -> Self {
        Self {
            sabre_shield_dome: true,
            sabre_rocket_pods: true,
        }
    }

    pub const fn with_sabre_shield_dome(mut self, enabled: bool) -> Self {
        self.sabre_shield_dome = enabled;
        self
    }

    pub const fn with_sabre_rocket_pods(mut self, enabled: bool) -> Self {
        self.sabre_rocket_pods = enabled;
        self
    }
}

/// One 3D solid or emissive sub-part descriptor of a deployed Vault Hunter action skill
/// (**UNVERIFIED** clean-room host geometry; UE3 left-handed Z-up world units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeployedSkillRenderPart {
    /// Stable semantic sub-part name (e.g. `"tripod_leg_0"`, `"barrel_left"`, `"deathtrap_optic_eye"`).
    pub part_name: &'static str,
    /// Canonical primitive shape instanced through [`Self::world_transform`].
    pub primitive: DeployedSkillPrimitive,
    /// World-space center in UE3 Unreal units (`+X` forward, `+Y` right, `+Z` up).
    pub world_center: [f32; 3],
    /// Positive local half-extents `[hx, hy, hz]` in UE3 Unreal units.
    pub half_extents: [f32; 3],
    /// Orthonormal world-space local basis `[axis_x, axis_y, axis_z]` (`det = +1`).
    pub local_axes: [[f32; 3]; 3],
    /// Column-major 4x4 model matrix mapping canonical `[-1, 1]^3` primitive coordinates to world uu.
    pub world_transform: Mat4,
    /// Linear RGB base albedo tint in `0.0..=1.0`.
    pub base_color: [f32; 3],
    /// HDR linear RGB emissive glow (`>= 0.0`) for optics, muzzle flashes, holograms, shields, and jets.
    pub emissive_color: [f32; 3],
    /// Surface opacity in `0.0..=1.0` (`1.0` for opaque armor/metal, `< 1.0` for energy/hologram parts).
    pub opacity: f32,
    /// Metallic sheen hint in `0.0..=1.0`.
    pub metallic: f32,
    /// True when the renderer should draw this part with additive blending (energy domes, scanlines, plumes).
    pub additive: bool,
}

impl DeployedSkillRenderPart {
    /// True when every transform entry, extent, basis vector, and colour component is finite and in range.
    pub fn is_finite(&self) -> bool {
        self.world_center.iter().all(|c| c.is_finite())
            && self.half_extents.iter().all(|c| c.is_finite() && *c > 0.0)
            && self
                .local_axes
                .iter()
                .all(|axis| axis.iter().all(|c| c.is_finite()))
            && self.world_transform.is_finite()
            && self.base_color.iter().all(|c| c.is_finite() && *c >= 0.0)
            && self.emissive_color.iter().all(|c| c.is_finite() && *c >= 0.0)
            && self.opacity.is_finite()
            && (0.0..=1.0).contains(&self.opacity)
            && self.metallic.is_finite()
            && (0.0..=1.0).contains(&self.metallic)
    }

    /// Maps a local point in canonical `[-1, 1]^3` primitive space into world UE3 coordinates.
    pub fn world_point(&self, local_unit: [f32; 3]) -> [f32; 3] {
        let p = self
            .world_transform
            .apply([local_unit[0], local_unit[1], local_unit[2], 1.0]);
        [p[0], p[1], p[2]]
    }

    /// Tight analytical world-space axis-aligned bounding box `(min, max)` of this oriented part.
    pub fn world_aabb(&self) -> ([f32; 3], [f32; 3]) {
        let mut mn = [0.0f32; 3];
        let mut mx = [0.0f32; 3];
        for axis in 0..3 {
            let reach = self.local_axes[0][axis].abs() * self.half_extents[0]
                + self.local_axes[1][axis].abs() * self.half_extents[1]
                + self.local_axes[2][axis].abs() * self.half_extents[2];
            mn[axis] = self.world_center[axis] - reach;
            mx[axis] = self.world_center[axis] + reach;
        }
        (mn, mx)
    }
}

/// Computes the combined world-space AABB `(min, max)` covering all finite parts in `parts`
/// (`None` when `parts` is empty).
pub fn deployed_skill_bounds(parts: &[DeployedSkillRenderPart]) -> Option<([f32; 3], [f32; 3])> {
    let mut mn = [f32::INFINITY; 3];
    let mut mx = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for part in parts {
        if !part.is_finite() {
            continue;
        }
        let (p_min, p_max) = part.world_aabb();
        for axis in 0..3 {
            mn[axis] = mn[axis].min(p_min[axis]);
            mx[axis] = mx[axis].max(p_max[axis]);
        }
        any = true;
    }
    any.then_some((mn, mx))
}

fn dsv_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn dsv_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dsv_scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn dsv_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dsv_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dsv_len(v: [f64; 3]) -> f64 {
    sqrt_f64(dsv_dot(v, v))
}

fn dsv_norm(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let len = dsv_len(v);
    if len.is_finite() && len > 1e-8 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

/// Builds a right-handed orthonormal basis `[x, y, z]` (`x × y = z`) whose `+Z` axis points along `z_dir`.
fn dsv_basis_from_z(z_dir: [f64; 3], ref_hint: [f64; 3]) -> [[f64; 3]; 3] {
    let z = dsv_norm(z_dir, [0.0, 0.0, 1.0]);
    let hint = if dsv_dot(z, ref_hint).abs() > 0.95 {
        if z[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        }
    } else {
        ref_hint
    };
    let x = dsv_norm(dsv_cross(hint, z), [1.0, 0.0, 0.0]);
    let y = dsv_norm(dsv_cross(z, x), [0.0, 1.0, 0.0]);
    [x, y, z]
}

fn dsv_offset(origin: [f64; 3], basis: [[f64; 3]; 3], local: [f64; 3]) -> [f64; 3] {
    [
        origin[0] + basis[0][0] * local[0] + basis[1][0] * local[1] + basis[2][0] * local[2],
        origin[1] + basis[0][1] * local[0] + basis[1][1] * local[1] + basis[2][1] * local[2],
        origin[2] + basis[0][2] * local[0] + basis[1][2] * local[1] + basis[2][2] * local[2],
    ]
}

#[derive(Clone, Copy)]
struct PartMaterial {
    base: [f32; 3],
    emissive: [f32; 3],
    opacity: f32,
    metallic: f32,
    additive: bool,
}

impl PartMaterial {
    const fn solid(base: [f32; 3], metallic: f32) -> Self {
        Self {
            base,
            emissive: [0.0, 0.0, 0.0],
            opacity: 1.0,
            metallic,
            additive: false,
        }
    }

    const fn lit(base: [f32; 3], emissive: [f32; 3], metallic: f32) -> Self {
        Self {
            base,
            emissive,
            opacity: 1.0,
            metallic,
            additive: false,
        }
    }

    const fn glow(base: [f32; 3], emissive: [f32; 3], opacity: f32) -> Self {
        Self {
            base,
            emissive,
            opacity,
            metallic: 0.0,
            additive: true,
        }
    }
}

struct PartSpec {
    name: &'static str,
    primitive: DeployedSkillPrimitive,
    center: [f64; 3],
    half_extents: [f64; 3],
    basis: [[f64; 3]; 3],
    material: PartMaterial,
}

fn make_deployed_part(spec: PartSpec) -> DeployedSkillRenderPart {
    let clean_f = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { lo };
    let hx = spec.half_extents[0].max(0.1) as f32;
    let hy = spec.half_extents[1].max(0.1) as f32;
    let hz = spec.half_extents[2].max(0.1) as f32;
    let ax = [spec.basis[0][0] as f32, spec.basis[0][1] as f32, spec.basis[0][2] as f32];
    let ay = [spec.basis[1][0] as f32, spec.basis[1][1] as f32, spec.basis[1][2] as f32];
    let az = [spec.basis[2][0] as f32, spec.basis[2][1] as f32, spec.basis[2][2] as f32];
    let wc = [spec.center[0] as f32, spec.center[1] as f32, spec.center[2] as f32];
    let world_transform = Mat4 {
        cols: [
            [ax[0] * hx, ax[1] * hx, ax[2] * hx, 0.0],
            [ay[0] * hy, ay[1] * hy, ay[2] * hy, 0.0],
            [az[0] * hz, az[1] * hz, az[2] * hz, 0.0],
            [wc[0], wc[1], wc[2], 1.0],
        ],
    };
    let mat = spec.material;
    DeployedSkillRenderPart {
        part_name: spec.name,
        primitive: spec.primitive,
        world_center: wc,
        half_extents: [hx, hy, hz],
        local_axes: [ax, ay, az],
        world_transform,
        base_color: [
            clean_f(mat.base[0], 0.0, 1.0),
            clean_f(mat.base[1], 0.0, 1.0),
            clean_f(mat.base[2], 0.0, 1.0),
        ],
        emissive_color: [
            clean_f(mat.emissive[0], 0.0, 16.0),
            clean_f(mat.emissive[1], 0.0, 16.0),
            clean_f(mat.emissive[2], 0.0, 16.0),
        ],
        opacity: clean_f(mat.opacity, 0.0, 1.0),
        metallic: clean_f(mat.metallic, 0.0, 1.0),
        additive: mat.additive,
    }
}

/// Builds clean, self-contained 3D multi-part solid & emissive render descriptors for a deployed or
/// active Vault Hunter Action Skill (`SabreTurret`, `HolographicDecoy`, `Deathtrap`, `OffHandGunzerk`,
/// `BuzzAxe`; **UNVERIFIED** clean-room host geometry).
///
/// - Returns an empty `Vec` if `world_pos` contains any non-finite coordinate.
/// - Non-finite `yaw_rad`, `aim_pitch_rad`, `age_s`, or `firing_flash` are sanitized cleanly to `0.0`.
/// - `aim_pitch_rad` is clamped to `[-DEPLOYED_SKILL_MAX_AIM_PITCH_RAD, DEPLOYED_SKILL_MAX_AIM_PITCH_RAD]`.
/// - `firing_flash` is clamped to `0.0..=1.0`.
pub fn build_deployed_skill_render_parts(
    kind: DeployedSkillKind,
    world_pos: [f32; 3],
    yaw_rad: f32,
    aim_pitch_rad: f32,
    age_s: f32,
    firing_flash: f32,
) -> Vec<DeployedSkillRenderPart> {
    build_deployed_skill_render_parts_with_options(
        kind,
        world_pos,
        yaw_rad,
        aim_pitch_rad,
        age_s,
        firing_flash,
        DeployedSkillVisualOptions::default(),
    )
}

/// Builds 3D multi-part solid & emissive render descriptors for a deployed Action Skill with
/// optional skill-tree visual attachments (e.g. Sabre Turret Phalanx Shield dome & shoulder rocket pods;
/// **UNVERIFIED** clean-room host stand-in).
pub fn build_deployed_skill_render_parts_with_options(
    kind: DeployedSkillKind,
    world_pos: [f32; 3],
    yaw_rad: f32,
    aim_pitch_rad: f32,
    age_s: f32,
    firing_flash: f32,
    options: DeployedSkillVisualOptions,
) -> Vec<DeployedSkillRenderPart> {
    if !world_pos.iter().all(|c| c.is_finite()) {
        return Vec::new();
    }
    let origin = [
        f64::from(world_pos[0]),
        f64::from(world_pos[1]),
        f64::from(world_pos[2]),
    ];
    let yaw = if yaw_rad.is_finite() {
        f64::from(yaw_rad).rem_euclid(std::f64::consts::TAU)
    } else {
        0.0
    };
    let pitch = if aim_pitch_rad.is_finite() {
        f64::from(
            aim_pitch_rad.clamp(
                -DEPLOYED_SKILL_MAX_AIM_PITCH_RAD,
                DEPLOYED_SKILL_MAX_AIM_PITCH_RAD,
            ),
        )
    } else {
        0.0
    };
    let age = if age_s.is_finite() && age_s >= 0.0 {
        f64::from(age_s)
    } else {
        0.0
    };
    let flash = if firing_flash.is_finite() {
        firing_flash.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let cy = cos_f64(yaw);
    let sy = sin_f64(yaw);
    let cp = cos_f64(pitch);
    let sp = sin_f64(pitch);

    let fwd_xy = [cy, sy, 0.0];
    let right_xy = [-sy, cy, 0.0];
    let up_world = [0.0, 0.0, 1.0];
    let yaw_basis = [fwd_xy, right_xy, up_world];

    let aim_fwd = [cy * cp, sy * cp, sp];
    let aim_right = right_xy;
    let aim_up = [-cy * sp, -sy * sp, cp];
    let aim_basis = [aim_fwd, aim_right, aim_up];
    // Orthonormal barrel/cone basis whose local `+Z` aligns with `aim_fwd` (`(-aim_up) × aim_right = aim_fwd`).
    let barrel_basis = [dsv_scale(aim_up, -1.0), aim_right, aim_fwd];

    match kind {
        DeployedSkillKind::SabreTurret => build_sabre_turret_parts(
            origin,
            yaw,
            age,
            flash,
            yaw_basis,
            aim_basis,
            barrel_basis,
            options,
        ),
        DeployedSkillKind::HolographicDecoy => {
            build_holographic_decoy_parts(origin, age, flash, yaw_basis, aim_basis)
        }
        DeployedSkillKind::Deathtrap => {
            build_deathtrap_parts(origin, age, flash, yaw_basis, aim_basis, barrel_basis)
        }
        DeployedSkillKind::OffHandGunzerk => {
            build_offhand_gunzerk_parts(origin, age, flash, aim_basis, barrel_basis)
        }
        DeployedSkillKind::BuzzAxe => build_buzz_axe_parts(origin, age, flash, aim_basis),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sabre_turret_parts(
    origin: [f64; 3],
    yaw: f64,
    age: f64,
    flash: f32,
    yaw_basis: [[f64; 3]; 3],
    aim_basis: [[f64; 3]; 3],
    barrel_basis: [[f64; 3]; 3],
    options: DeployedSkillVisualOptions,
) -> Vec<DeployedSkillRenderPart> {
    let mut parts = Vec::with_capacity(19);
    let armor_olive = [0.24, 0.28, 0.21];
    let gunmetal = [0.16, 0.18, 0.21];
    let trim_khaki = [0.42, 0.37, 0.24];

    // 1. Grounded tripod legs + foot pads (fixed to ground, 120 deg apart).
    let leg_names = ["tripod_leg_0", "tripod_leg_1", "tripod_leg_2"];
    let foot_names = ["tripod_foot_0", "tripod_foot_1", "tripod_foot_2"];
    let hub_top = dsv_add(origin, [0.0, 0.0, 28.0]);
    for i in 0..3 {
        let angle = yaw + (i as f64) * (std::f64::consts::TAU / 3.0) + std::f64::consts::FRAC_PI_3;
        let leg_dir_xy = [cos_f64(angle), sin_f64(angle), 0.0];
        let foot_pos = dsv_add(origin, [leg_dir_xy[0] * 31.0, leg_dir_xy[1] * 31.0, 2.0]);
        let strut_vec = dsv_sub(hub_top, foot_pos);
        let strut_len = dsv_len(strut_vec);
        let strut_center = dsv_scale(dsv_add(hub_top, foot_pos), 0.5);
        let strut_basis = dsv_basis_from_z(strut_vec, [0.0, 0.0, 1.0]);
        parts.push(make_deployed_part(PartSpec {
            name: leg_names[i],
            primitive: DeployedSkillPrimitive::Box,
            center: strut_center,
            half_extents: [3.2, 3.8, strut_len * 0.5],
            basis: strut_basis,
            material: PartMaterial::solid(gunmetal, 0.72),
        }));
        let foot_basis = [
            leg_dir_xy,
            [-leg_dir_xy[1], leg_dir_xy[0], 0.0],
            [0.0, 0.0, 1.0],
        ];
        parts.push(make_deployed_part(PartSpec {
            name: foot_names[i],
            primitive: DeployedSkillPrimitive::Disc,
            center: dsv_add(origin, [leg_dir_xy[0] * 32.0, leg_dir_xy[1] * 32.0, 1.8]),
            half_extents: [7.0, 7.0, 1.8],
            basis: foot_basis,
            material: PartMaterial::solid(armor_olive, 0.60),
        }));
    }

    // 2. Armored pedestal core + yaw swivel collar.
    parts.push(make_deployed_part(PartSpec {
        name: "pedestal_core",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: dsv_add(origin, [0.0, 0.0, 25.0]),
        half_extents: [12.5, 12.5, 14.0],
        basis: yaw_basis,
        material: PartMaterial::solid(armor_olive, 0.65),
    }));
    let collar_pulse = (0.55 + 0.45 * sin_f64((age * 4.5).rem_euclid(std::f64::consts::TAU))) as f32;
    let collar_emit = [0.45 * collar_pulse, 0.34 * collar_pulse, 0.06 * collar_pulse];
    parts.push(make_deployed_part(PartSpec {
        name: "pedestal_collar",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: dsv_add(origin, [0.0, 0.0, 42.0]),
        half_extents: [15.0, 15.0, 4.2],
        basis: yaw_basis,
        material: PartMaterial::lit(gunmetal, collar_emit, 0.78),
    }));

    // 3. Rotating twin-barrel turret head aimed by yaw_rad & aim_pitch_rad.
    let pivot = dsv_add(origin, [0.0, 0.0, 51.0]);
    let recoil = f64::from(flash) * 4.2;
    parts.push(make_deployed_part(PartSpec {
        name: "turret_housing",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(pivot, aim_basis, [-2.0 - recoil * 0.35, 0.0, 3.0]),
        half_extents: [18.0, 13.5, 9.5],
        basis: aim_basis,
        material: PartMaterial::solid(armor_olive, 0.58),
    }));
    let optic_emit = [1.45 + 1.10 * flash, 0.95 + 0.65 * flash, 0.18 + 0.14 * flash];
    parts.push(make_deployed_part(PartSpec {
        name: "turret_optic_sensor",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(pivot, aim_basis, [13.5, 0.0, 13.0]),
        half_extents: [5.0, 6.2, 3.2],
        basis: aim_basis,
        material: PartMaterial::lit(gunmetal, optic_emit, 0.75),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "turret_ammo_drum",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: dsv_offset(pivot, aim_basis, [-19.5, 0.0, 1.5]),
        half_extents: [8.5, 9.5, 7.5],
        basis: aim_basis,
        material: PartMaterial::solid(trim_khaki, 0.55),
    }));

    let barrel_heat = [flash * 1.4, flash * 0.72, flash * 0.18];
    let muzzle_emit = [3.4 * flash, 2.1 * flash, 0.55 * flash];
    let muzzle_opacity = (0.45 + 0.50 * flash).clamp(0.0, 1.0);
    for (barrel_name, flash_name, lateral) in [
        ("barrel_left", "muzzle_flash_left", -7.5f64),
        ("barrel_right", "muzzle_flash_right", 7.5f64),
    ] {
        parts.push(make_deployed_part(PartSpec {
            name: barrel_name,
            primitive: DeployedSkillPrimitive::Cylinder,
            center: dsv_offset(pivot, aim_basis, [28.0 - recoil, lateral, 2.0]),
            half_extents: [2.6, 2.6, 17.5],
            basis: barrel_basis,
            material: PartMaterial::lit(gunmetal, barrel_heat, 0.86),
        }));
        if flash > 0.01 {
            let f = f64::from(flash);
            parts.push(make_deployed_part(PartSpec {
                name: flash_name,
                primitive: DeployedSkillPrimitive::Cone,
                center: dsv_offset(pivot, aim_basis, [49.0 - recoil, lateral, 2.0]),
                half_extents: [3.5 + 3.2 * f, 3.5 + 3.2 * f, 6.5 + 8.5 * f],
                basis: barrel_basis,
                material: PartMaterial::glow([1.0, 0.88, 0.48], muzzle_emit, muzzle_opacity),
            }));
        }
    }

    // 4. Optional Scorched Earth shoulder rocket pods.
    if options.sabre_rocket_pods {
        let pod_emit = [0.55 + 0.85 * flash, 0.16 + 0.35 * flash, 0.04];
        for (pod_name, lateral) in [
            ("rocket_pod_left", -19.5f64),
            ("rocket_pod_right", 19.5f64),
        ] {
            parts.push(make_deployed_part(PartSpec {
                name: pod_name,
                primitive: DeployedSkillPrimitive::Box,
                center: dsv_offset(pivot, aim_basis, [-1.5, lateral, 7.5]),
                half_extents: [11.5, 5.2, 5.6],
                basis: aim_basis,
                material: PartMaterial::lit(trim_khaki, pod_emit, 0.62),
            }));
        }
    }

    // 5. Optional Phalanx Shield glowing energy dome + grounded ring.
    if options.sabre_shield_dome {
        let dome_pulse =
            (0.84 + 0.16 * sin_f64((age * 3.6).rem_euclid(std::f64::consts::TAU))) as f32;
        let dome_emit = [0.28 * dome_pulse, 1.25 * dome_pulse, 2.15 * dome_pulse];
        let ring_emit = [0.35 * dome_pulse, 1.55 * dome_pulse, 2.55 * dome_pulse];
        parts.push(make_deployed_part(PartSpec {
            name: "shield_dome_shell",
            primitive: DeployedSkillPrimitive::DomeShell,
            center: dsv_add(origin, [0.0, 0.0, 52.0]),
            half_extents: [142.0, 142.0, 126.0],
            basis: yaw_basis,
            material: PartMaterial::glow([0.24, 0.72, 1.0], dome_emit, 0.26),
        }));
        parts.push(make_deployed_part(PartSpec {
            name: "shield_dome_ring",
            primitive: DeployedSkillPrimitive::Disc,
            center: dsv_add(origin, [0.0, 0.0, 2.0]),
            half_extents: [142.0, 142.0, 1.6],
            basis: yaw_basis,
            material: PartMaterial::glow([0.32, 0.82, 1.0], ring_emit, 0.42),
        }));
    }

    parts
}

fn build_holographic_decoy_parts(
    origin: [f64; 3],
    age: f64,
    flash: f32,
    yaw_basis: [[f64; 3]; 3],
    aim_basis: [[f64; 3]; 3],
) -> Vec<DeployedSkillRenderPart> {
    let mut parts = Vec::with_capacity(11);
    // Flickering holographic pulse driven by ow_core::num::sin_f64.
    let flicker_slow = sin_f64((age * 11.0).rem_euclid(std::f64::consts::TAU));
    let flicker_fast = sin_f64((age * 29.0 + 0.7).rem_euclid(std::f64::consts::TAU));
    let pulse = (0.78 + 0.14 * flicker_slow + 0.08 * flicker_fast).clamp(0.45, 1.10) as f32;
    let surge = 1.0 + 1.15 * flash;
    let holo_base = [0.18, 0.88, 1.0];
    let holo_emit = [0.26 * pulse * surge, 1.75 * pulse * surge, 2.45 * pulse * surge];
    let holo_opacity = (0.56 * pulse + 0.16 * flash).clamp(0.28, 0.88);
    let holo_mat = PartMaterial::glow(holo_base, holo_emit, holo_opacity);
    let arm_mat = PartMaterial::glow(holo_base, holo_emit, holo_opacity * 0.92);
    let emitter_dark = [0.14, 0.18, 0.22];
    let emitter_emit = [0.30 * surge, 1.50 * surge, 2.20 * surge];
    let cone_emit = [0.18 * pulse * surge, 1.10 * pulse * surge, 1.65 * pulse * surge];

    // 1. Grounding hologram emitter disc + projection cone.
    parts.push(make_deployed_part(PartSpec {
        name: "emitter_disc",
        primitive: DeployedSkillPrimitive::Disc,
        center: dsv_add(origin, [0.0, 0.0, 2.4]),
        half_extents: [34.0, 34.0, 2.4],
        basis: yaw_basis,
        material: PartMaterial {
            base: emitter_dark,
            emissive: emitter_emit,
            opacity: 0.96,
            metallic: 0.75,
            additive: false,
        },
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "emitter_cone",
        primitive: DeployedSkillPrimitive::Cone,
        center: dsv_add(origin, [0.0, 0.0, 24.0]),
        half_extents: [27.0, 27.0, 21.0],
        basis: yaw_basis,
        material: PartMaterial::glow(holo_base, cone_emit, 0.26),
    }));

    // 2. Stylized upright assassin silhouette (split legs, lean coat torso, poised arms, helmet + visor).
    for (name, lateral) in [("decoy_leg_left", -9.5f64), ("decoy_leg_right", 9.5f64)] {
        parts.push(make_deployed_part(PartSpec {
            name,
            primitive: DeployedSkillPrimitive::Cylinder,
            center: dsv_offset(origin, yaw_basis, [0.0, lateral, 45.0]),
            half_extents: [6.2, 6.8, 39.0],
            basis: yaw_basis,
            material: holo_mat,
        }));
    }
    let torso_sway_z = 2.2 * sin_f64((age * 2.6).rem_euclid(std::f64::consts::TAU));
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_torso",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(origin, yaw_basis, [0.0, 0.0, 113.0 + torso_sway_z]),
        half_extents: [10.5, 17.5, 28.0],
        basis: yaw_basis,
        material: holo_mat,
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_arm_left",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: dsv_offset(origin, yaw_basis, [-2.5, -21.5, 112.0 + torso_sway_z]),
        half_extents: [4.8, 4.8, 25.0],
        basis: yaw_basis,
        material: arm_mat,
    }));
    let right_arm_center = dsv_offset(
        dsv_add(origin, [0.0, 0.0, 118.0 + torso_sway_z]),
        aim_basis,
        [11.0, 20.0, -4.0],
    );
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_arm_right",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: right_arm_center,
        half_extents: [4.8, 4.8, 24.0],
        basis: aim_basis,
        material: arm_mat,
    }));

    let head_center = dsv_add(origin, [0.0, 0.0, 155.0 + torso_sway_z]);
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_head",
        primitive: DeployedSkillPrimitive::Sphere,
        center: head_center,
        half_extents: [9.5, 9.0, 12.2],
        basis: aim_basis,
        material: PartMaterial::glow(holo_base, holo_emit, (holo_opacity + 0.12).clamp(0.0, 1.0)),
    }));
    let visor_emit = [1.25 * surge, 2.85 * surge, 3.40 * surge];
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_visor_glyph",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(head_center, aim_basis, [8.6, 0.0, 1.0]),
        half_extents: [1.8, 5.2, 6.2],
        basis: aim_basis,
        material: PartMaterial::glow([0.82, 0.98, 1.0], visor_emit, 0.92),
    }));

    // 3. Sweeping flickering scanline rings along vertical silhouette height.
    let scan1_z = 92.0 + 68.0 * sin_f64((age * 3.8).rem_euclid(std::f64::consts::TAU));
    let scan2_z = 92.0 + 62.0 * sin_f64((age * 6.3 + 1.9).rem_euclid(std::f64::consts::TAU));
    let scan1_emit = [0.55 * surge, 2.40 * surge, 3.10 * surge];
    let scan2_emit = [0.38 * surge, 1.85 * surge, 2.55 * surge];
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_scanline_primary",
        primitive: DeployedSkillPrimitive::Disc,
        center: dsv_add(origin, [0.0, 0.0, scan1_z]),
        half_extents: [24.0, 24.0, 1.4],
        basis: yaw_basis,
        material: PartMaterial::glow([0.55, 0.98, 1.0], scan1_emit, (0.50 * pulse).clamp(0.15, 0.95)),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "decoy_scanline_secondary",
        primitive: DeployedSkillPrimitive::Disc,
        center: dsv_add(origin, [0.0, 0.0, scan2_z]),
        half_extents: [20.5, 20.5, 1.0],
        basis: yaw_basis,
        material: PartMaterial::glow([0.45, 0.92, 1.0], scan2_emit, (0.38 * pulse).clamp(0.12, 0.85)),
    }));

    parts
}

fn build_deathtrap_parts(
    origin: [f64; 3],
    age: f64,
    flash: f32,
    yaw_basis: [[f64; 3]; 3],
    aim_basis: [[f64; 3]; 3],
    barrel_basis: [[f64; 3]; 3],
) -> Vec<DeployedSkillRenderPart> {
    let mut parts = Vec::with_capacity(12);
    let hover_bob = 10.5 * sin_f64((age * 2.8).rem_euclid(std::f64::consts::TAU));
    let hover_center = dsv_add(origin, [0.0, 0.0, 92.0 + hover_bob]);
    let thruster_osc = (0.72 + 0.28 * sin_f64((age * 18.0).rem_euclid(std::f64::consts::TAU))) as f32;
    let claw_sway = sin_f64((age * 3.4).rem_euclid(std::f64::consts::TAU)) * 6.5;
    let eye_pulse = (0.85 + 0.15 * sin_f64((age * 7.5).rem_euclid(std::f64::consts::TAU))) as f32;

    let chassis_ochre = [0.64, 0.46, 0.16];
    let chassis_iron = [0.22, 0.24, 0.28];
    let claw_steel = [0.46, 0.49, 0.54];

    // 1. Hovering robotic torso & tapered lower spine.
    parts.push(make_deployed_part(PartSpec {
        name: "deathtrap_torso",
        primitive: DeployedSkillPrimitive::Box,
        center: hover_center,
        half_extents: [18.5, 22.0, 23.0],
        basis: yaw_basis,
        material: PartMaterial::solid(chassis_ochre, 0.74),
    }));
    let down_basis = [
        yaw_basis[0],
        dsv_scale(yaw_basis[1], -1.0),
        [0.0, 0.0, -1.0],
    ];
    parts.push(make_deployed_part(PartSpec {
        name: "deathtrap_lower_chassis",
        primitive: DeployedSkillPrimitive::Cone,
        center: dsv_add(hover_center, [0.0, 0.0, -34.0]),
        half_extents: [14.5, 16.0, 14.0],
        basis: down_basis,
        material: PartMaterial::solid(chassis_iron, 0.78),
    }));

    // 2. Oscillating dual thruster jets beneath rear chassis.
    let jet_len = 13.0 + 7.5 * f64::from(thruster_osc);
    let jet_emit = [
        (0.55 + 1.20 * thruster_osc) * (1.0 + 0.4 * flash),
        (1.35 + 0.90 * thruster_osc) * (1.0 + 0.3 * flash),
        (2.40 + 1.10 * thruster_osc) * (1.0 + 0.4 * flash),
    ];
    let jet_mat = PartMaterial::glow([0.35, 0.78, 1.0], jet_emit, 0.78);
    for (name, lateral) in [
        ("deathtrap_thruster_left", -12.5f64),
        ("deathtrap_thruster_right", 12.5f64),
    ] {
        parts.push(make_deployed_part(PartSpec {
            name,
            primitive: DeployedSkillPrimitive::Cone,
            center: dsv_offset(hover_center, yaw_basis, [-14.0, lateral, -24.0 - jet_len * 0.45]),
            half_extents: [5.8, 5.8, jet_len * 0.5],
            basis: down_basis,
            material: jet_mat,
        }));
    }

    // 3. Articulated shoulders, arms, and twin claws tracking aim_pitch_rad and swaying with age_s.
    let claw_emit = [flash * 1.15, flash * 1.85, flash * 2.95];
    for (shoulder_name, arm_name, claw_name, lateral, phase_sign) in [
        ("deathtrap_shoulder_left", "deathtrap_arm_left", "deathtrap_claw_left", -27.5f64, 1.0f64),
        ("deathtrap_shoulder_right", "deathtrap_arm_right", "deathtrap_claw_right", 27.5f64, -1.0f64),
    ] {
        let shoulder_pos = dsv_offset(hover_center, yaw_basis, [2.0, lateral, 13.0]);
        parts.push(make_deployed_part(PartSpec {
            name: shoulder_name,
            primitive: DeployedSkillPrimitive::Sphere,
            center: shoulder_pos,
            half_extents: [9.5, 9.5, 9.5],
            basis: yaw_basis,
            material: PartMaterial::solid(chassis_ochre, 0.72),
        }));
        let arm_local = [
            14.0 + claw_sway * phase_sign * 0.4,
            lateral.signum() * 3.5,
            -16.0 + claw_sway * phase_sign,
        ];
        let arm_pos = dsv_offset(shoulder_pos, aim_basis, arm_local);
        parts.push(make_deployed_part(PartSpec {
            name: arm_name,
            primitive: DeployedSkillPrimitive::Cylinder,
            center: arm_pos,
            half_extents: [5.2, 5.2, 16.5],
            basis: barrel_basis,
            material: PartMaterial::solid(chassis_iron, 0.80),
        }));
        parts.push(make_deployed_part(PartSpec {
            name: claw_name,
            primitive: DeployedSkillPrimitive::Box,
            center: dsv_offset(arm_pos, aim_basis, [21.0, 0.0, -2.0]),
            half_extents: [12.5, 4.0, 7.5],
            basis: aim_basis,
            material: PartMaterial::lit(claw_steel, claw_emit, 0.90),
        }));
    }

    // 4. Head cowl & glowing crimson/amber central optic eye.
    let head_pos = dsv_add(hover_center, [0.0, 0.0, 30.0]);
    parts.push(make_deployed_part(PartSpec {
        name: "deathtrap_head_cowl",
        primitive: DeployedSkillPrimitive::Box,
        center: head_pos,
        half_extents: [12.5, 13.0, 11.5],
        basis: aim_basis,
        material: PartMaterial::solid(chassis_iron, 0.78),
    }));
    let eye_emit = [
        (2.85 + 2.40 * flash) * eye_pulse,
        (0.95 + 1.10 * flash) * eye_pulse,
        (0.18 + 0.25 * flash) * eye_pulse,
    ];
    parts.push(make_deployed_part(PartSpec {
        name: "deathtrap_optic_eye",
        primitive: DeployedSkillPrimitive::Sphere,
        center: dsv_offset(head_pos, aim_basis, [12.0, 0.0, 1.0]),
        half_extents: [5.2, 5.2, 5.2],
        basis: aim_basis,
        material: PartMaterial::lit([1.0, 0.34, 0.12], eye_emit, 0.20),
    }));

    parts
}

fn build_offhand_gunzerk_parts(
    origin: [f64; 3],
    age: f64,
    flash: f32,
    aim_basis: [[f64; 3]; 3],
    barrel_basis: [[f64; 3]; 3],
) -> Vec<DeployedSkillRenderPart> {
    let mut parts = Vec::with_capacity(6);
    let sway_z = 1.1 * sin_f64((age * 5.2).rem_euclid(std::f64::consts::TAU));
    let recoil = f64::from(flash) * 2.8;
    let anchor = dsv_offset(origin, aim_basis, [-recoil, 0.0, sway_z]);
    let gunmetal = [0.18, 0.20, 0.24];
    let receiver_steel = [0.30, 0.27, 0.24];
    let grip_dark = [0.12, 0.13, 0.15];
    let fury_pulse = (0.72 + 0.28 * sin_f64((age * 9.0).rem_euclid(std::f64::consts::TAU))) as f32;

    parts.push(make_deployed_part(PartSpec {
        name: "gunzerk_receiver",
        primitive: DeployedSkillPrimitive::Box,
        center: anchor,
        half_extents: [13.0, 3.6, 5.2],
        basis: aim_basis,
        material: PartMaterial::solid(receiver_steel, 0.74),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "gunzerk_barrel",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: dsv_offset(anchor, aim_basis, [22.0, 0.0, 1.2]),
        half_extents: [2.1, 2.1, 11.5],
        basis: barrel_basis,
        material: PartMaterial::lit(gunmetal, [flash * 1.1, flash * 0.52, flash * 0.12], 0.88),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "gunzerk_grip",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(anchor, aim_basis, [-8.5, 0.0, -9.0]),
        half_extents: [3.2, 2.8, 7.2],
        basis: aim_basis,
        material: PartMaterial::solid(grip_dark, 0.35),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "gunzerk_magazine",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(anchor, aim_basis, [3.5, 0.0, -10.5]),
        half_extents: [3.6, 2.6, 7.8],
        basis: aim_basis,
        material: PartMaterial::solid(gunmetal, 0.68),
    }));
    let rail_emit = [
        (0.95 + 1.45 * flash) * fury_pulse,
        (0.42 + 0.72 * flash) * fury_pulse,
        (0.08 + 0.18 * flash) * fury_pulse,
    ];
    parts.push(make_deployed_part(PartSpec {
        name: "gunzerk_rail_accent",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(anchor, aim_basis, [1.5, 0.0, 6.0]),
        half_extents: [10.0, 1.8, 1.2],
        basis: aim_basis,
        material: PartMaterial::lit([0.92, 0.48, 0.14], rail_emit, 0.55),
    }));

    if flash > 0.01 {
        let f = f64::from(flash);
        let flash_emit = [3.2 * flash, 1.9 * flash, 0.45 * flash];
        parts.push(make_deployed_part(PartSpec {
            name: "gunzerk_muzzle_flash",
            primitive: DeployedSkillPrimitive::Cone,
            center: dsv_offset(anchor, aim_basis, [36.5, 0.0, 1.2]),
            half_extents: [2.8 + 2.8 * f, 2.8 + 2.8 * f, 5.5 + 6.5 * f],
            basis: barrel_basis,
            material: PartMaterial::glow([1.0, 0.85, 0.42], flash_emit, (0.45 + 0.50 * flash).clamp(0.0, 1.0)),
        }));
    }

    parts
}

fn build_buzz_axe_parts(
    origin: [f64; 3],
    age: f64,
    flash: f32,
    aim_basis: [[f64; 3]; 3],
) -> Vec<DeployedSkillRenderPart> {
    let mut parts = Vec::with_capacity(7);
    let aim_fwd = aim_basis[0];
    let aim_right = aim_basis[1];
    let aim_up = aim_basis[2];

    let handle_wrap = [0.22, 0.18, 0.16];
    let psycho_rust = [0.44, 0.14, 0.11];
    let blade_steel = [0.58, 0.60, 0.64];
    let blade_heat = [flash * 2.2, flash * 0.48, flash * 0.14];

    // 1. Handle shaft + weighted pommel + bolted motor collar.
    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_handle",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: origin,
        half_extents: [2.2, 2.2, 20.0],
        basis: aim_basis,
        material: PartMaterial::solid(handle_wrap, 0.42),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_pommel",
        primitive: DeployedSkillPrimitive::Sphere,
        center: dsv_offset(origin, aim_basis, [0.0, 0.0, -21.5]),
        half_extents: [3.6, 3.6, 3.6],
        basis: aim_basis,
        material: PartMaterial::solid(psycho_rust, 0.70),
    }));
    let head_anchor = dsv_offset(origin, aim_basis, [1.5, 0.0, 16.5]);
    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_collar",
        primitive: DeployedSkillPrimitive::Box,
        center: head_anchor,
        half_extents: [6.2, 4.4, 5.6],
        basis: aim_basis,
        material: PartMaterial::lit(psycho_rust, [0.35 * flash, 0.08 * flash, 0.03 * flash], 0.65),
    }));

    // 2. Heavy forged axe head plate extending forward.
    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_head",
        primitive: DeployedSkillPrimitive::Box,
        center: dsv_offset(head_anchor, aim_basis, [9.5, 0.0, 1.5]),
        half_extents: [10.2, 2.1, 7.8],
        basis: aim_basis,
        material: PartMaterial::lit(blade_steel, blade_heat, 0.85),
    }));

    // 3. Spinning motorized sawblade disc + hub rotating continuously around `aim_right` via sin_f64/cos_f64.
    let spin_rad = (age * 22.0).rem_euclid(std::f64::consts::TAU);
    let sc = cos_f64(spin_rad);
    let ss = sin_f64(spin_rad);
    let disc_x = dsv_add(dsv_scale(aim_fwd, -sc), dsv_scale(aim_up, ss));
    let disc_y = dsv_add(dsv_scale(aim_up, sc), dsv_scale(aim_fwd, ss));
    let saw_basis = [disc_x, disc_y, aim_right];
    let saw_center = dsv_offset(head_anchor, aim_basis, [15.5, 0.0, 2.0]);
    let saw_emit = [0.25 + 2.35 * flash, 0.08 + 0.65 * flash, 0.04 + 0.16 * flash];

    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_sawblade",
        primitive: DeployedSkillPrimitive::Disc,
        center: saw_center,
        half_extents: [12.5, 12.5, 1.1],
        basis: saw_basis,
        material: PartMaterial::lit(blade_steel, saw_emit, 0.94),
    }));
    parts.push(make_deployed_part(PartSpec {
        name: "buzzaxe_saw_hub",
        primitive: DeployedSkillPrimitive::Cylinder,
        center: saw_center,
        half_extents: [3.4, 3.4, 2.8],
        basis: saw_basis,
        material: PartMaterial::solid(psycho_rust, 0.78),
    }));

    if flash > 0.01 {
        let spark_r = 14.5 + 3.0 * f64::from(flash);
        let spark_emit = [3.2 * flash, 1.35 * flash, 0.25 * flash];
        parts.push(make_deployed_part(PartSpec {
            name: "buzzaxe_spark_arc",
            primitive: DeployedSkillPrimitive::Disc,
            center: saw_center,
            half_extents: [spark_r, spark_r, 1.4],
            basis: saw_basis,
            material: PartMaterial::glow([1.0, 0.55, 0.20], spark_emit, (0.35 + 0.50 * flash).clamp(0.0, 1.0)),
        }));
    }

    parts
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

    fn discover_test_bl2_install() -> crate::Install {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for key in [
            "OW_COOKED_DIR",
            "BL2_COOKED",
            "OW_BL2_ROOT",
            "OPENWILLOW_BL2",
            "BL2_ROOT",
            "BL2_GAME_DIR",
            "OW_GAME_DIR",
        ] {
            if let Some(val) = std::env::var_os(key)
                && !val.is_empty()
            {
                let p = PathBuf::from(val);
                candidates.push(p.clone());
                if let Some(root) = p.parent().and_then(|q| q.parent()) {
                    candidates.push(root.to_path_buf());
                }
            }
        }
        candidates.push(PathBuf::from(
            "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
        ));
        if let Some(home) = std::env::var_os("HOME") {
            let h = PathBuf::from(home);
            candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
            candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        }
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        ));
        candidates.push(PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\Borderlands 2",
        ));
        for candidate in &candidates {
            if let Ok(install) = crate::find_install(candidate) {
                return install;
            }
        }
        panic!(
            "BL2 install not found; set OW_BL2_ROOT or OW_COOKED_DIR (checked: {candidates:?})"
        );
    }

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
    fn static_mesh_pickup_constructors_and_fallbacks_cover_all_10_assets() {
        let mut specs = Vec::new();
        for family in WeaponFamily::ALL {
            let s = GearVisualSpec::ammo_pickup(family, false);
            assert!(s.has_3d_asset(), "ammo pickup {family:?} must carry a 3D asset");
            assert!(s.is_static_mesh(), "ammo pickup {family:?} must report is_static_mesh");
            assert!(!s.is_gestalt());
            assert!(!s.is_skeletal());
            assert_eq!(s.fallback_material_path(), Some(AMMO_PICKUP_FALLBACK_MATERIAL));
            assert_eq!(s.material_path.as_deref(), Some(AMMO_PICKUP_FALLBACK_MATERIAL));
            specs.push(s);
        }
        let grenade = GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true);
        assert_eq!(grenade.skeletal_mesh_path.as_deref(), Some(AMMO_PICKUP_GRENADE_MESH));
        assert!(grenade.has_3d_asset() && grenade.is_static_mesh());
        assert_eq!(grenade.fallback_material_path(), Some(AMMO_PICKUP_FALLBACK_MATERIAL));
        specs.push(grenade);

        let health = GearVisualSpec::health_vial();
        assert_eq!(health.skeletal_mesh_path.as_deref(), Some(HEALTH_VIAL_MESH));
        assert!(health.has_3d_asset() && health.is_static_mesh());
        assert_eq!(health.fallback_material_path(), Some(HEALTH_VIAL_FALLBACK_MATERIAL));
        assert_eq!(health.material_path.as_deref(), Some(HEALTH_VIAL_FALLBACK_MATERIAL));
        specs.push(health);

        let eridium_bar = GearVisualSpec::eridium_bar();
        assert_eq!(eridium_bar.skeletal_mesh_path.as_deref(), Some(ERIDIUM_BAR_MESH));
        assert!(eridium_bar.has_3d_asset() && eridium_bar.is_static_mesh());
        assert_eq!(eridium_bar.fallback_material_path(), Some(ERIDIUM_BAR_FALLBACK_MATERIAL));
        assert_eq!(eridium_bar.material_path.as_deref(), Some(ERIDIUM_BAR_FALLBACK_MATERIAL));
        specs.push(eridium_bar);

        assert_eq!(specs.len(), 9);
        let unique_meshes: DetSet<&str> = specs
            .iter()
            .filter_map(|s| s.skeletal_mesh_path.as_deref())
            .collect();
        assert_eq!(unique_meshes.len(), 9, "all 9 pickup specs must map to distinct StaticMeshes");

        let eridium_canister = GearVisualSpec::eridium_container();
        assert_eq!(
            eridium_canister.skeletal_mesh_path.as_deref(),
            Some(ERIDIUM_CONTAINER_MESH)
        );
        assert!(eridium_canister.has_3d_asset() && eridium_canister.is_static_mesh());
        assert_eq!(
            eridium_canister.fallback_material_path(),
            Some(ERIDIUM_CONTAINER_FALLBACK_MATERIAL)
        );

        // Verify pkg: prefix & whitespace tolerance plus mutual exclusivity of is_gestalt / is_static_mesh / is_skeletal.
        let prefixed_health = GearVisualSpec {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some(format!("  Startup:{HEALTH_VIAL_MESH}  ")),
            material_path: None,
        };
        assert!(prefixed_health.is_static_mesh());
        assert!(!prefixed_health.is_skeletal());
        assert_eq!(
            prefixed_health.fallback_material_path(),
            Some(HEALTH_VIAL_FALLBACK_MATERIAL)
        );

        let gestalt_with_mesh_field = GearVisualSpec {
            gestalt_def_path: Some("GD_Shields.Mesh.SynShieldDef".into()),
            gestalt_mesh_path: None,
            gestalt_fragments: vec!["Body".into()],
            skeletal_mesh_path: Some("SynClassMod.Meshes.Fallback".into()),
            material_path: None,
        };
        assert!(gestalt_with_mesh_field.is_gestalt());
        assert!(!gestalt_with_mesh_field.is_static_mesh());
        assert!(!gestalt_with_mesh_field.is_skeletal());
    }

    #[test]
    fn mesh_class_filter_requires_exact_leaf_and_respects_allow_static() {
        use ow_package::testkit::{PackageBuilder, words};

        assert!(is_static_mesh_class("Engine.StaticMesh"));
        assert!(is_static_mesh_class("WillowGame.WiringMesh"));
        assert!(!is_static_mesh_class("Engine.FracturedStaticMesh"));
        assert!(is_skeletal_mesh_class("Engine.SkeletalMesh"));
        assert!(!is_skeletal_mesh_class("Engine.CustomSkeletalMesh"));

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let engine_pkg = b.add_import("Core", "Package", 0, "Engine");
        let cls_fractured = b.add_import("Core", "Class", engine_pkg, "FracturedStaticMesh");
        let cls_static = b.add_import("Core", "Class", engine_pkg, "StaticMesh");

        // Place a FracturedStaticMesh ahead of the real StaticMesh with the same leaf name.
        let mut dummy_payload = words(&[0]);
        dummy_payload.extend(b.none());
        b.add_export(cls_fractured, "SharedBox", dummy_payload.clone());
        b.add_export(cls_static, "SharedBox", dummy_payload);

        let pkg = Package::from_decoded(Default::default(), "SynthClassFilter.upk".into(), b.build())
            .expect("synthetic class-filter package");

        let found = find_mesh_export_in_package(&pkg, "  Startup:SharedBox  ", true)
            .expect("exact StaticMesh leaf must match past FracturedStaticMesh");
        assert_eq!(found, (2, true));

        // Gestalt lookups (`allow_static = false`) must never pick a StaticMesh export.
        assert_eq!(find_mesh_export_in_package(&pkg, "SharedBox", false), None);

        // `decode_package_mesh_export` rejects FracturedStaticMesh and rejects StaticMesh when allow_static is false.
        assert!(decode_package_mesh_export(&pkg, 1, "SharedBox", None, true).is_err());
        assert!(decode_package_mesh_export(&pkg, 2, "SharedBox", None, false).is_err());
    }

    #[test]
    fn static_mesh_to_assembled_converts_valid_mesh_and_sanitizes_normals() {
        use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};

        let mut v0 = MeshVertex::default();
        v0.position = [0.0, 0.0, 0.0];
        v0.normal = [0.0, 0.0, 2.0]; // non-unit -> normalized to [0, 0, 1]
        v0.uvs = vec![[0.25, 0.5], [0.75, 0.25]];

        let mut v1 = MeshVertex::default();
        v1.position = [12.0, 0.0, 0.0];
        v1.normal = [0.0, 0.0, 0.0]; // degenerate zero normal -> finite fallback [0, 0, 1]
        v1.uvs = vec![[1.0, 0.0]];

        let mut v2 = MeshVertex::default();
        v2.position = [0.0, 8.0, 4.0];
        v2.normal = [f32::NAN, 1.0, 0.0]; // non-finite normal -> finite fallback [0, 0, 1]
        v2.uvs = vec![[f32::INFINITY, 0.5]]; // non-finite UV -> fallback [0, 0]

        let mut sec = MeshSection::default();
        sec.material_path = "SynPickup.Materials.Mat_Box".to_string();
        sec.first_index = 0;
        sec.face_count = 1;
        sec.min_vertex = 0;
        sec.max_vertex = 2;

        let mut lod = MeshLod::default();
        lod.vertices = vec![v0, v1, v2];
        lod.indices = vec![0, 1, 2];
        lod.sections = vec![sec];
        lod.index_width = 2;
        lod.uv_set_count = 1;

        let mut asset = MeshAsset::default();
        asset.path = "SynPickup.Meshes.Box".to_string();
        asset.lods = vec![lod];

        let assembled = static_mesh_to_assembled(&asset).expect("valid static mesh must assemble");
        assert_eq!(assembled.vertex_count, 3);
        assert_eq!(assembled.triangle_count, 1);
        assert_eq!(assembled.mesh.bones.len(), 1);
        assert_eq!(assembled.mesh.bones[0].name, "Root");
        assert_eq!(assembled.mesh.bones[0].bind, BoneTransform::IDENTITY);
        assert_eq!(assembled.material_paths, vec!["SynPickup.Materials.Mat_Box"]);
        assert_eq!(assembled.mesh.sections.len(), 1);
        for v in &assembled.mesh.vertices {
            assert_eq!(v.influences, vec![Influence::new(0, 1.0)]);
            assert!(v.uv.iter().all(|c| c.is_finite()));
            assert!(v.uv1.iter().all(|c| c.is_finite()));
        }
        assert_eq!(assembled.mesh.vertices[0].uv, [0.25, 0.5]);
        assert_eq!(assembled.mesh.vertices[0].uv1, [0.75, 0.25]);
        assert_eq!(assembled.mesh.vertices[2].uv, [0.0, 0.0]);
        for n in &assembled.normals {
            assert!(n.iter().all(|c| c.is_finite()));
            assert!((n[2] - 1.0).abs() < 1e-5, "expected unit +Z normal, got {n:?}");
        }
        let bounds = assembled
            .reference_pose_bounds
            .expect("static mesh must populate reference_pose_bounds");
        assert_eq!(bounds.origin, [6.0, 4.0, 2.0]);
        assert_eq!(bounds.box_extent, [6.0, 4.0, 2.0]);
        assert!(bounds.sphere_radius.is_finite() && bounds.sphere_radius > 0.0);
    }

    #[test]
    fn static_mesh_to_assembled_rejects_empty_and_invalid_meshes() {
        use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};

        // 1. No LODs
        let empty = MeshAsset::default();
        assert!(static_mesh_to_assembled(&empty).is_err());

        // 2. Empty vertices/indices
        let mut no_geo = MeshAsset::default();
        no_geo.lods = vec![MeshLod::default()];
        assert!(static_mesh_to_assembled(&no_geo).is_err());

        // 3. Index count not multiple of 3
        let mut v = MeshVertex::default();
        v.position = [1.0, 2.0, 3.0];
        let mut bad_count_lod = MeshLod::default();
        bad_count_lod.vertices = vec![v.clone(), v.clone(), v.clone()];
        bad_count_lod.indices = vec![0, 1];
        let mut bad_count = MeshAsset::default();
        bad_count.lods = vec![bad_count_lod];
        assert!(static_mesh_to_assembled(&bad_count).is_err());

        // 4. Out-of-bounds vertex index
        let mut oob_lod = MeshLod::default();
        oob_lod.vertices = vec![v.clone(), v.clone(), v.clone()];
        oob_lod.indices = vec![0, 1, 9];
        let mut oob = MeshAsset::default();
        oob.lods = vec![oob_lod];
        assert!(static_mesh_to_assembled(&oob).is_err());

        // 5. Non-finite vertex position
        let mut nan_v = MeshVertex::default();
        nan_v.position = [f32::NAN, 0.0, 0.0];
        let mut nan_lod = MeshLod::default();
        nan_lod.vertices = vec![nan_v, v.clone(), v.clone()];
        nan_lod.indices = vec![0, 1, 2];
        let mut nan_mesh = MeshAsset::default();
        nan_mesh.lods = vec![nan_lod];
        assert!(static_mesh_to_assembled(&nan_mesh).is_err());

        // 6. Out-of-bounds section span
        let mut bad_sec = MeshSection::default();
        bad_sec.first_index = 0;
        bad_sec.face_count = 4; // 12 indices > 3
        let mut bad_sec_lod = MeshLod::default();
        bad_sec_lod.vertices = vec![v.clone(), v.clone(), v.clone()];
        bad_sec_lod.indices = vec![0, 1, 2];
        bad_sec_lod.sections = vec![bad_sec];
        let mut bad_sec_mesh = MeshAsset::default();
        bad_sec_mesh.lods = vec![bad_sec_lod];
        assert!(static_mesh_to_assembled(&bad_sec_mesh).is_err());

        // 7. All sections empty (face_count == 0)
        let mut zero_sec = MeshSection::default();
        zero_sec.first_index = 0;
        zero_sec.face_count = 0;
        let mut zero_sec_lod = MeshLod::default();
        zero_sec_lod.vertices = vec![v.clone(), v.clone(), v];
        zero_sec_lod.indices = vec![0, 1, 2];
        zero_sec_lod.sections = vec![zero_sec];
        let mut zero_sec_mesh = MeshAsset::default();
        zero_sec_mesh.lods = vec![zero_sec_lod];
        assert!(static_mesh_to_assembled(&zero_sec_mesh).is_err());
    }

    #[test]
    fn synthetic_package_static_mesh_assembles_and_caches_end_to_end() {
        use ow_package::testkit::{PackageBuilder, words};

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let engine_pkg = b.add_import("Core", "Package", 0, "Engine");
        let cls_static = b.add_import("Core", "Class", engine_pkg, "StaticMesh");

        // Build a minimal valid 1-LOD, 1-section, 1-triangle UE3 832/46 StaticMesh export payload
        // matching `ow_assets::mesh::read_mesh` layout (invented coordinates).
        let mut native = vec![0u8; 28 + 4 + 24];
        native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 1, 0, 1, 0, 2, 0, 0]));
        native.push(0);
        native.extend(words(&[12, 3, 12, 3]));
        for coord in [0.0f32, 0.0, 0.0, 16.0, 0.0, 0.0, 0.0, 12.0, 4.0] {
            native.extend(coord.to_le_bytes());
        }
        // 1 UV set, half-precision (stride = 12).
        native.extend(words(&[1, 12, 3, 0, 12, 3]));
        for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0)] {
            native.extend([255, 128, 128, 255, 128, 128, 255, 255]);
            for x in [u, v] {
                native.extend(if x == 0.0 { [0u8, 0] } else { [0, 0x3c] });
            }
        }
        // No color stream; 3 vertices, 16-bit indices [0, 1, 2].
        native.extend(words(&[0, 0, 3, 2, 3]));
        for idx in [0u16, 1, 2] {
            native.extend(idx.to_le_bytes());
        }
        let mut payload = words(&[0]);
        payload.extend(b.none());
        payload.extend(native);
        b.add_export(cls_static, "SynthPickupBox", payload);

        let pkg = Package::from_decoded(Default::default(), "SynthStartup.upk".into(), b.build())
            .expect("synthetic StaticMesh package");
        let temp_dir = std::env::temp_dir().join(format!(
            "ow_host_static_mesh_gear_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);
        let mut defs = DefStore::open(
            temp_dir.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("SynthStaticTest", SceneAssets::new(temp_dir.clone()));
        let mut library = MaterialLibrary::default();
        let mut base_cache = DetMap::new();

        let spec = GearVisualSpec {
            gestalt_def_path: None,
            gestalt_mesh_path: None,
            gestalt_fragments: Vec::new(),
            skeletal_mesh_path: Some("SynthPickupBox".to_string()),
            material_path: None,
        };
        assert!(spec.has_3d_asset());

        let visual_first = assemble_gear_visual_with_cache(
            &temp_dir,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &spec,
            rarity_color_for_band("Common"),
            Some(128),
            Some(&pkg),
            &mut base_cache,
        )
        .expect("assemble synthetic StaticMesh export");
        assert_eq!(visual_first.assembled.vertex_count, 3);
        assert_eq!(visual_first.assembled.triangle_count, 1);
        assert_eq!(visual_first.assembled.mesh.bones.len(), 1);
        assert_eq!(visual_first.materials.len(), 1);
        assert_eq!(base_cache.len(), 1, "decoded StaticMesh must populate base_cache");

        // Second call must reuse cached NativeSkeletalMesh without failing even with no fallback_pkg.
        let visual_cached = assemble_gear_visual_with_cache(
            &temp_dir,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &spec,
            rarity_color_for_band("Common"),
            Some(128),
            None,
            &mut base_cache,
        )
        .expect("cached StaticMesh assembly");
        assert_eq!(visual_cached.assembled.vertex_count, 3);
        assert_eq!(visual_cached.assembled.triangle_count, 1);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_assembles_all_10_pickup_static_meshes_from_startup_upk() {
        let install = discover_test_bl2_install();
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("PickupStaticMeshTest", SceneAssets::new(install.cooked.clone()));
        let mut library = MaterialLibrary::default();
        let mut base_cache = DetMap::new();

        let cases = [
            (
                "Pistol Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, false),
                "AmmoPickups_Dif",
            ),
            (
                "SMG Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::Smg, false),
                "AmmoPickups_Dif",
            ),
            (
                "Assault Rifle Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::AssaultRifle, false),
                "AmmoPickups_Dif",
            ),
            (
                "Shotgun Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::Shotgun, false),
                "AmmoPickups_Dif",
            ),
            (
                "Sniper Rifle Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::SniperRifle, false),
                "AmmoPickups_Dif",
            ),
            (
                "Rocket Launcher Ammo Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::Launcher, false),
                "AmmoPickups_Dif",
            ),
            (
                "Grenade Pickup",
                GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true),
                "AmmoPickups_Dif",
            ),
            ("Health Vial", GearVisualSpec::health_vial(), "HealthVial_Dif"),
            ("Eridium Bar", GearVisualSpec::eridium_bar(), "Eridium_Pickups"),
            ("Eridium Container", GearVisualSpec::eridium_container(), "Eridium_Pickups"),
        ];

        for (label, spec, expected_tex_leaf) in cases {
            let mat_path = spec.material_path.as_deref().expect("pickup material_path");
            let resolved_mat = library.resolve_skinned_material_gpu_with_mip_cap(
                &mut defs,
                &mut space,
                &scene,
                mat_path,
                Some(256),
            );
            assert!(
                resolved_mat
                    .material
                    .diffuse
                    .iter()
                    .any(|p| p.path.to_ascii_lowercase().contains(&expected_tex_leaf.to_ascii_lowercase())),
                "{label}: material {mat_path} did not resolve diffuse containing {expected_tex_leaf}; got {:?}",
                resolved_mat.material.diffuse
            );

            let visual = assemble_gear_visual_with_cache(
                &install.cooked,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &spec,
                rarity_color_for_band("Common"),
                Some(256),
                None,
                &mut base_cache,
            )
            .unwrap_or_else(|e| panic!("assemble {label} failed: {e}"));

            let mut mn = [f32::INFINITY; 3];
            let mut mx = [f32::NEG_INFINITY; 3];
            for v in &visual.assembled.mesh.vertices {
                for k in 0..3 {
                    assert!(v.position[k].is_finite(), "{label} non-finite vertex pos");
                    mn[k] = mn[k].min(v.position[k]);
                    mx[k] = mx[k].max(v.position[k]);
                }
                assert!(v.uv.iter().all(|c| c.is_finite()), "{label} non-finite uv0");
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
            let has_emis = visual
                .materials
                .iter()
                .any(|m| m.base.emissive.is_some() || m.gpu_emissive.is_some());
            eprintln!(
                "  [PICKUP OK] {label}: verts={} tris={} secs={} mats={} mesh_mats={:?} resolved_diff={:?} diff={has_diff} nrm={has_nrm} emis={has_emis} aabb_ext=({}, {}, {})",
                visual.assembled.vertex_count,
                visual.assembled.triangle_count,
                visual.assembled.mesh.sections.len(),
                visual.materials.len(),
                visual.assembled.material_paths,
                resolved_mat.material.diffuse,
                ow_core::fmt::fmt_f(f64::from(ext[0]), 1),
                ow_core::fmt::fmt_f(f64::from(ext[1]), 1),
                ow_core::fmt::fmt_f(f64::from(ext[2]), 1),
            );
            assert!(visual.assembled.vertex_count > 10, "{label} too few verts");
            assert!(visual.assembled.triangle_count > 10, "{label} too few tris");
            assert!(
                ext.iter().all(|&e| e.is_finite()) && ext.iter().any(|&e| e > 0.5),
                "{label} degenerate AABB: {ext:?}"
            );
            assert!(has_diff, "{label} must resolve a real diffuse texture");
        }

        // Also verify `material_path: None` falls through to the StaticMesh's own section material.
        let mut no_mat_vial = GearVisualSpec::health_vial();
        no_mat_vial.material_path = None;
        let vial_visual = assemble_gear_visual_with_cache(
            &install.cooked,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &no_mat_vial,
            rarity_color_for_band("Common"),
            Some(256),
            None,
            &mut base_cache,
        )
        .expect("HealthVial with material_path=None must resolve its own section material");
        assert!(
            vial_visual
                .materials
                .iter()
                .any(|m| m.base.diffuse.is_some() || m.gpu_diffuse.is_some()),
            "HealthVial with material_path=None must resolve diffuse texture from mesh section"
        );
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
        let install = discover_test_bl2_install();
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

    #[test]
    fn synthetic_nonweapon_gear_discovery_rolling_stats_and_visual_extraction() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use ow_package::testkit::{Export, PackageBuilder, ints};

        static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let root_dir = std::env::temp_dir().join(format!(
            "ow_host_gear_roll_synth_{}_{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root_dir);
        let cooked_dir = root_dir.join("WillowGame").join("CookedPCConsole");
        let dlc_dir = root_dir
            .join("DLC")
            .join("SynthDlc")
            .join("Compat")
            .join("Content");
        std::fs::create_dir_all(&cooked_dir).unwrap();
        std::fs::create_dir_all(&dlc_dir).unwrap();

        let tagged_payload = |p: &mut PackageBuilder, tags: &[Vec<u8>]| -> Vec<u8> {
            let mut body = ints(&[0]);
            for t in tags {
                body.extend_from_slice(t);
            }
            body.extend_from_slice(&p.none());
            body
        };
        let add_child = |p: &mut PackageBuilder, cls: i32, outer: i32, name: &str, payload: Vec<u8>| -> i32 {
            let mut exp = Export::new(cls, name, payload);
            exp.outer = outer;
            p.add_export_with(exp)
        };
        let make_init = |p: &mut PackageBuilder, field: &str, constant: f32| -> Vec<u8> {
            let mut body = Vec::new();
            let t1 = p.float_tag("BaseValueConstant", constant);
            let t2 = p.float_tag("BaseValueScaleConstant", 1.0);
            let tn = p.none();
            body.extend_from_slice(&t1);
            body.extend_from_slice(&t2);
            body.extend_from_slice(&tn);
            p.struct_tag(field, "AttributeInitializationData", &body)
        };
        let make_ext_effect = |p: &mut PackageBuilder, attr: i32, mod_type: &str, amount: f32| -> Vec<u8> {
            let mut body = Vec::new();
            let t1 = p.object_tag("AttributeToModify", attr);
            let t2 = p.enum_tag("ModifierType", "EModifierType", mod_type);
            let t3 = make_init(p, "BaseModifierValue", amount);
            let tn = p.none();
            body.extend_from_slice(&t1);
            body.extend_from_slice(&t2);
            body.extend_from_slice(&t3);
            body.extend_from_slice(&tn);
            body
        };
        let make_slot_effect = |p: &mut PackageBuilder,
                                slot_name: &str,
                                attr: i32,
                                mod_type: &str,
                                base_val: f32,
                                per_grade: f32,
                                external: bool|
         -> Vec<u8> {
            let mut body = Vec::new();
            let t1 = p.name_tag("SlotName", slot_name);
            let t2 = p.bool_tag("bExternalSlot", external);
            body.extend_from_slice(&t1);
            body.extend_from_slice(&t2);
            if attr != 0 {
                let ta = p.object_tag("AttributeToModify", attr);
                body.extend_from_slice(&ta);
            }
            let t3 = p.enum_tag("ModifierType", "EModifierType", mod_type);
            let t4 = make_init(p, "BaseModifierValue", base_val);
            let t5 = make_init(p, "PerGradeUpgrade", per_grade);
            let tn = p.none();
            body.extend_from_slice(&t3);
            body.extend_from_slice(&t4);
            body.extend_from_slice(&t5);
            body.extend_from_slice(&tn);
            body
        };
        let make_slot_upgrade = |p: &mut PackageBuilder, slot_name: &str, inc: i32, activate: bool| -> Vec<u8> {
            let mut body = Vec::new();
            let t1 = p.name_tag("SlotName", slot_name);
            let t2 = p.int_tag("GradeIncrease", inc);
            let t3 = p.bool_tag("bActivateSlot", activate);
            let tn = p.none();
            body.extend_from_slice(&t1);
            body.extend_from_slice(&t2);
            body.extend_from_slice(&t3);
            body.extend_from_slice(&tn);
            body
        };
        let make_part_data = |p: &mut PackageBuilder, slot_prop: &str, part_ref: i32| -> Vec<u8> {
            let mut wp = Vec::new();
            let tp = p.object_tag("Part", part_ref);
            let tn = p.none();
            wp.extend_from_slice(&tp);
            wp.extend_from_slice(&tn);
            let weighted_arr = p.array_tag("WeightedParts", 1, &wp);
            let mut list_body = Vec::new();
            let te = p.bool_tag("bEnabled", true);
            let tn2 = p.none();
            list_body.extend_from_slice(&te);
            list_body.extend_from_slice(&weighted_arr);
            list_body.extend_from_slice(&tn2);
            p.struct_tag(slot_prop, "ItemPartListData", &list_body)
        };
        let make_mfgs_tag = |p: &mut PackageBuilder, mfg_ref: i32| -> Vec<u8> {
            let mut req = Vec::new();
            let r1 = p.int_tag("MinGameStage", 1);
            let r2 = p.int_tag("MaxGameStage", 100);
            let rn = p.none();
            req.extend_from_slice(&r1);
            req.extend_from_slice(&r2);
            req.extend_from_slice(&rn);
            let req_tag = p.struct_tag("GameStageRequirement", "GameStageRange", &req);
            let mut gmod = Vec::new();
            let g1 = p.int_tag("ExpLevel", 1);
            let gn = p.none();
            gmod.extend_from_slice(&g1);
            gmod.extend_from_slice(&gn);
            let gmod_tag = p.struct_tag("GradeModifiers", "GradeModifierData", &gmod);
            let mut grade = Vec::new();
            let gn2 = p.none();
            grade.extend_from_slice(&req_tag);
            grade.extend_from_slice(&gmod_tag);
            grade.extend_from_slice(&gn2);
            let grades_arr = p.array_tag("Grades", 1, &grade);
            let mut mfg_entry = Vec::new();
            let m1 = p.object_tag("Manufacturer", mfg_ref);
            let mn = p.none();
            mfg_entry.extend_from_slice(&m1);
            mfg_entry.extend_from_slice(&grades_arr);
            mfg_entry.extend_from_slice(&mn);
            p.array_tag("Manufacturers", 1, &mfg_entry)
        };

        // --- Build synthetic Startup.upk containing Shield, GrenadeMod, Siren ClassMod, and Relic ---
        let mut p = PackageBuilder::new_empty();
        let core_pkg = p.add_import("Core", "Package", 0, "Core");
        let engine_pkg = p.add_import("Core", "Package", 0, "Engine");
        let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");

        let cls_pkg = p.add_import("Core", "Class", core_pkg, "Package");
        let cls_attr = p.add_import("Core", "Class", willow_pkg, "AttributeDefinition");
        let cls_ibal = p.add_import("Core", "Class", willow_pkg, "InventoryBalanceDefinition");
        let cls_cmbal = p.add_import("Core", "Class", willow_pkg, "ClassModBalanceDefinition");
        let cls_icoll = p.add_import("Core", "Class", willow_pkg, "ItemPartListCollectionDefinition");
        let cls_shdef = p.add_import("Core", "Class", willow_pkg, "ShieldDefinition");
        let cls_shpart = p.add_import("Core", "Class", willow_pkg, "ShieldPartDefinition");
        let cls_gmdef = p.add_import("Core", "Class", willow_pkg, "GrenadeModDefinition");
        let cls_gmpart = p.add_import("Core", "Class", willow_pkg, "GrenadeModPartDefinition");
        let cls_cmdef = p.add_import("Core", "Class", willow_pkg, "ClassModDefinition");
        let cls_cmpart = p.add_import("Core", "Class", willow_pkg, "ClassModPartDefinition");
        let cls_artdef = p.add_import("Core", "Class", willow_pkg, "ArtifactDefinition");
        let cls_artpart = p.add_import("Core", "Class", willow_pkg, "ArtifactPartDefinition");
        let cls_name = p.add_import("Core", "Class", willow_pkg, "ItemNamePartDefinition");
        let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
        let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
        let cls_skel = p.add_import("Core", "Class", engine_pkg, "SkeletalMesh");
        let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");
        let cls_pcid = p.add_import("Core", "Class", willow_pkg, "PlayerClassIdentifierDefinition");

        let empty = tagged_payload(&mut p, &[]);
        let root = p.add_export(cls_pkg, "SynGear", empty.clone());

        // Attribute targets matching BL2's exact attribute paths.
        let d_attrs = p.add_export(cls_pkg, "D_Attributes", empty.clone());
        let sh_pool = add_child(&mut p, cls_pkg, d_attrs, "ShieldResourcePool", empty.clone());
        let attr_sh_cap = add_child(&mut p, cls_attr, sh_pool, "ShieldMaxValue", empty.clone());
        let attr_sh_rate = add_child(&mut p, cls_attr, sh_pool, "ShieldOnIdleRegenerationRate", empty.clone());
        let attr_sh_delay = add_child(&mut p, cls_attr, sh_pool, "ShieldOnIdleRegenerationDelay", empty.clone());
        let gm_attrs = add_child(&mut p, cls_pkg, d_attrs, "GrenadeMod", empty.clone());
        let attr_gm_dmg = add_child(&mut p, cls_attr, gm_attrs, "GrenadeDamage", empty.clone());
        let attr_gm_rad = add_child(&mut p, cls_attr, gm_attrs, "BlastRadius", empty.clone());
        let attr_gm_fuse = add_child(&mut p, cls_attr, gm_attrs, "FuseTime", empty.clone());
        let sk_attrs = add_child(&mut p, cls_pkg, d_attrs, "Skills", empty.clone());
        let attr_cooldown = add_child(&mut p, cls_attr, sk_attrs, "ActionSkillCooldownRate", empty.clone());
        let attr_wreck = add_child(&mut p, cls_attr, sk_attrs, "SkillGrade_Wreck", empty.clone());

        let mfg_tags = [p.str_tag("ManufacturerName", "SynthWorks")];
        let mfg_payload = tagged_payload(&mut p, &mfg_tags);
        let mfg = add_child(&mut p, cls_mfg, root, "Mfg_SynthWorks", mfg_payload);
        let siren_id = add_child(&mut p, cls_pcid, root, "Siren", empty.clone());

        // 1) Synthetic Shield
        let sh_gestalt = add_child(&mut p, cls_gestalt, root, "GestaltDef_SynthShield", empty.clone());
        let sh_mat_gestalt = add_child(&mut p, cls_mic, root, "MIC_SynthShield_Gestalt", empty.clone());
        let sh_mat_fb = add_child(&mut p, cls_mic, root, "MIC_SynthShield_Fallback", empty.clone());
        let t_sh_pref = [p.str_tag("PartName", "Sturdy")];
        let p_sh_pref = tagged_payload(&mut p, &t_sh_pref);
        let sh_prefix = add_child(&mut p, cls_name, root, "Prefix_Sturdy", p_sh_pref);
        let t_sh_title = [p.str_tag("PartName", "Bulwark")];
        let p_sh_title = tagged_payload(&mut p, &t_sh_title);
        let sh_title = add_child(&mut p, cls_name, root, "Title_Bulwark", p_sh_title);
        let mut sh_ext_bytes = Vec::new();
        sh_ext_bytes.extend_from_slice(&make_ext_effect(&mut p, attr_sh_cap, "MT_PreAdd", 250.0));
        sh_ext_bytes.extend_from_slice(&make_ext_effect(&mut p, attr_sh_rate, "MT_PreAdd", 45.0));
        sh_ext_bytes.extend_from_slice(&make_ext_effect(&mut p, attr_sh_delay, "MT_PreAdd", 2.6));
        let sh_ext_arr = p.array_tag("ExternalAttributeEffects", 3, &sh_ext_bytes);
        let sh_addl_name = p.fname("Synth_Shield_Cap", 0);
        let sh_addl_arr = p.array_tag("AdditionalGestaltModeSkeletalMeshNames", 1, &sh_addl_name);
        let sh_prefix_arr = p.array_tag("PrefixList", 1, &sh_prefix.to_le_bytes());
        let sh_title_arr = p.array_tag("TitleList", 1, &sh_title.to_le_bytes());
        let sh_body_tags = [
            p.bool_tag("bIsGestaltMode", true),
            p.name_tag("GestaltModeSkeletalMeshName", "Synth_Shield_Body"),
            sh_addl_arr,
            sh_ext_arr,
            sh_prefix_arr,
            sh_title_arr,
        ];
        let sh_body_payload = tagged_payload(&mut p, &sh_body_tags);
        let sh_body = add_child(&mut p, cls_shpart, root, "Part_SynthShield_Body", sh_body_payload);
        let sh_mat_tags = [
            p.object_tag("GestaltModeMaterial", sh_mat_gestalt),
            p.object_tag("Material", sh_mat_fb),
            make_init(&mut p, "Rarity", 3.0),
        ];
        let sh_mat_payload = tagged_payload(&mut p, &sh_mat_tags);
        let sh_mat_part = add_child(&mut p, cls_shpart, root, "Part_SynthShield_Mat", sh_mat_payload);
        let sh_def_tags = [
            p.object_tag("GestaltMesh", sh_gestalt),
            p.float_tag("BaseMonetaryValueModifier", 1.5),
        ];
        let sh_def_payload = tagged_payload(&mut p, &sh_def_tags);
        let sh_def = add_child(&mut p, cls_shdef, root, "Def_SynthShield", sh_def_payload);
        let sh_coll_tags = [
            make_part_data(&mut p, "AlphaPartData", sh_body),
            make_part_data(&mut p, "MaterialPartData", sh_mat_part),
        ];
        let sh_coll_payload = tagged_payload(&mut p, &sh_coll_tags);
        let sh_coll = add_child(&mut p, cls_icoll, root, "Coll_SynthShield", sh_coll_payload);
        let sh_mfgs = make_mfgs_tag(&mut p, mfg);
        let sh_bal_tags = [
            p.object_tag("InventoryDefinition", sh_def),
            p.object_tag("PartListCollection", sh_coll),
            sh_mfgs,
        ];
        let sh_bal_payload = tagged_payload(&mut p, &sh_bal_tags);
        let _sh_bal = add_child(&mut p, cls_ibal, root, "Bal_SynthShield", sh_bal_payload);

        // 2) Synthetic Grenade Mod
        let gm_gestalt = add_child(&mut p, cls_gestalt, root, "GestaltDef_SynthGrenade", empty.clone());
        let gm_mat_obj = add_child(&mut p, cls_mic, root, "MIC_SynthGrenade", empty.clone());
        let t_gm_title = [p.str_tag("PartName", "Spark Orb")];
        let p_gm_title = tagged_payload(&mut p, &t_gm_title);
        let gm_title = add_child(&mut p, cls_name, root, "Title_SparkOrb", p_gm_title);
        let mut gm_slot_fx = Vec::new();
        gm_slot_fx.extend_from_slice(&make_slot_effect(&mut p, "Damage", attr_gm_dmg, "MT_Scale", 0.5, 0.0, false));
        gm_slot_fx.extend_from_slice(&make_slot_effect(
            &mut p,
            "BlastRadius",
            attr_gm_rad,
            "MT_PreAdd",
            -60.0,
            0.0,
            false,
        ));
        gm_slot_fx.extend_from_slice(&make_slot_effect(
            &mut p,
            "FuseTime",
            attr_gm_fuse,
            "MT_PreAdd",
            1.2,
            0.0,
            false,
        ));
        gm_slot_fx.extend_from_slice(&make_slot_effect(&mut p, "IsShock", 0, "MT_Scale", 0.0, 0.0, false));
        let gm_slot_fx_arr = p.array_tag("AttributeSlotEffects", 4, &gm_slot_fx);
        let gm_def_tags = [p.object_tag("GestaltMesh", gm_gestalt), gm_slot_fx_arr];
        let gm_def_payload = tagged_payload(&mut p, &gm_def_tags);
        let gm_def = add_child(&mut p, cls_gmdef, root, "Def_SynthGrenade", gm_def_payload);
        let mut gm_upg = Vec::new();
        gm_upg.extend_from_slice(&make_slot_upgrade(&mut p, "Damage", 0, true));
        gm_upg.extend_from_slice(&make_slot_upgrade(&mut p, "BlastRadius", 0, true));
        gm_upg.extend_from_slice(&make_slot_upgrade(&mut p, "FuseTime", 0, true));
        gm_upg.extend_from_slice(&make_slot_upgrade(&mut p, "IsShock", 0, true));
        let gm_upg_arr = p.array_tag("AttributeSlotUpgrades", 4, &gm_upg);
        let gm_title_arr = p.array_tag("TitleList", 1, &gm_title.to_le_bytes());
        let gm_core_tags = [
            p.name_tag("GestaltModeSkeletalMeshName", "Synth_Grenade_Core"),
            gm_upg_arr,
            gm_title_arr,
        ];
        let gm_core_payload = tagged_payload(&mut p, &gm_core_tags);
        let gm_core = add_child(&mut p, cls_gmpart, root, "Part_SynthGrenade_Core", gm_core_payload);
        let gm_mat_tags = [
            p.object_tag("Material", gm_mat_obj),
            make_init(&mut p, "Rarity", 2.0),
        ];
        let gm_mat_payload = tagged_payload(&mut p, &gm_mat_tags);
        let gm_mat_part = add_child(&mut p, cls_gmpart, root, "Part_SynthGrenade_Mat", gm_mat_payload);
        let gm_coll_tags = [
            make_part_data(&mut p, "AlphaPartData", gm_core),
            make_part_data(&mut p, "MaterialPartData", gm_mat_part),
        ];
        let gm_coll_payload = tagged_payload(&mut p, &gm_coll_tags);
        let gm_coll = add_child(&mut p, cls_icoll, root, "Coll_SynthGrenade", gm_coll_payload);
        let gm_mfgs = make_mfgs_tag(&mut p, mfg);
        let gm_bal_tags = [
            p.object_tag("InventoryDefinition", gm_def),
            p.object_tag("PartListCollection", gm_coll),
            gm_mfgs,
        ];
        let gm_bal_payload = tagged_payload(&mut p, &gm_bal_tags);
        let _gm_bal = add_child(&mut p, cls_ibal, root, "Bal_SynthGrenade", gm_bal_payload);

        // 3) Synthetic Siren Class Mod (plain SkeletalMesh via NongestaltSkeletalMesh)
        let cm_mesh = add_child(&mut p, cls_skel, root, "Synth_Siren_ComMesh", empty.clone());
        let cm_mat_obj = add_child(&mut p, cls_mic, root, "MIC_SynthSirenCom", empty.clone());
        let t_cm_pref = [p.str_tag("PartName", "Swift")];
        let p_cm_pref = tagged_payload(&mut p, &t_cm_pref);
        let cm_prefix = add_child(&mut p, cls_name, root, "Prefix_Swift", p_cm_pref);
        let t_cm_title = [p.str_tag("PartName", "Adept")];
        let p_cm_title = tagged_payload(&mut p, &t_cm_title);
        let cm_title = add_child(&mut p, cls_name, root, "Title_Adept", p_cm_title);
        let mut cm_ext = Vec::new();
        cm_ext.extend_from_slice(&make_ext_effect(&mut p, attr_cooldown, "MT_Scale", 0.22));
        cm_ext.extend_from_slice(&make_ext_effect(&mut p, attr_wreck, "MT_PostAdd", 2.0));
        let cm_ext_arr = p.array_tag("ExternalAttributeEffects", 2, &cm_ext);
        let cm_def_tags = [
            p.str_tag("ItemName", "Class Mod"),
            p.object_tag("RequiredPlayerClass", siren_id),
            cm_ext_arr,
        ];
        let cm_def_payload = tagged_payload(&mut p, &cm_def_tags);
        let cm_def = add_child(&mut p, cls_cmdef, root, "Def_SynthClassMod_Siren", cm_def_payload);
        let cm_prefix_arr = p.array_tag("PrefixList", 1, &cm_prefix.to_le_bytes());
        let cm_title_arr = p.array_tag("TitleList", 1, &cm_title.to_le_bytes());
        let cm_part_tags = [
            p.bool_tag("bIsGestaltMode", false),
            p.object_tag("NongestaltSkeletalMesh", cm_mesh),
            p.object_tag("Material", cm_mat_obj),
            make_init(&mut p, "Rarity", 3.0),
            cm_prefix_arr,
            cm_title_arr,
        ];
        let cm_part_payload = tagged_payload(&mut p, &cm_part_tags);
        let cm_part = add_child(&mut p, cls_cmpart, root, "Part_SynthClassMod_Body", cm_part_payload);
        let cm_coll_tags = [make_part_data(&mut p, "AlphaPartData", cm_part)];
        let cm_coll_payload = tagged_payload(&mut p, &cm_coll_tags);
        let cm_coll = add_child(&mut p, cls_icoll, root, "Coll_SynthClassMod", cm_coll_payload);
        let cm_defs_arr = p.array_tag("ClassModDefinitions", 1, &cm_def.to_le_bytes());
        let cm_mfgs = make_mfgs_tag(&mut p, mfg);
        let cm_bal_tags = [cm_defs_arr, p.object_tag("PartListCollection", cm_coll), cm_mfgs];
        let cm_bal_payload = tagged_payload(&mut p, &cm_bal_tags);
        let _cm_bal = add_child(&mut p, cls_cmbal, root, "Bal_SynthClassMod_Siren", cm_bal_payload);

        // 4) Synthetic Relic (ArtifactDefinition, material omitted -> verified fallback material)
        let art_gestalt = add_child(&mut p, cls_gestalt, root, "GestaltDef_SynthRelic", empty.clone());
        let t_art_title = [p.str_tag("PartName", "Focus")];
        let p_art_title = tagged_payload(&mut p, &t_art_title);
        let art_title = add_child(&mut p, cls_name, root, "Title_Focus", p_art_title);
        let art_fx = make_slot_effect(&mut p, "Effect1", attr_cooldown, "MT_Scale", 0.15, 0.02, true);
        let art_fx_arr = p.array_tag("AttributeSlotEffects", 1, &art_fx);
        let art_def_tags = [
            p.object_tag("GestaltMesh", art_gestalt),
            p.str_tag("ItemName", "Relic"),
            art_fx_arr,
        ];
        let art_def_payload = tagged_payload(&mut p, &art_def_tags);
        let art_def = add_child(&mut p, cls_artdef, root, "Def_SynthRelic", art_def_payload);
        let art_upg = make_slot_upgrade(&mut p, "Effect1", 2, true);
        let art_upg_arr = p.array_tag("AttributeSlotUpgrades", 1, &art_upg);
        let art_addl_name = p.fname("Synth_Relic_Ring", 0);
        let art_addl_arr = p.array_tag("AdditionalGestaltModeSkeletalMeshNames", 1, &art_addl_name);
        let art_title_arr = p.array_tag("TitleList", 1, &art_title.to_le_bytes());
        let art_part_tags = [
            p.name_tag("GestaltModeSkeletalMeshName", "Synth_Relic_Core"),
            art_addl_arr,
            art_upg_arr,
            art_title_arr,
            make_init(&mut p, "Rarity", 2.0),
        ];
        let art_part_payload = tagged_payload(&mut p, &art_part_tags);
        let art_part = add_child(&mut p, cls_artpart, root, "Part_SynthRelic_Body", art_part_payload);
        let art_coll_tags = [make_part_data(&mut p, "AlphaPartData", art_part)];
        let art_coll_payload = tagged_payload(&mut p, &art_coll_tags);
        let art_coll = add_child(&mut p, cls_icoll, root, "Coll_SynthRelic", art_coll_payload);
        let art_bal_tags = [
            p.object_tag("InventoryDefinition", art_def),
            p.object_tag("PartListCollection", art_coll),
        ];
        let art_bal_payload = tagged_payload(&mut p, &art_bal_tags);
        let _art_bal = add_child(&mut p, cls_ibal, root, "Bal_SynthRelic", art_bal_payload);

        // 5) Enemy Shield + non-Siren Soldier Class Mod (must be excluded in favor of preferred player/Siren balances).
        let enemy_sh_bal_tags = [
            p.object_tag("InventoryDefinition", sh_def),
            p.object_tag("PartListCollection", sh_coll),
        ];
        let enemy_sh_bal_payload = tagged_payload(&mut p, &enemy_sh_bal_tags);
        let _enemy_sh_bal = add_child(&mut p, cls_ibal, root, "Bal_Enemy_SynthShield", enemy_sh_bal_payload);

        let soldier_cm_def_tags = [
            p.str_tag("ItemName", "Soldier Class Mod"),
            p.object_tag("Material", cm_mat_obj),
        ];
        let soldier_cm_def_payload = tagged_payload(&mut p, &soldier_cm_def_tags);
        let soldier_cm_def = add_child(&mut p, cls_cmdef, root, "Def_Soldier_Com", soldier_cm_def_payload);
        let soldier_cm_defs_arr = p.array_tag("ClassModDefinitions", 1, &soldier_cm_def.to_le_bytes());
        let soldier_cm_bal_tags = [
            soldier_cm_defs_arr,
            p.object_tag("PartListCollection", cm_coll),
        ];
        let soldier_cm_bal_payload = tagged_payload(&mut p, &soldier_cm_bal_tags);
        let _soldier_cm_bal = add_child(
            &mut p,
            cls_cmbal,
            root,
            "Bal_SynthClassMod_Soldier",
            soldier_cm_bal_payload,
        );

        std::fs::write(cooked_dir.join("Startup.upk"), p.build()).unwrap();

        // Extra DLC package + corrupt bad-magic file (must be skipped cleanly).
        let mut dp = PackageBuilder::new_empty();
        let d_core = dp.add_import("Core", "Package", 0, "Core");
        let d_willow = dp.add_import("Core", "Package", 0, "WillowGame");
        let d_cls_pkg = dp.add_import("Core", "Class", d_core, "Package");
        let d_cls_ibal = dp.add_import("Core", "Class", d_willow, "InventoryBalanceDefinition");
        let d_cls_shdef = dp.add_import("Core", "Class", d_willow, "ShieldDefinition");
        let d_empty = tagged_payload(&mut dp, &[]);
        let d_root = dp.add_export(d_cls_pkg, "SynDlcGear", d_empty.clone());
        let d_sh_def = add_child(&mut dp, d_cls_shdef, d_root, "Def_DlcShield", d_empty);
        let d_bal_tags = [dp.object_tag("InventoryDefinition", d_sh_def)];
        let d_bal_payload = tagged_payload(&mut dp, &d_bal_tags);
        let _d_sh_bal = add_child(&mut dp, d_cls_ibal, d_root, "Bal_DlcShield", d_bal_payload);
        std::fs::write(dlc_dir.join("SynthDlc_Gear.upk"), dp.build()).unwrap();
        std::fs::write(dlc_dir.join("BadMagic_Meta.upk"), b"NOT_A_UPK_FILE").unwrap();

        // 1. Discovery scope check (`BaseStartupOnly` = 6 including enemy shield + soldier COM, `BaseAndDlc` = 7).
        let base_cat = list_gear_balances(&root_dir, GearRegistryScope::BaseStartupOnly).unwrap();
        assert_eq!(base_cat.len(), 6);
        assert!(base_cat.iter().any(|e| e.kind == GearSlotKind::Shield));
        assert!(base_cat.iter().any(|e| e.kind == GearSlotKind::GrenadeMod));
        assert!(base_cat.iter().any(|e| e.kind == GearSlotKind::ClassMod));
        assert!(base_cat.iter().any(|e| e.kind == GearSlotKind::Relic));

        let dlc_cat = list_gear_balances(&root_dir, GearRegistryScope::BaseAndDlc).unwrap();
        assert_eq!(dlc_cat.len(), 7, "DLC shield must appear in BaseAndDlc and bad magic skipped");

        // 2. Deterministic rolling + stats + visual extraction for all 4 categories.
        let shield_a = roll_gear_balance(&root_dir, GearRegistryScope::BaseStartupOnly, "Bal_SynthShield", 8, 42).unwrap();
        let shield_b = roll_gear_balance(&root_dir, GearRegistryScope::BaseStartupOnly, "Bal_SynthShield", 8, 42).unwrap();
        assert_eq!(shield_a, shield_b);
        assert_eq!(shield_a.slot, GearSlotKind::Shield);
        assert_eq!(shield_a.title, "Sturdy Bulwark");
        assert_eq!(shield_a.manufacturer, "SynthWorks");
        assert_eq!(shield_a.rarity_name, "Rare");
        assert_eq!(shield_a.level, 8);
        assert!(shield_a.monetary_value > 0);
        assert_eq!(shield_a.stats[0].display, "250");
        assert_eq!(shield_a.stats[1].display, "45");
        assert_eq!(shield_a.stats[2].display, "2.6");
        assert_eq!(
            shield_a.visual.gestalt_def_path.as_deref(),
            Some("SynGear.GestaltDef_SynthShield")
        );
        assert_eq!(
            shield_a.visual.gestalt_fragments,
            vec!["Synth_Shield_Body", "Synth_Shield_Cap"]
        );
        assert_eq!(
            shield_a.visual.material_path.as_deref(),
            Some("SynGear.MIC_SynthShield_Gestalt")
        );

        let grenade = roll_gear_balance(&root_dir, GearRegistryScope::BaseStartupOnly, "Bal_SynthGrenade", 8, 42).unwrap();
        assert_eq!(grenade.slot, GearSlotKind::GrenadeMod);
        assert_eq!(grenade.title, "Spark Orb");
        assert_eq!(grenade.element.as_deref(), Some("shock"));
        assert_eq!(grenade.stats[1].display, "440");
        assert_eq!(grenade.stats[2].display, "1.2");
        assert_eq!(
            grenade.visual.gestalt_def_path.as_deref(),
            Some("SynGear.GestaltDef_SynthGrenade")
        );
        assert_eq!(grenade.visual.gestalt_fragments, vec!["Synth_Grenade_Core"]);
        assert_eq!(grenade.visual.material_path.as_deref(), Some("SynGear.MIC_SynthGrenade"));

        let class_mod =
            roll_gear_balance(&root_dir, GearRegistryScope::BaseStartupOnly, "Bal_SynthClassMod_Siren", 8, 42).unwrap();
        assert_eq!(class_mod.slot, GearSlotKind::ClassMod);
        assert_eq!(class_mod.title, "Swift Adept Class Mod");
        assert!(class_mod.visual.is_skeletal() && !class_mod.visual.is_gestalt());
        assert_eq!(
            class_mod.visual.skeletal_mesh_path.as_deref(),
            Some("SynGear.Synth_Siren_ComMesh")
        );
        assert_eq!(
            class_mod.visual.material_path.as_deref(),
            Some("SynGear.MIC_SynthSirenCom")
        );
        assert!(
            class_mod.stats.iter().any(|s| s.display == "+22%"),
            "ClassMod must decode passive cooldown bonus: {:?}",
            class_mod.stats
        );
        assert!(
            class_mod
                .stats
                .iter()
                .any(|s| s.label.contains("Wreck") && s.display == "+2"),
            "ClassMod must decode Siren skill bonus: {:?}",
            class_mod.stats
        );

        let relic = roll_gear_balance(&root_dir, GearRegistryScope::BaseStartupOnly, "Bal_SynthRelic", 8, 42).unwrap();
        assert_eq!(relic.slot, GearSlotKind::Relic);
        assert_eq!(relic.title, "Focus Relic");
        assert_eq!(relic.manufacturer, "Eridian");
        assert!(
            relic.stats.iter().any(|s| s.display == "+19%"),
            "Relic Effect1 at grade 1+2=3 must give 0.15 + 2*0.02 = +19%: {:?}",
            relic.stats
        );
        assert_eq!(
            relic.visual.gestalt_fragments,
            vec!["Synth_Relic_Core", "Synth_Relic_Ring"]
        );
        assert_eq!(
            relic.visual.material_path.as_deref(),
            Some("Item_Artifacts.Materials.Mati_ArtifactEridianUncommon")
        );

        // 3. Starter loadout rolls all 4 equipped + 2 backup with 0 fallback notes on synthetic packages,
        //    strictly preferring Siren Class Mod and regular player Shield across many seeds (r1 Finding #1).
        for seed in 0..12u64 {
            let (starter, notes) = roll_starter_gear_loadout(&root_dir, DEFAULT_GEAR_SEED ^ seed, 8);
            assert!(notes.is_empty(), "expected 0 fallback notes on complete synthetic dir (seed={seed}): {notes:?}");
            assert_eq!(starter.equipped_slot(GearSlotKind::Shield).title, "Sturdy Bulwark");
            assert_eq!(starter.equipped_slot(GearSlotKind::GrenadeMod).title, "Spark Orb");
            assert_eq!(
                starter.equipped_slot(GearSlotKind::ClassMod).title,
                "Swift Adept Class Mod",
                "seed={seed} must never pick Soldier Class Mod when Siren Class Mod exists"
            );
            assert_eq!(starter.equipped_slot(GearSlotKind::Relic).title, "Focus Relic");
            assert_eq!(starter.backpack.len(), 2);
        }

        let missing_dir = root_dir.join("does_not_exist");
        let (fb, fb_notes) = roll_starter_gear_loadout(&missing_dir, DEFAULT_GEAR_SEED, 8);
        assert!(!fb_notes.is_empty());
        assert_eq!(fb.equipped.len(), 4);
        assert_eq!(fb.backpack.len(), 2);

        let _ = std::fs::remove_dir_all(&root_dir);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_rolls_and_assembles_nonweapon_gear_census() {
        let install = discover_test_bl2_install();

        // 1. Catalog counts: Startup.upk fast path and full BaseAndDlc scan.
        let startup_catalog = list_gear_balances(&install.cooked, GearRegistryScope::BaseStartupOnly)
            .expect("list_gear_balances(BaseStartupOnly)");
        let mut startup_by_kind: DetMap<GearSlotKind, usize> = DetMap::new();
        for entry in &startup_catalog {
            *startup_by_kind.entry(entry.kind).or_insert(0) += 1;
        }
        eprintln!(
            "  [GEAR CENSUS Startup.upk] total={} shields={} grenades={} classmods={} relics={}",
            startup_catalog.len(),
            startup_by_kind.get(&GearSlotKind::Shield).copied().unwrap_or(0),
            startup_by_kind.get(&GearSlotKind::GrenadeMod).copied().unwrap_or(0),
            startup_by_kind.get(&GearSlotKind::ClassMod).copied().unwrap_or(0),
            startup_by_kind.get(&GearSlotKind::Relic).copied().unwrap_or(0),
        );
        for kind in GearSlotKind::ALL {
            assert!(
                startup_by_kind.get(&kind).copied().unwrap_or(0) > 0,
                "Startup.upk must contain at least one {kind:?} balance"
            );
        }

        let dlc_catalog = list_gear_balances(&install.root, GearRegistryScope::BaseAndDlc)
            .expect("list_gear_balances(BaseAndDlc)");
        let mut dlc_by_kind: DetMap<GearSlotKind, usize> = DetMap::new();
        for entry in &dlc_catalog {
            *dlc_by_kind.entry(entry.kind).or_insert(0) += 1;
        }
        eprintln!(
            "  [GEAR CENSUS BaseAndDlc] total={} shields={} grenades={} classmods={} relics={}",
            dlc_catalog.len(),
            dlc_by_kind.get(&GearSlotKind::Shield).copied().unwrap_or(0),
            dlc_by_kind.get(&GearSlotKind::GrenadeMod).copied().unwrap_or(0),
            dlc_by_kind.get(&GearSlotKind::ClassMod).copied().unwrap_or(0),
            dlc_by_kind.get(&GearSlotKind::Relic).copied().unwrap_or(0),
        );
        assert!(
            dlc_catalog.len() >= startup_catalog.len(),
            "BaseAndDlc catalog must be >= BaseStartupOnly catalog"
        );

        // 2. Roll starter gear loadout from Startup.upk and verify every equipped + backpack item
        //    carries non-zero stats, valid metadata, and assembles cleanly into a 3D AssembledWeaponVisual.
        let (starter, notes) = roll_starter_gear_loadout(&install.cooked, DEFAULT_GEAR_SEED, DEFAULT_GEAR_LEVEL);
        eprintln!("  [STARTER GEAR NOTES] count={}", notes.len());
        assert!(notes.is_empty(), "starter gear roll should have 0 fallback notes on full install: {notes:?}");
        assert_eq!(starter.equipped.len(), 4);
        assert_eq!(starter.backpack.len(), 2);

        // 3. Also roll explicit balances per category via roll_gear_balance and verify deterministic repeatability.
        // Verify starter Class Mod is actually a Siren Class Mod (r1 Finding #1).
        let starter_cm_mesh = starter
            .equipped_slot(GearSlotKind::ClassMod)
            .visual
            .skeletal_mesh_path
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        assert!(
            starter_cm_mesh.contains("siren") || starter_cm_mesh.contains("com_"),
            "starter Class Mod visual must be Siren-compatible: {starter_cm_mesh}"
        );
        let mut rolled_items: Vec<GearCardData> = starter.equipped.to_vec();
        rolled_items.extend(starter.backpack.iter().cloned());
        for kind in GearSlotKind::ALL {
            let query_entry = startup_catalog
                .iter()
                .find(|e| {
                    e.kind == kind
                        && !e.balance_path.to_ascii_lowercase().contains("enemy")
                        && (kind != GearSlotKind::ClassMod
                            || e.balance_path.to_ascii_lowercase().contains("siren"))
                })
                .expect("category sample entry");
            let a = roll_gear_balance(
                &install.cooked,
                GearRegistryScope::BaseStartupOnly,
                &query_entry.balance_path,
                15,
                0xBEEF_1234,
            )
            .expect("roll_gear_balance first");
            let b = roll_gear_balance(
                &install.cooked,
                GearRegistryScope::BaseStartupOnly,
                &query_entry.balance_path,
                15,
                0xBEEF_1234,
            )
            .expect("roll_gear_balance deterministic repeat");
            assert_eq!(a, b, "roll_gear_balance must be deterministic for same seed");
            rolled_items.push(a);
        }

        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("GearCensusTest", SceneAssets::new(install.cooked.clone()));
        let mut library = MaterialLibrary::default();
        let mut base_cache = DetMap::new();

        let mut assembled_ok = 0usize;
        let mut fallback_stat_count = 0usize;
        for item in &rolled_items {
            assert!(!item.title.trim().is_empty(), "rolled {:?} title empty", item.slot);
            assert!(item.level >= 1 && item.level <= 80, "rolled {:?} level out of range", item.slot);
            assert!(item.monetary_value > 0, "rolled {:?} monetary_value <= 0", item.slot);
            assert!(!item.stats.is_empty(), "rolled {:?} has no stats", item.slot);
            assert!(
                item.stats.iter().any(|s| s.value.is_finite() && s.value.abs() > 0.0),
                "rolled {:?} must have at least one non-zero stat",
                item.slot
            );
            if item
                .stats
                .iter()
                .any(|s| s.key == "classmodbonus" || s.key == "relicbonus")
            {
                fallback_stat_count += 1;
            }
            assert!(item.visual.has_3d_asset(), "rolled {:?} must carry a 3D visual spec", item.slot);

            let visual = assemble_gear_visual_with_cache(
                &install.cooked,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &item.visual,
                item.rarity_color,
                Some(256),
                None,
                &mut base_cache,
            )
            .unwrap_or_else(|e| panic!("assemble rolled {:?} visual failed: {e}", item.slot));
            assert!(visual.assembled.vertex_count > 20, "rolled {:?} mesh too few verts", item.slot);
            assert!(visual.assembled.triangle_count > 20, "rolled {:?} mesh too few tris", item.slot);
            assembled_ok += 1;
        }
        eprintln!(
            "  [GEAR CENSUS ASSEMBLED] ok={assembled_ok}/{} fallback_stat_items={fallback_stat_count} (counts only; no game payloads logged)",
            rolled_items.len()
        );
        assert_eq!(assembled_ok, rolled_items.len());
    }

    #[test]
    fn cash_pickup_spec_uses_cooked_cash_static_mesh_and_fallback() {
        let cash = GearVisualSpec::cash_pickup();
        assert_eq!(cash.skeletal_mesh_path.as_deref(), Some(CASH_PICKUP_MESH));
        assert_eq!(CASH_PICKUP_MESH, "Prop_Pickups.Meshes.CashPickup");
        assert!(cash.is_static_mesh());
        assert!(!cash.is_gestalt());
        assert!(cash.has_3d_asset());

        let fallback = GearVisualSpec::cash_pickup_fallback();
        assert_eq!(fallback.skeletal_mesh_path.as_deref(), Some(CASH_PICKUP_FALLBACK_MESH));
        assert_eq!(CASH_PICKUP_FALLBACK_MESH, "Prop_Pickups.Meshes.Money_02");
        assert!(fallback.is_static_mesh());
        assert!(fallback.has_3d_asset());
    }

    #[test]
    fn deployed_skill_all_archetypes_produce_finite_multipart_transforms() {
        let archetypes = [
            (ActionSkillArchetype::DeployTurret, Some(DeployedSkillKind::SabreTurret)),
            (ActionSkillArchetype::StealthDecoy, Some(DeployedSkillKind::HolographicDecoy)),
            (ActionSkillArchetype::SummonCompanion, Some(DeployedSkillKind::Deathtrap)),
            (ActionSkillArchetype::DualWield, Some(DeployedSkillKind::OffHandGunzerk)),
            (ActionSkillArchetype::MeleeRampage, Some(DeployedSkillKind::BuzzAxe)),
            (ActionSkillArchetype::Phaselock, None),
        ];
        for (arch, expected) in archetypes {
            assert_eq!(DeployedSkillKind::from_action_skill_archetype(arch), expected);
        }

        let world_pos = [120.0f32, -45.0, 16.0];
        for kind in DeployedSkillKind::ALL {
            let hint = kind.asset_hint();
            assert_eq!(hint.kind, kind);
            assert!(
                !hint.package_hints.is_empty(),
                "{kind:?} must expose package_hints"
            );
            assert!(
                !hint.skeletal_mesh_hints.is_empty(),
                "{kind:?} must expose skeletal_mesh_hints"
            );
            assert!(!kind.label().is_empty());

            let parts = build_deployed_skill_render_parts(kind, world_pos, 0.4, 0.15, 1.25, 0.5);
            assert!(
                parts.len() >= 5,
                "{kind:?} expected multi-part 3D geometry (>=5 parts), got {}",
                parts.len()
            );

            for part in &parts {
                assert!(part.is_finite(), "{kind:?} part {} not finite: {part:?}", part.part_name);
                assert!(!part.part_name.is_empty());
                let center_pt = part.world_point([0.0, 0.0, 0.0]);
                for axis in 0..3 {
                    assert!(
                        (center_pt[axis] - part.world_center[axis]).abs() < 1e-3,
                        "{kind:?} part {} center mismatch on axis {axis}: got {:?} vs {:?}",
                        part.part_name,
                        center_pt,
                        part.world_center
                    );
                }
                // Check basis orthonormality and positive right-handed determinant.
                let a = [
                    [
                        f64::from(part.local_axes[0][0]),
                        f64::from(part.local_axes[0][1]),
                        f64::from(part.local_axes[0][2]),
                    ],
                    [
                        f64::from(part.local_axes[1][0]),
                        f64::from(part.local_axes[1][1]),
                        f64::from(part.local_axes[1][2]),
                    ],
                    [
                        f64::from(part.local_axes[2][0]),
                        f64::from(part.local_axes[2][1]),
                        f64::from(part.local_axes[2][2]),
                    ],
                ];
                for (idx, v) in a.iter().enumerate() {
                    let len = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
                    assert!(
                        (len - 1.0).abs() < 1e-4,
                        "{kind:?} part {} axis {idx} non-unit len={len:?}",
                        part.part_name
                    );
                }
                let cross_xy = [
                    a[0][1] * a[1][2] - a[0][2] * a[1][1],
                    a[0][2] * a[1][0] - a[0][0] * a[1][2],
                    a[0][0] * a[1][1] - a[0][1] * a[1][0],
                ];
                let det = cross_xy[0] * a[2][0] + cross_xy[1] * a[2][1] + cross_xy[2] * a[2][2];
                assert!(
                    (det - 1.0).abs() < 1e-4,
                    "{kind:?} part {} basis det={det:?} (expected +1)",
                    part.part_name
                );
            }

            let (mn, mx) = deployed_skill_bounds(&parts).expect("non-empty skill must have bounds");
            for axis in 0..3 {
                assert!(
                    mn[axis].is_finite() && mx[axis].is_finite() && mx[axis] > mn[axis],
                    "{kind:?} invalid bounds axis {axis}: mn={mn:?} mx={mx:?}"
                );
            }
        }
    }

    #[test]
    fn deployed_skill_sabre_turret_responds_to_aim_firing_and_optional_upgrades() {
        let pos = [100.0f32, 200.0, 10.0];
        let idle = build_deployed_skill_render_parts(DeployedSkillKind::SabreTurret, pos, 0.0, 0.0, 0.5, 0.0);
        let find = |list: &[DeployedSkillRenderPart], name: &str| -> DeployedSkillRenderPart {
            *list
                .iter()
                .find(|p| p.part_name == name)
                .unwrap_or_else(|| panic!("missing part {name}"))
        };

        // Grounded tripod legs + foot pads seated near ground Z.
        for i in 0..3 {
            let foot_name = match i {
                0 => "tripod_foot_0",
                1 => "tripod_foot_1",
                _ => "tripod_foot_2",
            };
            let foot = find(&idle, foot_name);
            assert!(
                (foot.world_center[2] - (pos[2] + 1.8)).abs() < 0.5,
                "{foot_name} must sit grounded near ground Z: {:?}",
                foot.world_center
            );
        }
        assert!(idle.iter().all(|p| !p.part_name.starts_with("muzzle_flash")));

        // Rotating yaw by +PI/2 turns barrels from +X toward +Y while pedestal stays anchored.
        let turned = build_deployed_skill_render_parts(
            DeployedSkillKind::SabreTurret,
            pos,
            std::f32::consts::FRAC_PI_2,
            0.0,
            0.5,
            0.0,
        );
        let b_idle = find(&idle, "barrel_left");
        let b_turn = find(&turned, "barrel_left");
        assert!(b_idle.world_center[0] > pos[0] + 15.0);
        assert!(b_turn.world_center[1] > pos[1] + 15.0);
        assert_eq!(find(&idle, "pedestal_core").world_center, find(&turned, "pedestal_core").world_center);

        // Pitching up raises barrel center Z while tripod stays grounded.
        let pitched = build_deployed_skill_render_parts(DeployedSkillKind::SabreTurret, pos, 0.0, 0.55, 0.5, 0.0);
        assert!(
            find(&pitched, "barrel_left").world_center[2] > b_idle.world_center[2] + 8.0,
            "positive aim_pitch_rad must elevate Sabre barrels"
        );

        // Firing flash spawns twin additive muzzle flashes, recoils barrels, and heats barrel glow.
        let firing = build_deployed_skill_render_parts(DeployedSkillKind::SabreTurret, pos, 0.0, 0.0, 0.5, 0.9);
        let flash_l = find(&firing, "muzzle_flash_left");
        let flash_r = find(&firing, "muzzle_flash_right");
        assert!(flash_l.additive && flash_r.additive);
        assert!(flash_l.emissive_color[0] > 1.5);
        assert!(
            find(&firing, "barrel_left").world_center[0] < b_idle.world_center[0] - 2.0,
            "firing_flash must recoil Sabre barrels"
        );
        assert!(find(&firing, "barrel_left").emissive_color[0] > b_idle.emissive_color[0]);

        // Optional Phalanx Shield dome + shoulder rocket pods.
        let opts = DeployedSkillVisualOptions::sabre_full_kit();
        let upgraded = build_deployed_skill_render_parts_with_options(
            DeployedSkillKind::SabreTurret, pos, 0.2, 0.1, 1.0, 0.5, opts,
        );
        let dome = find(&upgraded, "shield_dome_shell");
        assert_eq!(dome.primitive, DeployedSkillPrimitive::DomeShell);
        assert!(dome.additive && dome.opacity < 0.5);
        assert!(upgraded.iter().any(|p| p.part_name == "shield_dome_ring"));
        assert!(upgraded.iter().any(|p| p.part_name == "rocket_pod_left"));
        assert!(upgraded.iter().any(|p| p.part_name == "rocket_pod_right"));
        assert!(upgraded.iter().all(DeployedSkillRenderPart::is_finite));
    }

    #[test]
    fn deployed_skill_decoy_deathtrap_gunzerk_and_buzz_axe_respond_to_age_and_flash() {
        let pos = [0.0f32, 0.0, 0.0];
        let find = |list: &[DeployedSkillRenderPart], name: &str| -> DeployedSkillRenderPart {
            *list
                .iter()
                .find(|p| p.part_name == name)
                .unwrap_or_else(|| panic!("missing part {name}"))
        };

        // 1. Zer0 Holographic Decoy: grounded emitter, cyan upright silhouette, moving scanline pulse, flash surge.
        let decoy_a = build_deployed_skill_render_parts(DeployedSkillKind::HolographicDecoy, pos, 0.0, 0.0, 0.1, 0.0);
        let decoy_b = build_deployed_skill_render_parts(DeployedSkillKind::HolographicDecoy, pos, 0.0, 0.0, 0.45, 0.85);
        assert_eq!(find(&decoy_a, "emitter_disc").primitive, DeployedSkillPrimitive::Disc);
        let scan_a = find(&decoy_a, "decoy_scanline_primary");
        let scan_b = find(&decoy_b, "decoy_scanline_primary");
        assert!(
            (scan_a.world_center[2] - scan_b.world_center[2]).abs() > 5.0,
            "Decoy scanline height must sweep smoothly with age_s: a={:?} b={:?}",
            scan_a.world_center,
            scan_b.world_center
        );
        assert!(
            find(&decoy_b, "decoy_visor_glyph").emissive_color[2]
                > find(&decoy_a, "decoy_visor_glyph").emissive_color[2],
            "Decoy firing_flash must surge hologram emissive intensity"
        );

        // 2. Gaige Deathtrap: hovers cleanly above ground, bobs with age_s, crimson/amber eye flares with flash.
        let dt_a = build_deployed_skill_render_parts(DeployedSkillKind::Deathtrap, pos, 0.0, 0.0, 0.0, 0.0);
        let dt_b = build_deployed_skill_render_parts(DeployedSkillKind::Deathtrap, pos, 0.0, 0.4, 0.55, 1.0);
        let torso_a = find(&dt_a, "deathtrap_torso");
        let torso_b = find(&dt_b, "deathtrap_torso");
        assert!(torso_a.world_center[2] > 70.0, "Deathtrap must hover above ground");
        assert!(
            (torso_b.world_center[2] - torso_a.world_center[2]).abs() > 5.0,
            "Deathtrap hover height must bob smoothly with age_s: a={:?} b={:?}",
            torso_a.world_center,
            torso_b.world_center
        );
        let eye_a = find(&dt_a, "deathtrap_optic_eye");
        let eye_b = find(&dt_b, "deathtrap_optic_eye");
        assert!(
            eye_a.emissive_color[0] > eye_a.emissive_color[1]
                && eye_a.emissive_color[1] > eye_a.emissive_color[2],
            "Deathtrap optic eye must glow warm crimson/amber: {:?}",
            eye_a.emissive_color
        );
        assert!(eye_b.emissive_color[0] > eye_a.emissive_color[0]);
        assert!(eye_b.world_center[2] > eye_a.world_center[2]);

        // 3. Salvador Off-Hand Gunzerk: aims cleanly and spawns additive muzzle flash when firing.
        let gz_idle = build_deployed_skill_render_parts(DeployedSkillKind::OffHandGunzerk, pos, 0.0, 0.0, 0.2, 0.0);
        let gz_fire = build_deployed_skill_render_parts(DeployedSkillKind::OffHandGunzerk, pos, 0.8, 0.35, 0.2, 0.95);
        assert!(gz_idle.iter().all(|p| p.part_name != "gunzerk_muzzle_flash"));
        let gz_flash = find(&gz_fire, "gunzerk_muzzle_flash");
        assert!(gz_flash.additive && gz_flash.emissive_color[0] > 1.0);
        assert!(find(&gz_fire, "gunzerk_barrel").world_center[2] > find(&gz_idle, "gunzerk_barrel").world_center[2]);

        // 4. Krieg Buzz Axe: spinning sawblade disc rotates continuously with age_s and emits sparks on flash.
        let axe_a = build_deployed_skill_render_parts(DeployedSkillKind::BuzzAxe, pos, 0.0, 0.0, 0.0, 0.0);
        let axe_b = build_deployed_skill_render_parts(DeployedSkillKind::BuzzAxe, pos, 0.0, 0.0, 0.08, 0.9);
        let saw_a = find(&axe_a, "buzzaxe_sawblade");
        let saw_b = find(&axe_b, "buzzaxe_sawblade");
        assert_eq!(saw_a.primitive, DeployedSkillPrimitive::Disc);
        let dot_spin = saw_a.local_axes[0][0] * saw_b.local_axes[0][0]
            + saw_a.local_axes[0][1] * saw_b.local_axes[0][1]
            + saw_a.local_axes[0][2] * saw_b.local_axes[0][2];
        assert!(
            dot_spin < 0.5,
            "Buzz Axe sawblade basis must spin with age_s (dot={dot_spin:?})"
        );
        assert!(axe_b.iter().any(|p| p.part_name == "buzzaxe_spark_arc" && p.additive));
    }

    #[test]
    fn deployed_skill_sanitizes_non_finite_inputs() {
        for kind in DeployedSkillKind::ALL {
            assert!(
                build_deployed_skill_render_parts(kind, [f32::NAN, 0.0, 0.0], 0.0, 0.0, 0.0, 0.0).is_empty(),
                "{kind:?} must return empty vec on NaN world_pos"
            );
            assert!(
                build_deployed_skill_render_parts(kind, [0.0, f32::INFINITY, 0.0], 0.0, 0.0, 0.0, 0.0).is_empty(),
                "{kind:?} must return empty vec on Inf world_pos"
            );
            let sanitized = build_deployed_skill_render_parts(
                kind,
                [10.0, -20.0, 30.0],
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
            );
            assert!(!sanitized.is_empty(), "{kind:?} must survive non-finite scalars");
            assert!(
                sanitized.iter().all(DeployedSkillRenderPart::is_finite),
                "{kind:?} produced non-finite part from non-finite scalars"
            );
        }
    }
}
