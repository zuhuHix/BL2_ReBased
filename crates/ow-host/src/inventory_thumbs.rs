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
//! - Bounded LRU GPU cache (`128` textures, ~14 MiB VRAM cap), item visual-signature deduplication, reusable
//!   `(width, height)` offscreen scratch targets & readback staging buffers, bounded assembled part-template
//!   caching, prioritized per-frame render budgeting (`ThumbnailRenderBudget` / `render_batch_budgeted`), and
//!   occlusion-aware WGSL cell compositor with `contain` aspect-ratio fitting, scroll `clip_rect_px`, and up to 2
//!   screen-space `card_occluders_px` (**UNVERIFIED**).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ow_assets::gestalt_mesh::AssembledGestaltMesh;
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_core::{DetMap, ObjectPath, ParityMode};
use ow_core::num::{pow_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;

use crate::anim::gpu::{SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines};
use crate::frame::{
    Affine, Mat4, Placement, ToEngine, perspective_reverse_z_infinite, rotator_axes, view_matrix,
};
use crate::gear_visuals::{
    ARTIFACT_GESTALT_MESH, GRENADE_GESTALT_MESH, GearVisualSpec, SHIELD_GESTALT_DEF,
    SHIELD_GESTALT_MESH, SIREN_CLASSMOD_MESH, STARTUP_PACKAGE, assemble_gear_visual_with_cache,
};
use crate::inventory::{GearSlotKind, InventoryOverlayView};
use crate::inventory_movie::{
    CellVisualSlot, InventoryVisualLayout, STATUS_MENU_STAGE_HEIGHT, STATUS_MENU_STAGE_WIDTH,
};
use crate::loadout::{LoadoutSlot, WeaponFamily};
use crate::material::MaterialLibrary;
use crate::render::{DEPTH_FORMAT, Lighting};
use crate::scene::{Scene, SceneAssets};
use crate::ui::{ClipBounds, Menu3dTilt};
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
/// Internal 2x SSAA render target width for anti-aliased 3D gear thumbnails (`320x240 -> 160x120`; `UNVERIFIED`).
const GEAR_SSAA_WIDTH: u32 = GEAR_ICON_WIDTH * 2;
/// Internal 2x SSAA render target height for anti-aliased 3D gear thumbnails (`UNVERIFIED`).
const GEAR_SSAA_HEIGHT: u32 = GEAR_ICON_HEIGHT * 2;
/// Geometry margin in output pixels around 3D gear silhouettes leaving room for dilated comic ink + drop shadow
/// without grazing square cell borders (`UNVERIFIED` host calibration).
const GEAR_THUMB_GEOM_MARGIN_PX: f64 = 12.0;

/// Default bounded cache capacity (`128` textures, <= ~14 MiB VRAM, covering 8 equipped slots + full 39-item
/// backpack + Vendor stock + Buyback without eviction thrashing; `UNVERIFIED` host choice).
pub const DEFAULT_THUMB_CACHE_CAPACITY: usize = 128;
/// Default bounded capacity for reusable `(width, height)` offscreen scratch targets and staging readback
/// buffers in [`WeaponThumbRenderer`] (`UNVERIFIED` host tuning).
pub const DEFAULT_SCRATCH_POOL_CAPACITY: usize = 8;
/// Default bounded capacity for raw decoded base-Gestalt `NativeSkeletalMesh`es cached in [`WeaponThumbRenderer`]
/// (`UNVERIFIED` host tuning).
pub const DEFAULT_BASE_MESH_CACHE_CAPACITY: usize = 32;
/// Default bounded capacity for [`PartTemplateCache`] reusing compacted CPU weapon/gear vertex+index buffers and
/// precomputed camera framing across identical chassis/part combinations (`UNVERIFIED` host tuning).
pub const DEFAULT_PART_TEMPLATE_CACHE_CAPACITY: usize = 64;
/// Default per-frame thumbnail render cap for [`ThumbnailRenderBudget::default`] (`2` thumbnails/frame smoothly
/// fills a 39-item backpack over ~20 frames with zero single-frame opening stall; `UNVERIFIED` host tuning).
pub const DEFAULT_BUDGET_THUMBS_PER_FRAME: usize = 2;
/// Default per-frame cap on cold synchronous CPU 2x2-SSAA fallback icon rasterizations in [`ThumbnailRenderBudget`]
/// (`UNVERIFIED` host tuning).
pub const DEFAULT_BUDGET_CPU_FALLBACKS_PER_FRAME: usize = 4;

/// Maximum simultaneous screen-space item card occluders (`mainCard.bkgd`, `compareCard.bkgd`).
pub const MAX_CARD_OCCLUDERS: usize = 2;

/// Texture format shared by all cached 3D weapon and CPU-rendered gear thumbnails.
///
/// `SkinnedMesh` outputs linear RGB (hardware encodes linear -> sRGB into `Rgba8UnormSrgb`), and CPU icon
/// rasterizers emit sRGB RGBA8 bytes (hardware decodes sRGB -> linear on sample in [`InventoryThumbCompositor`]).
pub const THUMB_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Maximum texture mip dimension decoded/uploaded for `256x112` 3D weapon & gear thumbnails (`2048` preserves
/// crisp multi-part Gestalt & UHD `Remaster_*` atlas detail with tiny native GPU BC1/BC3 uploads; `UNVERIFIED`
/// host tuning).
pub const WEAPON_THUMB_MAX_MIP_DIM: u32 = 2048;
/// Maximum texture mip dimension decoded/uploaded for large interactive 3D Inspect meshes (`8192` unlocks full
/// `8192x4096` `DLC/Mancana` `Remaster_Common_GunMaterials` native GPU BC1/BC3 atlases, `4096x4096` weapon
/// textures, and `2048x2048` gear textures with zero artificial downscaling; `UNVERIFIED` host tuning).
pub const WEAPON_INSPECT_MAX_MIP_DIM: u32 = 8192;

/// Default vertical FOV in degrees for the 3D weapon thumbnail telephoto studio camera (`UNVERIFIED`).
pub const WEAPON_THUMB_FOV_DEG: f32 = 26.0;
/// Target transparent margin in output pixels around the inked 3D weapon silhouette (`tools/render_weapon_previews.py`
/// `final_margin = 4`; `UNVERIFIED`).
pub const WEAPON_THUMB_MARGIN_PX: f64 = 4.0;
/// Geometry margin in output pixels leaving ~4 px transparent border outside the ~1.5 px dilated comic ink outline
/// and subtle drop shadow (`UNVERIFIED`).
const WEAPON_THUMB_GEOM_MARGIN_PX: f64 = 5.5;
/// Target fraction of thumbnail half-extents filled by the weapon along the shorter axis (`UNVERIFIED`).
pub const WEAPON_THUMB_FILL_FRACTION: f64 =
    (WEAPON_THUMB_HEIGHT as f64 - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX) / WEAPON_THUMB_HEIGHT as f64;
/// Default level horizontal weapon profile matching real BL2 & `tools/render_weapon_previews.py` (`UNVERIFIED`).
const WEAPON_THUMB_NOSE_UP_DEG: f64 = 0.0;
/// Side-3/4 horizontal camera yaw in degrees: base `+90°` places the camera on `-Y` looking toward `+Y` so the
/// aligned `+X` barrel/muzzle faces **LEFT** (matching BL2 & `tools/render_weapon_previews.py` `side=-1`), and
/// `+14°` (`+104°` total) turns the muzzle gently toward the camera for crisp 3/4 depth (`UNVERIFIED`).
const WEAPON_THUMB_CAM_YAW_DEG: f64 = 104.0;
/// Slight downward camera pitch in degrees (`7°` matching `tools/render_weapon_previews.py:783`) so top rails,
/// scopes, and receiver bevels read clearly (`UNVERIFIED`).
const WEAPON_THUMB_CAM_PITCH_DEG: f64 = -7.0;

/// Per-family Borderlands 2 inventory weapon thumbnail camera pose and framing calibration
/// (**UNVERIFIED** clean-room host calibration).
///
/// Every family keeps BL2's iconic side-profile 3/4 silhouette facing **LEFT** (`+X` barrel -> left), with
/// tailored yaw, slight top-down pitch (negative UE3 pitch), subtle upward nose tilt, and calibrated
/// horizontal/vertical fill fractions so pistols stay compact, rifles/shotguns/launchers fill cleanly, and
/// sniper rifles keep long thin barrels & scopes crisp without clipping dilated comic ink at cell edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponThumbPose {
    /// Side-3/4 horizontal camera yaw in degrees (`> 90°` turns the left-facing muzzle gently toward camera).
    pub cam_yaw_deg: f64,
    /// Camera pitch in degrees (negative = slight top-down elevation showing top rails and scopes).
    pub cam_pitch_deg: f64,
    /// Subtle upward barrel nose-up tilt in degrees (`0.0` = level).
    pub nose_up_deg: f64,
    /// Target horizontal NDC half-extent fill fraction (clamped safely inside ink margin).
    pub fill_x: f64,
    /// Target vertical NDC half-extent fill fraction (clamped safely inside ink margin).
    pub fill_y: f64,
}

impl WeaponThumbPose {
    /// Returns the calibrated 1:1 per-family Borderlands 2 inventory thumbnail pose (**UNVERIFIED** host calibration).
    pub const fn for_family(family: WeaponFamily) -> Self {
        match family {
            // Compact pistol silhouette: avoid vertical bloating while adding a dynamic +4° nose-up tilt.
            WeaponFamily::Pistol => Self {
                cam_yaw_deg: 106.0,
                cam_pitch_deg: -8.0,
                nose_up_deg: 4.0,
                fill_x: 0.90,
                fill_y: 0.78,
            },
            // Compact SMG: balanced vertical fill + gentle 2° nose-up energy.
            WeaponFamily::Smg => Self {
                cam_yaw_deg: 105.0,
                cam_pitch_deg: -7.0,
                nose_up_deg: 2.0,
                fill_x: 0.91,
                fill_y: 0.82,
            },
            // Assault rifle: crisp wide profile filling 92% width with subtle 1° nose-up.
            WeaponFamily::AssaultRifle => Self {
                cam_yaw_deg: 103.0,
                cam_pitch_deg: -7.0,
                nose_up_deg: 1.0,
                fill_x: 0.92,
                fill_y: 0.88,
            },
            // Shotgun: bold side-3/4 receiver & barrel filling 92% width.
            WeaponFamily::Shotgun => Self {
                cam_yaw_deg: 104.0,
                cam_pitch_deg: -7.0,
                nose_up_deg: 1.0,
                fill_x: 0.92,
                fill_y: 0.88,
            },
            // Sniper rifle: level & closer to pure side profile (101°) so long thin barrel + scope stay razor-crisp.
            WeaponFamily::SniperRifle => Self {
                cam_yaw_deg: 101.0,
                cam_pitch_deg: -6.0,
                nose_up_deg: 0.0,
                fill_x: 0.95,
                fill_y: 0.88,
            },
            // Rocket launcher: slightly elevated -8° pitch & +2° nose-up showing the tube + muzzle clearly.
            WeaponFamily::Launcher => Self {
                cam_yaw_deg: 104.0,
                cam_pitch_deg: -8.0,
                nose_up_deg: 2.0,
                fill_x: 0.93,
                fill_y: 0.88,
            },
        }
    }

    /// Computes camera-relative BL2 studio lighting matched to this pose's camera yaw & pitch (`UNVERIFIED`).
    pub fn studio_lighting(self) -> Lighting {
        let cam_rot = Rotator::new(deg_to_ru(self.cam_pitch_deg), deg_to_ru(self.cam_yaw_deg), 0);
        let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);
        studio_weapon_lighting_for_basis(cam_fwd, cam_right, cam_up)
    }
}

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

fn fnv1a_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
}

fn fnv1a_part_overrides(overrides: &[(String, [f32; 4])]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, val) in overrides {
        for b in name.bytes() {
            fnv1a_bytes(&mut hash, &[b.to_ascii_lowercase()]);
        }
        fnv1a_bytes(&mut hash, &[0xff]);
        for &c in val {
            let bits = if c.is_finite() {
                if c == 0.0 { 0u32 } else { c.to_bits() }
            } else {
                0x7fc0_0000
            };
            fnv1a_bytes(&mut hash, &bits.to_le_bytes());
        }
    }
    hash
}

/// Zero-allocation deterministic visual fingerprint of a [`LoadoutSlot`] used by [`InventoryThumbCache`]'s fast
/// `item_id -> ThumbKey` table to validate cache hits without cloning `String`s or `Vec<String>`.
fn weapon_slot_fingerprint(slot: &LoadoutSlot) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let fam_byte = match slot.weapon_type {
        WeaponFamily::Pistol => 1u8,
        WeaponFamily::Smg => 2,
        WeaponFamily::AssaultRifle => 3,
        WeaponFamily::Shotgun => 4,
        WeaponFamily::SniperRifle => 5,
        WeaponFamily::Launcher => 6,
    };
    fnv1a_bytes(&mut hash, &[fam_byte]);
    if let Some(p) = slot.gestalt_def_path.as_deref() {
        fnv1a_bytes(&mut hash, &[1]);
        fnv1a_bytes(&mut hash, p.as_bytes());
    } else {
        fnv1a_bytes(&mut hash, &[0]);
    }
    fnv1a_bytes(&mut hash, &(slot.gestalt_fragments.len() as u64).to_le_bytes());
    for f in &slot.gestalt_fragments {
        fnv1a_bytes(&mut hash, &[0xfe]);
        fnv1a_bytes(&mut hash, f.as_bytes());
    }
    fnv1a_bytes(&mut hash, &(slot.nongestalt_meshes.len() as u64).to_le_bytes());
    for m in &slot.nongestalt_meshes {
        fnv1a_bytes(&mut hash, &[0xfd]);
        fnv1a_bytes(&mut hash, m.as_bytes());
    }
    if let Some(s) = slot.skin_material_path.as_deref() {
        fnv1a_bytes(&mut hash, &[1]);
        fnv1a_bytes(&mut hash, s.as_bytes());
    } else {
        fnv1a_bytes(&mut hash, &[0]);
    }
    fnv1a_bytes(&mut hash, &fnv1a_part_overrides(&slot.part_vector_overrides).to_le_bytes());
    fnv1a_bytes(&mut hash, &quantize_rgb(slot.rarity_color));
    hash
}

/// Zero-allocation deterministic visual fingerprint of a 3D gear item used by [`InventoryThumbCache`]'s fast
/// `item_id -> ThumbKey` table to validate cache hits without cloning `String`s or `Vec<String>`.
fn gear_visual_fingerprint(
    kind: GearSlotKind,
    spec: &GearVisualSpec,
    rarity_color: [f32; 3],
) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let kind_byte = match kind {
        GearSlotKind::Shield => 1u8,
        GearSlotKind::GrenadeMod => 2,
        GearSlotKind::ClassMod => 3,
        GearSlotKind::Relic => 4,
    };
    fnv1a_bytes(&mut hash, &[kind_byte]);
    for opt in [
        spec.gestalt_def_path.as_deref(),
        spec.gestalt_mesh_path.as_deref(),
        spec.skeletal_mesh_path.as_deref(),
        spec.material_path.as_deref(),
    ] {
        if let Some(s) = opt {
            fnv1a_bytes(&mut hash, &[1]);
            fnv1a_bytes(&mut hash, s.as_bytes());
        } else {
            fnv1a_bytes(&mut hash, &[0]);
        }
    }
    fnv1a_bytes(&mut hash, &(spec.gestalt_fragments.len() as u64).to_le_bytes());
    for f in &spec.gestalt_fragments {
        fnv1a_bytes(&mut hash, &[0xfe]);
        fnv1a_bytes(&mut hash, f.as_bytes());
    }
    fnv1a_bytes(&mut hash, &quantize_rgb(rarity_color));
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
        nongestalt_meshes: Vec<String>,
        skin_material_path: Option<String>,
        part_override_hash: u64,
        rarity_rgb: [u8; 3],
    },
    /// Fallback 2D silhouette weapon icon (shared across identical family + rarity).
    WeaponFallback {
        family: WeaponFamily,
        rarity_rgb: [u8; 3],
    },
    /// Real 3D BL2 gear item (Shield, Grenade Mod, Class Mod, or Relic) keyed by item id + visual recipe.
    Gear3d {
        item_id: u64,
        kind: GearSlotKind,
        spec: GearVisualSpec,
        rarity_rgb: [u8; 3],
    },
    /// Anti-aliased 2D SDF gear fallback icon (shared across identical gear slot kind + rarity).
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
            nongestalt_meshes: slot.nongestalt_meshes.clone(),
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

    /// Builds the deterministic [`ThumbKey`] for a 3D BL2 non-weapon gear item.
    pub fn for_gear_3d(
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
    ) -> Self {
        Self::Gear3d {
            item_id,
            kind,
            spec: spec.clone(),
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Builds the deterministic [`ThumbKey`] for a non-weapon 2D fallback gear slot icon.
    pub fn for_gear(kind: GearSlotKind, rarity_color: [f32; 3]) -> Self {
        Self::Gear {
            kind,
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Projects this cache key into its item-ID-independent [`ItemVisualSignature`] for cross-menu visual
    /// deduplication (e.g. Vendor stock purchased into Backpack or duplicate gear items).
    pub fn visual_signature(&self) -> ItemVisualSignature {
        ItemVisualSignature::from_thumb_key(self)
    }

    /// Projects this cache key into its geometry-only [`PartTemplateKey`] (if 3D) so identical chassis/part
    /// combinations reuse assembled CPU vertex/index buffers regardless of skin or rarity.
    pub fn part_template_key(&self) -> Option<PartTemplateKey> {
        self.visual_signature().part_template_key()
    }
}

/// Deterministic geometry-only chassis & part combination key (`BTreeMap`-ordered, excluding `item_id`, skin
/// material, part vector overrides, and rarity color) so identical weapon/gear part templates share one cached
/// CPU [`AssembledPartTemplate`] vertex/index buffer (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartTemplateKey {
    Weapon {
        family: WeaponFamily,
        gestalt_def_path: Option<String>,
        gestalt_fragments: Vec<String>,
        nongestalt_meshes: Vec<String>,
    },
    Gear {
        kind: GearSlotKind,
        gestalt_def_path: Option<String>,
        gestalt_mesh_path: Option<String>,
        gestalt_fragments: Vec<String>,
        skeletal_mesh_path: Option<String>,
    },
}

impl PartTemplateKey {
    /// Builds the deterministic [`PartTemplateKey`] for a rolled [`LoadoutSlot`].
    pub fn for_weapon(slot: &LoadoutSlot) -> Self {
        Self::Weapon {
            family: slot.weapon_type,
            gestalt_def_path: slot.gestalt_def_path.clone(),
            gestalt_fragments: slot.gestalt_fragments.clone(),
            nongestalt_meshes: slot.nongestalt_meshes.clone(),
        }
    }

    /// Builds the deterministic [`PartTemplateKey`] for a 3D non-weapon gear item.
    pub fn for_gear(kind: GearSlotKind, spec: &GearVisualSpec) -> Self {
        Self::Gear {
            kind,
            gestalt_def_path: spec.gestalt_def_path.clone(),
            gestalt_mesh_path: spec.gestalt_mesh_path.clone(),
            gestalt_fragments: spec.gestalt_fragments.clone(),
            skeletal_mesh_path: spec.skeletal_mesh_path.clone(),
        }
    }

    /// Deterministic 64-bit FNV-1a fingerprint of this chassis/part template.
    pub fn fingerprint(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        match self {
            Self::Weapon {
                family,
                gestalt_def_path,
                gestalt_fragments,
                nongestalt_meshes,
            } => {
                let fam_byte = match family {
                    WeaponFamily::Pistol => 1u8,
                    WeaponFamily::Smg => 2,
                    WeaponFamily::AssaultRifle => 3,
                    WeaponFamily::Shotgun => 4,
                    WeaponFamily::SniperRifle => 5,
                    WeaponFamily::Launcher => 6,
                };
                fnv1a_bytes(&mut hash, &[0x11, fam_byte]);
                if let Some(p) = gestalt_def_path.as_deref() {
                    fnv1a_bytes(&mut hash, &[1]);
                    fnv1a_bytes(&mut hash, p.as_bytes());
                } else {
                    fnv1a_bytes(&mut hash, &[0]);
                }
                fnv1a_bytes(&mut hash, &(gestalt_fragments.len() as u64).to_le_bytes());
                for f in gestalt_fragments {
                    fnv1a_bytes(&mut hash, &[0xfe]);
                    fnv1a_bytes(&mut hash, f.as_bytes());
                }
                fnv1a_bytes(&mut hash, &(nongestalt_meshes.len() as u64).to_le_bytes());
                for m in nongestalt_meshes {
                    fnv1a_bytes(&mut hash, &[0xfd]);
                    fnv1a_bytes(&mut hash, m.as_bytes());
                }
            }
            Self::Gear {
                kind,
                gestalt_def_path,
                gestalt_mesh_path,
                gestalt_fragments,
                skeletal_mesh_path,
            } => {
                let kind_byte = match kind {
                    GearSlotKind::Shield => 1u8,
                    GearSlotKind::GrenadeMod => 2,
                    GearSlotKind::ClassMod => 3,
                    GearSlotKind::Relic => 4,
                };
                fnv1a_bytes(&mut hash, &[0x22, kind_byte]);
                for opt in [
                    gestalt_def_path.as_deref(),
                    gestalt_mesh_path.as_deref(),
                    skeletal_mesh_path.as_deref(),
                ] {
                    if let Some(s) = opt {
                        fnv1a_bytes(&mut hash, &[1]);
                        fnv1a_bytes(&mut hash, s.as_bytes());
                    } else {
                        fnv1a_bytes(&mut hash, &[0]);
                    }
                }
                fnv1a_bytes(&mut hash, &(gestalt_fragments.len() as u64).to_le_bytes());
                for f in gestalt_fragments {
                    fnv1a_bytes(&mut hash, &[0xfe]);
                    fnv1a_bytes(&mut hash, f.as_bytes());
                }
            }
        }
        hash
    }
}

/// Deterministic item-ID-independent visual signature identifying a rendered inventory or vendor thumbnail
/// (`O(log N)` lookup via `BTreeMap`). Two items with distinct `item_id`s (e.g. a Vendor weapon bought into
/// Backpack, duplicate stock items, or reopened menu views) share the same `ItemVisualSignature` and hit the
/// thumbnail cache with `0` GPU renders (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ItemVisualSignature {
    Weapon3d {
        family: WeaponFamily,
        gestalt_def_path: Option<String>,
        gestalt_fragments: Vec<String>,
        nongestalt_meshes: Vec<String>,
        skin_material_path: Option<String>,
        part_override_hash: u64,
        rarity_rgb: [u8; 3],
    },
    WeaponFallback {
        family: WeaponFamily,
        rarity_rgb: [u8; 3],
    },
    Gear3d {
        kind: GearSlotKind,
        spec: GearVisualSpec,
        rarity_rgb: [u8; 3],
    },
    GearFallback {
        kind: GearSlotKind,
        rarity_rgb: [u8; 3],
    },
}

impl ItemVisualSignature {
    /// Builds the deterministic [`ItemVisualSignature`] for a rolled [`LoadoutSlot`].
    pub fn for_weapon(slot: &LoadoutSlot) -> Self {
        Self::Weapon3d {
            family: slot.weapon_type,
            gestalt_def_path: slot.gestalt_def_path.clone(),
            gestalt_fragments: slot.gestalt_fragments.clone(),
            nongestalt_meshes: slot.nongestalt_meshes.clone(),
            skin_material_path: slot.skin_material_path.clone(),
            part_override_hash: fnv1a_part_overrides(&slot.part_vector_overrides),
            rarity_rgb: quantize_rgb(slot.rarity_color),
        }
    }

    /// Builds the deterministic [`ItemVisualSignature`] for a fallback 2D weapon silhouette.
    pub fn for_weapon_fallback(family: WeaponFamily, rarity_color: [f32; 3]) -> Self {
        Self::WeaponFallback {
            family,
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Builds the deterministic [`ItemVisualSignature`] for a 3D non-weapon gear item.
    pub fn for_gear_3d(
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
    ) -> Self {
        Self::Gear3d {
            kind,
            spec: spec.clone(),
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Builds the deterministic [`ItemVisualSignature`] for a 2D fallback gear icon.
    pub fn for_gear_fallback(kind: GearSlotKind, rarity_color: [f32; 3]) -> Self {
        Self::GearFallback {
            kind,
            rarity_rgb: quantize_rgb(rarity_color),
        }
    }

    /// Projects a [`ThumbKey`] into its item-ID-independent [`ItemVisualSignature`].
    pub fn from_thumb_key(key: &ThumbKey) -> Self {
        match key {
            ThumbKey::Weapon3d {
                family,
                gestalt_def_path,
                gestalt_fragments,
                nongestalt_meshes,
                skin_material_path,
                part_override_hash,
                rarity_rgb,
                ..
            } => Self::Weapon3d {
                family: *family,
                gestalt_def_path: gestalt_def_path.clone(),
                gestalt_fragments: gestalt_fragments.clone(),
                nongestalt_meshes: nongestalt_meshes.clone(),
                skin_material_path: skin_material_path.clone(),
                part_override_hash: *part_override_hash,
                rarity_rgb: *rarity_rgb,
            },
            ThumbKey::WeaponFallback { family, rarity_rgb } => Self::WeaponFallback {
                family: *family,
                rarity_rgb: *rarity_rgb,
            },
            ThumbKey::Gear3d {
                kind,
                spec,
                rarity_rgb,
                ..
            } => Self::Gear3d {
                kind: *kind,
                spec: spec.clone(),
                rarity_rgb: *rarity_rgb,
            },
            ThumbKey::Gear { kind, rarity_rgb } => Self::GearFallback {
                kind: *kind,
                rarity_rgb: *rarity_rgb,
            },
        }
    }

    /// Returns the geometry-only [`PartTemplateKey`] if this signature describes a 3D weapon or 3D gear item.
    pub fn part_template_key(&self) -> Option<PartTemplateKey> {
        match self {
            Self::Weapon3d {
                family,
                gestalt_def_path,
                gestalt_fragments,
                nongestalt_meshes,
                ..
            } => Some(PartTemplateKey::Weapon {
                family: *family,
                gestalt_def_path: gestalt_def_path.clone(),
                gestalt_fragments: gestalt_fragments.clone(),
                nongestalt_meshes: nongestalt_meshes.clone(),
            }),
            Self::Gear3d { kind, spec, .. } => Some(PartTemplateKey::for_gear(*kind, spec)),
            Self::WeaponFallback { .. } | Self::GearFallback { .. } => None,
        }
    }

    /// Deterministic 64-bit FNV-1a fingerprint of this visual signature.
    pub fn fingerprint(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        match self {
            Self::Weapon3d {
                family,
                gestalt_def_path,
                gestalt_fragments,
                nongestalt_meshes,
                skin_material_path,
                part_override_hash,
                rarity_rgb,
            } => {
                let tpl = PartTemplateKey::Weapon {
                    family: *family,
                    gestalt_def_path: gestalt_def_path.clone(),
                    gestalt_fragments: gestalt_fragments.clone(),
                    nongestalt_meshes: nongestalt_meshes.clone(),
                };
                fnv1a_bytes(&mut hash, &[0x01]);
                fnv1a_bytes(&mut hash, &tpl.fingerprint().to_le_bytes());
                if let Some(s) = skin_material_path.as_deref() {
                    fnv1a_bytes(&mut hash, &[1]);
                    fnv1a_bytes(&mut hash, s.as_bytes());
                } else {
                    fnv1a_bytes(&mut hash, &[0]);
                }
                fnv1a_bytes(&mut hash, &part_override_hash.to_le_bytes());
                fnv1a_bytes(&mut hash, rarity_rgb);
            }
            Self::WeaponFallback { family, rarity_rgb } => {
                let fam_byte = match family {
                    WeaponFamily::Pistol => 1u8,
                    WeaponFamily::Smg => 2,
                    WeaponFamily::AssaultRifle => 3,
                    WeaponFamily::Shotgun => 4,
                    WeaponFamily::SniperRifle => 5,
                    WeaponFamily::Launcher => 6,
                };
                fnv1a_bytes(&mut hash, &[0x02, fam_byte]);
                fnv1a_bytes(&mut hash, rarity_rgb);
            }
            Self::Gear3d {
                kind,
                spec,
                rarity_rgb,
            } => {
                fnv1a_bytes(&mut hash, &[0x03]);
                fnv1a_bytes(&mut hash, &PartTemplateKey::for_gear(*kind, spec).fingerprint().to_le_bytes());
                if let Some(m) = spec.material_path.as_deref() {
                    fnv1a_bytes(&mut hash, &[1]);
                    fnv1a_bytes(&mut hash, m.as_bytes());
                } else {
                    fnv1a_bytes(&mut hash, &[0]);
                }
                fnv1a_bytes(&mut hash, rarity_rgb);
            }
            Self::GearFallback { kind, rarity_rgb } => {
                let kind_byte = match kind {
                    GearSlotKind::Shield => 1u8,
                    GearSlotKind::GrenadeMod => 2,
                    GearSlotKind::ClassMod => 3,
                    GearSlotKind::Relic => 4,
                };
                fnv1a_bytes(&mut hash, &[0x04, kind_byte]);
                fnv1a_bytes(&mut hash, rarity_rgb);
            }
        }
        hash
    }
}

/// Deterministic bounded LRU cache backed by `BTreeMap` + monotonic access counter (`O(log N)` lookup, touch,
/// insert, and eviction with strictly deterministic ordering and zero non-deterministic hashing; `UNVERIFIED`).
#[derive(Debug, Clone)]
pub struct ThumbLruCache<K, V> {
    capacity: usize,
    access_counter: u64,
    entries: BTreeMap<K, (V, u64)>,
    lru_order: BTreeMap<u64, K>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<K: Ord, V> Default for ThumbLruCache<K, V> {
    fn default() -> Self {
        Self::new(DEFAULT_THUMB_CACHE_CAPACITY)
    }
}

impl<K: Ord, V> ThumbLruCache<K, V> {
    /// Creates an empty bounded LRU cache with capacity `capacity.max(1)`.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            access_counter: 0,
            entries: BTreeMap::new(),
            lru_order: BTreeMap::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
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

    pub fn access_counter(&self) -> u64 {
        self.access_counter
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Immutably peeks an entry without updating its LRU access timestamp.
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(v, _)| v)
    }

    /// Clears all cached entries while preserving cumulative hit/miss/eviction counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.lru_order.clear();
    }

    fn next_access_tick(&mut self) -> u64 {
        self.access_counter = self.access_counter.saturating_add(1);
        self.access_counter
    }
}

impl<K: Clone + Ord, V> ThumbLruCache<K, V> {
    /// Returns cached keys ordered strictly from least-recently-used (oldest) to most-recently-used (newest).
    pub fn lru_keys_oldest_first(&self) -> Vec<K> {
        self.lru_order.values().cloned().collect()
    }

    /// Looks up `key` in `O(log N)`, promoting it to most-recently-used without cloning `K` and incrementing `hits`.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let old_tick = self.entries.get(key)?.1;
        let new_tick = self.next_access_tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.1 = new_tick;
        }
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(new_tick, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        self.entries.get(key).map(|(v, _)| v)
    }

    /// Mutable lookup promoting `key` to most-recently-used in `O(log N)` without cloning `K` and incrementing `hits`.
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let old_tick = self.entries.get(key)?.1;
        let new_tick = self.next_access_tick();
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(new_tick, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.1 = new_tick;
        Some(&mut entry.0)
    }

    /// Inserts `(key, value)` in `O(log N)`, evicting the least-recently-used entry if full and returning the
    /// evicted `(K, V)` pair (if any). Overwriting an existing key updates its value and LRU rank without
    /// evicting another entry.
    pub fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        if let Some(existing) = self.entries.get_mut(&key) {
            let old_tick = existing.1;
            existing.0 = value;
            let new_tick = self.next_access_tick();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.1 = new_tick;
            }
            self.lru_order.remove(&old_tick);
            self.lru_order.insert(new_tick, key);
            return None;
        }

        let mut evicted = None;
        if self.entries.len() >= self.capacity
            && let Some((_, oldest_key)) = self.lru_order.pop_first()
            && let Some((oldest_val, _)) = self.entries.remove(&oldest_key)
        {
            self.evictions = self.evictions.saturating_add(1);
            evicted = Some((oldest_key, oldest_val));
        }

        let new_tick = self.next_access_tick();
        self.lru_order.insert(new_tick, key.clone());
        self.entries.insert(key, (value, new_tick));
        evicted
    }

    /// Removes `key` from the cache if present.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let (val, old_tick) = self.entries.remove(key)?;
        self.lru_order.remove(&old_tick);
        Some(val)
    }

    /// Returns a reference to the cached value for `key` (updating LRU rank and skipping `make` completely on
    /// hit), or invokes `make()` once on miss, caches the result with deterministic LRU eviction, and returns it.
    pub fn get_or_insert_with<E, F>(&mut self, key: K, make: F) -> Result<&V, E>
    where
        F: FnOnce() -> Result<V, E>,
    {
        use std::collections::btree_map::Entry;
        if self.entries.contains_key(&key) {
            self.access_counter = self.access_counter.saturating_add(1);
            let new_tick = self.access_counter;
            self.hits = self.hits.saturating_add(1);
            match self.entries.entry(key) {
                Entry::Occupied(mut occ) => {
                    let old_tick = occ.get().1;
                    occ.get_mut().1 = new_tick;
                    if let Some(moved_key) = self.lru_order.remove(&old_tick) {
                        self.lru_order.insert(new_tick, moved_key);
                    }
                    Ok(&occ.into_mut().0)
                }
                Entry::Vacant(vac) => {
                    let value = make()?;
                    self.lru_order.insert(new_tick, vac.key().clone());
                    Ok(&vac.insert((value, new_tick)).0)
                }
            }
        } else {
            self.misses = self.misses.saturating_add(1);
            let value = make()?;
            if self.entries.len() >= self.capacity
                && let Some((_, oldest_key)) = self.lru_order.pop_first()
                && self.entries.remove(&oldest_key).is_some()
            {
                self.evictions = self.evictions.saturating_add(1);
            }
            self.access_counter = self.access_counter.saturating_add(1);
            let new_tick = self.access_counter;
            self.lru_order.insert(new_tick, key.clone());
            let entry = match self.entries.entry(key) {
                Entry::Occupied(mut occ) => {
                    let old_tick = occ.get().1;
                    self.lru_order.remove(&old_tick);
                    occ.insert((value, new_tick));
                    occ.into_mut()
                }
                Entry::Vacant(vac) => vac.insert((value, new_tick)),
            };
            Ok(&entry.0)
        }
    }

    /// Executes a prioritized, deduplicated, per-frame budgeted render batch against this cache.
    pub fn render_batch_budgeted<E, F>(
        &mut self,
        budget: &mut ThumbnailRenderBudget,
        requests: &[ThumbnailBatchRequest<K>],
        render_one: F,
    ) -> BudgetedBatchReport
    where
        F: FnMut(&K) -> Result<V, E>,
    {
        render_batch_budgeted(self, budget, requests, render_one)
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

/// Camera-relative studio lighting preset so the camera-facing side of the weapon always receives a bright warm
/// key from upper-front-left (matching `tools/render_weapon_previews.py:523`), a cool ECHO sky rim on top bevels,
/// and a lifted underside fill (`UNVERIFIED` host approximation).
pub fn studio_weapon_lighting_for_basis(
    cam_fwd: [f64; 3],
    cam_right: [f64; 3],
    cam_up: [f64; 3],
) -> Lighting {
    let eye_dir = [-cam_fwd[0], -cam_fwd[1], -cam_fwd[2]];
    let key = [
        (-0.45 * cam_right[0] + 0.65 * cam_up[0] + 0.72 * eye_dir[0]) as f32,
        (-0.45 * cam_right[1] + 0.65 * cam_up[1] + 0.72 * eye_dir[1]) as f32,
        (-0.45 * cam_right[2] + 0.65 * cam_up[2] + 0.72 * eye_dir[2]) as f32,
    ];
    Lighting {
        sun_direction: normalize3_f32(key),
        sun: [1.34, 1.26, 1.14],
        sky_upper: [0.58, 0.72, 0.90],
        sky_lower: [0.30, 0.33, 0.40],
        exposure: 1.18,
        ..Lighting::viewer()
    }
}

/// Camera-relative balanced studio lighting preset for full-screen `1280x720` 3D Inspect mode
/// (`UNVERIFIED` host approximation).
///
/// Uses lower key intensity and exposure than [`studio_weapon_lighting_for_basis`] so glossy metallic
/// weapons and gear retain crisp material detail instead of blowing out to clipped white at full-screen
/// Inspect scale, while leaving small `256x112` / `160x120` thumbnail lighting unchanged.
pub fn studio_inspect_lighting_for_basis(
    cam_fwd: [f64; 3],
    cam_right: [f64; 3],
    cam_up: [f64; 3],
) -> Lighting {
    let eye_dir = [-cam_fwd[0], -cam_fwd[1], -cam_fwd[2]];
    let key = [
        (-0.45 * cam_right[0] + 0.65 * cam_up[0] + 0.72 * eye_dir[0]) as f32,
        (-0.45 * cam_right[1] + 0.65 * cam_up[1] + 0.72 * eye_dir[1]) as f32,
        (-0.45 * cam_right[2] + 0.65 * cam_up[2] + 0.72 * eye_dir[2]) as f32,
    ];
    Lighting {
        sun_direction: normalize3_f32(key),
        sun: [1.06, 1.01, 0.94],
        sky_upper: [0.36, 0.46, 0.60],
        sky_lower: [0.15, 0.17, 0.22],
        exposure: 0.98,
        ..Lighting::viewer()
    }
}

/// Crisp studio lighting preset for left-facing 3D weapon inventory thumbnails (`UNVERIFIED` host approximation).
///
/// Uses a bright warm key shining from upper-front-left onto the weapon's camera-facing `-Y` profile face, a cool
/// ECHO sky rim on top bevels, and a lifted underside fill so dark gunmetal pops clearly against BL2's dark
/// blue-steel cells.
pub fn studio_weapon_lighting() -> Lighting {
    let cam_rot = Rotator::new(
        deg_to_ru(WEAPON_THUMB_CAM_PITCH_DEG),
        deg_to_ru(WEAPON_THUMB_CAM_YAW_DEG),
        0,
    );
    let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);
    studio_weapon_lighting_for_basis(cam_fwd, cam_right, cam_up)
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

/// Shared helper computing the centered world placement, rest-pose skinned vertex cloud, and centered AABB
/// bounds for any skeletal mesh vertex slice + bind palette under `base_rot`.
fn compute_centered_vertices_with_rot(
    vertices: &[ow_assets::skeletal::SkinVertex],
    bind_palette: &[Mat4],
    base_rot: Affine,
    mesh_label: &str,
) -> Result<(Affine, Vec<[f64; 3]>, [f32; 3], [f32; 3]), String> {
    if vertices.is_empty() {
        return Err(format!("{mesh_label} mesh has no vertices"));
    }
    let mut rotated_pts: Vec<[f64; 3]> = Vec::with_capacity(vertices.len());
    let mut aabb_min = [f64::INFINITY; 3];
    let mut aabb_max = [f64::NEG_INFINITY; 3];
    for v in vertices {
        let sp = bind_skinned_vertex_position(v, bind_palette);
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
        return Err(format!("{mesh_label} mesh has no finite vertices"));
    }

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
        return Err(format!("computed {mesh_label} thumbnail placement is not finite"));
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
    if !centered_min.iter().all(|c| c.is_finite()) || !centered_max.iter().all(|c| c.is_finite()) {
        return Err(format!("computed {mesh_label} thumbnail bounds are not finite"));
    }
    Ok((placement, centered_pts, centered_min, centered_max))
}

/// Computes the world-space placement (aligning BL2's `-Y` barrel onto `+X`, applying an optional subtle
/// `nose_up_deg` pitch, and centering the rest-pose AABB at origin), centered vertex cloud, and centered AABB
/// bounds for a [`WeaponVisualSlot`].
fn compute_centered_weapon_geometry_with_nose_up(
    visual: &WeaponVisualSlot,
    nose_up_deg: f64,
) -> Result<(Affine, Vec<[f64; 3]>, [f32; 3], [f32; 3]), String> {
    let align_axes = native_weapon_bone_alignment();
    let base_rot = if nose_up_deg.is_finite() && nose_up_deg.abs() > 1e-6 {
        let nose_up = Placement::new(
            [0.0, 0.0, 0.0],
            Rotator::new(deg_to_ru(nose_up_deg), 0, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine()
        .ok_or_else(|| "invalid nose-up placement".to_string())?;
        align_axes.then(&nose_up)
    } else {
        align_axes
    };
    compute_centered_vertices_with_rot(
        &visual.assembled.mesh.vertices,
        &visual.bind_palette,
        base_rot,
        "weapon",
    )
}

fn compute_centered_weapon_geometry(
    visual: &WeaponVisualSlot,
) -> Result<(Affine, Vec<[f64; 3]>, [f32; 3], [f32; 3]), String> {
    compute_centered_weapon_geometry_with_nose_up(visual, WEAPON_THUMB_NOSE_UP_DEG)
}

/// Solves a tight perspective `view_proj` + camera-relative [`Lighting`] framing `points` at arbitrary
/// `(cam_yaw_deg, cam_pitch_deg, zoom)` with explicit horizontal/vertical fill fractions and safe ink margins.
#[allow(clippy::too_many_arguments)]
fn compute_framing_for_points_with_fill(
    placement: Affine,
    points: &[[f64; 3]],
    centered_min: [f32; 3],
    centered_max: [f32; 3],
    width: u32,
    height: u32,
    cam_yaw_deg: f64,
    cam_pitch_deg: f64,
    zoom: f64,
    fill_x: f64,
    fill_y: f64,
    center_offset_ndc: [f64; 2],
) -> Result<(WeaponThumbFraming, Lighting), String> {
    if width == 0 || height == 0 {
        return Err("thumbnail dimensions must be non-zero".into());
    }
    if points.is_empty() {
        return Err("weapon mesh has no finite vertices".into());
    }
    if !centered_min.iter().all(|c| c.is_finite()) || !centered_max.iter().all(|c| c.is_finite()) {
        return Err("mesh bounding box contains non-finite coordinates".into());
    }
    let safe_yaw = if cam_yaw_deg.is_finite() {
        cam_yaw_deg
    } else {
        WEAPON_THUMB_CAM_YAW_DEG
    };
    let safe_pitch = if cam_pitch_deg.is_finite() {
        cam_pitch_deg.clamp(-85.0, 85.0)
    } else {
        WEAPON_THUMB_CAM_PITCH_DEG
    };
    let cam_rot = Rotator::new(deg_to_ru(safe_pitch), deg_to_ru(safe_yaw), 0);
    let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);

    let aspect = f64::from(width) / f64::from(height);
    let half_fov_rad = f64::from(WEAPON_THUMB_FOV_DEG) * (std::f64::consts::PI / 360.0);
    let tan_y = tan_f64(half_fov_rad);
    let tan_x = tan_y * aspect;

    let fill_x = if fill_x.is_finite() {
        fill_x.clamp(0.40, 0.96)
    } else {
        0.92
    };
    let fill_y = if fill_y.is_finite() {
        fill_y.clamp(0.40, 0.92)
    } else {
        0.88
    };

    let mut target = [0.0f64; 3];
    let near = 1.0f32;

    for _iter in 0..3 {
        let mut req_dist = 10.0f64;
        for p in points {
            if !p.iter().all(|c| c.is_finite()) {
                continue;
            }
            let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
            let vr = dot3(rel, cam_right);
            let vu = dot3(rel, cam_up);
            let vf = dot3(rel, cam_fwd);
            let d_x = vr.abs() / (fill_x * tan_x) - vf;
            let d_y = vu.abs() / (fill_y * tan_y) - vf;
            let d_near = f64::from(near) * 4.0 - vf;
            if d_x.is_finite() {
                req_dist = req_dist.max(d_x);
            }
            if d_y.is_finite() {
                req_dist = req_dist.max(d_y);
            }
            if d_near.is_finite() {
                req_dist = req_dist.max(d_near);
            }
        }
        let dist = req_dist;
        if !dist.is_finite() || dist <= 0.0 {
            return Err("degenerate thumbnail camera distance".into());
        }

        let mut ndc_x_min = f64::INFINITY;
        let mut ndc_x_max = f64::NEG_INFINITY;
        let mut ndc_y_min = f64::INFINITY;
        let mut ndc_y_max = f64::NEG_INFINITY;
        for p in points {
            if !p.iter().all(|c| c.is_finite()) {
                continue;
            }
            let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
            let vr = dot3(rel, cam_right);
            let vu = dot3(rel, cam_up);
            let z = (dist + dot3(rel, cam_fwd)).max(0.1);
            let nx = vr / (z * tan_x);
            let ny = vu / (z * tan_y);
            if nx.is_finite() && ny.is_finite() {
                ndc_x_min = ndc_x_min.min(nx);
                ndc_x_max = ndc_x_max.max(nx);
                ndc_y_min = ndc_y_min.min(ny);
                ndc_y_max = ndc_y_max.max(ny);
            }
        }
        if !(ndc_x_min.is_finite()
            && ndc_x_max.is_finite()
            && ndc_y_min.is_finite()
            && ndc_y_max.is_finite())
        {
            return Err("degenerate thumbnail point cloud produced non-finite NDC bounds".into());
        }
        let mid_nx = 0.5 * (ndc_x_min + ndc_x_max);
        let mid_ny = 0.5 * (ndc_y_min + ndc_y_max);
        let shift_r = mid_nx * dist * tan_x;
        let shift_u = mid_ny * dist * tan_y;
        if shift_r.is_finite() && shift_u.is_finite() {
            let nt0 = target[0] + cam_right[0] * shift_r + cam_up[0] * shift_u;
            let nt1 = target[1] + cam_right[1] * shift_r + cam_up[1] * shift_u;
            let nt2 = target[2] + cam_right[2] * shift_r + cam_up[2] * shift_u;
            if nt0.is_finite() && nt1.is_finite() && nt2.is_finite() {
                target = [nt0, nt1, nt2];
            }
        }
    }

    let mut base_dist = 10.0f64;
    for p in points {
        if !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        let rel = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
        let vr = dot3(rel, cam_right);
        let vu = dot3(rel, cam_up);
        let vf = dot3(rel, cam_fwd);
        let d_x = vr.abs() / (fill_x * tan_x) - vf;
        let d_y = vu.abs() / (fill_y * tan_y) - vf;
        let d_near = f64::from(near) * 4.0 - vf;
        if d_x.is_finite() {
            base_dist = base_dist.max(d_x);
        }
        if d_y.is_finite() {
            base_dist = base_dist.max(d_y);
        }
        if d_near.is_finite() {
            base_dist = base_dist.max(d_near);
        }
    }

    let safe_zoom = if zoom.is_finite() { zoom.clamp(0.4, 3.0) } else { 1.0 };
    let final_dist = (base_dist / safe_zoom).max(f64::from(near) * 4.0);
    if !final_dist.is_finite() {
        return Err("degenerate thumbnail final camera distance".into());
    }

    // Optional screen-space NDC shift (e.g. Inspect shifting the weapon slightly right of the left ItemCard).
    let off_x = if center_offset_ndc[0].is_finite() {
        center_offset_ndc[0].clamp(-0.6, 0.6)
    } else {
        0.0
    };
    let off_y = if center_offset_ndc[1].is_finite() {
        center_offset_ndc[1].clamp(-0.6, 0.6)
    } else {
        0.0
    };
    if off_x.abs() > 1e-6 || off_y.abs() > 1e-6 {
        let shift_r = -off_x * final_dist * tan_x;
        let shift_u = -off_y * final_dist * tan_y;
        target[0] += cam_right[0] * shift_r + cam_up[0] * shift_u;
        target[1] += cam_right[1] * shift_r + cam_up[1] * shift_u;
        target[2] += cam_right[2] * shift_r + cam_up[2] * shift_u;
    }

    let eye = [
        (target[0] - cam_fwd[0] * final_dist) as f32,
        (target[1] - cam_fwd[1] * final_dist) as f32,
        (target[2] - cam_fwd[2] * final_dist) as f32,
    ];
    if !eye.iter().all(|c| c.is_finite()) {
        return Err("thumbnail camera eye position is not finite".into());
    }
    let view = view_matrix(eye, cam_rot).ok_or_else(|| "invalid thumbnail view matrix".to_string())?;
    let proj = perspective_reverse_z_infinite(WEAPON_THUMB_FOV_DEG, aspect as f32, near)
        .ok_or_else(|| "invalid thumbnail projection matrix".to_string())?;
    let view_proj = proj.mul(&view);
    if !view_proj.is_finite() {
        return Err("thumbnail view_proj is not finite".into());
    }

    let mut ndc_min = [f32::INFINITY; 2];
    let mut ndc_max = [f32::NEG_INFINITY; 2];
    for p in points {
        if !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        let px = p[0] as f32;
        let py = p[1] as f32;
        let pz = p[2] as f32;
        if !(px.is_finite() && py.is_finite() && pz.is_finite()) {
            continue;
        }
        let clip = view_proj.apply([px, py, pz, 1.0]);
        if clip[3].is_finite() && clip[3].abs() > 1e-6 {
            let nx = clip[0] / clip[3];
            let ny = clip[1] / clip[3];
            if nx.is_finite() && ny.is_finite() {
                ndc_min[0] = ndc_min[0].min(nx);
                ndc_min[1] = ndc_min[1].min(ny);
                ndc_max[0] = ndc_max[0].max(nx);
                ndc_max[1] = ndc_max[1].max(ny);
            }
        }
    }
    if !ndc_min.iter().all(|c| c.is_finite()) || !ndc_max.iter().all(|c| c.is_finite()) {
        return Err("degenerate thumbnail framing: no vertices projected into finite NDC".into());
    }

    let lighting = studio_weapon_lighting_for_basis(cam_fwd, cam_right, cam_up);
    Ok((
        WeaponThumbFraming {
            placement,
            view_proj,
            eye,
            aabb_min: centered_min,
            aabb_max: centered_max,
            ndc_min,
            ndc_max,
        },
        lighting,
    ))
}

/// Solves a tight perspective `view_proj` + camera-relative [`Lighting`] framing `points` at arbitrary
/// `(cam_yaw_deg, cam_pitch_deg, zoom)` with per-axis pixel margin `margin_px` and optional `center_offset_ndc`.
#[allow(clippy::too_many_arguments)]
fn compute_framing_for_points(
    placement: Affine,
    points: &[[f64; 3]],
    centered_min: [f32; 3],
    centered_max: [f32; 3],
    width: u32,
    height: u32,
    cam_yaw_deg: f64,
    cam_pitch_deg: f64,
    zoom: f64,
    margin_px: f64,
    center_offset_ndc: [f64; 2],
) -> Result<(WeaponThumbFraming, Lighting), String> {
    if width == 0 || height == 0 {
        return Err("thumbnail dimensions must be non-zero".into());
    }
    let safe_margin = if margin_px.is_finite() {
        margin_px.max(0.0)
    } else {
        WEAPON_THUMB_GEOM_MARGIN_PX
    };
    let fill_x = ((f64::from(width) - 2.0 * safe_margin) / f64::from(width)).clamp(0.40, 0.96);
    let fill_y = ((f64::from(height) - 2.0 * safe_margin) / f64::from(height)).clamp(0.40, 0.92);
    compute_framing_for_points_with_fill(
        placement,
        points,
        centered_min,
        centered_max,
        width,
        height,
        cam_yaw_deg,
        cam_pitch_deg,
        zoom,
        fill_x,
        fill_y,
        center_offset_ndc,
    )
}

/// Computes the per-family world-space placement, tight perspective `view_proj`, and camera-relative studio
/// [`Lighting`] framing `visual` in Borderlands 2's authentic **left-facing** side-3/4 inventory profile
/// using [`WeaponThumbPose::for_family`] (**UNVERIFIED** host calibration).
pub fn compute_weapon_thumb_framing_with_lighting(
    visual: &WeaponVisualSlot,
    width: u32,
    height: u32,
) -> Result<(WeaponThumbFraming, Lighting), String> {
    if width == 0 || height == 0 {
        return Err("thumbnail dimensions must be non-zero".into());
    }
    let pose = WeaponThumbPose::for_family(visual.family);
    let (placement, centered_pts, centered_min, centered_max) =
        compute_centered_weapon_geometry_with_nose_up(visual, pose.nose_up_deg)?;
    // Never exceed the safe pixel margin so dilated comic silhouette ink + drop shadow stay inside cell edges.
    let safe_fill_x = ((f64::from(width) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX) / f64::from(width))
        .clamp(0.40, 0.96);
    let safe_fill_y = ((f64::from(height) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX) / f64::from(height))
        .clamp(0.40, 0.92);
    compute_framing_for_points_with_fill(
        placement,
        &centered_pts,
        centered_min,
        centered_max,
        width,
        height,
        pose.cam_yaw_deg,
        pose.cam_pitch_deg,
        1.0,
        pose.fill_x.min(safe_fill_x),
        pose.fill_y.min(safe_fill_y),
        [0.0, 0.0],
    )
}

/// Computes the world-space placement and tight perspective `view_proj` framing `visual` in Borderlands 2's
/// authentic **left-facing** side-3/4 inventory profile using [`WeaponThumbPose::for_family`] (`-Y` local
/// muzzle pointing **LEFT**, `+Z` scope/top pointing up, per-family 3/4 yaw/pitch/nose-up tilt and fill
/// fractions keeping dilated comic silhouette ink inside cell bounds; **UNVERIFIED**).
pub fn compute_weapon_thumb_framing(
    visual: &WeaponVisualSlot,
    width: u32,
    height: u32,
) -> Result<WeaponThumbFraming, String> {
    compute_weapon_thumb_framing_with_lighting(visual, width, height).map(|(framing, _)| framing)
}

/// Per-category local alignment rotating raw `Startup.upk` gear meshes upright into studio space
/// (`+X` primary display face, `+Z` up; **UNVERIFIED** host tuning measured against installed `Startup.upk` AABBs):
/// - `Shield`: thin along X (`7-10 uu`), wide Y (`37-40 uu`), tall Z (`26-39 uu`) -> upright already.
/// - `GrenadeMod`: upright along Z (`27-36 uu`) -> upright already.
/// - `ClassMod`: `SirenClassmod01` lies flat on XY (`21.4 x 19.1 x 6.0 uu`) -> pitched `-68°` so its sculpted
///   top cover stands heroically upright facing `+X`.
/// - `Relic`: roughly cubic Eridian double-ring emblem (`29 x 30 x 31 uu`) -> upright already.
fn gear_thumb_alignment(kind: GearSlotKind) -> Affine {
    match kind {
        GearSlotKind::ClassMod => Placement::new(
            [0.0, 0.0, 0.0],
            Rotator::new(deg_to_ru(-68.0), 0, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine()
        .unwrap_or(Affine::IDENTITY),
        GearSlotKind::Shield | GearSlotKind::GrenadeMod | GearSlotKind::Relic => Affine::IDENTITY,
    }
}

/// Heroic 3/4 studio camera `(cam_yaw_deg, cam_pitch_deg)` tailored per [`GearSlotKind`] so Shields, Grenade
/// Mods, Class Mods, and Relics each present their detailed front silhouette cleanly without edge-on flattening
/// (**UNVERIFIED** host tuning).
fn gear_thumb_camera_angles(kind: GearSlotKind) -> (f64, f64) {
    match kind {
        // Camera sits near +X looking toward -X with a 22° 3/4 turn & slight 10° elevation over the shield face.
        GearSlotKind::Shield => (158.0, -10.0),
        // 30° 3/4 turn & 14° downward pitch showcasing grenade body, spoon/cap, and payload modules.
        GearSlotKind::GrenadeMod => (150.0, -14.0),
        // Slight 20° 3/4 turn over the pitched-up Siren Class Mod cover.
        GearSlotKind::ClassMod => (160.0, -10.0),
        // Floating 3/4 isometric-ish showcase of the Eridian Relic rings & inner core.
        GearSlotKind::Relic => (148.0, -16.0),
    }
}

/// Computes the centered studio placement, vertex cloud, and AABB bounds for a 3D gear visual (`Shield`,
/// `GrenadeMod`, `ClassMod`, or `Relic`).
fn compute_centered_gear_geometry(
    kind: GearSlotKind,
    visual: &WeaponVisualSlot,
) -> Result<(Affine, Vec<[f64; 3]>, [f32; 3], [f32; 3]), String> {
    compute_centered_vertices_with_rot(
        &visual.assembled.mesh.vertices,
        &visual.bind_palette,
        gear_thumb_alignment(kind),
        "gear",
    )
}

/// Computes the heroic 3/4 framing and camera-relative studio [`Lighting`] for a 3D non-weapon gear thumbnail
/// (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`; **UNVERIFIED**).
pub fn compute_gear_thumb_framing(
    kind: GearSlotKind,
    visual: &WeaponVisualSlot,
    width: u32,
    height: u32,
) -> Result<(WeaponThumbFraming, Lighting), String> {
    let (placement, centered_pts, centered_min, centered_max) =
        compute_centered_gear_geometry(kind, visual)?;
    let (cam_yaw_deg, cam_pitch_deg) = gear_thumb_camera_angles(kind);
    compute_framing_for_points(
        placement,
        &centered_pts,
        centered_min,
        centered_max,
        width,
        height,
        cam_yaw_deg,
        cam_pitch_deg,
        1.0,
        GEAR_THUMB_GEOM_MARGIN_PX,
        [0.0, 0.0],
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Cached Assembled Weapon/Gear Part Templates (reused CPU vertex/index buffers & precomputed framing; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Cached CPU-side assembled weapon or gear mesh template holding compacted vertices, indices, normals, rest-pose
/// bone palette, centered studio bounds, and precomputed default thumbnail framing so items sharing a chassis/part
/// combination reuse CPU buffers via `Arc` without repeating Gestalt filtering or vertex skinning (`UNVERIFIED`).
#[derive(Debug, Clone)]
pub struct AssembledPartTemplate {
    pub key: PartTemplateKey,
    pub assembled: AssembledGestaltMesh,
    pub bind_palette: Vec<Mat4>,
    pub centered_placement: Affine,
    pub centered_pts: Vec<[f64; 3]>,
    pub aabb_min: [f32; 3],
    pub aabb_max: [f32; 3],
    pub default_size: (u32, u32),
    pub default_thumb_framing: (WeaponThumbFraming, Lighting),
}

impl AssembledPartTemplate {
    /// Builds a reusable [`AssembledPartTemplate`] directly from compacted `AssembledGestaltMesh` + `bind_palette`.
    pub fn from_assembled_parts(
        key: PartTemplateKey,
        assembled: AssembledGestaltMesh,
        bind_palette: Vec<Mat4>,
    ) -> Result<Self, String> {
        match &key {
            PartTemplateKey::Weapon { family, .. } => {
                let pose = WeaponThumbPose::for_family(*family);
                let align_axes = native_weapon_bone_alignment();
                let base_rot = if pose.nose_up_deg.is_finite() && pose.nose_up_deg.abs() > 1e-6 {
                    let nose_up = Placement::new(
                        [0.0, 0.0, 0.0],
                        Rotator::new(deg_to_ru(pose.nose_up_deg), 0, 0),
                        1.0,
                        [1.0, 1.0, 1.0],
                    )
                    .affine()
                    .ok_or_else(|| "invalid nose-up placement".to_string())?;
                    align_axes.then(&nose_up)
                } else {
                    align_axes
                };
                let (centered_placement, centered_pts, aabb_min, aabb_max) =
                    compute_centered_vertices_with_rot(
                        &assembled.mesh.vertices,
                        &bind_palette,
                        base_rot,
                        "weapon",
                    )?;
                let default_size = (WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT);
                let safe_fill_x = ((f64::from(default_size.0) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX)
                    / f64::from(default_size.0))
                .clamp(0.40, 0.96);
                let safe_fill_y = ((f64::from(default_size.1) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX)
                    / f64::from(default_size.1))
                .clamp(0.40, 0.92);
                let default_thumb_framing = compute_framing_for_points_with_fill(
                    centered_placement,
                    &centered_pts,
                    aabb_min,
                    aabb_max,
                    default_size.0,
                    default_size.1,
                    pose.cam_yaw_deg,
                    pose.cam_pitch_deg,
                    1.0,
                    pose.fill_x.min(safe_fill_x),
                    pose.fill_y.min(safe_fill_y),
                    [0.0, 0.0],
                )?;
                Ok(Self {
                    key,
                    assembled,
                    bind_palette,
                    centered_placement,
                    centered_pts,
                    aabb_min,
                    aabb_max,
                    default_size,
                    default_thumb_framing,
                })
            }
            PartTemplateKey::Gear { kind, .. } => {
                let kind = *kind;
                let (centered_placement, centered_pts, aabb_min, aabb_max) =
                    compute_centered_vertices_with_rot(
                        &assembled.mesh.vertices,
                        &bind_palette,
                        gear_thumb_alignment(kind),
                        "gear",
                    )?;
                let default_size = (GEAR_ICON_WIDTH, GEAR_ICON_HEIGHT);
                let (cam_yaw_deg, cam_pitch_deg) = gear_thumb_camera_angles(kind);
                let default_thumb_framing = compute_framing_for_points(
                    centered_placement,
                    &centered_pts,
                    aabb_min,
                    aabb_max,
                    default_size.0,
                    default_size.1,
                    cam_yaw_deg,
                    cam_pitch_deg,
                    1.0,
                    GEAR_THUMB_GEOM_MARGIN_PX,
                    [0.0, 0.0],
                )?;
                Ok(Self {
                    key,
                    assembled,
                    bind_palette,
                    centered_placement,
                    centered_pts,
                    aabb_min,
                    aabb_max,
                    default_size,
                    default_thumb_framing,
                })
            }
        }
    }

    /// Builds a reusable [`AssembledPartTemplate`] from an assembled weapon [`WeaponVisualSlot`].
    pub fn from_weapon_visual(
        key: PartTemplateKey,
        visual: &WeaponVisualSlot,
    ) -> Result<Self, String> {
        Self::from_assembled_parts(key, visual.assembled.clone(), visual.bind_palette.clone())
    }

    /// Builds a reusable [`AssembledPartTemplate`] from an assembled 3D gear [`WeaponVisualSlot`].
    pub fn from_gear_visual(
        key: PartTemplateKey,
        visual: &WeaponVisualSlot,
    ) -> Result<Self, String> {
        Self::from_assembled_parts(key, visual.assembled.clone(), visual.bind_palette.clone())
    }

    /// Returns cached `(WeaponThumbFraming, Lighting)` immediately when `(width, height)` matches the default
    /// thumbnail dimensions, or computes tight framing for custom `(width, height)` reusing `centered_pts`
    /// without re-skinning vertices on CPU.
    pub fn framing_for_size(
        &self,
        width: u32,
        height: u32,
    ) -> Result<(WeaponThumbFraming, Lighting), String> {
        if (width, height) == self.default_size {
            return Ok(self.default_thumb_framing.clone());
        }
        match &self.key {
            PartTemplateKey::Weapon { family, .. } => {
                if width == 0 || height == 0 {
                    return Err("thumbnail dimensions must be non-zero".into());
                }
                let pose = WeaponThumbPose::for_family(*family);
                let safe_fill_x =
                    ((f64::from(width) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX) / f64::from(width))
                        .clamp(0.40, 0.96);
                let safe_fill_y =
                    ((f64::from(height) - 2.0 * WEAPON_THUMB_GEOM_MARGIN_PX) / f64::from(height))
                        .clamp(0.40, 0.92);
                compute_framing_for_points_with_fill(
                    self.centered_placement,
                    &self.centered_pts,
                    self.aabb_min,
                    self.aabb_max,
                    width,
                    height,
                    pose.cam_yaw_deg,
                    pose.cam_pitch_deg,
                    1.0,
                    pose.fill_x.min(safe_fill_x),
                    pose.fill_y.min(safe_fill_y),
                    [0.0, 0.0],
                )
            }
            PartTemplateKey::Gear { kind, .. } => {
                let (cam_yaw_deg, cam_pitch_deg) = gear_thumb_camera_angles(*kind);
                compute_framing_for_points(
                    self.centered_placement,
                    &self.centered_pts,
                    self.aabb_min,
                    self.aabb_max,
                    width,
                    height,
                    cam_yaw_deg,
                    cam_pitch_deg,
                    1.0,
                    GEAR_THUMB_GEOM_MARGIN_PX,
                    [0.0, 0.0],
                )
            }
        }
    }

    pub fn vertex_count(&self) -> usize {
        self.assembled.mesh.vertices.len()
    }

    pub fn index_count(&self) -> usize {
        self.assembled.mesh.indices.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.assembled.triangle_count
    }
}

/// Bounded deterministic LRU cache of assembled weapon/gear CPU part templates (`BTreeMap` + monotonic counter)
/// so identical chassis/part combinations share compacted CPU vertex/index buffers via `Arc` (`UNVERIFIED`).
#[derive(Debug, Clone)]
pub struct PartTemplateCache {
    inner: ThumbLruCache<PartTemplateKey, Arc<AssembledPartTemplate>>,
}

impl Default for PartTemplateCache {
    fn default() -> Self {
        Self::new(DEFAULT_PART_TEMPLATE_CACHE_CAPACITY)
    }
}

impl PartTemplateCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: ThumbLruCache::new(capacity),
        }
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.inner.capacity()
    }

    pub fn hits(&self) -> u64 {
        self.inner.hits()
    }

    pub fn misses(&self) -> u64 {
        self.inner.misses()
    }

    pub fn evictions(&self) -> u64 {
        self.inner.evictions()
    }

    pub fn contains(&self, key: &PartTemplateKey) -> bool {
        self.inner.contains(key)
    }

    pub fn peek(&self, key: &PartTemplateKey) -> Option<&Arc<AssembledPartTemplate>> {
        self.inner.peek(key)
    }

    pub fn get(&mut self, key: &PartTemplateKey) -> Option<Arc<AssembledPartTemplate>> {
        self.inner.get(key).cloned()
    }

    pub fn insert(
        &mut self,
        key: PartTemplateKey,
        template: AssembledPartTemplate,
    ) -> Arc<AssembledPartTemplate> {
        let arc = Arc::new(template);
        self.inner.insert(key, Arc::clone(&arc));
        arc
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }

    /// Returns a shared `Arc<AssembledPartTemplate>` on hit (`0` mesh assembly calls), or invokes `assemble()`
    /// once on miss and stores the template with bounded deterministic LRU eviction.
    pub fn get_or_assemble_with<F>(
        &mut self,
        key: PartTemplateKey,
        assemble: F,
    ) -> Result<Arc<AssembledPartTemplate>, String>
    where
        F: FnOnce() -> Result<AssembledPartTemplate, String>,
    {
        self.inner
            .get_or_insert_with(key, || assemble().map(Arc::new))
            .map(Arc::clone)
    }

    /// Reuses an existing weapon [`AssembledPartTemplate`] for `slot`'s chassis/part combination, or builds and
    /// caches one from `visual` on miss.
    pub fn get_or_insert_weapon_visual(
        &mut self,
        slot: &LoadoutSlot,
        visual: &WeaponVisualSlot,
    ) -> Result<Arc<AssembledPartTemplate>, String> {
        let key = PartTemplateKey::for_weapon(slot);
        let key_for_build = key.clone();
        self.get_or_assemble_with(key, || {
            AssembledPartTemplate::from_weapon_visual(key_for_build, visual)
        })
    }

    /// Reuses an existing gear [`AssembledPartTemplate`] for `(kind, spec)`'s mesh/part combination, or builds
    /// and caches one from `visual` on miss.
    pub fn get_or_insert_gear_visual(
        &mut self,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        visual: &WeaponVisualSlot,
    ) -> Result<Arc<AssembledPartTemplate>, String> {
        let key = PartTemplateKey::for_gear(kind, spec);
        let key_for_build = key.clone();
        self.get_or_assemble_with(key, || {
            AssembledPartTemplate::from_gear_visual(key_for_build, visual)
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 2x SSAA Alpha-Weighted Resolve + Dilated Comic Silhouette Ink & Drop Shadow Shader + WeaponThumbRenderer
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
    // Alpha-weighted 2x2 downsample from 512x224 -> 256x112 with zero dark-halo edge bleeding,
    // plus GPU-only dilated dark comic silhouette ink outline (~1.5 px) and subtle cell drop shadow
    // matching `tools/render_weapon_previews.py:658-671` and `tools/hud_overlay/inventory.html:24`.
    let dims = vec2<i32>(textureDimensions(ssaa_tex));
    let lo = vec2<i32>(0, 0);
    let hi = max(dims - vec2<i32>(1, 1), lo);
    let base = vec2<i32>(i32(pos.x) * 2, i32(pos.y) * 2);

    let s0 = textureLoad(ssaa_tex, clamp(base + vec2<i32>(0, 0), lo, hi), 0);
    let s1 = textureLoad(ssaa_tex, clamp(base + vec2<i32>(1, 0), lo, hi), 0);
    let s2 = textureLoad(ssaa_tex, clamp(base + vec2<i32>(0, 1), lo, hi), 0);
    let s3 = textureLoad(ssaa_tex, clamp(base + vec2<i32>(1, 1), lo, hi), 0);
    let a_sum = s0.a + s1.a + s2.a + s3.a;
    let weapon_a = a_sum * 0.25;
    var weapon_rgb = vec3<f32>(0.0, 0.0, 0.0);
    if (a_sum > 0.0001) {
        weapon_rgb = (s0.rgb * s0.a + s1.rgb * s1.a + s2.rgb * s2.a + s3.rgb * s3.a) / a_sum;
    }
    if (weapon_a >= 0.999) {
        return vec4<f32>(weapon_rgb, 1.0);
    }

    // Dilated circular comic ink silhouette around the weapon alpha boundary (~1.5 output px = 3 SSAA texels).
    var ink_a = 0.0;
    for (var dy = -3; dy <= 4; dy = dy + 1) {
        let fy = f32(dy) - 0.5;
        for (var dx = -3; dx <= 4; dx = dx + 1) {
            let fx = f32(dx) - 0.5;
            let r2 = fx * fx + fy * fy;
            if (r2 <= 11.25) {
                let sa = textureLoad(ssaa_tex, clamp(base + vec2<i32>(dx, dy), lo, hi), 0).a;
                if (sa > 0.001) {
                    let r = sqrt(r2);
                    let w = 1.0 - smoothstep(1.9, 3.35, r);
                    ink_a = max(ink_a, sa * w);
                }
            }
        }
    }

    // Subtle dark drop shadow cast (+1.0 px right, +1.5 px down) behind the inked silhouette.
    let sh_center = base + vec2<i32>(-2, -3);
    let sh0 = textureLoad(ssaa_tex, clamp(sh_center, lo, hi), 0).a;
    let sh1 = textureLoad(ssaa_tex, clamp(sh_center + vec2<i32>(-2, 0), lo, hi), 0).a;
    let sh2 = textureLoad(ssaa_tex, clamp(sh_center + vec2<i32>(2, 0), lo, hi), 0).a;
    let sh3 = textureLoad(ssaa_tex, clamp(sh_center + vec2<i32>(0, -2), lo, hi), 0).a;
    let sh4 = textureLoad(ssaa_tex, clamp(sh_center + vec2<i32>(0, 2), lo, hi), 0).a;
    let shadow_a = (sh0 * 0.36 + (sh1 + sh2 + sh3 + sh4) * 0.16) * 0.52;

    // Linear RGB equivalents of comic ink sRGB (10, 10, 16) and drop shadow #07111a.
    let ink_col = vec3<f32>(0.003, 0.003, 0.006);
    let shadow_col = vec3<f32>(0.002, 0.006, 0.011);

    // Porter-Duff composite: weapon over ink over drop shadow.
    let sh_pm = shadow_col * shadow_a;
    let ink_pm = ink_col * ink_a + sh_pm * (1.0 - ink_a);
    let ink_out_a = ink_a + shadow_a * (1.0 - ink_a);
    let out_pm = weapon_rgb * weapon_a + ink_pm * (1.0 - weapon_a);
    let out_a = weapon_a + ink_out_a * (1.0 - weapon_a);
    if (out_a <= 0.0005) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return vec4<f32>(out_pm / out_a, clamp(out_a, 0.0, 1.0));
}
"#;

/// Interactive camera parameters for [`InspectWeaponPass`] / `render_inspect_weapon` (`UNVERIFIED` host choice).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectViewParams {
    /// Horizontal orbit offset in degrees relative to the default left-facing 3/4 view (`0.0` = default BL2 view).
    pub yaw_deg: f32,
    /// Vertical elevation offset in degrees (`0.0` = default `-7°` slight top-down angle; clamped to `-75..=75`).
    pub pitch_deg: f32,
    /// Zoom multiplier (`1.0` = crisp full-frame fit; clamped to `0.4..=2.5`).
    pub zoom: f32,
    /// Optional screen-space NDC center offset (`[0.0, 0.0]` centered; e.g. `[0.12, 0.0]` clears left ItemCard).
    pub center_offset_ndc: [f32; 2],
}

impl Default for InspectViewParams {
    fn default() -> Self {
        Self {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            zoom: 1.0,
            center_offset_ndc: [0.0, 0.0],
        }
    }
}

impl InspectViewParams {
    pub fn new(yaw_deg: f32, pitch_deg: f32, zoom: f32) -> Self {
        Self {
            yaw_deg,
            pitch_deg,
            zoom,
            center_offset_ndc: [0.0, 0.0],
        }
    }

    pub fn with_center_offset_ndc(mut self, offset: [f32; 2]) -> Self {
        self.center_offset_ndc = offset;
        self
    }
}

const INSPECT_COMPOSITE_SHADER: &str = r#"
struct InspectUniform {
    // xy = viewport width/height, zw = 1/width, 1/height
    viewport: vec4<f32>,
};

@group(0) @binding(0) var weapon_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: InspectUniform;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

fn srgb_to_linear_rgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

fn linear_channel_to_srgb(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn sd_tapered_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r0: f32, r1: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = max(dot(ba, ba), 1e-8);
    let h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    let r = mix(r0, r1, h);
    return length(pa - ba * h) - r;
}

fn smin_cubic(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / max(k, 1e-6);
    return min(a, b) - h * h * h * k * (1.0 / 6.0);
}

fn vault_arch_pt(t: f32, r: f32) -> vec2<f32> {
    // Quadratic Bezier leg from pointed apex at top inner ring -> flared foot at lower-right ring junction.
    let a = vec2<f32>(0.0, -0.96) * r;
    let b = vec2<f32>(0.18, -0.10) * r;
    let c = vec2<f32>(0.65, 0.77) * r;
    let u = 1.0 - t;
    return u * u * a + 2.0 * u * t * b + t * t * c;
}

fn vault_arch_radius(t: f32, r: f32) -> f32 {
    // Bold tapered Vault arch leg: sleek apex flaring gracefully into the lower ring junction.
    return r * mix(0.088, 0.132, pow(clamp(t, 0.0, 1.0), 0.72));
}

// Resolution-independent Borderlands 2 Vault Symbol SDF: bold circular outer Vault ring unioned with the
// iconic symmetric curved inverted-V Vault arch (clean apex meeting the upper ring, curved flaring legs
// joining the lower-left and lower-right ring junctions; UNVERIFIED procedural clean-room SDF).
fn sd_bl2_vault_symbol(p: vec2<f32>, r: f32) -> f32 {
    let dist_center = length(p);
    let ring_half_thick = r * 0.095;
    let d_ring = abs(dist_center - r) - ring_half_thick;

    // Evaluate symmetric right half (q.x >= 0) along 8 quadratic Bezier segments for smooth curved legs.
    let q = vec2<f32>(abs(p.x), p.y);
    var d_arch = 1e6;
    var p0 = vault_arch_pt(0.0, r);
    var w0 = vault_arch_radius(0.0, r);
    for (var i = 1; i <= 8; i = i + 1) {
        let t1 = f32(i) * 0.125;
        let p1 = vault_arch_pt(t1, r);
        let w1 = vault_arch_radius(t1, r);
        d_arch = min(d_arch, sd_tapered_segment(q, p0, p1, w0, w1));
        p0 = p1;
        w0 = w1;
    }

    // Clip arch legs cleanly inside the outer ring midline and fillet-union with the ring.
    let d_arch_clipped = max(d_arch, dist_center - r);
    return smin_cubic(d_ring, d_arch_clipped, r * 0.030);
}

// Dark BL2 Inspect radial slate backdrop + faint 6px ECHO technical grid + concentric pulse rings +
// authentic beveled procedural Borderlands 2 Vault Arch SDF (resolution-independent at 720p/1080p/4K; UNVERIFIED).
fn inspect_backdrop_linear(px: vec2<f32>) -> vec3<f32> {
    let uv = px * params.viewport.zw;
    // Soft dark slate radial gradient dialed toward Round 19 real-game Inspect grey samples
    // (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md:1244`: top center ~84, top corners ~55, bottom corners ~30; UNVERIFIED).
    let g_delta = vec2<f32>((uv.x - 0.50) / 0.85, (uv.y - 0.06) / 1.12);
    let g_r = clamp(length(g_delta), 0.0, 1.0);
    let top_col = vec3<f32>(0.325, 0.333, 0.365);
    let mid_col = vec3<f32>(0.205, 0.214, 0.242);
    let bot_col = vec3<f32>(0.095, 0.102, 0.125);
    var bg_srgb = mix(top_col, mid_col, smoothstep(0.0, 0.52, g_r));
    bg_srgb = mix(bg_srgb, bot_col, smoothstep(0.45, 1.0, g_r));

    // Faint 6x6 px ECHO technical grid.
    let gx = px.x - floor(px.x / 6.0) * 6.0;
    let gy = px.y - floor(px.y / 6.0) * 6.0;
    let grid = select(0.0, 0.015, gx < 1.0 || gy < 1.0);

    // Subtle concentric pulse rings + soft radial ripple around the Vault emblem center, shifted slightly right
    // to frame heroically behind the card-cleared 3D item (`center_offset_ndc.x = +0.24` -> screen `x = 0.62`; UNVERIFIED).
    let aspect = params.viewport.x * params.viewport.w;
    let center = vec2<f32>(0.575, 0.490);
    let d_emblem = vec2<f32>((uv.x - center.x) * aspect, uv.y - center.y);
    let r_emblem = length(d_emblem);
    let ring1 = exp(-pow((r_emblem - 0.475) * 145.0, 2.0)) * 0.042;
    let ring2 = exp(-pow((r_emblem - 0.415) * 155.0, 2.0)) * 0.032;
    let ring3 = exp(-pow((r_emblem - 0.215) * 165.0, 2.0)) * 0.022;
    let wave = (0.5 + 0.5 * cos(r_emblem * 46.0)) * 0.011 * (1.0 - smoothstep(0.28, 0.90, r_emblem));

    let base_add = grid + ring1 + ring2 + ring3 + wave;
    var srgb = bg_srgb + vec3<f32>(base_add * 0.92, base_add * 0.96, base_add * 1.06);

    // Authentic beveled Borderlands 2 Vault Symbol SDF (resolution-independent AA via 1/viewport_height).
    let vault_r = 0.345;
    let aa = max(params.viewport.w * 1.35, 0.00075);
    let d_vault = sd_bl2_vault_symbol(d_emblem, vault_r);

    // Soft recessed drop shadow behind the Vault symbol so it reads as a recessed slate watermark.
    let d_shadow = sd_bl2_vault_symbol(d_emblem - vec2<f32>(0.007, 0.010), vault_r);
    let shadow_mask = (1.0 - smoothstep(-0.005, 0.026, d_shadow)) * smoothstep(-aa, aa * 2.0, d_vault);
    srgb = srgb - vec3<f32>(0.93, 1.00, 1.20) * (0.036 * shadow_mask);

    // Subtle metallic Vault fill with upper-left bevel highlight and lower-right engraved bevel shadow.
    let fill = 1.0 - smoothstep(-aa, aa, d_vault);
    if (fill > 0.001) {
        let eps = vault_r * 0.018;
        let d_tl = sd_bl2_vault_symbol(d_emblem + vec2<f32>(-eps, -eps), vault_r);
        let d_br = sd_bl2_vault_symbol(d_emblem + vec2<f32>(eps, eps), vault_r);
        let bevel = clamp((d_br - d_tl) / (2.0 * eps), -1.0, 1.0);

        // Edge bevel band strongest near the Vault rim, flattening smoothly across the broad interior stroke.
        let rim_band = 1.0 - smoothstep(0.0, vault_r * 0.058, -d_vault);
        let hi = max(bevel, 0.0) * rim_band * 0.072;
        let lo = max(-bevel, 0.0) * rim_band * 0.056;
        // Subtle vertical brushed sheen across the emblem face.
        let sheen = (0.5 - clamp(d_emblem.y / (vault_r * 2.2), -0.5, 0.5)) * 0.028;
        let body_lift = 0.052 + sheen + hi - lo;
        srgb = srgb + vec3<f32>(body_lift * 0.94, body_lift * 0.98, body_lift * 1.08) * fill;
    }

    // Crisp hairline specular rim just along the outer Vault border.
    let edge_line = exp(-pow(d_vault / (aa * 1.55), 2.0)) * 0.026;
    srgb = srgb + vec3<f32>(edge_line * 0.90, edge_line * 0.96, edge_line * 1.08);

    return srgb_to_linear_rgb(srgb);
}

fn shade_inspect_linear(px: vec2<f32>) -> vec3<f32> {
    let dims = vec2<i32>(textureDimensions(weapon_tex));
    let lo = vec2<i32>(0, 0);
    let hi = max(dims - vec2<i32>(1, 1), lo);
    let p = clamp(vec2<i32>(i32(px.x), i32(px.y)), lo, hi);

    let bg = inspect_backdrop_linear(px);
    let center = textureLoad(weapon_tex, p, 0);
    let weapon_a = center.a;
    if (weapon_a >= 0.999) {
        return center.rgb;
    }

    // Crisp ~2 px dilated comic silhouette ink outline around the inspected weapon.
    var ink_a = 0.0;
    for (var dy = -2; dy <= 2; dy = dy + 1) {
        for (var dx = -2; dx <= 2; dx = dx + 1) {
            let r2 = f32(dx * dx + dy * dy);
            if (r2 <= 5.25) {
                let sa = textureLoad(weapon_tex, clamp(p + vec2<i32>(dx, dy), lo, hi), 0).a;
                if (sa > 0.001) {
                    let w = 1.0 - smoothstep(1.35, 2.30, sqrt(r2));
                    ink_a = max(ink_a, sa * w);
                }
            }
        }
    }

    // Soft studio drop shadow cast below-right behind the inspected weapon.
    let sc = p + vec2<i32>(-5, -8);
    let sh0 = textureLoad(weapon_tex, clamp(sc, lo, hi), 0).a;
    let sh1 = textureLoad(weapon_tex, clamp(sc + vec2<i32>(-4, 0), lo, hi), 0).a;
    let sh2 = textureLoad(weapon_tex, clamp(sc + vec2<i32>(4, 0), lo, hi), 0).a;
    let sh3 = textureLoad(weapon_tex, clamp(sc + vec2<i32>(0, -4), lo, hi), 0).a;
    let sh4 = textureLoad(weapon_tex, clamp(sc + vec2<i32>(0, 4), lo, hi), 0).a;
    let shadow_a = (sh0 * 0.36 + (sh1 + sh2 + sh3 + sh4) * 0.16) * 0.42;

    let ink_col = vec3<f32>(0.003, 0.003, 0.006);
    var col = mix(bg, bg * 0.25, shadow_a);
    col = mix(col, ink_col, ink_a);
    col = mix(col, center.rgb, weapon_a);
    return col;
}

@fragment
fn fs_linear_target(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(shade_inspect_linear(pos.xy), 1.0);
}

@fragment
fn fs_srgb_target(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let lin = shade_inspect_linear(pos.xy);
    return vec4<f32>(
        linear_channel_to_srgb(lin.r),
        linear_channel_to_srgb(lin.g),
        linear_channel_to_srgb(lin.b),
        1.0,
    );
}
"#;

struct CachedInspectMesh {
    item_id: u64,
    key: ThumbKey,
    skinned: SkinnedMesh,
    bind_palette: Vec<Mat4>,
    placement: Affine,
    centered_pts: Vec<[f64; 3]>,
    aabb_min: [f32; 3],
    aabb_max: [f32; 3],
    base_yaw_deg: f64,
    base_pitch_deg: f64,
    skinned_once: bool,
}

/// Interactive full-screen / offscreen 3D weapon Inspect renderer (`UNVERIFIED` host approximation).
///
/// Reuses [`WeaponThumbRenderer`]'s shared [`SkinnedSharedPipelines`] and caches the inspected weapon's
/// [`SkinnedMesh`] + rest-pose skinned output by `(item_id, ThumbKey)` so orbiting/zooming at 60-160 FPS costs
/// `< 0.2 ms/frame` with zero mesh or shader rebuilds.
pub struct InspectWeaponPass {
    shared_skinned: Arc<SkinnedSharedPipelines>,
    target_format: wgpu::TextureFormat,
    composite_pipeline: wgpu::RenderPipeline,
    composite_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    weapon_size: (u32, u32),
    weapon_color: Option<wgpu::Texture>,
    weapon_color_view: Option<wgpu::TextureView>,
    weapon_depth: Option<wgpu::Texture>,
    weapon_depth_view: Option<wgpu::TextureView>,
    composite_bind_group: Option<wgpu::BindGroup>,
    cached_mesh: Option<CachedInspectMesh>,
}

impl InspectWeaponPass {
    /// Compiles the lightweight Inspect backdrop + comic-ink composite pipeline targeting `target_format`, sharing
    /// `shared_skinned` for zero redundant `SkinnedMesh` PSO compilation.
    pub fn new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        shared_skinned: Arc<SkinnedSharedPipelines>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host inspect weapon composite shader"),
            source: wgpu::ShaderSource::Wgsl(INSPECT_COMPOSITE_SHADER.into()),
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host inspect weapon composite layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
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
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host inspect weapon composite pipeline layout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let fragment_entry = if target_format.is_srgb() {
            "fs_linear_target"
        } else {
            "fs_srgb_target"
        };
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host inspect weapon composite pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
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
                module: &shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host inspect weapon uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            shared_skinned,
            target_format,
            composite_pipeline,
            composite_layout,
            uniform_buffer,
            weapon_size: (0, 0),
            weapon_color: None,
            weapon_color_view: None,
            weapon_depth: None,
            weapon_depth_view: None,
            composite_bind_group: None,
            cached_mesh: None,
        }
    }

    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    pub fn cached_item_id(&self) -> Option<u64> {
        self.cached_mesh.as_ref().map(|m| m.item_id)
    }

    pub fn clear_cached_weapon(&mut self) {
        self.cached_mesh = None;
    }

    /// Uploads and caches `visual` under `(item_id, key)`. Subsequent calls for the same `(item_id, key)` are an
    /// `O(1)` no-op so interactive orbiting/zooming rebuilds nothing.
    pub fn set_weapon_from_visual(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        key: ThumbKey,
        visual: &WeaponVisualSlot,
    ) -> Result<bool, String> {
        if let Some(existing) = self.cached_mesh.as_ref()
            && existing.item_id == item_id
            && existing.key == key
        {
            return Ok(false);
        }
        let (placement, centered_pts, aabb_min, aabb_max) =
            compute_centered_weapon_geometry(visual)?;
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_skinned),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_INSPECT_MAX_MIP_DIM),
        )?;
        self.cached_mesh = Some(CachedInspectMesh {
            item_id,
            key,
            skinned,
            bind_palette: visual.bind_palette.clone(),
            placement,
            centered_pts,
            aabb_min,
            aabb_max,
            base_yaw_deg: WEAPON_THUMB_CAM_YAW_DEG,
            base_pitch_deg: WEAPON_THUMB_CAM_PITCH_DEG,
            skinned_once: false,
        });
        Ok(true)
    }

    /// Uploads and caches a 3D non-weapon gear visual (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`) under
    /// `(item_id, key)` using its tailored heroic 3/4 alignment and camera orientation. Subsequent calls for
    /// the same `(item_id, key)` are an `O(1)` no-op so interactive orbiting/zooming rebuilds nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn set_gear_from_visual(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        key: ThumbKey,
        kind: GearSlotKind,
        visual: &WeaponVisualSlot,
    ) -> Result<bool, String> {
        if let Some(existing) = self.cached_mesh.as_ref()
            && existing.item_id == item_id
            && existing.key == key
        {
            return Ok(false);
        }
        let (placement, centered_pts, aabb_min, aabb_max) =
            compute_centered_gear_geometry(kind, visual)?;
        let (base_yaw_deg, base_pitch_deg) = gear_thumb_camera_angles(kind);
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_skinned),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_INSPECT_MAX_MIP_DIM),
        )?;
        self.cached_mesh = Some(CachedInspectMesh {
            item_id,
            key,
            skinned,
            bind_palette: visual.bind_palette.clone(),
            placement,
            centered_pts,
            aabb_min,
            aabb_max,
            base_yaw_deg,
            base_pitch_deg,
            skinned_once: false,
        });
        Ok(true)
    }

    fn ensure_offscreen_targets(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.weapon_size == size && self.composite_bind_group.is_some() {
            return;
        }
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host inspect weapon color"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: THUMB_TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host inspect weapon depth"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host inspect weapon composite bind group"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
            ],
        });
        self.weapon_size = size;
        self.weapon_color = Some(color);
        self.weapon_color_view = Some(color_view);
        self.weapon_depth = Some(depth);
        self.weapon_depth_view = Some(depth_view);
        self.composite_bind_group = Some(bg);
    }

    /// Renders the currently cached weapon into `target` over the dark BL2 Inspect backdrop with dilated comic
    /// silhouette ink at interactive `(yaw_deg, pitch_deg, zoom)`. Runs compute skinning once per cached weapon,
    /// then updates only camera uniforms on subsequent orbit/zoom frames (`< 0.2 ms/frame`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_into_target(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport_size: (u32, u32),
        params: InspectViewParams,
    ) -> Result<WeaponThumbFraming, String> {
        if viewport_size.0 == 0 || viewport_size.1 == 0 {
            return Err("inspect viewport size must be non-zero".into());
        }
        self.ensure_offscreen_targets(device, viewport_size);

        let mesh = self
            .cached_mesh
            .as_mut()
            .ok_or_else(|| "no weapon loaded into InspectWeaponPass".to_string())?;

        let yaw_deg = mesh.base_yaw_deg
            + if params.yaw_deg.is_finite() {
                f64::from(params.yaw_deg)
            } else {
                0.0
            };
        let pitch_deg = (mesh.base_pitch_deg
            + if params.pitch_deg.is_finite() {
                f64::from(params.pitch_deg)
            } else {
                0.0
            })
        .clamp(-78.0, 78.0);
        let zoom = if params.zoom.is_finite() {
            f64::from(params.zoom).clamp(0.4, 2.5)
        } else {
            1.0
        };
        let margin_px = (f64::from(viewport_size.0.min(viewport_size.1)) * 0.14).max(24.0);
        let (framing, _thumb_lighting) = compute_framing_for_points(
            mesh.placement,
            &mesh.centered_pts,
            mesh.aabb_min,
            mesh.aabb_max,
            viewport_size.0,
            viewport_size.1,
            yaw_deg,
            pitch_deg,
            zoom,
            margin_px,
            [
                f64::from(params.center_offset_ndc[0]),
                f64::from(params.center_offset_ndc[1]),
            ],
        )?;
        let cam_rot = Rotator::new(deg_to_ru(pitch_deg), deg_to_ru(yaw_deg), 0);
        let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);
        let lighting = studio_inspect_lighting_for_basis(cam_fwd, cam_right, cam_up);

        if !mesh.skinned_once {
            mesh.skinned.skin(
                queue,
                encoder,
                &mesh.bind_palette,
                &framing.placement.to_engine(),
            )?;
            mesh.skinned_once = true;
        }
        mesh.skinned.set_view(queue, &framing.view_proj, &lighting);

        let vp_w = viewport_size.0 as f32;
        let vp_h = viewport_size.1 as f32;
        let mut uniform_bytes = [0u8; 16];
        for (i, v) in [vp_w, vp_h, 1.0 / vp_w, 1.0 / vp_h].iter().enumerate() {
            uniform_bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.uniform_buffer, 0, &uniform_bytes);

        let (Some(weapon_color_view), Some(weapon_depth_view), Some(composite_bg)) = (
            self.weapon_color_view.as_ref(),
            self.weapon_depth_view.as_ref(),
            self.composite_bind_group.as_ref(),
        ) else {
            return Err("inspect offscreen targets not initialized".into());
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host inspect weapon 3d pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: weapon_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: weapon_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            mesh.skinned.draw_in(&mut pass);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host inspect backdrop and ink pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, composite_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        Ok(framing)
    }

    /// Renders the currently cached weapon into a fresh offscreen `target_format` texture (ready for PNG export or
    /// UI compositing).
    pub fn render_to_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        params: InspectViewParams,
    ) -> Result<(wgpu::Texture, WeaponThumbFraming), String> {
        if size.0 == 0 || size.1 == 0 {
            return Err("inspect output texture size must be non-zero".into());
        }
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host inspect weapon output"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host inspect weapon offscreen encode"),
        });
        let framing = self.encode_into_target(device, queue, &mut encoder, &out_view, size, params)?;
        queue.submit([encoder.finish()]);
        Ok((out_tex, framing))
    }
}

/// Reusable offscreen 2x-SSAA color/depth + resolved output GPU scratch target allocated ONCE per `(width, height)`
/// inside [`WeaponThumbRenderer`] so rendering dozens of inventory/vendor thumbnails never recreates offscreen
/// render targets per item (`UNVERIFIED`).
struct OffscreenThumbScratch {
    width: u32,
    height: u32,
    ssaa_width: u32,
    ssaa_height: u32,
    _ssaa_color: wgpu::Texture,
    ssaa_color_view: wgpu::TextureView,
    _ssaa_depth: wgpu::Texture,
    ssaa_depth_view: wgpu::TextureView,
    resolve_bind_group: wgpu::BindGroup,
    resolved_color: wgpu::Texture,
    resolved_color_view: wgpu::TextureView,
}

impl OffscreenThumbScratch {
    fn new(
        device: &wgpu::Device,
        resolve_layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
        label_prefix: &str,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err(format!("{label_prefix} scratch dimensions must be non-zero"));
        }
        let ssaa_width = width
            .checked_mul(2)
            .ok_or_else(|| format!("{label_prefix} 2x SSAA width overflow for {width}"))?;
        let ssaa_height = height
            .checked_mul(2)
            .ok_or_else(|| format!("{label_prefix} 2x SSAA height overflow for {height}"))?;
        let max_dim = device.limits().max_texture_dimension_2d;
        if ssaa_width > max_dim || ssaa_height > max_dim {
            return Err(format!(
                "{label_prefix} 2x SSAA size {ssaa_width}x{ssaa_height} exceeds device max_texture_dimension_2d ({max_dim})"
            ));
        }

        let ssaa_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host thumb scratch ssaa color"),
            size: wgpu::Extent3d {
                width: ssaa_width,
                height: ssaa_height,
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
            label: Some("ow-host thumb scratch ssaa depth"),
            size: wgpu::Extent3d {
                width: ssaa_width,
                height: ssaa_height,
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

        let resolve_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host thumb scratch resolve bind group"),
            layout: resolve_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&ssaa_color_view),
            }],
        });

        let resolved_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host thumb scratch resolved color"),
            size: wgpu::Extent3d {
                width,
                height,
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
        let resolved_color_view =
            resolved_color.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Self {
            width,
            height,
            ssaa_width,
            ssaa_height,
            _ssaa_color: ssaa_color,
            ssaa_color_view,
            _ssaa_depth: ssaa_depth,
            ssaa_depth_view,
            resolve_bind_group,
            resolved_color,
            resolved_color_view,
        })
    }

    fn new_clamped(
        device: &wgpu::Device,
        resolve_layout: &wgpu::BindGroupLayout,
        requested_width: u32,
        requested_height: u32,
    ) -> Self {
        let max_base = (device.limits().max_texture_dimension_2d / 2).max(1);
        let width = requested_width.clamp(1, max_base);
        let height = requested_height.clamp(1, max_base);
        let ssaa_width = width.saturating_mul(2);
        let ssaa_height = height.saturating_mul(2);

        let ssaa_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host thumb scratch ssaa color"),
            size: wgpu::Extent3d {
                width: ssaa_width,
                height: ssaa_height,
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
            label: Some("ow-host thumb scratch ssaa depth"),
            size: wgpu::Extent3d {
                width: ssaa_width,
                height: ssaa_height,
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

        let resolve_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host thumb scratch resolve bind group"),
            layout: resolve_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&ssaa_color_view),
            }],
        });

        let resolved_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host thumb scratch resolved color"),
            size: wgpu::Extent3d {
                width,
                height,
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
        let resolved_color_view =
            resolved_color.create_view(&wgpu::TextureViewDescriptor::default());

        Self {
            width,
            height,
            ssaa_width,
            ssaa_height,
            _ssaa_color: ssaa_color,
            ssaa_color_view,
            _ssaa_depth: ssaa_depth,
            ssaa_depth_view,
            resolve_bind_group,
            resolved_color,
            resolved_color_view,
        }
    }
}

/// Reusable GPU-to-CPU RGBA8 readback staging buffer allocated ONCE per `(width, height)` inside
/// [`WeaponThumbRenderer`] (zero per-thumbnail `MAP_READ` buffer churn; `UNVERIFIED`).
struct StagingReadbackBuffer {
    width: u32,
    height: u32,
    padded_bytes_per_row: u32,
    buffer: wgpu::Buffer,
}

impl StagingReadbackBuffer {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("staging readback dimensions must be non-zero".into());
        }
        let row_bytes = width
            .checked_mul(4)
            .ok_or_else(|| format!("staging row byte width overflow for width {width}"))?;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = row_bytes
            .div_ceil(align)
            .checked_mul(align)
            .ok_or_else(|| format!("staging padded row overflow for width {width}"))?;
        let buf_size = u64::from(padded_bytes_per_row)
            .checked_mul(u64::from(height))
            .ok_or_else(|| format!("staging buffer byte size overflow for {width}x{height}"))?;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host thumb reusable readback staging"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            width,
            height,
            padded_bytes_per_row,
            buffer,
        })
    }

    fn encode_copy_from(&self, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn map_and_read(&self, device: &wgpu::Device) -> Result<Vec<u8>, String> {
        let slice = self.buffer.slice(..);
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |res| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(res);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("polling readback staging buffer: {e:?}"))?;
        let map_res = mapped
            .lock()
            .map_err(|_| "readback staging callback lock poisoned".to_string())?
            .take()
            .ok_or_else(|| "readback staging map callback did not fire".to_string())?;
        map_res.map_err(|e| format!("mapping readback staging buffer: {e:?}"))?;

        let read_res = (|| -> Result<Vec<u8>, String> {
            let data = slice
                .get_mapped_range()
                .map_err(|e| format!("reading mapped staging range: {e:?}"))?;
            let row_bytes = (self.width as usize) * 4;
            let padded = self.padded_bytes_per_row as usize;
            let mut out = Vec::with_capacity(row_bytes * (self.height as usize));
            for y in 0..(self.height as usize) {
                let start = y * padded;
                out.extend_from_slice(&data[start..start + row_bytes]);
            }
            Ok(out)
        })();
        self.buffer.unmap();
        read_res
    }
}

/// Offscreen 3D BL2 Gestalt weapon & gear thumbnail renderer (`512x224` 2x SSAA -> `256x112` weapons,
/// `320x240` 2x SSAA -> `160x120` gear, plus reusable `(width, height)` offscreen scratch targets & readback
/// staging buffers).
///
/// Reuses `crate::viewmodel::assemble_weapon_slot_visual` and a single shared [`SkinnedSharedPipelines`] bundle
/// (`Master_Gun` multi-region paint shading, tangent-space normal maps, comic ink contours), reusable offscreen
/// scratch color/depth targets and readback staging buffers allocated ONCE per `(width, height)`, GPU-only
/// dilated comic silhouette ink + subtle drop shadow resolve, [`WEAPON_THUMB_MAX_MIP_DIM`]-capped (`2048px`)
/// texture upload, a bounded base-Gestalt `NativeSkeletalMesh` cache, and a bounded [`PartTemplateCache`]
/// reusing assembled CPU vertex/index buffers across identical chassis/part combinations (`UNVERIFIED`).
pub struct WeaponThumbRenderer {
    weapon_scratch: OffscreenThumbScratch,
    gear_scratch: OffscreenThumbScratch,
    resolve_layout: wgpu::BindGroupLayout,
    resolve_pipeline: wgpu::RenderPipeline,
    custom_scratch_pool: ThumbLruCache<(u32, u32), OffscreenThumbScratch>,
    staging_pool: ThumbLruCache<(u32, u32), StagingReadbackBuffer>,
    scratch_target_allocations: u64,
    staging_buffer_allocations: u64,
    shared_pipelines: Arc<SkinnedSharedPipelines>,
    inspect_pass: Option<InspectWeaponPass>,
    lighting: Option<Lighting>,
    base_cache: DetMap<String, NativeSkeletalMesh>,
    base_cache_max_entries: usize,
    base_cache_tick: u64,
    base_cache_ticks: BTreeMap<String, u64>,
    part_templates: PartTemplateCache,
}

impl WeaponThumbRenderer {
    /// Creates the offscreen 3D weapon & gear thumbnail renderer (call lazily when the inventory opens for zero
    /// overhead while closed). Compiles the shared [`SkinnedSharedPipelines`] ONCE for all weapon thumbnails,
    /// gear thumbnails, Maya's ECHO stage, and Inspect, and pre-allocates reusable weapon (`256x112`) and gear
    /// (`160x120`) 2x-SSAA scratch targets.
    pub fn new(device: &wgpu::Device) -> Self {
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

        let weapon_scratch = OffscreenThumbScratch::new_clamped(
            device,
            &resolve_layout,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
        );
        debug_assert_eq!(
            (weapon_scratch.ssaa_width, weapon_scratch.ssaa_height),
            (WEAPON_SSAA_WIDTH, WEAPON_SSAA_HEIGHT)
        );

        let gear_scratch = OffscreenThumbScratch::new_clamped(
            device,
            &resolve_layout,
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
        );
        debug_assert_eq!(
            (gear_scratch.ssaa_width, gear_scratch.ssaa_height),
            (GEAR_SSAA_WIDTH, GEAR_SSAA_HEIGHT)
        );

        let shared_pipelines = Arc::new(SkinnedSharedPipelines::new(device, THUMB_TEXTURE_FORMAT));

        Self {
            weapon_scratch,
            gear_scratch,
            resolve_layout,
            resolve_pipeline,
            custom_scratch_pool: ThumbLruCache::new(DEFAULT_SCRATCH_POOL_CAPACITY),
            staging_pool: ThumbLruCache::new(DEFAULT_SCRATCH_POOL_CAPACITY),
            scratch_target_allocations: 2,
            staging_buffer_allocations: 0,
            shared_pipelines,
            inspect_pass: None,
            lighting: None,
            base_cache: DetMap::new(),
            base_cache_max_entries: DEFAULT_BASE_MESH_CACHE_CAPACITY,
            base_cache_tick: 0,
            base_cache_ticks: BTreeMap::new(),
            part_templates: PartTemplateCache::default(),
        }
    }

    /// Returns the shared [`SkinnedSharedPipelines`] bundle compiled once for `THUMB_TEXTURE_FORMAT`.
    pub fn shared_pipelines(&self) -> Arc<SkinnedSharedPipelines> {
        Arc::clone(&self.shared_pipelines)
    }

    /// Alias for [`Self::shared_pipelines`] so callers (e.g. `InventoryMayaStage` / Wave 2) can reuse ONE
    /// compiled [`SkinnedSharedPipelines`] bundle across weapons, gear, inspect, and Maya's ECHO stage.
    pub fn shared_skinned_pipelines(&self) -> Arc<SkinnedSharedPipelines> {
        Arc::clone(&self.shared_pipelines)
    }

    /// Overrides the studio lighting used for subsequent weapon thumbnail renders.
    pub fn with_lighting(mut self, lighting: Lighting) -> Self {
        self.lighting = Some(lighting);
        self
    }

    /// Cumulative number of offscreen `(width, height)` scratch GPU target sets allocated (starts at `2` for
    /// pre-allocated weapon + gear presets; never grows on repeated renders at cached sizes).
    pub fn scratch_target_allocations(&self) -> u64 {
        self.scratch_target_allocations
    }

    /// Cumulative number of reusable `(width, height)` readback staging buffers allocated.
    pub fn staging_buffer_allocations(&self) -> u64 {
        self.staging_buffer_allocations
    }

    /// Number of distinct `(width, height)` offscreen scratch targets currently resident (including presets).
    pub fn cached_scratch_sizes(&self) -> usize {
        2 + self.custom_scratch_pool.len()
    }

    /// Number of distinct `(width, height)` staging readback buffers currently resident.
    pub fn cached_staging_sizes(&self) -> usize {
        self.staging_pool.len()
    }

    /// Read-only view of the bounded CPU assembled part-template cache.
    pub fn part_template_cache(&self) -> &PartTemplateCache {
        &self.part_templates
    }

    /// Mutable access to the bounded CPU assembled part-template cache.
    pub fn part_template_cache_mut(&mut self) -> &mut PartTemplateCache {
        &mut self.part_templates
    }

    /// Clears the CPU assembled part-template cache.
    pub fn clear_part_template_cache(&mut self) {
        self.part_templates.clear();
    }

    /// Clears cached base Gestalt `NativeSkeletalMesh`es and any cached Inspect mesh to free memory when
    /// inventory closes.
    pub fn clear_base_mesh_cache(&mut self) {
        self.base_cache.clear();
        self.base_cache_ticks.clear();
        if let Some(inspect) = self.inspect_pass.as_mut() {
            inspect.clear_cached_weapon();
        }
    }

    /// Synchronizes LRU ticks for `self.base_cache` and evicts oldest entries past `base_cache_max_entries` so
    /// raw unfiltered base-Gestalt skeletal meshes never grow without bound across long play sessions.
    fn prune_base_cache(&mut self) {
        for key in self.base_cache.keys() {
            if !self.base_cache_ticks.contains_key(key) {
                self.base_cache_tick = self.base_cache_tick.saturating_add(1);
                self.base_cache_ticks.insert(key.clone(), self.base_cache_tick);
            }
        }
        let max_cap = self.base_cache_max_entries.max(4);
        while self.base_cache.len() > max_cap {
            let oldest = self
                .base_cache_ticks
                .iter()
                .filter(|(k, _)| self.base_cache.contains_key(*k))
                .min_by_key(|(_, tick)| **tick)
                .map(|(k, _)| k.clone());
            let Some(evict_key) = oldest else {
                break;
            };
            self.base_cache.remove(&evict_key);
            self.base_cache_ticks.remove(&evict_key);
        }
    }

    /// Ensures a reusable `(width, height)` offscreen 2x-SSAA scratch target exists, allocating ONCE per
    /// distinct `(width, height)`.
    pub fn ensure_scratch_target(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("thumbnail scratch dimensions must be non-zero".into());
        }
        if (width, height) == (self.weapon_scratch.width, self.weapon_scratch.height)
            || (width, height) == (self.gear_scratch.width, self.gear_scratch.height)
        {
            return Ok(());
        }
        let key = (width, height);
        if self.custom_scratch_pool.get(&key).is_some() {
            return Ok(());
        }
        let scratch =
            OffscreenThumbScratch::new(device, &self.resolve_layout, width, height, "custom thumb")?;
        self.custom_scratch_pool.insert(key, scratch);
        self.scratch_target_allocations = self.scratch_target_allocations.saturating_add(1);
        Ok(())
    }

    /// Ensures a reusable `(width, height)` RGBA8 readback staging buffer exists, allocating ONCE per distinct
    /// `(width, height)`.
    pub fn ensure_staging_buffer(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("staging readback dimensions must be non-zero".into());
        }
        let key = (width, height);
        if self.staging_pool.get(&key).is_some() {
            return Ok(());
        }
        let staging = StagingReadbackBuffer::new(device, width, height)?;
        self.staging_pool.insert(key, staging);
        self.staging_buffer_allocations = self.staging_buffer_allocations.saturating_add(1);
        Ok(())
    }

    fn scratch_for_size(&self, width: u32, height: u32) -> Option<&OffscreenThumbScratch> {
        if (width, height) == (self.weapon_scratch.width, self.weapon_scratch.height) {
            Some(&self.weapon_scratch)
        } else if (width, height) == (self.gear_scratch.width, self.gear_scratch.height) {
            Some(&self.gear_scratch)
        } else {
            self.custom_scratch_pool.peek(&(width, height))
        }
    }

    /// Reads back RGBA8 bytes (`width * height * 4`) from `texture` reusing the cached `(width, height)`
    /// [`StagingReadbackBuffer`] (zero per-thumbnail staging buffer allocations on warm sizes).
    pub fn readback_texture_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        self.ensure_staging_buffer(device, width, height)?;
        let staging = self
            .staging_pool
            .peek(&(width, height))
            .ok_or_else(|| "staging buffer missing after ensure_staging_buffer".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host thumb reusable readback encode"),
        });
        staging.encode_copy_from(&mut encoder, texture);
        queue.submit([encoder.finish()]);
        staging.map_and_read(device)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_skinned_into_scratch(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        skinned: &SkinnedMesh,
        bind_palette: &[Mat4],
        framing: &WeaponThumbFraming,
        lighting: &Lighting,
        scratch: &OffscreenThumbScratch,
        out_view: &wgpu::TextureView,
    ) -> Result<(), String> {
        skinned.skin(queue, encoder, bind_palette, &framing.placement.to_engine())?;
        skinned.set_view(queue, &framing.view_proj, lighting);

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host thumb ssaa pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scratch.ssaa_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &scratch.ssaa_depth_view,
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
                label: Some("ow-host thumb resolve pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out_view,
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
            pass.set_bind_group(0, &scratch.resolve_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        Ok(())
    }

    fn create_output_thumb_texture(
        device: &wgpu::Device,
        label: &str,
        width: u32,
        height: u32,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Renders an already-assembled [`WeaponVisualSlot`] into a fresh transparent left-facing `256x112`
    /// `Rgba8UnormSrgb` `wgpu::Texture` (2x SSAA with GPU comic silhouette ink + subtle drop shadow, reverse-Z
    /// depth, shared `SkinnedSharedPipelines`, [`WEAPON_THUMB_MAX_MIP_DIM`] native GPU BC1/BC3 mip cap,
    /// per-family [`WeaponThumbPose`] framing & studio lighting, and full `Master_Gun` + normal maps).
    pub fn render_weapon_visual(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        visual: &WeaponVisualSlot,
    ) -> Result<wgpu::Texture, String> {
        let (framing, pose_lighting) = compute_weapon_thumb_framing_with_lighting(
            visual,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
        )?;
        let lighting = self.lighting.as_ref().unwrap_or(&pose_lighting);
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;

        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host weapon thumb 256x112",
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host weapon thumb encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            lighting,
            &self.weapon_scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Renders a weapon [`WeaponVisualSlot`] at arbitrary `(width, height)`, allocating and reusing one
    /// offscreen 2x-SSAA scratch target per `(width, height)`.
    pub fn render_weapon_visual_sized(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        visual: &WeaponVisualSlot,
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, String> {
        self.ensure_scratch_target(device, width, height)?;
        let (framing, pose_lighting) =
            compute_weapon_thumb_framing_with_lighting(visual, width, height)?;
        let lighting = self.lighting.as_ref().unwrap_or(&pose_lighting);
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;

        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host weapon thumb sized",
            width,
            height,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let scratch = self
            .scratch_for_size(width, height)
            .ok_or_else(|| "scratch target missing after ensure_scratch_target".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host weapon thumb sized encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            lighting,
            scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Renders a weapon [`WeaponVisualSlot`] into RGBA8 bytes (`width * height * 4`) using ONLY the reusable
    /// `(width, height)` offscreen scratch target + resolved target + reusable staging buffer in a SINGLE GPU
    /// submit (0 per-thumbnail texture allocations and 0 per-thumbnail staging buffer allocations once warm).
    pub fn render_weapon_visual_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        visual: &WeaponVisualSlot,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        self.ensure_scratch_target(device, width, height)?;
        self.ensure_staging_buffer(device, width, height)?;
        let (framing, pose_lighting) =
            compute_weapon_thumb_framing_with_lighting(visual, width, height)?;
        let lighting = self.lighting.as_ref().unwrap_or(&pose_lighting);
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;

        let scratch = self
            .scratch_for_size(width, height)
            .ok_or_else(|| "scratch target missing after ensure_scratch_target".to_string())?;
        let staging = self
            .staging_pool
            .peek(&(width, height))
            .ok_or_else(|| "staging buffer missing after ensure_staging_buffer".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host weapon thumb rgba encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            lighting,
            scratch,
            &scratch.resolved_color_view,
        )?;
        staging.encode_copy_from(&mut encoder, &scratch.resolved_color);
        queue.submit([encoder.finish()]);
        staging.map_and_read(device)
    }

    /// Renders directly from a cached [`AssembledPartTemplate`] and material specs at its default thumbnail
    /// dimensions (`256x112` for weapons, `160x120` for gear), reusing the template's compacted CPU vertex/index
    /// buffers, bone palette, and precomputed framing with ZERO redundant vertex skinning or framing solves.
    pub fn render_from_part_template(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        template: &AssembledPartTemplate,
        materials: &[SkinnedMaterialSpec],
    ) -> Result<wgpu::Texture, String> {
        let (width, height) = template.default_size;
        let (framing, pose_lighting) = &template.default_thumb_framing;
        let lighting = match template.key {
            PartTemplateKey::Weapon { .. } => self.lighting.as_ref().unwrap_or(pose_lighting),
            PartTemplateKey::Gear { .. } => pose_lighting,
        };
        let scratch = match template.key {
            PartTemplateKey::Weapon { .. } => &self.weapon_scratch,
            PartTemplateKey::Gear { .. } => &self.gear_scratch,
        };
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &template.assembled.mesh,
            Some(&template.assembled.normals),
            materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;
        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host template thumb",
            width,
            height,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host template thumb encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &template.bind_palette,
            framing,
            lighting,
            scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Renders directly from a cached [`AssembledPartTemplate`] at custom `(width, height)`, reusing both the
    /// cached CPU template geometry and the cached `(width, height)` offscreen scratch target.
    pub fn render_from_part_template_sized(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        template: &AssembledPartTemplate,
        materials: &[SkinnedMaterialSpec],
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, String> {
        self.ensure_scratch_target(device, width, height)?;
        let (framing, pose_lighting) = template.framing_for_size(width, height)?;
        let lighting = match template.key {
            PartTemplateKey::Weapon { .. } => self.lighting.as_ref().unwrap_or(&pose_lighting),
            PartTemplateKey::Gear { .. } => &pose_lighting,
        };
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &template.assembled.mesh,
            Some(&template.assembled.normals),
            materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;
        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host template thumb sized",
            width,
            height,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let scratch = self
            .scratch_for_size(width, height)
            .ok_or_else(|| "scratch target missing after ensure_scratch_target".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host template thumb sized encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &template.bind_palette,
            &framing,
            lighting,
            scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Alias for [`Self::render_weapon_visual`] allowing callers (e.g. `LoadoutVisuals`) to render an already
    /// assembled equipped [`WeaponVisualSlot`] directly with zero `.upk` re-decode.
    pub fn render_from_existing_visual(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        visual: &WeaponVisualSlot,
    ) -> Result<wgpu::Texture, String> {
        self.render_weapon_visual(device, queue, visual)
    }

    /// Assembles a rolled [`LoadoutSlot`] via [`assemble_weapon_slot_visual`] with `2048px` mip-capped texture
    /// decoding + shared `MaterialLibrary` decoded-texture caching + [`PartTemplateCache`] framing/geometry reuse,
    /// and renders its left-facing `256x112` 3D thumbnail texture.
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
        let prev_cap = library.set_max_decode_mip_dim(Some(WEAPON_THUMB_MAX_MIP_DIM));
        let assembled = assemble_weapon_slot_visual(
            0,
            slot,
            defs,
            space,
            scene,
            library,
            &mut self.base_cache,
        );
        library.set_max_decode_mip_dim(prev_cap);
        self.prune_base_cache();
        let (visual, report) = assembled?;
        let template = self
            .part_templates
            .get_or_insert_weapon_visual(slot, &visual)?;
        let tex = self.render_from_part_template(device, queue, &template, &visual.materials)?;
        Ok((tex, report))
    }

    /// Renders an inspected [`WeaponVisualSlot`] into a fresh offscreen `target_format` texture at interactive
    /// `(yaw_deg, pitch_deg, zoom)` over the dark BL2 Inspect backdrop with comic silhouette ink, reusing the
    /// shared [`SkinnedSharedPipelines`] and caching the uploaded `SkinnedMesh` by `(item_id, key)`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_weapon_visual(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        item_id: u64,
        key: ThumbKey,
        visual: &WeaponVisualSlot,
        size: (u32, u32),
        params: InspectViewParams,
    ) -> Result<(wgpu::Texture, WeaponThumbFraming), String> {
        let shared = Arc::clone(&self.shared_pipelines);
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = None;
        }
        let pass = self
            .inspect_pass
            .get_or_insert_with(|| InspectWeaponPass::new(device, target_format, shared));
        pass.set_weapon_from_visual(device, queue, item_id, key, visual)?;
        pass.render_to_texture(device, queue, size, params)
    }

    /// Assembles (only on cache miss for `item_id`) and renders a rolled [`LoadoutSlot`] into an offscreen
    /// `target_format` Inspect texture at interactive `(yaw_deg, pitch_deg, zoom)`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_weapon_slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        item_id: u64,
        slot: &LoadoutSlot,
        size: (u32, u32),
        params: InspectViewParams,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Result<(wgpu::Texture, WeaponThumbFraming), String> {
        let key = ThumbKey::for_weapon(item_id, slot);
        let shared = Arc::clone(&self.shared_pipelines);
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = Some(InspectWeaponPass::new(device, target_format, shared));
        }
        let already_cached = self
            .inspect_pass
            .as_ref()
            .and_then(|p| p.cached_mesh.as_ref())
            .is_some_and(|m| m.item_id == item_id && m.key == key);
        if !already_cached {
            let prev_cap = library.set_max_decode_mip_dim(Some(WEAPON_INSPECT_MAX_MIP_DIM));
            let assembled = assemble_weapon_slot_visual(
                0,
                slot,
                defs,
                space,
                scene,
                library,
                &mut self.base_cache,
            );
            library.set_max_decode_mip_dim(prev_cap);
            self.prune_base_cache();
            let (visual, _report) = assembled?;
            let pass = self
                .inspect_pass
                .as_mut()
                .ok_or_else(|| "inspect pass not initialized".to_string())?;
            pass.set_weapon_from_visual(device, queue, item_id, key, &visual)?;
        }
        let pass = self
            .inspect_pass
            .as_mut()
            .ok_or_else(|| "inspect pass not initialized".to_string())?;
        pass.render_to_texture(device, queue, size, params)
    }

    /// Renders an already-assembled 3D non-weapon gear visual (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`)
    /// into a fresh transparent `160x120` `Rgba8UnormSrgb` `wgpu::Texture` (`2x SSAA 320x240 -> 160x120` with
    /// the same GPU dilated comic silhouette ink + subtle drop shadow and heroic 3/4 framing; **UNVERIFIED**).
    pub fn render_gear_visual(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        visual: &WeaponVisualSlot,
    ) -> Result<wgpu::Texture, String> {
        let (framing, lighting) =
            compute_gear_thumb_framing(kind, visual, GEAR_ICON_WIDTH, GEAR_ICON_HEIGHT)?;
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;

        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host gear thumb 160x120",
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host gear thumb encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            &lighting,
            &self.gear_scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Renders a 3D gear [`WeaponVisualSlot`] at arbitrary `(width, height)`, reusing one offscreen 2x-SSAA
    /// scratch target per `(width, height)`.
    pub fn render_gear_visual_sized(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        visual: &WeaponVisualSlot,
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, String> {
        self.ensure_scratch_target(device, width, height)?;
        let (framing, lighting) = compute_gear_thumb_framing(kind, visual, width, height)?;
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;
        let out_tex = Self::create_output_thumb_texture(
            device,
            "ow-host gear thumb sized",
            width,
            height,
        );
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let scratch = self
            .scratch_for_size(width, height)
            .ok_or_else(|| "scratch target missing after ensure_scratch_target".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host gear thumb sized encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            &lighting,
            scratch,
            &out_view,
        )?;
        queue.submit([encoder.finish()]);
        Ok(out_tex)
    }

    /// Renders a 3D gear [`WeaponVisualSlot`] into RGBA8 bytes (`width * height * 4`) using ONLY the reusable
    /// `(width, height)` offscreen scratch target + resolved target + reusable staging buffer in one GPU submit.
    pub fn render_gear_visual_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        visual: &WeaponVisualSlot,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        self.ensure_scratch_target(device, width, height)?;
        self.ensure_staging_buffer(device, width, height)?;
        let (framing, lighting) = compute_gear_thumb_framing(kind, visual, width, height)?;
        let skinned = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&self.shared_pipelines),
            &visual.assembled.mesh,
            Some(&visual.assembled.normals),
            &visual.materials,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
        )?;
        let scratch = self
            .scratch_for_size(width, height)
            .ok_or_else(|| "scratch target missing after ensure_scratch_target".to_string())?;
        let staging = self
            .staging_pool
            .peek(&(width, height))
            .ok_or_else(|| "staging buffer missing after ensure_staging_buffer".to_string())?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ow-host gear thumb rgba encode"),
        });
        self.encode_skinned_into_scratch(
            queue,
            &mut encoder,
            &skinned,
            &visual.bind_palette,
            &framing,
            &lighting,
            scratch,
            &scratch.resolved_color_view,
        )?;
        staging.encode_copy_from(&mut encoder, &scratch.resolved_color);
        queue.submit([encoder.finish()]);
        staging.map_and_read(device)
    }

    /// Assembles a real 3D BL2 gear item (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`) from `Startup.upk`
    /// via [`assemble_gear_visual_with_cache`] and renders its `160x120` 2x SSAA inked 3D thumbnail texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_gear_spec(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        cooked: &Path,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Result<wgpu::Texture, String> {
        self.render_gear_spec_with_startup(
            device,
            queue,
            kind,
            spec,
            rarity_color,
            cooked,
            defs,
            space,
            scene,
            library,
            None,
        )
    }

    /// Variant of [`Self::render_gear_spec`] forwarding an optional pre-opened `Startup.upk` package so
    /// gear assembly never re-reads `Startup.upk` from disk.
    #[allow(clippy::too_many_arguments)]
    pub fn render_gear_spec_with_startup(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        cooked: &Path,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
        prewarmed_startup: Option<&Package>,
    ) -> Result<wgpu::Texture, String> {
        let visual = assemble_gear_visual_with_cache(
            cooked,
            defs,
            space,
            scene,
            library,
            spec,
            rarity_color,
            Some(WEAPON_THUMB_MAX_MIP_DIM),
            prewarmed_startup,
            &mut self.base_cache,
        )?;
        self.prune_base_cache();
        let template = self
            .part_templates
            .get_or_insert_gear_visual(kind, spec, &visual)?;
        self.render_from_part_template(device, queue, &template, &visual.materials)
    }

    /// Assembles (only on cache miss for `item_id`) and renders a 3D BL2 non-weapon gear item into an offscreen
    /// `target_format` Inspect texture over the procedural BL2 Vault Arch SDF backdrop at interactive
    /// `(yaw_deg, pitch_deg, zoom)`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_gear(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        size: (u32, u32),
        params: InspectViewParams,
        cooked: &Path,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Result<(wgpu::Texture, WeaponThumbFraming), String> {
        let key = ThumbKey::for_gear_3d(item_id, kind, spec, rarity_color);
        let shared = Arc::clone(&self.shared_pipelines);
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = Some(InspectWeaponPass::new(device, target_format, shared));
        }
        let already_cached = self
            .inspect_pass
            .as_ref()
            .and_then(|p| p.cached_mesh.as_ref())
            .is_some_and(|m| m.item_id == item_id && m.key == key);
        if !already_cached {
            let visual = assemble_gear_visual_with_cache(
                cooked,
                defs,
                space,
                scene,
                library,
                spec,
                rarity_color,
                Some(WEAPON_INSPECT_MAX_MIP_DIM),
                None,
                &mut self.base_cache,
            )?;
            self.prune_base_cache();
            let pass = self
                .inspect_pass
                .as_mut()
                .ok_or_else(|| "inspect pass not initialized".to_string())?;
            pass.set_gear_from_visual(device, queue, item_id, key, kind, &visual)?;
        }
        let pass = self
            .inspect_pass
            .as_mut()
            .ok_or_else(|| "inspect pass not initialized".to_string())?;
        pass.render_to_texture(device, queue, size, params)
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
    if n < 3 || !px.is_finite() || !py.is_finite() {
        return 1e6;
    }
    let mut d2 = f64::INFINITY;
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let Some(&(ax, ay)) = pts.get(i) else { break };
        let Some(&(bx, by)) = pts.get(j) else {
            j = i;
            continue;
        };
        if !(ax.is_finite() && ay.is_finite() && bx.is_finite() && by.is_finite()) {
            j = i;
            continue;
        }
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
    if !edge0.is_finite() || !edge1.is_finite() || !x.is_finite() {
        return 0.0;
    }
    if (edge1 - edge0).abs() <= 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let s = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    [
        a[0] + (b[0] - a[0]) * s,
        a[1] + (b[1] - a[1]) * s,
        a[2] + (b[2] - a[2]) * s,
    ]
}

fn to_u8_srgb(v: f64) -> u8 {
    if !v.is_finite() {
        return 0;
    }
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

/// Generic 2x2-supersampled SDF rasterizer producing straight sRGB RGBA8 (`width * height * 4` bytes).
///
/// Uses 4 stratified subpixel samples/pixel (`4x` faster than 4x4 SSAA while staying crisp at inventory cell size).
/// When `mirror_x` is `true`, evaluates `eval_sdf(vb_w - vx, vy)` so right-pointing polygon coordinates render facing
/// **LEFT** while preserving natural top-left metallic bevel lighting (`nx`, `ny`).
#[derive(Clone, Copy)]
struct IconRasterSpec {
    width: u32,
    height: u32,
    vb_w: f64,
    vb_h: f64,
    rarity_color: [f32; 3],
    ink_width: f64,
    rim_width: f64,
    line_half_width: f64,
    mirror_x: bool,
}

fn rasterize_icon_2x2<F>(spec: IconRasterSpec, eval_sdf: F) -> Vec<u8>
where
    F: Fn(f64, f64) -> (f64, f64),
{
    let rarity = sanitize_rarity_srgb(spec.rarity_color);
    let mut out = vec![0u8; (spec.width as usize) * (spec.height as usize) * 4];
    let inv_w = 1.0 / f64::from(spec.width);
    let inv_h = 1.0 / f64::from(spec.height);
    // 2x2 uniform stratified subpixel offsets (4 samples/pixel).
    const OFFSETS: [f64; 2] = [0.25, 0.75];

    for py in 0..spec.height {
        for px in 0..spec.width {
            let mut r_acc = 0.0f64;
            let mut g_acc = 0.0f64;
            let mut b_acc = 0.0f64;
            let mut a_acc = 0.0f64;

            for &oy in &OFFSETS {
                let ny = (f64::from(py) + oy) * inv_h;
                let vy = ny * spec.vb_h;
                for &ox in &OFFSETS {
                    let nx = (f64::from(px) + ox) * inv_w;
                    let vx = if spec.mirror_x { (1.0 - nx) * spec.vb_w } else { nx * spec.vb_w };
                    let (d_fill, d_line) = eval_sdf(vx, vy);
                    let s = shade_icon_sample(
                        d_fill,
                        d_line,
                        nx,
                        ny,
                        rarity,
                        spec.ink_width,
                        spec.rim_width,
                        spec.line_half_width,
                    );
                    if s[3] > 0.0 {
                        r_acc += s[0] * s[3];
                        g_acc += s[1] * s[3];
                        b_acc += s[2] * s[3];
                        a_acc += s[3];
                    }
                }
            }

            let idx = ((py as usize) * (spec.width as usize) + (px as usize)) * 4;
            if a_acc > 1e-5 {
                let inv_a = 1.0 / a_acc;
                out[idx] = to_u8_srgb(r_acc * inv_a);
                out[idx + 1] = to_u8_srgb(g_acc * inv_a);
                out[idx + 2] = to_u8_srgb(b_acc * inv_a);
                out[idx + 3] = to_u8_srgb(a_acc * 0.25);
            }
        }
    }
    out
}

/// Renders a crisp 2x2-supersampled anti-aliased `160x120` RGBA8 sRGB icon for a Borderlands 2 non-weapon gear item
/// (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`), tinted with `rarity_color` (`UNVERIFIED` placeholder art
/// matching `tools/hud_overlay/inventory.js` `gearIconShapes`).
pub fn render_gear_icon_rgba(kind: GearSlotKind, rarity_color: [f32; 3]) -> Vec<u8> {
    match kind {
        GearSlotKind::Shield => {
            let body = shield_outline_polygon();
            let inner = shield_inner_crest();
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: GEAR_ICON_WIDTH,
                    height: GEAR_ICON_HEIGHT,
                    vb_w: 64.0,
                    vb_h: 48.0,
                    rarity_color,
                    ink_width: 1.45,
                    rim_width: 2.2,
                    line_half_width: 0.95,
                    mirror_x: false,
                },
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
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: GEAR_ICON_WIDTH,
                    height: GEAR_ICON_HEIGHT,
                    vb_w: 64.0,
                    vb_h: 48.0,
                    rarity_color,
                    ink_width: 1.45,
                    rim_width: 2.1,
                    line_half_width: 1.05,
                    mirror_x: false,
                },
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
        GearSlotKind::ClassMod => rasterize_icon_2x2(
            IconRasterSpec {
                width: GEAR_ICON_WIDTH,
                height: GEAR_ICON_HEIGHT,
                vb_w: 64.0,
                vb_h: 48.0,
                rarity_color,
                ink_width: 1.40,
                rim_width: 2.1,
                line_half_width: 1.10,
                mirror_x: false,
            },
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
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: GEAR_ICON_WIDTH,
                    height: GEAR_ICON_HEIGHT,
                    vb_w: 64.0,
                    vb_h: 48.0,
                    rarity_color,
                    ink_width: 1.40,
                    rim_width: 2.0,
                    line_half_width: 0.95,
                    mirror_x: false,
                },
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

/// Renders a crisp 2x2-supersampled anti-aliased `256x112` RGBA8 sRGB fallback weapon silhouette pointing **LEFT**
/// (matching Borderlands 2's inventory orientation & `tools/render_weapon_previews.py`), tinted with `rarity_color`
/// (`UNVERIFIED` placeholder art derived from `tools/hud_overlay/inventory.js` `weaponIconShapes`, used when a
/// weapon lacks Gestalt parts or while its 3D thumbnail streams in on the next amortized frame).
pub fn render_weapon_fallback_rgba(family: WeaponFamily, rarity_color: [f32; 3]) -> Vec<u8> {
    match family {
        WeaponFamily::Pistol => {
            // Mirrored horizontally via `mirror_x = true`: muzzle points LEFT, angled grip on lower-right.
            let body = [
                (16.0, 10.0), (72.0, 10.0), (72.0, 22.0), (44.0, 22.0), (40.0, 27.0),
                (37.0, 38.0), (26.0, 38.0), (30.0, 22.0), (16.0, 22.0),
            ];
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.35,
                    rim_width: 2.0,
                    line_half_width: 0.95,
                    mirror_x: true,
                },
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
            let body = [
                (14.0, 11.0), (66.0, 11.0), (66.0, 22.0), (52.0, 22.0), (49.0, 26.0),
                (51.0, 38.0), (41.0, 38.0), (38.0, 22.0), (14.0, 22.0),
            ];
            let shroud = [(66.0, 12.0), (76.0, 12.0), (76.0, 20.0), (66.0, 20.0)];
            let muzzle = [(76.0, 13.0), (84.0, 13.0), (84.0, 19.0), (76.0, 19.0)];
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.30,
                    rim_width: 1.9,
                    line_half_width: 0.95,
                    mirror_x: true,
                },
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
                (12.0, 12.0), (68.0, 12.0), (74.0, 16.0), (90.0, 18.0),
                (90.0, 27.0), (72.0, 27.0), (67.0, 31.0), (60.0, 31.0),
                (60.0, 40.0), (51.0, 40.0), (48.0, 31.0), (12.0, 31.0),
            ];
            let optic = [(40.0, 6.0), (56.0, 6.0), (56.0, 12.0), (40.0, 12.0)];
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.25,
                    rim_width: 1.8,
                    line_half_width: 0.90,
                    mirror_x: true,
                },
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
                (6.0, 14.0), (60.0, 14.0), (68.0, 17.0), (86.0, 19.0), (86.0, 27.0),
                (70.0, 27.0), (62.0, 31.0), (60.0, 31.0), (52.0, 34.0), (6.0, 34.0),
            ];
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.30,
                    rim_width: 1.9,
                    line_half_width: 0.95,
                    mirror_x: true,
                },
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
                (4.0, 15.0), (64.0, 15.0), (72.0, 17.0), (92.0, 20.0),
                (92.0, 27.0), (70.0, 27.0), (64.0, 30.0), (52.0, 30.0),
                (52.0, 36.0), (42.0, 36.0), (40.0, 30.0), (4.0, 30.0),
            ];
            let scope = [(30.0, 6.0), (56.0, 6.0), (56.0, 13.0), (30.0, 13.0)];
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.25,
                    rim_width: 1.8,
                    line_half_width: 0.90,
                    mirror_x: true,
                },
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
            rasterize_icon_2x2(
                IconRasterSpec {
                    width: WEAPON_THUMB_WIDTH,
                    height: WEAPON_THUMB_HEIGHT,
                    vb_w: 96.0,
                    vb_h: 44.0,
                    rarity_color,
                    ink_width: 1.30,
                    rim_width: 2.0,
                    line_half_width: 0.95,
                    mirror_x: true,
                },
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
// Bounded Lazy LRU Thumbnail Cache (0 GPU overhead when closed, O(log N) cached lookup, 0 per-frame allocations)
// ---------------------------------------------------------------------------------------------------------------

/// Shared format-independent compositor item bind-group layout and sampler allowing [`InventoryThumbCache`] to
/// pre-build and store each thumbnail's `wgpu::BindGroup` ONCE at insert time (zero per-frame `create_bind_group`!).
pub struct ThumbItemBindings {
    pub item_layout: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
}

impl ThumbItemBindings {
    pub fn new(device: &wgpu::Device) -> Self {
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
            item_layout,
            sampler,
        }
    }

    pub fn create_bind_group(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host inventory thumb item bind group"),
            layout: &self.item_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

/// One cached thumbnail texture, view, and optional prebuilt compositor `BindGroup` stored in
/// [`InventoryThumbCache`].
pub struct CachedThumb {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// Prebuilt compositor bind group created at insert time when item bindings are attached (zero per-frame
    /// `device.create_bind_group` churn!).
    pub bind_group: Option<wgpu::BindGroup>,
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

/// Bounded LRU cache of rendered inventory thumbnail textures (`BTreeMap` `O(log N)` lookup & eviction via
/// monotonic access counter, fast zero-allocation `u64` `item_id` lookup, cross-item [`ItemVisualSignature`]
/// GPU-handle deduplication, zero GPU allocation when constructed or while closed, per-frame render budget
/// throttling, and prebuilt compositor `BindGroup` caching).
pub struct InventoryThumbCache {
    capacity: usize,
    tick: u64,
    entries: BTreeMap<ThumbKey, CachedThumb>,
    /// Monotonic `last_used_tick -> ThumbKey` index enabling `O(log N)` deterministic LRU eviction and
    /// zero-clone tick promotion via `BTreeMap::remove` + `insert`.
    lru_order: BTreeMap<u64, ThumbKey>,
    /// Fast `item_id -> (slot_fingerprint, ThumbKey)` table so weapon cache hits never construct
    /// `ThumbKey::for_weapon` or clone `Vec<String>`.
    weapon_id_index: BTreeMap<u64, (u64, ThumbKey)>,
    /// Fast `item_id -> (gear_fingerprint, ThumbKey)` table so 3D gear cache hits never clone `GearVisualSpec`.
    gear_id_index: BTreeMap<u64, (u64, ThumbKey)>,
    /// Item-ID-independent [`ItemVisualSignature`] -> live `ThumbKey` index so identical visual items across
    /// Vendor/Backpack/Buyback share the already-rendered GPU texture/view/bind_group with `0` GPU renders.
    signature_index: BTreeMap<ItemVisualSignature, ThumbKey>,
    item_bindings: Option<Arc<ThumbItemBindings>>,
    renders_this_frame: usize,
    max_renders_per_frame: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
    signature_dedup_hits: u64,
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
            lru_order: BTreeMap::new(),
            weapon_id_index: BTreeMap::new(),
            gear_id_index: BTreeMap::new(),
            signature_index: BTreeMap::new(),
            item_bindings: None,
            renders_this_frame: 0,
            max_renders_per_frame: usize::MAX,
            hits: 0,
            misses: 0,
            evictions: 0,
            signature_dedup_hits: 0,
        }
    }

    /// Attaches shared compositor item bindings so every newly inserted thumbnail builds and stores its
    /// `wgpu::BindGroup` ONCE at insert time (zero per-frame `device.create_bind_group` churn).
    pub fn with_item_bindings(mut self, bindings: Arc<ThumbItemBindings>) -> Self {
        self.item_bindings = Some(bindings);
        self
    }

    /// Attaches or replaces shared compositor item bindings for subsequent inserts.
    pub fn set_item_bindings(&mut self, bindings: Arc<ThumbItemBindings>) {
        self.item_bindings = Some(bindings);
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

    /// Cumulative number of cache hits satisfied by visual-signature deduplication across distinct `item_id`s
    /// (`0` redundant GPU renders, `0` extra VRAM).
    pub fn signature_dedup_hits(&self) -> u64 {
        self.signature_dedup_hits
    }

    /// Releases all cached GPU textures.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.lru_order.clear();
        self.weapon_id_index.clear();
        self.gear_id_index.clear();
        self.signature_index.clear();
    }

    pub fn contains(&self, key: &ThumbKey) -> bool {
        self.entries.contains_key(key)
    }

    /// True when any live cached thumbnail matches the item-ID-independent [`ItemVisualSignature`].
    pub fn contains_signature(&self, sig: &ItemVisualSignature) -> bool {
        self.signature_index
            .get(sig)
            .is_some_and(|key| self.entries.contains_key(key))
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    fn evict_if_full(&mut self, incoming_key: &ThumbKey) {
        if self.entries.contains_key(incoming_key) || self.entries.len() < self.capacity {
            return;
        }
        // O(log N) deterministic LRU eviction via monotonic `lru_order` map.
        while self.entries.len() >= self.capacity {
            let Some((_, evict_key)) = self.lru_order.pop_first() else {
                break;
            };
            if self.entries.remove(&evict_key).is_none() {
                continue;
            }
            if let ThumbKey::Weapon3d { item_id, .. } = &evict_key
                && self
                    .weapon_id_index
                    .get(item_id)
                    .is_some_and(|(_, indexed_key)| indexed_key == &evict_key)
            {
                self.weapon_id_index.remove(item_id);
            }
            if let ThumbKey::Gear3d { item_id, .. } = &evict_key
                && self
                    .gear_id_index
                    .get(item_id)
                    .is_some_and(|(_, indexed_key)| indexed_key == &evict_key)
            {
                self.gear_id_index.remove(item_id);
            }
            let sig = evict_key.visual_signature();
            if self
                .signature_index
                .get(&sig)
                .is_some_and(|indexed_key| indexed_key == &evict_key)
            {
                self.signature_index.remove(&sig);
            }
            self.evictions = self.evictions.saturating_add(1);
        }
    }

    /// Looks up a cached thumbnail immutably without updating LRU state (used when borrowing multiple views for
    /// a single compositor pass right after [`Self::get`] / `get_or_render_*`).
    pub fn peek(&self, key: &ThumbKey) -> Option<&CachedThumb> {
        self.entries.get(key)
    }

    /// Immutably peeks a cached thumbnail matching `sig` without updating LRU timestamps.
    pub fn peek_by_signature(&self, sig: &ItemVisualSignature) -> Option<&CachedThumb> {
        let key = self.signature_index.get(sig)?;
        self.entries.get(key)
    }

    /// Fast zero-allocation immutable lookup of a cached weapon thumbnail by `item_id`.
    pub fn peek_weapon_by_id(&self, item_id: u64) -> Option<&CachedThumb> {
        let (_, key) = self.weapon_id_index.get(&item_id)?;
        self.entries.get(key)
    }

    /// Fast zero-allocation immutable lookup of a cached 3D gear thumbnail by `item_id`.
    pub fn peek_gear_by_id(&self, item_id: u64) -> Option<&CachedThumb> {
        let (_, key) = self.gear_id_index.get(&item_id)?;
        self.entries.get(key)
    }

    /// Fast zero-allocation immutable lookup validating `(item_id, slot)` via `weapon_slot_fingerprint`.
    pub fn contains_weapon_by_id(&self, item_id: u64, slot: &LoadoutSlot) -> bool {
        let fp = weapon_slot_fingerprint(slot);
        self.weapon_id_index
            .get(&item_id)
            .is_some_and(|(cached_fp, key)| *cached_fp == fp && self.entries.contains_key(key))
    }

    /// Fast zero-allocation immutable lookup validating `(item_id, kind, spec, rarity_color)`.
    pub fn contains_gear_by_id(
        &self,
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
    ) -> bool {
        let fp = gear_visual_fingerprint(kind, spec, rarity_color);
        self.gear_id_index
            .get(&item_id)
            .is_some_and(|(cached_fp, key)| *cached_fp == fp && self.entries.contains_key(key))
    }

    /// Looks up a cached thumbnail in `O(log N)`, updating its LRU timestamp without cloning keys or touching GPU.
    pub fn get(&mut self, key: &ThumbKey) -> Option<&CachedThumb> {
        let old_tick = self.entries.get(key)?.last_used_tick;
        let now = self.next_tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used_tick = now;
        }
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(now, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        self.entries.get(key)
    }

    /// Looks up a cached thumbnail by its item-ID-independent [`ItemVisualSignature`] in `O(log N)`, updating
    /// LRU timestamp without touching GPU.
    pub fn get_by_signature(&mut self, sig: &ItemVisualSignature) -> Option<&CachedThumb> {
        let old_tick = {
            let key = self.signature_index.get(sig)?;
            self.entries.get(key)?.last_used_tick
        };
        let now = self.next_tick();
        if let Some(key) = self.signature_index.get(sig)
            && let Some(entry) = self.entries.get_mut(key)
        {
            entry.last_used_tick = now;
        }
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(now, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        let key = self.signature_index.get(sig)?;
        self.entries.get(key)
    }

    /// Fast zero-allocation lookup of a cached weapon thumbnail by `(item_id, slot)`, validating its visual
    /// fingerprint without constructing `ThumbKey::for_weapon` or cloning `Vec<String>`.
    pub fn get_weapon_by_id(&mut self, item_id: u64, slot: &LoadoutSlot) -> Option<&CachedThumb> {
        let fp = weapon_slot_fingerprint(slot);
        let old_tick = {
            let (cached_fp, key) = self.weapon_id_index.get(&item_id)?;
            if *cached_fp != fp {
                return None;
            }
            self.entries.get(key)?.last_used_tick
        };
        let now = self.next_tick();
        if let Some((_, key)) = self.weapon_id_index.get(&item_id)
            && let Some(entry) = self.entries.get_mut(key)
        {
            entry.last_used_tick = now;
        }
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(now, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        let (_, key) = self.weapon_id_index.get(&item_id)?;
        self.entries.get(key)
    }

    /// Fast zero-allocation lookup of a cached 3D gear thumbnail by `(item_id, kind, spec, rarity_color)`.
    pub fn get_gear_by_id(
        &mut self,
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
    ) -> Option<&CachedThumb> {
        let fp = gear_visual_fingerprint(kind, spec, rarity_color);
        let old_tick = {
            let (cached_fp, key) = self.gear_id_index.get(&item_id)?;
            if *cached_fp != fp {
                return None;
            }
            self.entries.get(key)?.last_used_tick
        };
        let now = self.next_tick();
        if let Some((_, key)) = self.gear_id_index.get(&item_id)
            && let Some(entry) = self.entries.get_mut(key)
        {
            entry.last_used_tick = now;
        }
        if let Some(moved_key) = self.lru_order.remove(&old_tick) {
            self.lru_order.insert(now, moved_key);
        }
        self.hits = self.hits.saturating_add(1);
        let (_, key) = self.gear_id_index.get(&item_id)?;
        self.entries.get(key)
    }

    /// Convenience helper returning just the cached `&wgpu::TextureView`.
    pub fn get_view(&mut self, key: &ThumbKey) -> Option<&wgpu::TextureView> {
        self.get(key).map(|entry| &entry.view)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_cached_parts_inner(
        &mut self,
        device: Option<&wgpu::Device>,
        key: ThumbKey,
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        existing_bind_group: Option<wgpu::BindGroup>,
        width: u32,
        height: u32,
        is_3d: bool,
        weapon_fp: Option<u64>,
    ) -> &CachedThumb {
        if let Some(prev) = self.entries.get(&key) {
            let old_tick = prev.last_used_tick;
            self.lru_order.remove(&old_tick);
        } else {
            self.evict_if_full(&key);
        }
        let now = self.next_tick();
        let bind_group = existing_bind_group.or_else(|| match (device, self.item_bindings.as_ref()) {
            (Some(dev), Some(bindings)) => Some(bindings.create_bind_group(dev, &view)),
            _ => None,
        });
        if let (ThumbKey::Weapon3d { item_id, .. }, Some(fp)) = (&key, weapon_fp) {
            self.weapon_id_index.insert(*item_id, (fp, key.clone()));
        }
        if let (ThumbKey::Gear3d { item_id, .. }, Some(fp)) = (&key, weapon_fp) {
            self.gear_id_index.insert(*item_id, (fp, key.clone()));
        }
        self.signature_index
            .insert(key.visual_signature(), key.clone());
        self.lru_order.insert(now, key.clone());
        let thumb = CachedThumb {
            texture,
            view,
            bind_group,
            width,
            height,
            is_3d,
            last_used_tick: now,
        };
        match self.entries.entry(key) {
            std::collections::btree_map::Entry::Occupied(mut occ) => {
                occ.insert(thumb);
                occ.into_mut()
            }
            std::collections::btree_map::Entry::Vacant(vac) => vac.insert(thumb),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_texture_inner(
        &mut self,
        device: Option<&wgpu::Device>,
        key: ThumbKey,
        texture: wgpu::Texture,
        width: u32,
        height: u32,
        is_3d: bool,
        weapon_fp: Option<u64>,
    ) -> &CachedThumb {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.insert_cached_parts_inner(
            device,
            key,
            texture,
            view,
            None,
            width,
            height,
            is_3d,
            weapon_fp,
        )
    }

    /// Attempts to satisfy a cache lookup for `key` by cloning the cheap `Arc`-backed GPU texture/view/bind_group
    /// handles of an already-cached entry sharing the identical [`ItemVisualSignature`] (`0` GPU renders, `0`
    /// budget consumed, `0` extra VRAM).
    fn try_reuse_by_signature(
        &mut self,
        device: &wgpu::Device,
        key: ThumbKey,
        sig: ItemVisualSignature,
        item_fp: Option<u64>,
    ) -> Option<&CachedThumb> {
        let cloned = self
            .signature_index
            .get(&sig)
            .and_then(|existing_key| self.entries.get(existing_key))
            .map(|e| {
                (
                    e.texture.clone(),
                    e.view.clone(),
                    e.bind_group.clone(),
                    e.width,
                    e.height,
                    e.is_3d,
                )
            })?;
        self.hits = self.hits.saturating_add(1);
        self.signature_dedup_hits = self.signature_dedup_hits.saturating_add(1);
        Some(self.insert_cached_parts_inner(
            Some(device),
            key,
            cloned.0,
            cloned.1,
            cloned.2,
            cloned.3,
            cloned.4,
            cloned.5,
            item_fp,
        ))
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
        self.insert_texture_inner(None, key, texture, width, height, is_3d, None)
    }

    /// Inserts an already-rendered `wgpu::Texture` and builds its cached compositor `BindGroup` immediately when
    /// shared [`ThumbItemBindings`] are attached.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_texture_with_bind_group(
        &mut self,
        device: &wgpu::Device,
        key: ThumbKey,
        texture: wgpu::Texture,
        width: u32,
        height: u32,
        is_3d: bool,
        weapon_fingerprint: Option<u64>,
    ) -> &CachedThumb {
        self.insert_texture_inner(
            Some(device),
            key,
            texture,
            width,
            height,
            is_3d,
            weapon_fingerprint,
        )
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
        Ok(self.insert_texture_inner(Some(device), key, tex, width, height, is_3d, None))
    }

    /// Returns a cached gear icon texture, lazily rasterizing and uploading it once on miss (respects frame budget).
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

    /// Returns a cached 2x2-SSAA gear icon immediately without consuming the heavy 3D weapon budget.
    pub fn get_or_render_gear_instant(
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
        self.misses = self.misses.saturating_add(1);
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

    /// Returns a cached 2x2-SSAA left-facing fallback weapon silhouette immediately without consuming the 3D weapon
    /// budget (shown instantly on frame 1 while amortized 3D Gestalt renders stream in smoothly at 1 weapon/frame).
    pub fn get_or_render_weapon_fallback_instant(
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
        self.misses = self.misses.saturating_add(1);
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

    /// Returns a cached 3D Gestalt weapon thumbnail for `(item_id, slot)`, using the fast `u64` `item_id` lookup
    /// table on cache hits (zero `ThumbKey` / `Vec<String>` allocations!), reusing an identical cached
    /// [`ItemVisualSignature`] handle with `0` GPU renders when present under another `item_id`, lazily calling
    /// `render_3d` on cache miss (within the per-frame render budget), or falling back cleanly to a 2x2-SSAA
    /// left-facing silhouette when `render_3d` returns `Err` or the weapon lacks Gestalt parts.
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
        let fp = weapon_slot_fingerprint(slot);
        let indexed_hit = self
            .weapon_id_index
            .get(&item_id)
            .is_some_and(|(cached_fp, key)| *cached_fp == fp && self.entries.contains_key(key));
        if indexed_hit {
            return self.get_weapon_by_id(item_id, slot);
        }

        // Secondary fallback in case an entry was inserted via `insert_texture` without the id index.
        let key = ThumbKey::for_weapon(item_id, slot);
        if self.entries.contains_key(&key) {
            self.weapon_id_index.insert(item_id, (fp, key.clone()));
            return self.get(&key);
        }

        // Cross-item visual-signature deduplication (e.g. Vendor weapon moved into Backpack, duplicate drops):
        // shares the existing Arc-backed GPU texture/view/bind_group with 0 GPU renders and 0 budget spent.
        let sig = key.visual_signature();
        if self.contains_signature(&sig) {
            return self.try_reuse_by_signature(device, key, sig, Some(fp));
        }

        if !self.can_render_more() {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.renders_this_frame = self.renders_this_frame.saturating_add(1);

        let has_3d_weapon = (slot.gestalt_def_path.is_some() && !slot.gestalt_fragments.is_empty())
            || !slot.nongestalt_meshes.is_empty();
        if has_3d_weapon
            && let Ok(tex) = render_3d(slot)
        {
            return Some(self.insert_texture_inner(
                Some(device),
                key,
                tex,
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
                true,
                Some(fp),
            ));
        }

        // Graceful fallback when the weapon has no Gestalt parts (e.g. synthetic or minimal package tests).
        let rgba = render_weapon_fallback_rgba(slot.weapon_type, slot.rarity_color);
        let tex = upload_rgba_thumb_texture(
            device,
            queue,
            "ow-host cached weapon fallback thumb",
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
            &rgba,
        )
        .ok()?;
        Some(self.insert_texture_inner(
            Some(device),
            key,
            tex,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
            false,
            Some(fp),
        ))
    }

    /// Returns a cached 3D Gestalt weapon thumbnail for `(item_id, slot)`, lazily assembling & rendering it on
    /// cache miss (within the per-frame render budget), or falling back cleanly to a 2x2-SSAA silhouette if the
    /// weapon lacks Gestalt parts or fails assembly.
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

    /// Returns a cached 3D gear thumbnail for `(item_id, kind, spec, rarity_color)`, using the fast `u64`
    /// `item_id` lookup table on cache hits (zero `GearVisualSpec` clones!), reusing identical cached
    /// [`ItemVisualSignature`] GPU handles across distinct `item_id`s with `0` GPU renders, lazily calling
    /// `render_3d` on cache miss (within the per-frame render budget), or falling back cleanly to the crisp 2D
    /// SDF gear icon when `render_3d` returns `Err` or `spec` has no 3D asset.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_render_gear_3d_with<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        render_3d: F,
    ) -> Option<&CachedThumb>
    where
        F: FnOnce(&GearVisualSpec) -> Result<wgpu::Texture, String>,
    {
        let fp = gear_visual_fingerprint(kind, spec, rarity_color);
        let indexed_hit = self
            .gear_id_index
            .get(&item_id)
            .is_some_and(|(cached_fp, key)| *cached_fp == fp && self.entries.contains_key(key));
        if indexed_hit {
            return self.get_gear_by_id(item_id, kind, spec, rarity_color);
        }

        let key = ThumbKey::for_gear_3d(item_id, kind, spec, rarity_color);
        if self.entries.contains_key(&key) {
            self.gear_id_index.insert(item_id, (fp, key.clone()));
            return self.get(&key);
        }

        let sig = key.visual_signature();
        if self.contains_signature(&sig) {
            return self.try_reuse_by_signature(device, key, sig, Some(fp));
        }

        if !self.can_render_more() {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.renders_this_frame = self.renders_this_frame.saturating_add(1);

        if spec.has_3d_asset()
            && let Ok(tex) = render_3d(spec)
        {
            return Some(self.insert_texture_inner(
                Some(device),
                key,
                tex,
                GEAR_ICON_WIDTH,
                GEAR_ICON_HEIGHT,
                true,
                Some(fp),
            ));
        }

        // Graceful fallback to crisp 2x2-SSAA SDF gear icon when Startup.upk or 3D gear asset is unavailable.
        let rgba = render_gear_icon_rgba(kind, rarity_color);
        let tex = upload_rgba_thumb_texture(
            device,
            queue,
            "ow-host cached gear fallback thumb",
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
            &rgba,
        )
        .ok()?;
        Some(self.insert_texture_inner(
            Some(device),
            key,
            tex,
            GEAR_ICON_WIDTH,
            GEAR_ICON_HEIGHT,
            false,
            Some(fp),
        ))
    }

    /// Returns a cached 3D BL2 gear thumbnail for `(item_id, kind, spec, rarity_color)`, lazily assembling &
    /// rendering it from `Startup.upk` on miss (within the per-frame render budget), or falling back cleanly to
    /// the 2D SDF gear icon.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_render_gear_3d(
        &mut self,
        renderer: &mut WeaponThumbRenderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        cooked: &Path,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        library: &mut MaterialLibrary,
    ) -> Option<&CachedThumb> {
        self.get_or_render_gear_3d_with(device, queue, item_id, kind, spec, rarity_color, |s| {
            renderer.render_gear_spec(
                device,
                queue,
                kind,
                s,
                rarity_color,
                cooked,
                defs,
                space,
                scene,
                library,
            )
        })
    }

    /// Processes a prioritized, deduplicated batch of [`ThumbKey`] requests within `budget`, serving cache hits
    /// and [`ItemVisualSignature`]-deduplicated hits at `0` GPU cost and deferring excess uncached thumbnails to
    /// subsequent frames with zero drops or duplicates (`UNVERIFIED`).
    pub fn render_batch_budgeted<F>(
        &mut self,
        device: &wgpu::Device,
        budget: &mut ThumbnailRenderBudget,
        requests: &[ThumbnailBatchRequest<ThumbKey>],
        mut render_one: F,
    ) -> BudgetedBatchReport
    where
        F: FnMut(&ThumbKey) -> Result<(wgpu::Texture, u32, u32, bool), String>,
    {
        let prioritized = budget.prioritize_requests(requests);
        let deduplicated = requests.len().saturating_sub(prioritized.len());
        let mut report = BudgetedBatchReport {
            total_requests: prioritized.len(),
            deduplicated,
            ..BudgetedBatchReport::default()
        };

        for req in &prioritized {
            if self.entries.contains_key(&req.key) {
                let _ = self.get(&req.key);
                report.cache_hits = report.cache_hits.saturating_add(1);
                continue;
            }
            let sig = req.key.visual_signature();
            if self.contains_signature(&sig) {
                let _ = self.try_reuse_by_signature(device, req.key.clone(), sig, None);
                report.cache_hits = report.cache_hits.saturating_add(1);
                continue;
            }
            if !budget.try_consume_render() {
                report.deferred_remaining = report.deferred_remaining.saturating_add(1);
                continue;
            }
            self.misses = self.misses.saturating_add(1);
            self.renders_this_frame = self.renders_this_frame.saturating_add(1);
            match render_one(&req.key) {
                Ok((tex, w, h, is_3d)) => {
                    self.insert_texture_inner(Some(device), req.key.clone(), tex, w, h, is_3d, None);
                    report.rendered_this_frame = report.rendered_this_frame.saturating_add(1);
                }
                Err(_) => {
                    report.failed_this_frame = report.failed_this_frame.saturating_add(1);
                }
            }
        }
        report
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Per-Frame Thumbnail Render Budget & Priority Queue (Zero-Stutter Backpack / Vendor Streaming; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Deterministic priority tier for per-frame budgeted thumbnail rendering (`UNVERIFIED` host ordering).
///
/// Smaller variants always take precedence so the player's currently selected/hovered item renders first,
/// followed by equipped slots, visible scroll-viewport rows, and offscreen prefetch items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThumbnailPriority {
    /// Currently selected, hovered, or inspected item — always rendered first.
    Selected = 0,
    /// Visible equipped weapon or gear cell.
    VisibleEquipped = 1,
    /// Visible backpack or vendor row inside the scroll viewport.
    Visible = 2,
    /// Offscreen backpack or vendor row queued for smooth background streaming.
    Prefetch = 3,
}

/// One prioritized thumbnail request submitted to [`ThumbnailRenderBudget`] / [`render_batch_budgeted`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailBatchRequest<K> {
    pub key: K,
    pub priority: ThumbnailPriority,
    /// Deterministic tie-breaker within a priority tier (e.g. equipped slot index or backpack row index).
    pub order_hint: usize,
}

impl<K> ThumbnailBatchRequest<K> {
    pub const fn new(key: K, priority: ThumbnailPriority, order_hint: usize) -> Self {
        Self {
            key,
            priority,
            order_hint,
        }
    }

    pub const fn selected(key: K, order_hint: usize) -> Self {
        Self::new(key, ThumbnailPriority::Selected, order_hint)
    }

    pub const fn visible_equipped(key: K, order_hint: usize) -> Self {
        Self::new(key, ThumbnailPriority::VisibleEquipped, order_hint)
    }

    pub const fn visible(key: K, order_hint: usize) -> Self {
        Self::new(key, ThumbnailPriority::Visible, order_hint)
    }

    pub const fn prefetch(key: K, order_hint: usize) -> Self {
        Self::new(key, ThumbnailPriority::Prefetch, order_hint)
    }
}

/// Partition of a deduplicated, priority-sorted thumbnail request batch produced by
/// [`ThumbnailRenderBudget::select_next_batch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetedSelection<K> {
    /// Already-cached keys costing `0` GPU renders.
    pub cached_hits: Vec<K>,
    /// Uncached keys scheduled to render on the current frame (bounded by `max_renders_per_frame`).
    pub to_render: Vec<K>,
    /// Uncached keys cleanly deferred to subsequent frames once the per-frame cap is reached.
    pub deferred: Vec<K>,
    /// Duplicate requests collapsed within the submitted batch.
    pub deduplicated: usize,
}

/// Summary of one frame's [`render_batch_budgeted`] tick so UI layers (`play/ui_layer.rs` / `play/drawer.rs`)
/// can keep streaming frames awake until [`Self::is_complete`] becomes `true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BudgetedBatchReport {
    /// Unique requests after collapsing duplicates within the batch.
    pub total_requests: usize,
    /// Duplicate requests collapsed before scheduling.
    pub deduplicated: usize,
    /// Instant cache hits costing `0` renders.
    pub cache_hits: usize,
    /// Newly rendered thumbnails completed within this frame's budget.
    pub rendered_this_frame: usize,
    /// Render attempts that returned `Err`.
    pub failed_this_frame: usize,
    /// Uncached thumbnails remaining for subsequent frames.
    pub deferred_remaining: usize,
}

impl BudgetedBatchReport {
    /// True once zero uncached items remain deferred after this tick.
    pub const fn is_complete(&self) -> bool {
        self.deferred_remaining == 0
    }
}

/// Per-frame thumbnail render budget helper capping expensive 3D renders and cold CPU fallback rasterizations
/// per frame while prioritizing selected and visible items so opening a 39-item backpack never stalls a single
/// frame (`UNVERIFIED` host frame-pacing tuning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThumbnailRenderBudget {
    max_renders_per_frame: usize,
    max_cpu_fallbacks_per_frame: usize,
    renders_used: usize,
    cpu_fallbacks_used: usize,
}

impl Default for ThumbnailRenderBudget {
    fn default() -> Self {
        Self::new(DEFAULT_BUDGET_THUMBS_PER_FRAME)
    }
}

impl ThumbnailRenderBudget {
    /// Creates a new per-frame budget allowing at most `max_renders_per_frame` 3D renders per frame
    /// (`0` on the very first open frame keeps menu-open latency under 16 ms).
    pub const fn new(max_renders_per_frame: usize) -> Self {
        Self {
            max_renders_per_frame,
            max_cpu_fallbacks_per_frame: DEFAULT_BUDGET_CPU_FALLBACKS_PER_FRAME,
            renders_used: 0,
            cpu_fallbacks_used: 0,
        }
    }

    /// Configures the per-frame cap on cold synchronous CPU 2x2-SSAA fallback rasterizations.
    pub const fn with_cpu_fallback_cap(mut self, max_cpu_fallbacks_per_frame: usize) -> Self {
        self.max_cpu_fallbacks_per_frame = max_cpu_fallbacks_per_frame;
        self
    }

    /// Resets per-frame counters at the start of a new frame tick.
    pub fn reset_frame(&mut self) {
        self.renders_used = 0;
        self.cpu_fallbacks_used = 0;
    }

    pub const fn max_renders_per_frame(&self) -> usize {
        self.max_renders_per_frame
    }

    pub const fn max_cpu_fallbacks_per_frame(&self) -> usize {
        self.max_cpu_fallbacks_per_frame
    }

    pub const fn renders_used(&self) -> usize {
        self.renders_used
    }

    pub const fn cpu_fallbacks_used(&self) -> usize {
        self.cpu_fallbacks_used
    }

    pub const fn remaining(&self) -> usize {
        self.max_renders_per_frame.saturating_sub(self.renders_used)
    }

    pub const fn can_render(&self) -> bool {
        self.renders_used < self.max_renders_per_frame
    }

    /// Consumes one 3D render slot if remaining budget allows, returning `true` when granted.
    pub fn try_consume_render(&mut self) -> bool {
        if self.renders_used < self.max_renders_per_frame {
            self.renders_used = self.renders_used.saturating_add(1);
            true
        } else {
            false
        }
    }

    pub const fn can_rasterize_fallback(&self) -> bool {
        self.cpu_fallbacks_used < self.max_cpu_fallbacks_per_frame
    }

    /// Consumes one cold CPU fallback rasterization slot if remaining budget allows.
    pub fn try_consume_fallback(&mut self) -> bool {
        if self.cpu_fallbacks_used < self.max_cpu_fallbacks_per_frame {
            self.cpu_fallbacks_used = self.cpu_fallbacks_used.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Deterministically deduplicates `requests` (preserving the highest priority / lowest `order_hint` across
    /// duplicates via `BTreeMap`) and sorts them by `(priority, order_hint, key)`.
    pub fn prioritize_requests<K: Clone + Ord>(
        &self,
        requests: &[ThumbnailBatchRequest<K>],
    ) -> Vec<ThumbnailBatchRequest<K>> {
        let mut best_by_key: BTreeMap<K, (ThumbnailPriority, usize)> = BTreeMap::new();
        for req in requests {
            let candidate = (req.priority, req.order_hint);
            match best_by_key.get_mut(&req.key) {
                Some(existing) => {
                    if candidate < *existing {
                        *existing = candidate;
                    }
                }
                None => {
                    best_by_key.insert(req.key.clone(), candidate);
                }
            }
        }
        let mut ordered: Vec<ThumbnailBatchRequest<K>> = best_by_key
            .into_iter()
            .map(|(key, (priority, order_hint))| ThumbnailBatchRequest {
                key,
                priority,
                order_hint,
            })
            .collect();
        ordered.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.order_hint.cmp(&b.order_hint))
                .then_with(|| a.key.cmp(&b.key))
        });
        ordered
    }

    /// Partitions `requests` into instant cache hits, up to `self.remaining()` prioritized misses to render this
    /// frame, and deferred misses for subsequent frames (zero drops, zero duplicates).
    pub fn select_next_batch<K, F>(
        &mut self,
        requests: &[ThumbnailBatchRequest<K>],
        is_cached: F,
    ) -> BudgetedSelection<K>
    where
        K: Clone + Ord,
        F: Fn(&K) -> bool,
    {
        let prioritized = self.prioritize_requests(requests);
        let deduplicated = requests.len().saturating_sub(prioritized.len());
        let mut cached_hits = Vec::new();
        let mut to_render = Vec::new();
        let mut deferred = Vec::new();

        for req in prioritized {
            if is_cached(&req.key) {
                cached_hits.push(req.key);
            } else if self.try_consume_render() {
                to_render.push(req.key);
            } else {
                deferred.push(req.key);
            }
        }

        BudgetedSelection {
            cached_hits,
            to_render,
            deferred,
            deduplicated,
        }
    }
}

/// Executes one frame tick of prioritized, deduplicated, budgeted thumbnail rendering against a deterministic
/// [`ThumbLruCache`], rendering at most `budget.remaining()` uncached items in `(priority, order_hint, key)`
/// order and leaving all remaining uncached items cleanly deferred for subsequent ticks (`UNVERIFIED`).
pub fn render_batch_budgeted<K, V, E, F>(
    cache: &mut ThumbLruCache<K, V>,
    budget: &mut ThumbnailRenderBudget,
    requests: &[ThumbnailBatchRequest<K>],
    mut render_one: F,
) -> BudgetedBatchReport
where
    K: Clone + Ord,
    F: FnMut(&K) -> Result<V, E>,
{
    let prioritized = budget.prioritize_requests(requests);
    let deduplicated = requests.len().saturating_sub(prioritized.len());
    let mut report = BudgetedBatchReport {
        total_requests: prioritized.len(),
        deduplicated,
        ..BudgetedBatchReport::default()
    };

    for req in &prioritized {
        if cache.get(&req.key).is_some() {
            report.cache_hits = report.cache_hits.saturating_add(1);
            continue;
        }
        if !budget.try_consume_render() {
            report.deferred_remaining = report.deferred_remaining.saturating_add(1);
            continue;
        }
        match cache.get_or_insert_with(req.key.clone(), || render_one(&req.key)) {
            Ok(_) => {
                report.rendered_this_frame = report.rendered_this_frame.saturating_add(1);
            }
            Err(_) => {
                report.failed_this_frame = report.failed_this_frame.saturating_add(1);
            }
        }
    }
    report
}

// ---------------------------------------------------------------------------------------------------------------
// Aspect-Ratio `contain` Fitting, Perspective `Menu3dTilt` Projection & Occlusion-Aware GPU Cell Compositor
// ---------------------------------------------------------------------------------------------------------------

/// Fits an intrinsic `thumb_size` (`width`, `height`) inside `cell_px` (`[x0, y0, x1, y1]`) preserving aspect
/// ratio (`CSS object-fit: contain`), centered within the cell.
pub fn contain_fit_rect(cell_px: [f32; 4], thumb_size: (u32, u32)) -> [f32; 4] {
    if !cell_px.iter().all(|c| c.is_finite()) {
        return [0.0; 4];
    }
    let x0 = cell_px[0].min(cell_px[2]);
    let y0 = cell_px[1].min(cell_px[3]);
    let x1 = cell_px[0].max(cell_px[2]);
    let y1 = cell_px[1].max(cell_px[3]);
    let cw = (x1 - x0).max(0.0);
    let ch = (y1 - y0).max(0.0);
    if cw <= 0.0 || ch <= 0.0 || thumb_size.0 == 0 || thumb_size.1 == 0 {
        return [x0, y0, x1, y1];
    }
    let tw = thumb_size.0 as f32;
    let th = thumb_size.1 as f32;
    let scale = (cw / tw).min(ch / th);
    let fit_w = tw * scale;
    let fit_h = th * scale;
    let fx0 = x0 + 0.5 * (cw - fit_w);
    let fy0 = y0 + 0.5 * (ch - fit_h);
    [fx0, fy0, fx0 + fit_w, fy0 + fit_h]
}

/// Exact inverse of [`Menu3dTilt::project_rect_f32`]: recovers the unturned `1280x720` stage rectangle
/// `[xm0, ym0, xm1, ym1]` whose forward perspective projection produced the tilted screen-space AABB `screen_rect`.
///
/// Allows [`InventoryThumbLayer`] to inset & `contain`-fit thumbnails in unturned movie space and then project the
/// 4 quad corners with exact hardware perspective-correct UV interpolation matching `UiCompositor::vs_tilted`.
pub fn unproject_tilted_stage_rect(tilt: Menu3dTilt, screen_rect: [f32; 4]) -> [f32; 4] {
    if !screen_rect.iter().all(|c| c.is_finite()) || !tilt.is_active() {
        return screen_rect;
    }
    let x0 = f64::from(screen_rect[0].min(screen_rect[2]));
    let x1 = f64::from(screen_rect[0].max(screen_rect[2]));
    let y0 = f64::from(screen_rect[1].min(screen_rect[3]));
    let y1 = f64::from(screen_rect[1].max(screen_rect[3]));
    let ox = f64::from(tilt.origin_x);
    let oy = f64::from(tilt.origin_y);
    let f = f64::from(tilt.focal_length);
    let sin_a = sin_f64(f64::from(tilt.y_rotation_deg).to_radians());

    let (xm0, _) = tilt.to_movie(x0, oy);
    let (xm1, _) = tilt.to_movie(x1, oy);
    let denom_l = (f + (xm0 - ox) * sin_a).max(1e-6);
    let denom_r = (f + (xm1 - ox) * sin_a).max(1e-6);
    let k_l = f / denom_l;
    let k_r = f / denom_r;
    let k_min = k_l.min(k_r);
    let k_max = k_l.max(k_r);

    // Points above `oy` expand upward by `k_max` at the nearer edge (and compress by `k_min` at the farther edge);
    // symmetrically for points below `oy`.
    let k_top = if y0 < oy { k_max } else { k_min };
    let k_bot = if y1 > oy { k_max } else { k_min };
    let ym0 = oy + (y0 - oy) / k_top;
    let ym1 = oy + (y1 - oy) / k_bot;

    let out = [xm0.min(xm1) as f32, ym0.min(ym1) as f32, xm0.max(xm1) as f32, ym0.max(ym1) as f32];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        screen_rect
    }
}

/// Projects one unturned `1280x720` stage corner `(x, y)` into homogeneous clip coordinates `(clip_x, clip_y, w_persp)`
/// matching `UiCompositor`'s `vs_tilted` (full yaw + pitch + scale + focal length) bit-for-bit so the GPU performs
/// exact perspective-correct UV interpolation across tilted & swaying inventory cells.
fn project_stage_corner_to_clip(tilt: Menu3dTilt, x: f32, y: f32) -> [f32; 3] {
    tilt.project_stage_to_clip(x, y)
}

/// Reprojects a `1280x720` stage rectangle projected under `base_tilt` into `active_tilt` so scroll
/// clip rects and card occluders stay pixel-locked during mouse sway and open/close transitions.
fn reproject_stage_rect(base_tilt: Menu3dTilt, active_tilt: Menu3dTilt, rect: [f32; 4]) -> [f32; 4] {
    if base_tilt == active_tilt || !rect.iter().all(|c| c.is_finite()) {
        return rect;
    }
    let unturned = unproject_tilted_stage_rect(base_tilt, rect);
    let projected = active_tilt.project_rect_f32(ClipBounds {
        x_min: f64::from(unturned[0]),
        y_min: f64::from(unturned[1]),
        x_max: f64::from(unturned[2]),
        y_max: f64::from(unturned[3]),
    });
    if projected.iter().all(|c| c.is_finite()) {
        projected
    } else {
        rect
    }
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

/// One thumbnail draw call submitted to [`InventoryThumbCompositor::encode`] or
/// [`InventoryThumbCompositor::encode_with_tilt`].
pub struct ThumbDrawItem<'a> {
    /// Destination cell rectangle `[x0, y0, x1, y1]`: in viewport pixels for [`InventoryThumbCompositor::encode`],
    /// or in unturned `1280x720` stage coordinates for [`InventoryThumbCompositor::encode_with_tilt`] with `Some(tilt)`.
    pub dst_rect_px: [f32; 4],
    /// Optional scroll viewport clip rectangle `[x0, y0, x1, y1]` in viewport pixels (e.g. `storagePanel` list).
    pub clip_rect_px: Option<[f32; 4]>,
    /// Cached thumbnail texture view (`THUMB_TEXTURE_FORMAT`).
    pub texture_view: &'a wgpu::TextureView,
    /// Optional prebuilt bind group from [`CachedThumb::bind_group`] (eliminates per-frame `create_bind_group`).
    pub bind_group: Option<&'a wgpu::BindGroup>,
    /// Intrinsic thumbnail `(width, height)` for `contain` aspect-ratio fitting (`(0, 0)` fills `dst_rect_px`).
    pub thumb_size: (u32, u32),
    /// Opacity multiplier in `0.0..=1.0`.
    pub alpha: f32,
    /// When `true` (default), fragments covered by `card_occluders_px` are discarded. Set to `false` on backpack
    /// cells in single-card view so `mainCard` glow overhang never clips backpack thumbnails (`inventory.js:1195, 1208`).
    pub apply_occluders: bool,
}

impl<'a> ThumbDrawItem<'a> {
    /// Convenience constructor with default `alpha = 1.0`, `apply_occluders = true`, and no scroll clip.
    pub fn new(
        dst_rect_px: [f32; 4],
        texture_view: &'a wgpu::TextureView,
        thumb_size: (u32, u32),
    ) -> Self {
        Self {
            dst_rect_px,
            clip_rect_px: None,
            texture_view,
            bind_group: None,
            thumb_size,
            alpha: 1.0,
            apply_occluders: true,
        }
    }

    pub fn from_cached(dst_rect_px: [f32; 4], cached: &'a CachedThumb) -> Self {
        Self {
            dst_rect_px,
            clip_rect_px: None,
            texture_view: &cached.view,
            bind_group: cached.bind_group.as_ref(),
            thumb_size: cached.size(),
            alpha: 1.0,
            apply_occluders: true,
        }
    }

    pub fn with_clip(mut self, clip_rect_px: Option<[f32; 4]>) -> Self {
        self.clip_rect_px = clip_rect_px;
        self
    }

    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    pub fn with_occluders(mut self, apply_occluders: bool) -> Self {
        self.apply_occluders = apply_occluders;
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
    // Homogeneous clip coordinates (clip_x, clip_y, w_persp) for hardware perspective-correct UV interpolation.
    @location(0) clip_xyw: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) clip_rect: vec4<f32>,
    // x = alpha, y = apply_occluders (> 0.5 tests card occluders; <= 0.5 exempts single-card backpack cells)
    @location(3) alpha_and_occ: vec2<f32>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) clip_rect: vec4<f32>,
    @location(2) alpha_and_occ: vec2<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.position = vec4<f32>(v.clip_xyw.x, v.clip_xyw.y, 0.0, v.clip_xyw.z);
    out.uv = v.uv;
    out.clip_rect = v.clip_rect;
    out.alpha_and_occ = v.alpha_and_occ;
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

fn should_discard(px: vec2<f32>, clip_rect: vec4<f32>, apply_occ: f32) -> bool {
    if (!in_rect(px, clip_rect)) {
        return true;
    }
    if (apply_occ > 0.5) {
        if (globals.occluder_meta.x > 0.5 && in_rect(px, globals.occluder0)) {
            return true;
        }
        if (globals.occluder_meta.x > 1.5 && in_rect(px, globals.occluder1)) {
            return true;
        }
    }
    return false;
}

@fragment
fn fs_linear_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Sample in uniform control flow before discarding.
    let tex = textureSample(thumb_tex, thumb_sampler, in.uv);
    if (should_discard(in.position.xy, in.clip_rect, in.alpha_and_occ.y)) {
        discard;
    }
    let a = clamp(tex.a * in.alpha_and_occ.x, 0.0, 1.0);
    if (a <= 0.001) {
        discard;
    }
    return vec4<f32>(tex.rgb, a);
}

@fragment
fn fs_srgb_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Sample in uniform control flow before discarding.
    let tex = textureSample(thumb_tex, thumb_sampler, in.uv);
    if (should_discard(in.position.xy, in.clip_rect, in.alpha_and_occ.y)) {
        discard;
    }
    let a = clamp(tex.a * in.alpha_and_occ.x, 0.0, 1.0);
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
const COMPOSITOR_VERTEX_STRIDE: u64 = 44; // 11 f32s: clip_xyw(3) + uv(2) + clip_rect(4) + alpha_and_occ(2)
const COMPOSITOR_MIN_QUAD_CAPACITY: usize = 32;

/// Lightweight occlusion-aware GPU cell compositor (`LoadOp::Load`, straight alpha blending, no depth, handling
/// both sRGB and linear target formats, optional 3D `Menu3dTilt` perspective-correct quads, scroll clip rectangles,
/// per-item card occluder exemption, cached item `BindGroup` reuse, and a persistent reusable vertex buffer with
/// zero per-frame GPU allocation churn).
pub struct InventoryThumbCompositor {
    pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    bindings: Arc<ThumbItemBindings>,
    target_format: wgpu::TextureFormat,
    vertex_buffer: Option<wgpu::Buffer>,
    vertex_buffer_capacity: u64,
    scratch_vertices: Vec<u8>,
    last_vertex_bytes: Vec<u8>,
    last_globals_bytes: [u8; COMPOSITOR_GLOBALS_BYTES as usize],
    has_uploaded_globals: bool,
    vertex_buffer_allocations: u64,
    vertex_buffer_uploads: u64,
    transient_bind_groups: u64,
}

impl InventoryThumbCompositor {
    /// Compiles the single compositor pipeline targeting `target_format` (handles both sRGB and non-sRGB targets).
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let bindings = Arc::new(ThumbItemBindings::new(device));
        Self::new_with_bindings(device, target_format, bindings)
    }

    /// Compiles the compositor pipeline targeting `target_format` while reusing existing format-independent
    /// [`ThumbItemBindings`] so every cached [`CachedThumb::bind_group`] stays valid across swapchain format changes.
    pub fn new_with_bindings(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        bindings: Arc<ThumbItemBindings>,
    ) -> Self {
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

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host inventory thumb compositor pipeline layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&bindings.item_layout)],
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
                        0 => Float32x3,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32x2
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

        Self {
            pipeline,
            globals_buffer,
            globals_group,
            bindings,
            target_format,
            vertex_buffer: None,
            vertex_buffer_capacity: 0,
            scratch_vertices: Vec::with_capacity(COMPOSITOR_MIN_QUAD_CAPACITY * 6 * COMPOSITOR_VERTEX_STRIDE as usize),
            last_vertex_bytes: Vec::new(),
            last_globals_bytes: [0u8; COMPOSITOR_GLOBALS_BYTES as usize],
            has_uploaded_globals: false,
            vertex_buffer_allocations: 0,
            vertex_buffer_uploads: 0,
            transient_bind_groups: 0,
        }
    }

    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Returns the shared format-independent item bind-group layout + sampler for [`InventoryThumbCache`].
    pub fn item_bindings(&self) -> Arc<ThumbItemBindings> {
        Arc::clone(&self.bindings)
    }

    /// Diagnostic counters for tests verifying zero steady-state per-frame GPU allocation churn.
    pub fn vertex_buffer_allocations(&self) -> u64 {
        self.vertex_buffer_allocations
    }

    pub fn vertex_buffer_uploads(&self) -> u64 {
        self.vertex_buffer_uploads
    }

    pub fn transient_bind_groups(&self) -> u64 {
        self.transient_bind_groups
    }

    /// Composites every [`ThumbDrawItem`] in `items` over `target` (`LoadOp::Load`) inside one render pass
    /// without 3D tilt (`dst_rect_px` in viewport pixels).
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport_size: (u32, u32),
        items: &[ThumbDrawItem<'_>],
        card_occluders_px: &[[f32; 4]],
    ) {
        self.encode_with_tilt(
            device,
            queue,
            encoder,
            target,
            viewport_size,
            items,
            card_occluders_px,
            None,
        );
    }

    /// Composites every [`ThumbDrawItem`] in `items` over `target` (`LoadOp::Load`) inside one render pass,
    /// optionally projecting each quad through `tilt` (`Menu3dTilt`, with hardware perspective-correct UV
    /// interpolation matching `UiCompositor`'s `vs_tilted`), preserving aspect ratio (`contain`), clipping to each
    /// item's `clip_rect_px`, and pixel-perfectly discarding any fragment covered by up to `2` screen-space
    /// `card_occluders_px` when `item.apply_occluders` is `true`.
    ///
    /// No-op when `items` is empty or `viewport_size` has a zero dimension.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_tilt(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport_size: (u32, u32),
        items: &[ThumbDrawItem<'_>],
        card_occluders_px: &[[f32; 4]],
        tilt: Option<Menu3dTilt>,
    ) {
        if items.is_empty() || viewport_size.0 == 0 || viewport_size.1 == 0 {
            return;
        }
        let vp_w = viewport_size.0 as f32;
        let vp_h = viewport_size.1 as f32;
        let inv_vp_w = 1.0 / vp_w;
        let inv_vp_h = 1.0 / vp_h;

        let (occ_count, occ) = normalize_card_occluders(card_occluders_px);
        let globals_f32: [f32; 16] = [
            vp_w,
            vp_h,
            inv_vp_w,
            inv_vp_h,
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
        if !self.has_uploaded_globals || globals_bytes != self.last_globals_bytes {
            queue.write_buffer(&self.globals_buffer, 0, &globals_bytes);
            self.last_globals_bytes = globals_bytes;
            self.has_uploaded_globals = true;
        }

        enum BoundGroup<'a> {
            Cached(&'a wgpu::BindGroup),
            Transient(wgpu::BindGroup),
        }

        self.scratch_vertices.clear();
        let mut bound_groups: Vec<BoundGroup<'_>> = Vec::with_capacity(items.len());

        let tilt_alpha = tilt
            .map(|t| if t.alpha.is_finite() { t.alpha.clamp(0.0, 1.0) } else { 1.0 })
            .unwrap_or(1.0);
        if tilt_alpha <= 0.0 {
            return;
        }

        for item in items {
            let alpha = if item.alpha.is_finite() {
                (item.alpha * tilt_alpha).clamp(0.0, 1.0)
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
            let occ_flag = if item.apply_occluders { 1.0f32 } else { 0.0f32 };

            let to_clip = |x: f32, y: f32| -> [f32; 3] {
                if let Some(t) = tilt {
                    project_stage_corner_to_clip(t, x, y)
                } else {
                    [(x * inv_vp_w) * 2.0 - 1.0, 1.0 - (y * inv_vp_h) * 2.0, 1.0]
                }
            };
            let tl = to_clip(fit[0], fit[1]);
            let bl = to_clip(fit[0], fit[3]);
            let tr = to_clip(fit[2], fit[1]);
            let br = to_clip(fit[2], fit[3]);

            let push_v = |buf: &mut Vec<u8>, c: [f32; 3], u: f32, v: f32| {
                let vals = [c[0], c[1], c[2], u, v, clip[0], clip[1], clip[2], clip[3], alpha, occ_flag];
                for f in vals {
                    buf.extend_from_slice(&f.to_le_bytes());
                }
            };
            // Two triangles forming the quad (TL, BL, TR) and (TR, BL, BR).
            push_v(&mut self.scratch_vertices, tl, 0.0, 0.0);
            push_v(&mut self.scratch_vertices, bl, 0.0, 1.0);
            push_v(&mut self.scratch_vertices, tr, 1.0, 0.0);
            push_v(&mut self.scratch_vertices, tr, 1.0, 0.0);
            push_v(&mut self.scratch_vertices, bl, 0.0, 1.0);
            push_v(&mut self.scratch_vertices, br, 1.0, 1.0);

            if let Some(bg) = item.bind_group {
                bound_groups.push(BoundGroup::Cached(bg));
            } else {
                self.transient_bind_groups = self.transient_bind_groups.saturating_add(1);
                bound_groups.push(BoundGroup::Transient(
                    self.bindings.create_bind_group(device, item.texture_view),
                ));
            }
        }

        if bound_groups.is_empty() {
            return;
        }

        let needed_bytes = self.scratch_vertices.len() as u64;
        if self.vertex_buffer.is_none() || needed_bytes > self.vertex_buffer_capacity {
            let min_bytes = (COMPOSITOR_MIN_QUAD_CAPACITY as u64) * 6 * COMPOSITOR_VERTEX_STRIDE;
            let mut new_cap = self.vertex_buffer_capacity.max(min_bytes);
            while new_cap < needed_bytes {
                new_cap = new_cap.saturating_mul(2);
            }
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ow-host inventory thumb quads persistent"),
                size: new_cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.vertex_buffer = Some(buf);
            self.vertex_buffer_capacity = new_cap;
            self.last_vertex_bytes.clear();
            self.vertex_buffer_allocations = self.vertex_buffer_allocations.saturating_add(1);
        }

        let Some(vertex_buffer) = self.vertex_buffer.as_ref() else {
            return;
        };
        if self.scratch_vertices != self.last_vertex_bytes {
            queue.write_buffer(vertex_buffer, 0, &self.scratch_vertices);
            self.last_vertex_bytes.clear();
            self.last_vertex_bytes.extend_from_slice(&self.scratch_vertices);
            self.vertex_buffer_uploads = self.vertex_buffer_uploads.saturating_add(1);
        }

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
        pass.set_vertex_buffer(0, vertex_buffer.slice(0..needed_bytes));
        for (i, group) in bound_groups.iter().enumerate() {
            let start = (i as u32) * 6;
            let bg = match group {
                BoundGroup::Cached(g) => *g,
                BoundGroup::Transient(g) => g,
            };
            pass.set_bind_group(1, bg, &[]);
            pass.draw(start..(start + 6), 0..1);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Live Inventory Thumbnail Layer (`PlayDrawer` integration; lane VP-INV3 / P3-THUMBS-PERF, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum new 3D weapon thumbnails rendered on a single open-inventory frame (`1` weapon/frame = ~10-25 ms/frame
/// smooth amortized build with zero multi-second opening hitch; unrendered weapons display an instant crisp
/// left-facing 2x2-SSAA silhouette until their 3D Gestalt render arrives on the next frame; `UNVERIFIED`).
pub const DEFAULT_MAX_THUMBS_PER_FRAME: usize = 1;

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

/// Strictly `Send` pre-warmed `Startup.upk` package and pre-decoded base gear `NativeSkeletalMesh`es
/// prepared on a background thread so Wave 2 can eliminate first-open `Startup.upk` parse & mesh-decode
/// latency without blocking the render thread.
pub struct PrewarmedStartupContext {
    /// Pre-parsed `Startup.upk` package (`Arc<Package>` is `Send + Sync`).
    pub startup_package: Arc<Package>,
    /// Pre-decoded base gear meshes (`GestaltDef_Shields`, `GestaltDef_Grenades`, `GestaltDef_Artifact`,
    /// `SirenClassmod01`) keyed by lowercase object path, ready to merge into `WeaponThumbRenderer::base_cache`.
    pub base_meshes: DetMap<String, NativeSkeletalMesh>,
}

impl PrewarmedStartupContext {
    /// Loads `Startup.upk` and pre-decodes the 4 shared base gear skeletal meshes off-thread (`Send`).
    pub fn open_startup(cooked: &Path) -> Result<Self, String> {
        let upk_path = ow_core::install::resolve_or_join(cooked, STARTUP_PACKAGE)
            .map_err(|e| format!("locating {STARTUP_PACKAGE}: {e}"))?;
        if !upk_path.is_file() {
            return Err(format!("missing {}", upk_path.display()));
        }
        let startup_package = Package::load(&upk_path)
            .map_err(|e| format!("loading {STARTUP_PACKAGE}: {e}"))?;
        let mut base_meshes = DetMap::new();
        for mesh_path in [
            SHIELD_GESTALT_MESH,
            GRENADE_GESTALT_MESH,
            ARTIFACT_GESTALT_MESH,
            SIREN_CLASSMOD_MESH,
        ] {
            let short = mesh_path.rsplit_once(':').map_or(mesh_path, |(_, tail)| tail);
            for idx in 1..=startup_package.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if startup_package
                    .path_of(exp)
                    .is_ok_and(|p| p.eq_ignore_ascii_case(short))
                    && let Ok(decoded) = lod0_to_skeletal_mesh(&startup_package, exp)
                {
                    base_meshes.insert(mesh_path.to_ascii_lowercase(), decoded);
                    break;
                }
            }
        }
        Ok(Self {
            startup_package,
            base_meshes,
        })
    }
}

/// Shared lazily-opened (or same-thread pre-warmed) package/material context used by [`InventoryThumbLayer`]
/// for 3D weapon & gear thumbnails and `[F]` Inspect, avoiding re-opening `Startup.upk` / `WillowGame.upk`
/// per item. (For background-thread `Send` pre-warming, see [`PrewarmedStartupContext`].)
pub struct ThumbPackageContext {
    defs: DefStore,
    space: ObjectSpace,
    scene: Scene,
    library: MaterialLibrary,
}

impl ThumbPackageContext {
    /// Opens the package store and empty scene/material library for 3D inventory thumbnails.
    ///
    /// When installed DLC content folders (`ow_core::install::dlc_content_roots`) exist alongside `cooked`,
    /// `DefStore` opens on the install content root so both base `WillowGame/CookedPCConsole` AND DLC weapon
    /// packages (`DLC/*/{Compat,Lic}/Content`) resolve seamlessly, while `SceneAssets` stays anchored at `cooked`
    /// so `TfcStore` discovers base + `dlc_tfc_roots` and `MaterialLibrary` loads `DLC/Mancana` `RemasterTextureIndex`.
    pub fn open(cooked: &Path) -> Result<Self, String> {
        let cooked_dir = ow_core::install::cooked_folder(cooked)
            .ok()
            .flatten()
            .unwrap_or_else(|| cooked.to_path_buf());
        let has_dlc = !ow_core::install::dlc_content_roots(&cooked_dir).is_empty();
        let store_root = if has_dlc {
            cooked_dir
                .parent()
                .and_then(Path::parent)
                .map(|p| {
                    if p.as_os_str().is_empty() {
                        PathBuf::from(".")
                    } else {
                        p.to_path_buf()
                    }
                })
                .unwrap_or_else(|| cooked_dir.clone())
        } else {
            cooked_dir.clone()
        };
        let defs = DefStore::open(
            store_root,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .map_err(|e| format!("opening cooked packages for inventory thumbnails: {e}"))?;
        let space = ObjectSpace::new();
        let scene = Scene::empty("InventoryThumbs", SceneAssets::new(cooked_dir));
        let mut library = MaterialLibrary::default();
        library.set_max_decode_mip_dim(Some(WEAPON_THUMB_MAX_MIP_DIM));
        Ok(Self {
            defs,
            space,
            scene,
            library,
        })
    }

    /// Opens the cooked package store AND eagerly parses `Startup.upk` (ideal for background-thread pre-warming
    /// so the first inventory open incurs zero `Startup.upk` parse hitch).
    pub fn open_and_preload_startup(cooked: &Path) -> Result<Self, String> {
        let mut ctx = Self::open(cooked)?;
        if let Ok(path) = ObjectPath::parse(SHIELD_GESTALT_DEF) {
            let _ = ctx.defs.find(&mut ctx.space, &path);
        }
        Ok(ctx)
    }
}

/// Zero-allocation handle pointing to a cached entry inside [`InventoryThumbCache`] for one composited cell.
#[derive(Debug, Clone, Copy)]
enum ResolvedKey {
    WeaponId(u64),
    WeaponFallback(WeaponFamily, [u8; 3]),
    GearId(u64),
    Gear(GearSlotKind, [u8; 3]),
}

#[derive(Debug, Clone, Copy)]
struct ResolvedThumbDraw {
    draw_order: usize,
    key: ResolvedKey,
    /// Unturned `1280x720` stage rect (projected via `layout.tilt` on GPU for exact perspective-correct tilt).
    dst_stage_rect: [f32; 4],
    clip_rect_px: Option<[f32; 4]>,
    apply_occluders: bool,
}

#[derive(Debug, Clone, Copy)]
struct PendingCellDraw {
    draw_order: usize,
    priority: ThumbnailPriority,
    is_equipped: bool,
    cell_index: usize,
    dst_stage_rect: [f32; 4],
    clip_rect_px: Option<[f32; 4]>,
    apply_occluders: bool,
}

#[derive(Debug, Clone, Copy)]
struct CellResolveOutcome {
    key: Option<ResolvedKey>,
    cache_hit: bool,
    rendered_3d: bool,
    deferred_3d: bool,
}

/// Callback type assembling a rolled [`LoadoutSlot`] into a [`WeaponVisualSlot`] using already-loaded Sanctuary
/// packages/materials (matches [`crate::play::WeaponSlotBuilder`]).
pub type ThumbWeaponAssembler<'a> = dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String> + 'a;

/// Callback type assembling a non-weapon [`GearVisualSpec`] into a [`WeaponVisualSlot`] using already-loaded
/// Sanctuary packages/materials and `InventoryThumbLayer`'s prewarmed `Startup.upk` + base gear mesh cache
/// (avoids opening a second `DefStore` on live `--play` first open!).
pub type ThumbGearAssembler<'a> = dyn FnMut(
        &GearVisualSpec,
        [f32; 3],
        Option<u32>,
        Option<&Package>,
        &mut DetMap<String, NativeSkeletalMesh>,
    ) -> Result<WeaponVisualSlot, String>
    + 'a;

/// Lazy live-play inventory thumbnail & 3D Inspect layer owned by [`crate::play::PlayDrawer`].
///
/// Remains `None` on `PlayDrawer` until the first frame `Snapshot::inventory_ui.is_some()` AND
/// `WindowedUiLayer::is_bl2_inventory_ready()`, guaranteeing zero GPU allocations at startup and zero CPU/GPU
/// work while the inventory is closed (`UNVERIFIED` host presentation layer).
pub struct InventoryThumbLayer {
    renderer: WeaponThumbRenderer,
    cache: InventoryThumbCache,
    compositor: InventoryThumbCompositor,
    inspect_pass: Option<InspectWeaponPass>,
    cooked: Option<PathBuf>,
    packages: Option<ThumbPackageContext>,
    prewarmed_startup: Option<Arc<Package>>,
    packages_failed: bool,
    last_drawn_cells: usize,
    last_deferred_thumbs: usize,
    pending_cells_scratch: Vec<PendingCellDraw>,
    resolved_scratch: Vec<ResolvedThumbDraw>,
}

impl InventoryThumbLayer {
    /// Creates the offscreen 3D weapon renderer (compiling one shared `SkinnedSharedPipelines`), bounded LRU cache
    /// with prebuilt compositor bind-group support, and persistent-buffer tilted cell compositor.
    /// Call lazily on the first frame native `StatusMenu` is open and ready.
    pub fn new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        cooked: Option<PathBuf>,
    ) -> Self {
        let compositor = InventoryThumbCompositor::new(device, target_format);
        let cache = InventoryThumbCache::default().with_item_bindings(compositor.item_bindings());
        Self {
            renderer: WeaponThumbRenderer::new(device),
            cache,
            compositor,
            inspect_pass: None,
            cooked,
            packages: None,
            prewarmed_startup: None,
            packages_failed: false,
            last_drawn_cells: 0,
            last_deferred_thumbs: 0,
            pending_cells_scratch: Vec::with_capacity(24),
            resolved_scratch: Vec::with_capacity(24),
        }
    }

    pub fn cache(&self) -> &InventoryThumbCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut InventoryThumbCache {
        &mut self.cache
    }

    pub fn renderer(&self) -> &WeaponThumbRenderer {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut WeaponThumbRenderer {
        &mut self.renderer
    }

    pub fn compositor(&self) -> &InventoryThumbCompositor {
        &self.compositor
    }

    pub fn last_drawn_cells(&self) -> usize {
        self.last_drawn_cells
    }

    /// Number of uncached 3D thumbnails deferred to subsequent frames on the most recent encode call.
    pub fn last_deferred_thumbs(&self) -> usize {
        self.last_deferred_thumbs
    }

    /// True when at least one visible 3D thumbnail was deferred by the per-frame render budget on the most
    /// recent encode call (signals `play/ui_layer.rs` / `play/drawer.rs` to keep streaming frames active).
    pub fn has_pending_thumbs(&self) -> bool {
        self.last_deferred_thumbs > 0
    }

    /// Exposes the single compiled [`SkinnedSharedPipelines`] bundle so Wave 2 can share ONE WGSL PSO
    /// compilation with `InventoryMayaStage` (eliminating duplicate 560-line shader compilation on first open!).
    pub fn shared_skinned_pipelines(&self) -> Arc<SkinnedSharedPipelines> {
        self.renderer.shared_skinned_pipelines()
    }

    /// Installs a pre-opened (off-thread prepared) [`ThumbPackageContext`] at construction time.
    pub fn with_package_context(mut self, ctx: ThumbPackageContext) -> Self {
        self.packages = Some(ctx);
        self.packages_failed = false;
        self
    }

    /// Installs or replaces a pre-opened (off-thread prepared) [`ThumbPackageContext`] so first-open 3D
    /// weapon/gear thumbnails and `[F]` Inspect incur zero `Startup.upk` parse latency.
    pub fn install_package_context(&mut self, ctx: ThumbPackageContext) {
        self.packages = Some(ctx);
        self.packages_failed = false;
    }

    /// Installs a background-thread pre-warmed [`PrewarmedStartupContext`] (`Send`) at construction time,
    /// seeding `WeaponThumbRenderer`'s base gear mesh cache and retaining the pre-parsed `Startup.upk`.
    pub fn with_prewarmed_startup(mut self, prewarmed: PrewarmedStartupContext) -> Self {
        self.install_prewarmed_startup(prewarmed);
        self
    }

    /// Installs a background-thread pre-warmed [`PrewarmedStartupContext`] (`Send`), seeding
    /// `WeaponThumbRenderer`'s base gear mesh cache so first-open gear rendering skips `Startup.upk` LOD0 decode.
    pub fn install_prewarmed_startup(&mut self, prewarmed: PrewarmedStartupContext) {
        for (k, v) in prewarmed.base_meshes {
            self.renderer.base_cache.insert(k, v);
        }
        self.prewarmed_startup = Some(prewarmed.startup_package);
        self.packages_failed = false;
    }

    /// Returns the pre-warmed `Startup.upk` handle if installed via [`Self::install_prewarmed_startup`].
    pub fn prewarmed_startup_package(&self) -> Option<&Arc<Package>> {
        self.prewarmed_startup.as_ref()
    }

    /// True if a [`ThumbPackageContext`] is already installed or lazily opened.
    pub fn has_package_context(&self) -> bool {
        self.packages.is_some()
    }

    /// Releases cached CPU base-Gestalt `NativeSkeletalMesh`es and cached Inspect mesh when inventory closes while
    /// retaining the bounded GPU thumbnail LRU cache so re-opening inventory is instant.
    pub fn clear_base_mesh_cache(&mut self) {
        self.renderer.clear_base_mesh_cache();
        if let Some(inspect) = self.inspect_pass.as_mut() {
            inspect.clear_cached_weapon();
        }
    }

    /// Releases any cached 3D Inspect mesh without touching the thumbnail cache.
    pub fn clear_inspect_cache(&mut self) {
        if let Some(inspect) = self.inspect_pass.as_mut() {
            inspect.clear_cached_weapon();
        }
    }

    /// Primes the thumbnail cache directly from an already-assembled equipped [`WeaponVisualSlot`] (e.g. from
    /// `LoadoutVisuals`) with ZERO `.upk` re-decode and ZERO material re-resolution.
    ///
    /// Returns `Ok(true)` if newly rendered and cached, or `Ok(false)` if `(item_id, slot)` is already cached.
    pub fn prime_from_visual_slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        item_id: u64,
        slot: &LoadoutSlot,
        visual: &WeaponVisualSlot,
    ) -> Result<bool, String> {
        if self.cache.contains_weapon_by_id(item_id, slot) {
            return Ok(false);
        }
        let tex = self.renderer.render_from_existing_visual(device, queue, visual)?;
        let key = ThumbKey::for_weapon(item_id, slot);
        let fp = weapon_slot_fingerprint(slot);
        self.cache.insert_texture_with_bind_group(
            device,
            key,
            tex,
            WEAPON_THUMB_WIDTH,
            WEAPON_THUMB_HEIGHT,
            true,
            Some(fp),
        );
        Ok(true)
    }

    /// Primes all already-assembled equipped weapon visuals from `visuals` (`0..4`) matching `view.equipped_weapons`
    /// with ZERO `.upk` re-decode. Returns the number of newly primed 3D thumbnails.
    pub fn prime_from_loadout_visuals(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &InventoryOverlayView,
        visuals: &[Option<&WeaponVisualSlot>],
    ) -> usize {
        let mut primed = 0usize;
        for (idx, card_opt) in view.equipped_weapons.iter().enumerate() {
            let Some(card) = card_opt.as_ref() else {
                continue;
            };
            let Some(visual) = visuals.get(idx).and_then(|v| *v) else {
                continue;
            };
            let Some(slot) = view.weapon_slot(card.id) else {
                continue;
            };
            if self
                .prime_from_visual_slot(device, queue, card.id, slot, visual)
                .is_ok_and(|inserted| inserted)
            {
                primed += 1;
            }
        }
        primed
    }

    /// Renders the inspected weapon large & centered directly into `target` over the dark BL2 Inspect backdrop with
    /// comic silhouette ink at interactive `(yaw_deg, pitch_deg, zoom)`. Reuses [`WeaponThumbRenderer`]'s shared
    /// `SkinnedSharedPipelines` and caches the uploaded `SkinnedMesh` by `(item_id, slot)` so orbiting/zooming
    /// costs `< 0.2 ms/frame` with zero rebuild.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_weapon_from_visual(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        item_id: u64,
        slot: &LoadoutSlot,
        visual: &WeaponVisualSlot,
        params: InspectViewParams,
    ) -> Result<WeaponThumbFraming, String> {
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = None;
        }
        let shared = self.renderer.shared_pipelines();
        let pass = self
            .inspect_pass
            .get_or_insert_with(|| InspectWeaponPass::new(device, target_format, shared));
        let key = ThumbKey::for_weapon(item_id, slot);
        pass.set_weapon_from_visual(device, queue, item_id, key, visual)?;
        pass.encode_into_target(device, queue, encoder, target, viewport_size, params)
    }

    /// Assembles (only on cache miss for `item_id`) and renders the inspected weapon directly into `target` over
    /// the dark BL2 Inspect backdrop at interactive `(yaw_deg, pitch_deg, zoom)`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_weapon(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        item_id: u64,
        slot: &LoadoutSlot,
        params: InspectViewParams,
        weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
    ) -> Result<WeaponThumbFraming, String> {
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = Some(InspectWeaponPass::new(
                device,
                target_format,
                self.renderer.shared_pipelines(),
            ));
        }
        let key = ThumbKey::for_weapon(item_id, slot);
        let already_cached = self
            .inspect_pass
            .as_ref()
            .and_then(|p| p.cached_mesh.as_ref())
            .is_some_and(|m| m.item_id == item_id && m.key == key);
        if !already_cached {
            let mut assembler_err: Option<String> = None;
            let visual_from_assembler = if let Some(assembler) = weapon_assembler {
                match assembler(0, slot) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        assembler_err = Some(e);
                        None
                    }
                }
            } else {
                None
            };
            let visual = if let Some(v) = visual_from_assembler {
                v
            } else {
                // Fall back to `ThumbPackageContext` (opened on install content root when DLC is present) so
                // DLC weapons still render even if `weapon_assembler` was backed by a cooked-only `DefStore`.
                if self.packages_failed {
                    return Err(assembler_err.unwrap_or_else(|| "cooked packages unavailable for 3D inspect".into()));
                }
                let Some(cooked_dir) = self.cooked.as_ref() else {
                    return Err(assembler_err.unwrap_or_else(|| "no cooked directory configured for 3D inspect".into()));
                };
                if self.packages.is_none() {
                    match ThumbPackageContext::open(cooked_dir) {
                        Ok(ctx) => self.packages = Some(ctx),
                        Err(err) => {
                            self.packages_failed = true;
                            return Err(err);
                        }
                    }
                }
                let ctx = self
                    .packages
                    .as_mut()
                    .ok_or_else(|| "inspect package context missing".to_string())?;
                let prev_cap = ctx
                    .library
                    .set_max_decode_mip_dim(Some(WEAPON_INSPECT_MAX_MIP_DIM));
                let assembled = assemble_weapon_slot_visual(
                    0,
                    slot,
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                    &mut self.renderer.base_cache,
                );
                ctx.library.set_max_decode_mip_dim(prev_cap);
                let (v, _) = assembled?;
                v
            };
            let pass = self
                .inspect_pass
                .as_mut()
                .ok_or_else(|| "inspect pass not initialized".to_string())?;
            pass.set_weapon_from_visual(device, queue, item_id, key, &visual)?;
        }
        let pass = self
            .inspect_pass
            .as_mut()
            .ok_or_else(|| "inspect pass not initialized".to_string())?;
        pass.encode_into_target(device, queue, encoder, target, viewport_size, params)
    }

    /// Renders an already-assembled 3D non-weapon gear item (`Shield`, `GrenadeMod`, `ClassMod`, or `Relic`)
    /// directly into `target` over the procedural BL2 Vault Arch SDF backdrop with dilated comic silhouette ink
    /// at interactive `(yaw_deg, pitch_deg, zoom)`. Reuses [`WeaponThumbRenderer`]'s shared
    /// `SkinnedSharedPipelines` and caches the uploaded `SkinnedMesh` by `(item_id, kind, spec, rarity_color)`
    /// so orbiting/zooming costs `< 0.2 ms/frame` with zero rebuild.
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_gear_from_visual(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        visual: &WeaponVisualSlot,
        params: InspectViewParams,
    ) -> Result<WeaponThumbFraming, String> {
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = None;
        }
        let shared = self.renderer.shared_pipelines();
        let pass = self
            .inspect_pass
            .get_or_insert_with(|| InspectWeaponPass::new(device, target_format, shared));
        let key = ThumbKey::for_gear_3d(item_id, kind, spec, rarity_color);
        pass.set_gear_from_visual(device, queue, item_id, key, kind, visual)?;
        pass.encode_into_target(device, queue, encoder, target, viewport_size, params)
    }

    /// Assembles (only on cache miss for `item_id`) and renders an inspected 3D gear item (`Shield`,
    /// `GrenadeMod`, `ClassMod`, or `Relic`) directly into `target` over the procedural BL2 Vault Arch SDF
    /// backdrop at interactive `(yaw_deg, pitch_deg, zoom)` (`< 0.2 ms/frame` warm orbit).
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_gear(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        params: InspectViewParams,
    ) -> Result<WeaponThumbFraming, String> {
        self.render_inspect_gear_with_assembler(
            device,
            queue,
            encoder,
            target,
            target_format,
            viewport_size,
            item_id,
            kind,
            spec,
            rarity_color,
            params,
            None,
        )
    }

    /// Variant of [`Self::render_inspect_gear`] allowing an optional live-play [`ThumbGearAssembler`] that
    /// reuses already-loaded Sanctuary packages/materials before falling back to [`ThumbPackageContext`].
    #[allow(clippy::too_many_arguments)]
    pub fn render_inspect_gear_with_assembler(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        item_id: u64,
        kind: GearSlotKind,
        spec: &GearVisualSpec,
        rarity_color: [f32; 3],
        params: InspectViewParams,
        gear_assembler: Option<&mut ThumbGearAssembler<'_>>,
    ) -> Result<WeaponThumbFraming, String> {
        let needs_new = self
            .inspect_pass
            .as_ref()
            .is_none_or(|p| p.target_format() != target_format);
        if needs_new {
            self.inspect_pass = Some(InspectWeaponPass::new(
                device,
                target_format,
                self.renderer.shared_pipelines(),
            ));
        }
        let key = ThumbKey::for_gear_3d(item_id, kind, spec, rarity_color);
        let already_cached = self
            .inspect_pass
            .as_ref()
            .and_then(|p| p.cached_mesh.as_ref())
            .is_some_and(|m| m.item_id == item_id && m.key == key);
        if !already_cached {
            let visual = if let Some(assembler) = gear_assembler {
                assembler(
                    spec,
                    rarity_color,
                    Some(WEAPON_INSPECT_MAX_MIP_DIM),
                    self.prewarmed_startup.as_deref(),
                    &mut self.renderer.base_cache,
                )?
            } else {
                if self.packages_failed {
                    return Err("cooked packages unavailable for 3D gear inspect".into());
                }
                let Some(cooked_dir) = self.cooked.as_ref() else {
                    return Err("no cooked directory configured for 3D gear inspect".into());
                };
                if self.packages.is_none() {
                    match ThumbPackageContext::open(cooked_dir) {
                        Ok(ctx) => self.packages = Some(ctx),
                        Err(err) => {
                            self.packages_failed = true;
                            return Err(err);
                        }
                    }
                }
                let ctx = self
                    .packages
                    .as_mut()
                    .ok_or_else(|| "inspect package context missing".to_string())?;
                assemble_gear_visual_with_cache(
                    cooked_dir,
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                    spec,
                    rarity_color,
                    Some(WEAPON_INSPECT_MAX_MIP_DIM),
                    self.prewarmed_startup.as_deref(),
                    &mut self.renderer.base_cache,
                )?
            };
            let pass = self
                .inspect_pass
                .as_mut()
                .ok_or_else(|| "inspect pass not initialized".to_string())?;
            pass.set_gear_from_visual(device, queue, item_id, key, kind, &visual)?;
        }
        let pass = self
            .inspect_pass
            .as_mut()
            .ok_or_else(|| "inspect pass not initialized".to_string())?;
        pass.encode_into_target(device, queue, encoder, target, viewport_size, params)
    }

    /// Resolves every occupied Equipped & Backpack cell in `layout` through [`InventoryThumbCache`] (amortized
    /// left-facing 3D BL2 Gestalt weapon renders at `1/frame` with instant crisp left-facing 2x2-SSAA fallbacks
    /// while streaming in, plus instant 2x2-SSAA rarity-tinted gear icons) and composites them in one pass right
    /// after `WindowedUiLayer::encode_with_bl2_ui` as perspective-tilted quads matching `layout.tilt`, clipping
    /// backpack rows to `layout.backpack_clip_rect` and exempting backpack cells from single-card `mainCard`
    /// occlusion (`inventory.js:1195, 1208`).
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
        weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
    ) -> usize {
        self.encode_with_tilt(
            device,
            queue,
            encoder,
            target,
            target_format,
            viewport_size,
            view,
            layout,
            None,
            DEFAULT_MAX_THUMBS_PER_FRAME,
            weapon_assembler,
            None,
        )
    }

    /// Full-presentation variant of [`Self::encode`] projecting thumbnails, scroll clip rect, and card
    /// occluders through `active_tilt` (when provided from `WindowedUiLayer::active_inventory_tilt()`, carrying
    /// mouse sway + open/close scale/yaw/alpha tween) while unprojecting `layout`'s cached cell rectangles using
    /// `layout.tilt`, with an explicit `max_new_thumbs` per-frame budget (`0` on the very first open frame keeps
    /// first-open under `< 16 ms` while pre-warmed equipped 3D weapons draw immediately and remaining items stream
    /// in on subsequent frames!), and optionally reusing Sanctuary's already-loaded packages via `gear_assembler`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_tilt(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        view: &InventoryOverlayView,
        layout: &InventoryVisualLayout,
        active_tilt: Option<Menu3dTilt>,
        max_new_thumbs: usize,
        weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
        gear_assembler: Option<&mut ThumbGearAssembler<'_>>,
    ) -> usize {
        let mut budget = ThumbnailRenderBudget::new(max_new_thumbs).with_cpu_fallback_cap(
            if max_new_thumbs == 0 {
                0
            } else {
                DEFAULT_BUDGET_CPU_FALLBACKS_PER_FRAME
            },
        );
        let (drawn, _report) = self.encode_with_budget(
            device,
            queue,
            encoder,
            target,
            target_format,
            viewport_size,
            view,
            layout,
            active_tilt,
            &mut budget,
            weapon_assembler,
            gear_assembler,
        );
        drawn
    }

    /// Priority-budgeted variant of [`Self::encode_with_tilt`] returning `(drawn_cells, BudgetedBatchReport)`.
    ///
    /// Resolves currently selected cells FIRST (`ThumbnailPriority::Selected`), then visible equipped cells, then
    /// visible backpack rows, capping both 3D renders and cold CPU fallback rasterizations via `budget` while
    /// preserving original deterministic draw order for compositing (`UNVERIFIED`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_budget(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
        view: &InventoryOverlayView,
        layout: &InventoryVisualLayout,
        active_tilt: Option<Menu3dTilt>,
        budget: &mut ThumbnailRenderBudget,
        mut weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
        mut gear_assembler: Option<&mut ThumbGearAssembler<'_>>,
    ) -> (usize, BudgetedBatchReport) {
        if viewport_size.0 == 0 || viewport_size.1 == 0 {
            self.last_drawn_cells = 0;
            self.last_deferred_thumbs = 0;
            return (0, BudgetedBatchReport::default());
        }
        if self.compositor.target_format() != target_format {
            let bindings = self.compositor.item_bindings();
            self.compositor = InventoryThumbCompositor::new_with_bindings(device, target_format, bindings);
        }

        let effective_tilt = active_tilt.unwrap_or(layout.tilt);

        self.cache.begin_frame(budget.remaining());

        let backpack_clip_px = layout.backpack_clip_rect.map(|r| {
            scale_stage_rect(reproject_stage_rect(layout.tilt, effective_tilt, r), viewport_size)
        });
        let mut occluders_px = [[0.0f32; 4]; MAX_CARD_OCCLUDERS];
        let mut occluder_count = 0usize;
        for &r in layout.card_occluders.iter().take(MAX_CARD_OCCLUDERS) {
            occluders_px[occluder_count] = scale_stage_rect(
                reproject_stage_rect(layout.tilt, effective_tilt, r),
                viewport_size,
            );
            occluder_count += 1;
        }
        // Per `tools/hud_overlay/inventory.js:1195, 1208, 1646`: in single-card view (neither explicit Compare nor
        // an active swap/transfer), `mainCard` occludes equipped/gear cells only — NOT backpack cells — so card glow
        // overhang never clips backpack thumbnails. Whenever compare/swap is active, `compareCard` is shown over the
        // backpack area and both cards occlude overlapping cells.
        let backpack_apply_occluders = view.compare_active || view.pending_swap_label.is_some();

        self.pending_cells_scratch.clear();
        self.resolved_scratch.clear();
        let mut draw_order = 0usize;

        // 1. Collect occupied Equipped slots 0..4 (weapons) and 4..8 (2x2 gear).
        for (idx, cell_opt) in layout.equipped_cells.iter().enumerate() {
            let Some(cell) = cell_opt.as_ref() else {
                continue;
            };
            if cell.empty {
                continue;
            }
            let unturned_stage = unproject_tilted_stage_rect(layout.tilt, cell.screen_rect);
            let dst_stage_rect = if idx >= 4 {
                inset_cell_rect(
                    unturned_stage,
                    GEAR_CELL_INSET_HORIZ_FRAC,
                    GEAR_CELL_INSET_HORIZ_FRAC,
                    GEAR_CELL_INSET_VERT_FRAC,
                    GEAR_CELL_INSET_VERT_FRAC,
                )
            } else {
                inset_cell_rect(
                    unturned_stage,
                    WEAPON_CELL_INSET_LEFT_FRAC,
                    WEAPON_CELL_INSET_RIGHT_FRAC,
                    WEAPON_CELL_INSET_VERT_FRAC,
                    WEAPON_CELL_INSET_VERT_FRAC,
                )
            };
            let priority = if cell.selected {
                ThumbnailPriority::Selected
            } else {
                ThumbnailPriority::VisibleEquipped
            };
            self.pending_cells_scratch.push(PendingCellDraw {
                draw_order,
                priority,
                is_equipped: true,
                cell_index: idx,
                dst_stage_rect,
                clip_rect_px: None,
                apply_occluders: true,
            });
            draw_order += 1;
        }

        // 2. Collect occupied visible backpack rows clipped cleanly to `storagePanel`'s scroll viewport.
        for (idx, cell) in layout.backpack_cells.iter().enumerate() {
            if cell.empty {
                continue;
            }
            let unturned_stage = unproject_tilted_stage_rect(layout.tilt, cell.screen_rect);
            let dst_stage_rect = inset_cell_rect(
                unturned_stage,
                WEAPON_CELL_INSET_LEFT_FRAC,
                WEAPON_CELL_INSET_RIGHT_FRAC,
                WEAPON_CELL_INSET_VERT_FRAC,
                WEAPON_CELL_INSET_VERT_FRAC,
            );
            let priority = if cell.selected {
                ThumbnailPriority::Selected
            } else {
                ThumbnailPriority::Visible
            };
            self.pending_cells_scratch.push(PendingCellDraw {
                draw_order,
                priority,
                is_equipped: false,
                cell_index: idx,
                dst_stage_rect,
                clip_rect_px: backpack_clip_px,
                apply_occluders: backpack_apply_occluders,
            });
            draw_order += 1;
        }

        // Resolve in deterministic priority order (Selected -> VisibleEquipped -> Visible) so the hovered/selected
        // cell always receives the first 3D thumbnail budget slot.
        self.pending_cells_scratch.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.draw_order.cmp(&b.draw_order))
        });

        let mut report = BudgetedBatchReport {
            total_requests: self.pending_cells_scratch.len(),
            ..BudgetedBatchReport::default()
        };
        let pending_count = self.pending_cells_scratch.len();
        for i in 0..pending_count {
            let pending = self.pending_cells_scratch[i];
            let cell = if pending.is_equipped {
                let Some(c) = layout.equipped_cells[pending.cell_index].as_ref() else {
                    continue;
                };
                c
            } else {
                &layout.backpack_cells[pending.cell_index]
            };
            let outcome = self.resolve_cell_thumb(
                device,
                queue,
                cell,
                view,
                budget,
                weapon_assembler.as_deref_mut(),
                gear_assembler.as_deref_mut(),
            );
            if outcome.cache_hit {
                report.cache_hits = report.cache_hits.saturating_add(1);
            }
            if outcome.rendered_3d {
                report.rendered_this_frame = report.rendered_this_frame.saturating_add(1);
            }
            if outcome.deferred_3d {
                report.deferred_remaining = report.deferred_remaining.saturating_add(1);
            }
            if let Some(key) = outcome.key {
                self.resolved_scratch.push(ResolvedThumbDraw {
                    draw_order: pending.draw_order,
                    key,
                    dst_stage_rect: pending.dst_stage_rect,
                    clip_rect_px: pending.clip_rect_px,
                    apply_occluders: pending.apply_occluders,
                });
            }
        }

        // Restore original cell draw order before compositing.
        self.resolved_scratch.sort_unstable_by_key(|r| r.draw_order);

        let draw_items: Vec<ThumbDrawItem<'_>> = self
            .resolved_scratch
            .iter()
            .filter_map(|r| {
                let cached = match r.key {
                    ResolvedKey::WeaponId(id) => self.cache.peek_weapon_by_id(id)?,
                    ResolvedKey::WeaponFallback(family, rarity_rgb) => {
                        self.cache.peek(&ThumbKey::WeaponFallback { family, rarity_rgb })?
                    }
                    ResolvedKey::GearId(id) => self.cache.peek_gear_by_id(id)?,
                    ResolvedKey::Gear(kind, rarity_rgb) => {
                        self.cache.peek(&ThumbKey::Gear { kind, rarity_rgb })?
                    }
                };
                Some(
                    ThumbDrawItem::from_cached(r.dst_stage_rect, cached)
                        .with_clip(r.clip_rect_px)
                        .with_occluders(r.apply_occluders),
                )
            })
            .collect();

        self.compositor.encode_with_tilt(
            device,
            queue,
            encoder,
            target,
            viewport_size,
            &draw_items,
            &occluders_px[..occluder_count],
            Some(effective_tilt),
        );
        self.last_drawn_cells = draw_items.len();
        self.last_deferred_thumbs = report.deferred_remaining;
        (draw_items.len(), report)
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_cell_thumb(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cell: &CellVisualSlot,
        view: &InventoryOverlayView,
        budget: &mut ThumbnailRenderBudget,
        weapon_assembler: Option<&mut ThumbWeaponAssembler<'_>>,
        gear_assembler: Option<&mut ThumbGearAssembler<'_>>,
    ) -> CellResolveOutcome {
        if cell.is_weapon {
            if let Some(item_id) = cell.item_id
                && let Some(slot) = view.weapon_slot(item_id)
            {
                let renders_before = self.cache.renders_this_frame();
                let renderer = &mut self.renderer;
                let cooked = self.cooked.as_ref();
                let packages = &mut self.packages;
                let packages_failed = &mut self.packages_failed;
                let cached_ok = self
                    .cache
                    .get_or_render_weapon_with(
                        device,
                        queue,
                        item_id,
                        slot,
                        |s| {
                            let mut assembler_err: Option<String> = None;
                            if let Some(assembler) = weapon_assembler {
                                match assembler(0, s) {
                                    Ok(visual) => {
                                        let template = renderer
                                            .part_templates
                                            .get_or_insert_weapon_visual(s, &visual)?;
                                        return renderer.render_from_part_template(
                                            device,
                                            queue,
                                            &template,
                                            &visual.materials,
                                        );
                                    }
                                    Err(e) => assembler_err = Some(e),
                                }
                            }
                            if *packages_failed {
                                return Err(
                                    assembler_err.unwrap_or_else(|| "cooked packages unavailable for 3D thumbnails".into()),
                                );
                            }
                            let Some(cooked_dir) = cooked else {
                                return Err(
                                    assembler_err.unwrap_or_else(|| "no cooked directory configured for 3D thumbnails".into()),
                                );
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
                    )
                    .is_some();
                let rendered_now = self.cache.renders_this_frame() > renders_before;
                if rendered_now {
                    let _ = budget.try_consume_render();
                }
                if cached_ok {
                    return CellResolveOutcome {
                        key: Some(ResolvedKey::WeaponId(item_id)),
                        cache_hit: !rendered_now,
                        rendered_3d: rendered_now,
                        deferred_3d: false,
                    };
                }
                // Per-frame 3D render budget spent: show cached 2x2-SSAA fallback immediately (or rasterize within
                // `budget`'s CPU fallback cap) until the 3D Gestalt render streams in on a subsequent frame.
                let rgb = quantize_rgb(slot.rarity_color);
                let fb_key = ThumbKey::WeaponFallback {
                    family: slot.weapon_type,
                    rarity_rgb: rgb,
                };
                if self.cache.contains(&fb_key) {
                    let _ = self.cache.get(&fb_key);
                    return CellResolveOutcome {
                        key: Some(ResolvedKey::WeaponFallback(slot.weapon_type, rgb)),
                        cache_hit: false,
                        rendered_3d: false,
                        deferred_3d: true,
                    };
                }
                let fb_resolved = if budget.try_consume_fallback() {
                    self.cache
                        .get_or_render_weapon_fallback_instant(
                            device,
                            queue,
                            slot.weapon_type,
                            slot.rarity_color,
                        )
                        .map(|_| ResolvedKey::WeaponFallback(slot.weapon_type, rgb))
                } else {
                    None
                };
                return CellResolveOutcome {
                    key: fb_resolved,
                    cache_hit: false,
                    rendered_3d: false,
                    deferred_3d: true,
                };
            }
            let family = cell.weapon_family.unwrap_or(WeaponFamily::Pistol);
            let rgb = quantize_rgb(cell.rarity_color);
            let fb_key = ThumbKey::WeaponFallback { family, rarity_rgb: rgb };
            if self.cache.contains(&fb_key) {
                let _ = self.cache.get(&fb_key);
                return CellResolveOutcome {
                    key: Some(ResolvedKey::WeaponFallback(family, rgb)),
                    cache_hit: true,
                    rendered_3d: false,
                    deferred_3d: false,
                };
            }
            let fb_resolved = if budget.try_consume_fallback() {
                self.cache
                    .get_or_render_weapon_fallback_instant(device, queue, family, cell.rarity_color)
                    .map(|_| ResolvedKey::WeaponFallback(family, rgb))
            } else {
                None
            };
            return CellResolveOutcome {
                key: fb_resolved,
                cache_hit: false,
                rendered_3d: false,
                deferred_3d: fb_resolved.is_none(),
            };
        }

        let Some(gear_kind) = cell.gear_slot else {
            return CellResolveOutcome {
                key: None,
                cache_hit: false,
                rendered_3d: false,
                deferred_3d: false,
            };
        };
        let mut deferred_3d_gear = false;
        if let Some(item_id) = cell.item_id
            && let Some(spec) = view.gear_visual(item_id)
            && spec.has_3d_asset()
            && (gear_assembler.is_some() || (!self.packages_failed && self.cooked.is_some()))
        {
            let renders_before = self.cache.renders_this_frame();
            let renderer = &mut self.renderer;
            let cooked = self.cooked.as_ref();
            let packages = &mut self.packages;
            let packages_failed = &mut self.packages_failed;
            let prewarmed_startup = self.prewarmed_startup.as_deref();
            let cached_ok = self
                .cache
                .get_or_render_gear_3d_with(
                    device,
                    queue,
                    item_id,
                    gear_kind,
                    spec,
                    cell.rarity_color,
                    |s| {
                        if let Some(assembler) = gear_assembler {
                            let visual = assembler(
                                s,
                                cell.rarity_color,
                                Some(WEAPON_THUMB_MAX_MIP_DIM),
                                prewarmed_startup,
                                &mut renderer.base_cache,
                            )?;
                            renderer.prune_base_cache();
                            let template = renderer
                                .part_templates
                                .get_or_insert_gear_visual(gear_kind, s, &visual)?;
                            return renderer.render_from_part_template(
                                device,
                                queue,
                                &template,
                                &visual.materials,
                            );
                        }
                        if *packages_failed {
                            return Err("cooked packages unavailable for 3D gear thumbnails".into());
                        }
                        let Some(cooked_dir) = cooked else {
                            return Err("no cooked directory configured for 3D gear thumbnails".into());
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
                        renderer.render_gear_spec_with_startup(
                            device,
                            queue,
                            gear_kind,
                            s,
                            cell.rarity_color,
                            cooked_dir,
                            &mut ctx.defs,
                            &mut ctx.space,
                            &ctx.scene,
                            &mut ctx.library,
                            prewarmed_startup,
                        )
                    },
                )
                .is_some();
            let rendered_now = self.cache.renders_this_frame() > renders_before;
            if rendered_now {
                let _ = budget.try_consume_render();
            }
            if cached_ok {
                return CellResolveOutcome {
                    key: Some(ResolvedKey::GearId(item_id)),
                    cache_hit: !rendered_now,
                    rendered_3d: rendered_now,
                    deferred_3d: false,
                };
            }
            deferred_3d_gear = true;
        }

        let rgb = quantize_rgb(cell.rarity_color);
        let fb_key = ThumbKey::Gear { kind: gear_kind, rarity_rgb: rgb };
        if self.cache.contains(&fb_key) {
            let _ = self.cache.get(&fb_key);
            return CellResolveOutcome {
                key: Some(ResolvedKey::Gear(gear_kind, rgb)),
                cache_hit: !deferred_3d_gear,
                rendered_3d: false,
                deferred_3d: deferred_3d_gear,
            };
        }
        let fb_resolved = if budget.try_consume_fallback() {
            self.cache
                .get_or_render_gear_instant(device, queue, gear_kind, cell.rarity_color)
                .map(|_| ResolvedKey::Gear(gear_kind, rgb))
        } else {
            None
        };
        CellResolveOutcome {
            key: fb_resolved,
            cache_hit: false,
            rendered_3d: false,
            deferred_3d: deferred_3d_gear || fb_resolved.is_none(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 19B: Elemental/Rarity/Manufacturer Thumbnail Badges & Bounded LRU Cache Safety (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Hard upper bound on thumbnail cache entry count across long loot farming sessions (`UNVERIFIED`).
pub const MAX_THUMB_CACHE_CAPACITY: usize = 512;
/// Hard upper bound on a single thumbnail dimension in texels (`UNVERIFIED`).
pub const MAX_THUMB_DIM_PX: u32 = 4096;
/// Hard upper bound on resident RGBA thumbnail memory (64 MiB) for bounded eviction guards (`UNVERIFIED`).
pub const MAX_THUMB_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Clamps a requested thumbnail cache capacity safely into `1..=MAX_THUMB_CACHE_CAPACITY`.
pub const fn clamp_thumb_cache_capacity(requested: usize) -> usize {
    if requested == 0 {
        1
    } else if requested > MAX_THUMB_CACHE_CAPACITY {
        MAX_THUMB_CACHE_CAPACITY
    } else {
        requested
    }
}

/// Validates and clamps thumbnail dimensions, returning `None` if either dimension is zero.
pub const fn sanitize_thumb_dims(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let w = if width > MAX_THUMB_DIM_PX {
        MAX_THUMB_DIM_PX
    } else {
        width
    };
    let h = if height > MAX_THUMB_DIM_PX {
        MAX_THUMB_DIM_PX
    } else {
        height
    };
    Some((w, h))
}

/// Checked byte estimate (`width * height * 4`) for an RGBA8 thumbnail, returning `None` on zero dims
/// or arithmetic overflow.
pub fn estimate_thumb_rgba_bytes(width: u32, height: u32) -> Option<usize> {
    let (w, h) = sanitize_thumb_dims(width, height)?;
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

/// NaN-safe and zero-dim-safe wrapper around [`contain_fit_rect`], returning `None` for non-finite
/// rects, degenerate zero-area cells, or zero thumbnail dimensions.
pub fn safe_contain_fit_rect(cell_px: [f32; 4], thumb_size: (u32, u32)) -> Option<[f32; 4]> {
    if !cell_px.iter().all(|c| c.is_finite()) || thumb_size.0 == 0 || thumb_size.1 == 0 {
        return None;
    }
    let cw = (cell_px[2] - cell_px[0]).abs();
    let ch = (cell_px[3] - cell_px[1]).abs();
    if !cw.is_finite() || !ch.is_finite() || cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let fitted = contain_fit_rect(cell_px, thumb_size);
    if fitted.iter().all(|c| c.is_finite()) {
        Some(fitted)
    } else {
        None
    }
}

/// Outcome returned by [`BoundedThumbCacheGuard::insert_bytes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbAdmissionResult<K> {
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub evicted_keys: Vec<K>,
}

/// Bounded dual-limit (entry-count + byte-budget) LRU cache guard preventing unbounded GPU/CPU
/// thumbnail growth during long loot farming sessions (**UNVERIFIED** clean-room host guard).
#[derive(Debug, Clone)]
pub struct BoundedThumbCacheGuard<K> {
    lru: ThumbLruCache<K, usize>,
    max_bytes: usize,
    resident_bytes: usize,
}

impl<K: Clone + Ord> BoundedThumbCacheGuard<K> {
    /// Creates a bounded guard clamped to `1..=MAX_THUMB_CACHE_CAPACITY` entries and
    /// `1..=MAX_THUMB_BUDGET_BYTES` resident bytes.
    pub fn new(capacity: usize, max_bytes: usize) -> Self {
        let clamped_cap = clamp_thumb_cache_capacity(capacity);
        let clamped_bytes = max_bytes.clamp(1, MAX_THUMB_BUDGET_BYTES);
        Self {
            lru: ThumbLruCache::new(clamped_cap),
            max_bytes: clamped_bytes,
            resident_bytes: 0,
        }
    }

    /// Admits `(key, width, height)` after sanitizing dimensions and evicting oldest LRU entries
    /// until both entry count and byte budget limits are satisfied.
    ///
    /// Returns `None` if `width == 0`, `height == 0`, or the single sanitized thumbnail exceeds
    /// `max_bytes`.
    pub fn insert_bytes(
        &mut self,
        key: K,
        width: u32,
        height: u32,
    ) -> Option<ThumbAdmissionResult<K>> {
        let (w, h) = sanitize_thumb_dims(width, height)?;
        let bytes = estimate_thumb_rgba_bytes(w, h)?;
        if bytes > self.max_bytes {
            return None;
        }

        if let Some(prev_bytes) = self.lru.remove(&key) {
            self.resident_bytes = self.resident_bytes.saturating_sub(prev_bytes);
        }

        let mut evicted_keys = Vec::new();
        while (self.lru.len() >= self.lru.capacity()
            || self.resident_bytes.saturating_add(bytes) > self.max_bytes)
            && !self.lru.is_empty()
        {
            let oldest = self.lru.lru_keys_oldest_first().into_iter().next()?;
            if let Some(old_bytes) = self.lru.remove(&oldest) {
                self.resident_bytes = self.resident_bytes.saturating_sub(old_bytes);
                self.lru.evictions = self.lru.evictions.saturating_add(1);
                evicted_keys.push(oldest);
            } else {
                break;
            }
        }

        let _ = self.lru.insert(key, bytes);
        self.resident_bytes = self.resident_bytes.saturating_add(bytes);
        Some(ThumbAdmissionResult {
            width: w,
            height: h,
            bytes,
            evicted_keys,
        })
    }

    /// Promotes `key` to most-recently-used if present.
    pub fn touch(&mut self, key: &K) -> bool {
        self.lru.get(key).is_some()
    }

    /// Removes `key` and releases its tracked byte count.
    pub fn remove(&mut self, key: &K) -> Option<usize> {
        let removed = self.lru.remove(key)?;
        self.resident_bytes = self.resident_bytes.saturating_sub(removed);
        Some(removed)
    }

    pub fn len(&self) -> usize {
        self.lru.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lru.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.lru.capacity()
    }

    pub fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn evictions(&self) -> u64 {
        self.lru.evictions()
    }

    pub fn is_within_budget(&self) -> bool {
        self.lru.len() <= self.lru.capacity() && self.resident_bytes <= self.max_bytes
    }

    pub fn lru_keys_oldest_first(&self) -> Vec<K> {
        self.lru.lru_keys_oldest_first()
    }
}

/// Corner anchor slot for thumbnail overlay badges (`UNVERIFIED` host layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThumbBadgeCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Elemental badge classification for inventory gear thumbnails (`UNVERIFIED` host palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ThumbElementBadge {
    #[default]
    None,
    Incendiary,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl ThumbElementBadge {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Incendiary,
        Self::Shock,
        Self::Corrosive,
        Self::Slag,
        Self::Explosive,
    ];

    /// Parses an element label case-insensitively, falling back to [`Self::None`].
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "incendiary" | "fire" | "inc" => Self::Incendiary,
            "shock" | "electric" | "lightning" | "shk" => Self::Shock,
            "corrosive" | "acid" | "cor" => Self::Corrosive,
            "slag" | "slg" => Self::Slag,
            "explosive" | "blast" | "exp" => Self::Explosive,
            _ => Self::None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Incendiary => "Incendiary",
            Self::Shock => "Shock",
            Self::Corrosive => "Corrosive",
            Self::Slag => "Slag",
            Self::Explosive => "Explosive",
        }
    }

    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Incendiary => "INC",
            Self::Shock => "SHK",
            Self::Corrosive => "COR",
            Self::Slag => "SLG",
            Self::Explosive => "EXP",
        }
    }

    pub const fn color_rgba(self) -> [f32; 4] {
        match self {
            Self::None => [0.0, 0.0, 0.0, 0.0],
            Self::Incendiary => [1.00, 0.42, 0.12, 0.95],
            Self::Shock => [0.22, 0.72, 1.00, 0.95],
            Self::Corrosive => [0.36, 0.92, 0.24, 0.95],
            Self::Slag => [0.68, 0.28, 0.96, 0.95],
            Self::Explosive => [0.98, 0.82, 0.18, 0.95],
        }
    }

    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Manufacturer badge classification for inventory gear thumbnails (`UNVERIFIED` host palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ThumbManufacturerBadge {
    #[default]
    Unknown,
    Bandit,
    Dahl,
    Hyperion,
    Jakobs,
    Maliwan,
    Tediore,
    Torgue,
    Vladof,
    Anshin,
    Pangolin,
    Eridian,
}

impl ThumbManufacturerBadge {
    pub const ALL: [Self; 12] = [
        Self::Unknown,
        Self::Bandit,
        Self::Dahl,
        Self::Hyperion,
        Self::Jakobs,
        Self::Maliwan,
        Self::Tediore,
        Self::Torgue,
        Self::Vladof,
        Self::Anshin,
        Self::Pangolin,
        Self::Eridian,
    ];

    /// Parses a manufacturer name case-insensitively, falling back to [`Self::Unknown`].
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "bandit" | "scav" | "bnd" => Self::Bandit,
            "dahl" | "dhl" => Self::Dahl,
            "hyperion" | "hyp" => Self::Hyperion,
            "jakobs" | "jkb" => Self::Jakobs,
            "maliwan" | "mlw" => Self::Maliwan,
            "tediore" | "tdr" => Self::Tediore,
            "torgue" | "trg" => Self::Torgue,
            "vladof" | "vld" => Self::Vladof,
            "anshin" | "ans" => Self::Anshin,
            "pangolin" | "png" => Self::Pangolin,
            "eridian" | "erd" => Self::Eridian,
            _ => Self::Unknown,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Bandit => "Bandit",
            Self::Dahl => "Dahl",
            Self::Hyperion => "Hyperion",
            Self::Jakobs => "Jakobs",
            Self::Maliwan => "Maliwan",
            Self::Tediore => "Tediore",
            Self::Torgue => "Torgue",
            Self::Vladof => "Vladof",
            Self::Anshin => "Anshin",
            Self::Pangolin => "Pangolin",
            Self::Eridian => "Eridian",
        }
    }

    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::Bandit => "BND",
            Self::Dahl => "DHL",
            Self::Hyperion => "HYP",
            Self::Jakobs => "JKB",
            Self::Maliwan => "MLW",
            Self::Tediore => "TDR",
            Self::Torgue => "TRG",
            Self::Vladof => "VLD",
            Self::Anshin => "ANS",
            Self::Pangolin => "PNG",
            Self::Eridian => "ERD",
        }
    }

    pub const fn accent_rgba(self) -> [f32; 4] {
        match self {
            Self::Unknown => [0.0, 0.0, 0.0, 0.0],
            Self::Bandit => [0.84, 0.34, 0.24, 0.90],
            Self::Dahl => [0.54, 0.62, 0.44, 0.90],
            Self::Hyperion => [0.96, 0.80, 0.22, 0.90],
            Self::Jakobs => [0.76, 0.56, 0.34, 0.90],
            Self::Maliwan => [0.22, 0.84, 0.96, 0.90],
            Self::Tediore => [0.46, 0.72, 0.92, 0.90],
            Self::Torgue => [0.94, 0.52, 0.16, 0.90],
            Self::Vladof => [0.82, 0.26, 0.28, 0.90],
            Self::Anshin => [0.42, 0.84, 0.68, 0.90],
            Self::Pangolin => [0.64, 0.70, 0.78, 0.90],
            Self::Eridian => [0.82, 0.36, 0.98, 0.90],
        }
    }

    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

/// One corner badge overlay descriptor positioned inside an inventory thumbnail cell (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThumbCornerBadge {
    pub corner: ThumbBadgeCorner,
    pub tag: &'static str,
    pub color_rgba: [f32; 4],
    /// `[x0, y0, x1, y1]` in the same coordinate space as the input cell rect.
    pub rect_px: [f32; 4],
}

impl ThumbCornerBadge {
    /// True when rect and color values are finite, non-degenerate, and within `0.0..=1.0`.
    pub fn is_valid(&self) -> bool {
        self.rect_px.iter().all(|c| c.is_finite())
            && self.rect_px[2] > self.rect_px[0]
            && self.rect_px[3] > self.rect_px[1]
            && self
                .color_rgba
                .iter()
                .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
    }
}

fn thumb_badge_rarity_meta(rarity_name: &str) -> (&'static str, [f32; 4]) {
    let trimmed = rarity_name.trim();
    let stripped = trimmed.strip_prefix("RARITY_").unwrap_or(trimmed);
    match stripped.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => ("Uncommon", [0.22, 0.88, 0.36, 0.95]),
        "rare" | "blue" => ("Rare", [0.20, 0.56, 0.98, 0.95]),
        "epic" | "veryrare" | "very_rare" | "purple" => ("Epic", [0.66, 0.28, 0.96, 0.95]),
        "e-tech" | "etech" | "e_tech" | "magenta" => ("E-Tech", [0.96, 0.18, 0.78, 0.95]),
        "seraph" | "pink" => ("Seraph", [1.00, 0.48, 0.72, 0.95]),
        "legendary" | "orange" | "legendaryplus" => ("Legendary", [1.00, 0.52, 0.08, 0.95]),
        "pearlescent" | "pearl" | "cyan" | "rainbow" | "effervescent" => {
            ("Pearlescent", [0.14, 0.94, 0.98, 0.95])
        }
        _ => ("Common", [0.86, 0.88, 0.92, 0.85]),
    }
}

/// Complete corner badge overlay set (rarity pip + optional element + optional manufacturer) for a
/// gear thumbnail cell (**UNVERIFIED** clean-room host overlay descriptor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThumbBadgeOverlay {
    pub rarity_label: &'static str,
    pub rarity_color_rgba: [f32; 4],
    pub element: ThumbElementBadge,
    pub manufacturer: ThumbManufacturerBadge,
    /// `[top_left_rarity, top_right_element, bottom_left_manufacturer]`.
    pub corners: [Option<ThumbCornerBadge>; 3],
}

impl ThumbBadgeOverlay {
    /// Builds corner badge overlay descriptors strictly contained inside `cell_px`.
    /// Returns `None` if `cell_px` contains non-finite values or has zero/negative area.
    pub fn build(
        cell_px: [f32; 4],
        rarity_name: &str,
        element_name: &str,
        manufacturer_name: &str,
    ) -> Option<Self> {
        if !cell_px.iter().all(|c| c.is_finite()) {
            return None;
        }
        let x0 = cell_px[0].min(cell_px[2]);
        let y0 = cell_px[1].min(cell_px[3]);
        let x1 = cell_px[0].max(cell_px[2]);
        let y1 = cell_px[1].max(cell_px[3]);
        let cw = x1 - x0;
        let ch = y1 - y0;
        if !cw.is_finite() || !ch.is_finite() || cw <= 0.0 || ch <= 0.0 {
            return None;
        }

        let (rarity_label, rarity_color_rgba) = thumb_badge_rarity_meta(rarity_name);
        let element = ThumbElementBadge::from_name(element_name);
        let manufacturer = ThumbManufacturerBadge::from_name(manufacturer_name);

        let pad_x = (cw * 0.04).min(6.0);
        let pad_y = (ch * 0.06).min(6.0);
        let bw = (cw * 0.24).clamp(4.0, (cw - pad_x * 2.0).max(1.0));
        let bh = (ch * 0.22).clamp(4.0, (ch - pad_y * 2.0).max(1.0));
        let pip = (cw * 0.10).min(ch * 0.18).clamp(3.0, bh);

        let rarity_badge = Some(ThumbCornerBadge {
            corner: ThumbBadgeCorner::TopLeft,
            tag: rarity_label,
            color_rgba: rarity_color_rgba,
            rect_px: [x0 + pad_x, y0 + pad_y, x0 + pad_x + pip, y0 + pad_y + pip],
        });

        let element_badge = if element.is_visible() {
            Some(ThumbCornerBadge {
                corner: ThumbBadgeCorner::TopRight,
                tag: element.short_tag(),
                color_rgba: element.color_rgba(),
                rect_px: [x1 - pad_x - bw, y0 + pad_y, x1 - pad_x, y0 + pad_y + bh],
            })
        } else {
            None
        };

        let manufacturer_badge = if manufacturer.is_visible() {
            Some(ThumbCornerBadge {
                corner: ThumbBadgeCorner::BottomLeft,
                tag: manufacturer.short_tag(),
                color_rgba: manufacturer.accent_rgba(),
                rect_px: [x0 + pad_x, y1 - pad_y - bh, x0 + pad_x + bw, y1 - pad_y],
            })
        } else {
            None
        };

        let overlay = Self {
            rarity_label,
            rarity_color_rgba,
            element,
            manufacturer,
            corners: [rarity_badge, element_badge, manufacturer_badge],
        };
        if overlay.is_finite() {
            Some(overlay)
        } else {
            None
        }
    }

    pub fn active_count(&self) -> usize {
        self.corners.iter().filter(|c| c.is_some()).count()
    }

    pub fn is_finite(&self) -> bool {
        self.rarity_color_rgba
            .iter()
            .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
            && self
                .corners
                .iter()
                .all(|c| c.as_ref().is_none_or(ThumbCornerBadge::is_valid))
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
    fn weapon_thumb_framing_fits_all_archetypes_left_facing_and_upright_without_clipping() {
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
            // Zero clipping with tight ~4-5.5 px margin so dilated comic ink stays inside bounds.
            assert!(
                framing.ndc_min[0] >= -0.97 && framing.ndc_max[0] <= 0.97,
                "{fam:?} X NDC out of margin: {:?}",
                (framing.ndc_min[0], framing.ndc_max[0])
            );
            assert!(
                framing.ndc_min[1] >= -0.93 && framing.ndc_max[1] <= 0.93,
                "{fam:?} Y NDC out of margin: {:?}",
                (framing.ndc_min[1], framing.ndc_max[1])
            );
            // Tight per-family fill matching `WeaponThumbPose::for_family(fam)`.
            let pose = WeaponThumbPose::for_family(fam);
            let span_x = framing.ndc_max[0] - framing.ndc_min[0];
            let span_y = framing.ndc_max[1] - framing.ndc_min[1];
            let min_expected_span = (2.0 * pose.fill_x.min(pose.fill_y) * 0.90) as f32;
            assert!(
                span_x.max(span_y) >= min_expected_span,
                "{fam:?} under-filled frame: span=({span_x}, {span_y}), min_expected={min_expected_span}"
            );
            assert!(
                span_y <= (2.0 * pose.fill_y + 0.04) as f32,
                "{fam:?} exceeded calibrated vertical fill {}: span_y={span_y}",
                pose.fill_y
            );
            // BL2 orientation: muzzle (-Y local) projects to LEFT (-X NDC) of stock (+Y local),
            // and scope (+Z local) projects ABOVE (+Y NDC) grip (-Z local).
            let proj_pt = |local: [f64; 3]| -> [f32; 2] {
                let w = framing.placement.point(local);
                let c = framing.view_proj.apply([w[0] as f32, w[1] as f32, w[2] as f32, 1.0]);
                [c[0] / c[3], c[1] / c[3]]
            };
            let muzzle = proj_pt([0.0, -f64::from(len_y * 0.5), 0.0]);
            let stock = proj_pt([0.0, f64::from(len_y * 0.5), 0.0]);
            assert!(
                muzzle[0] < stock[0] - 0.5,
                "{fam:?} barrel must point LEFT: muzzle={muzzle:?}, stock={stock:?}"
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
    fn unproject_tilted_stage_rect_round_trips_menu3d_tilt_all_quadrants() {
        use crate::ui::ClipBounds;

        let tilt = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
        assert!(tilt.is_active());
        let cases = [
            [80.0f32, 90.0, 340.0, 210.0],    // top-left
            [780.0, 110.0, 1140.0, 240.0],    // top-right
            [100.0, 420.0, 360.0, 610.0],     // bottom-left
            [760.0, 440.0, 1120.0, 640.0],    // bottom-right
            [480.0, 280.0, 820.0, 460.0],     // straddling horizon & origin
        ];
        for r in cases {
            let projected = tilt.project_rect_f32(ClipBounds {
                x_min: f64::from(r[0]),
                y_min: f64::from(r[1]),
                x_max: f64::from(r[2]),
                y_max: f64::from(r[3]),
            });
            let recovered = unproject_tilted_stage_rect(tilt, projected);
            for k in 0..4 {
                assert!(
                    (recovered[k] - r[k]).abs() < 1e-2,
                    "round-trip mismatch for {r:?}: projected={projected:?}, recovered={recovered:?}"
                );
            }
        }
        // Identity tilt returns input unchanged.
        let flat = unproject_tilted_stage_rect(Menu3dTilt::identity(), [10.0, 20.0, 300.0, 140.0]);
        assert_eq!(flat, [10.0, 20.0, 300.0, 140.0]);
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

            // Confirm left-facing orientation on Pistol: lower grip pixels (bottom 30%) sit to the RIGHT of center.
            if family == WeaponFamily::Pistol {
                let mut sum_x = 0.0f64;
                let mut cnt = 0usize;
                for y in (WEAPON_THUMB_HEIGHT * 70 / 100)..WEAPON_THUMB_HEIGHT {
                    for x in 0..WEAPON_THUMB_WIDTH {
                        let a = rgba[((y * WEAPON_THUMB_WIDTH + x) * 4 + 3) as usize];
                        if a >= 200 {
                            sum_x += f64::from(x);
                            cnt += 1;
                        }
                    }
                }
                assert!(cnt > 50, "pistol grip should have solid pixels");
                let grip_mean_x = sum_x / cnt as f64;
                assert!(
                    grip_mean_x > f64::from(WEAPON_THUMB_WIDTH) * 0.55,
                    "left-facing pistol grip must sit on the right half (mean_x={})",
                    ow_core::fmt::fmt_f(grip_mean_x, 1)
                );
            }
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
        let required_features = adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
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

        let mut compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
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
        // Top half (y=16..60): occluded item (`apply_occluders = true`); bottom half (y=68..112):
        // backpack-exempt item (`apply_occluders = false`, matching single-card mode `inventory.js:1195, 1208`).
        compositor.encode(
            &device,
            &queue,
            &mut enc,
            &target_view,
            (w, h),
            &[
                ThumbDrawItem::new([16.0, 16.0, 240.0, 60.0], &solid_view, (0, 0))
                    .with_clip(Some([16.0, 16.0, 180.0, 112.0]))
                    .with_occluders(true),
                ThumbDrawItem::new([16.0, 68.0, 240.0, 112.0], &solid_view, (0, 0))
                    .with_clip(Some([16.0, 16.0, 180.0, 112.0]))
                    .with_occluders(false),
            ],
            &[[80.0, 0.0, 130.0, 128.0]],
        );
        queue.submit([enc.finish()]);

        let px = readback_rgba_texture(&device, &queue, &target, w, h);
        let sample = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // Visible left strip (x=40, y=38): orange!
        assert!(sample(40, 38)[0] > 200, "visible pixel should be orange: {:?}", sample(40, 38));
        // Card-occluded middle strip on top item (x=105, y=38): background dark blue!
        assert!(sample(105, 38)[0] < 45, "occluded pixel must be discarded: {:?}", sample(105, 38));
        // Single-card backpack-exempt bottom item inside occluder X range (x=105, y=90): stays orange!
        assert!(
            sample(105, 90)[0] > 200,
            "single-card exempt backpack cell must NOT be occluded: {:?}",
            sample(105, 90)
        );
        // Visible strip right of occluder, inside clip (x=155, y=38): orange!
        assert!(sample(155, 38)[0] > 200, "unoccluded pixel should be orange: {:?}", sample(155, 38));
        // Clipped strip outside clip_rect x=180..240 (x=210, y=38): background dark blue!
        assert!(sample(210, 38)[0] < 45, "clipped pixel must be discarded: {:?}", sample(210, 38));

        // 4. Verify zero steady-state per-frame GPU allocation/upload churn when using cached bind groups +
        //    persistent vertex buffer across repeated identical frames (and with 11-deg Menu3dTilt).
        let mut cached_compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut bound_cache = InventoryThumbCache::new(4).with_item_bindings(cached_compositor.item_bindings());
        bound_cache.begin_frame(4);
        let shield_key = ThumbKey::for_gear(GearSlotKind::Shield, [0.2, 0.6, 1.0]);
        assert!(bound_cache.get_or_render_gear(&device, &queue, GearSlotKind::Shield, [0.2, 0.6, 1.0]).is_some());
        let cached_entry = bound_cache.peek(&shield_key).expect("cached shield");
        assert!(cached_entry.bind_group.is_some(), "cached entry must prebuild bind_group");
        let tilt = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
        for _ in 0..3 {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            cached_compositor.encode_with_tilt(
                &device,
                &queue,
                &mut enc,
                &target_view,
                (w, h),
                &[ThumbDrawItem::from_cached([100.0, 100.0, 400.0, 300.0], cached_entry)],
                &[],
                Some(tilt),
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(cached_compositor.vertex_buffer_allocations(), 1, "persistent vertex buffer allocates once");
        assert_eq!(cached_compositor.vertex_buffer_uploads(), 1, "unchanged frames skip vertex upload");
        assert_eq!(cached_compositor.transient_bind_groups(), 0, "cached bind groups eliminate per-frame creation");

        // 5. Verify InspectWeaponPass renders a synthetic 3D weapon cleanly and caches mesh across orbit/zoom frames.
        let renderer = WeaponThumbRenderer::new(&device);
        let mut inspect = InspectWeaponPass::new(
            &device,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            renderer.shared_pipelines(),
        );
        let synth = synthetic_weapon_visual(WeaponFamily::AssaultRifle, 82.0, 9.0, 26.0);
        let synth_key = ThumbKey::WeaponFallback {
            family: WeaponFamily::AssaultRifle,
            rarity_rgb: [255, 160, 30],
        };
        assert!(inspect.set_weapon_from_visual(&device, &queue, 42, synth_key.clone(), &synth).expect("load inspect"));
        assert!(!inspect.set_weapon_from_visual(&device, &queue, 42, synth_key, &synth).expect("cached hit"));
        let (insp_tex, _) = inspect
            .render_to_texture(&device, &queue, (320, 180), InspectViewParams::new(25.0, -5.0, 1.15))
            .expect("inspect render");
        let insp_px = readback_rgba_texture(&device, &queue, &insp_tex, 320, 180);
        assert!(
            insp_px.chunks_exact(4).any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40),
            "inspect render should produce visible lit weapon + backdrop pixels"
        );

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
    #[ignore = "requires local Borderlands 2 installation and GPU adapter"]
    fn real_install_renders_3d_starter_weapon_and_gear_thumbnails() {
        let install = discover_test_bl2_install();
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

        let mut compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut renderer = WeaponThumbRenderer::new(&device);
        let mut cache = InventoryThumbCache::default().with_item_bindings(compositor.item_bindings());
        cache.begin_frame(32);

        let cold_start = std::time::Instant::now();
        let mut weapon_keys: Vec<ThumbKey> = Vec::with_capacity(all_weapons.len());
        for (idx, slot) in all_weapons.iter().enumerate() {
            let w_start = std::time::Instant::now();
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
            let w_ms = w_start.elapsed().as_secs_f64() * 1000.0;
            assert!(
                cached.is_3d,
                "weapon [{}] {} ({:?}) should render 3D Gestalt mesh, not fallback",
                idx + 1,
                slot.formatted_title(),
                slot.weapon_type
            );
            assert!(
                cached.bind_group.is_some(),
                "weapon [{}] cached entry should carry prebuilt bind_group",
                idx + 1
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
                "  [3D OK] #{}: {} ({:?}, {}) -> {} covered px ({} ms)",
                idx + 1,
                slot.formatted_title(),
                slot.weapon_type,
                slot.rarity_name,
                covered,
                ow_core::fmt::fmt_f(w_ms, 1)
            );
            weapon_keys.push(key);
        }
        let cold_total_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
        let (tex_len, tex_hits, tex_misses, tex_evict) = library.decoded_texture_cache_stats();
        eprintln!(
            "  [PERF] 7x 3D weapons cold build (incl. readback): {} ms total ({} ms/weapon) | DecodedTextureCache: len={}, hits={}, misses={}, evictions={}",
            ow_core::fmt::fmt_f(cold_total_ms, 1),
            ow_core::fmt::fmt_f(cold_total_ms / all_weapons.len() as f64, 1),
            tex_len,
            tex_hits,
            tex_misses,
            tex_evict
        );
        assert!(tex_hits > 0, "shared Master_Gun textures must hit DecodedTextureCache across 7 weapons");

        // Verify fast u64 item_id cache hit on second lookup incurs 0 new renders.
        let hits_before = cache.hits();
        let renders_before = cache.renders_this_frame();
        assert!(cache.get_weapon_by_id(1, &all_weapons[0]).is_some());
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
        assert_eq!(
            compositor.transient_bind_groups(),
            0,
            "all cached thumbnails must reuse prebuilt bind_groups with 0 per-frame creation"
        );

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
            "Saved P3 left-facing contact sheet ({}x{}, {} bytes) to {}",
            sheet_w,
            sheet_h,
            png_bytes.len(),
            out_path.display()
        );

        // 5. Real-install 3D Inspect capture + warm orbit benchmark (reusing shared SkinnedSharedPipelines).
        let inspect_slot = &all_weapons[0];
        let inspect_first_start = std::time::Instant::now();
        let (inspect_tex, _inspect_framing) = renderer
            .render_inspect_weapon_slot(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                1,
                inspect_slot,
                (1280, 720),
                InspectViewParams::new(10.0, -4.0, 1.10),
                &mut defs,
                &mut space,
                &scene,
                &mut library,
            )
            .expect("render 3D inspect weapon");
        let inspect_first_ms = inspect_first_start.elapsed().as_secs_f64() * 1000.0;

        // Warm orbit benchmark: 10 frames orbiting yaw/pitch with zero mesh rebuild.
        let orbit_target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("inspect orbit bench target"),
            size: wgpu::Extent3d {
                width: 1280,
                height: 720,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let orbit_view = orbit_target.create_view(&wgpu::TextureViewDescriptor::default());
        let orbit_start = std::time::Instant::now();
        for step in 0..10 {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            renderer
                .inspect_pass
                .as_mut()
                .expect("inspect pass cached")
                .encode_into_target(
                    &device,
                    &queue,
                    &mut enc,
                    &orbit_view,
                    (1280, 720),
                    InspectViewParams::new(step as f32 * 18.0, -4.0 + step as f32 * 1.5, 1.15),
                )
                .expect("orbit frame");
            queue.submit([enc.finish()]);
        }
        let orbit_avg_ms = (orbit_start.elapsed().as_secs_f64() * 1000.0) / 10.0;
        eprintln!(
            "  [INSPECT PERF] {} cold load+render: {} ms | 10-frame warm orbit encode avg: {} ms/frame",
            inspect_slot.formatted_title(),
            ow_core::fmt::fmt_f(inspect_first_ms, 1),
            ow_core::fmt::fmt_f(orbit_avg_ms, 3)
        );

        let inspect_rgba = readback_rgba_texture(&device, &queue, &inspect_tex, 1280, 720);
        let inspect_png =
            ow_assets::png::encode(1280, 720, &inspect_rgba).expect("encode inspect PNG");
        let inspect_path = std::env::var_os("OW_P3_INSPECT_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("ow-host-p3-inspect-weapon.png"));
        if let Some(parent) = inspect_path.parent() {
            std::fs::create_dir_all(parent).expect("create inspect dir");
        }
        std::fs::write(&inspect_path, &inspect_png).expect("write inspect PNG");
        eprintln!(
            "Saved P3 3D Inspect render (1280x720, {} bytes) to {}",
            inspect_png.len(),
            inspect_path.display()
        );

        let errs = errors.lock().expect("errors");
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }

    #[test]
    fn prewarmed_startup_context_is_send_for_off_thread_prewarm() {
        fn assert_send<T: Send>() {}
        assert_send::<PrewarmedStartupContext>();
    }

    #[test]
    fn gear_thumb_framing_fits_all_four_gear_archetypes_cleanly() {
        let cases = [
            (GearSlotKind::Shield, 10.0, 38.0, 28.0),
            (GearSlotKind::GrenadeMod, 14.0, 20.0, 30.0),
            (GearSlotKind::ClassMod, 21.4, 19.1, 6.0),
            (GearSlotKind::Relic, 29.0, 30.0, 31.0),
        ];
        for (kind, ext_x, ext_y, ext_z) in cases {
            // Reuse synthetic_weapon_visual (len_y = ext_y, width_x = ext_x, height_z = ext_z).
            let visual = synthetic_weapon_visual(WeaponFamily::Pistol, ext_y, ext_x, ext_z);
            let (framing, lighting) =
                compute_gear_thumb_framing(kind, &visual, GEAR_ICON_WIDTH, GEAR_ICON_HEIGHT)
                    .expect("gear framing");
            assert!(framing.view_proj.is_finite());
            assert!(lighting.sun_direction.iter().all(|c| c.is_finite()));
            assert!(
                framing.ndc_min[0] >= -0.96 && framing.ndc_max[0] <= 0.96,
                "{kind:?} X NDC out of margin: {:?}",
                (framing.ndc_min[0], framing.ndc_max[0])
            );
            assert!(
                framing.ndc_min[1] >= -0.95 && framing.ndc_max[1] <= 0.95,
                "{kind:?} Y NDC out of margin: {:?}",
                (framing.ndc_min[1], framing.ndc_max[1])
            );
            let span_x = framing.ndc_max[0] - framing.ndc_min[0];
            let span_y = framing.ndc_max[1] - framing.ndc_min[1];
            assert!(
                span_x.max(span_y) >= 1.55,
                "{kind:?} under-filled 160x120 cell: span=({span_x}, {span_y})"
            );
        }
    }

    #[test]
    fn gear_3d_thumb_key_and_fingerprint_are_deterministic() {
        let a = GearVisualSpec::starter_anshin_shield();
        let b = GearVisualSpec::starter_pangolin_shield();
        let col = rarity_color_for_band("Uncommon");
        assert_eq!(
            ThumbKey::for_gear_3d(100, GearSlotKind::Shield, &a, col),
            ThumbKey::for_gear_3d(100, GearSlotKind::Shield, &a, col)
        );
        assert_ne!(
            ThumbKey::for_gear_3d(100, GearSlotKind::Shield, &a, col),
            ThumbKey::for_gear_3d(100, GearSlotKind::Shield, &b, col)
        );
        assert_ne!(
            gear_visual_fingerprint(GearSlotKind::Shield, &a, col),
            gear_visual_fingerprint(GearSlotKind::Shield, &b, col)
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation and GPU adapter"]
    fn real_install_renders_3d_gear_contact_sheet_and_shield_inspect() {
        use crate::inventory::InventoryState;

        let install = discover_test_bl2_install();
        let (device, queue, errors) = headless_gpu().expect("GPU adapter required");

        // 1. Starter 4 equipped weapons + 2 extra backpack weapons + all 6 starter gear items via InventoryState!
        let loadout = roll_starter_loadout(
            &install.cooked,
            DEFAULT_LOADOUT_SEED,
            DEFAULT_LOADOUT_LEVEL,
            None,
        );
        assert_eq!(loadout.len(), 4);
        let backpack_seed = DEFAULT_LOADOUT_SEED ^ 0x4241_434B_5041_434B;
        let rolled_pool = roll_weapon_pool(&install.cooked, backpack_seed, DEFAULT_LOADOUT_LEVEL, 6, &[]);
        let mut extra_weapons = Vec::new();
        for wanted in [WeaponFamily::SniperRifle, WeaponFamily::Launcher] {
            if let Some(slot) = rolled_pool.iter().find(|s| s.weapon_type == wanted) {
                extra_weapons.push(slot.clone());
            }
        }

        let mut inv = InventoryState::with_starter_items(DEFAULT_LOADOUT_LEVEL, extra_weapons.clone());
        let _ = inv.open(Some(0));
        let view = inv
            .build_overlay_view(Some(&loadout), 1500, 8, DEFAULT_LOADOUT_LEVEL, &[100; 6], &[200; 6])
            .expect("open inventory overlay view");
        assert_eq!(
            view.gear_visuals.len(),
            6,
            "all 6 starter gear items (4 equipped + 2 backpack) must publish GearVisualSpec"
        );

        let mut starter_gear: Vec<(u64, String, GearSlotKind, GearVisualSpec, [f32; 3])> = Vec::new();
        for card in view.equipped_gear.iter().flatten() {
            let kind = card.gear_slot.expect("equipped gear slot");
            let spec = view.gear_visual(card.id).expect("equipped gear visual").clone();
            starter_gear.push((card.id, card.title.clone(), kind, spec, card.rarity_color));
        }
        for card in &view.backpack_rows {
            if let Some(kind) = card.gear_slot {
                let spec = view.gear_visual(card.id).expect("backpack gear visual").clone();
                starter_gear.push((card.id, card.title.clone(), kind, spec, card.rarity_color));
            }
        }
        assert_eq!(starter_gear.len(), 6, "expected 6 starter gear items");

        let mut all_weapons: Vec<LoadoutSlot> = loadout.slots.clone();
        all_weapons.extend(extra_weapons);
        assert_eq!(all_weapons.len(), 6);

        // 2. Pre-open ThumbPackageContext (verifying off-thread-compatible Startup.upk context).
        let mut ctx = ThumbPackageContext::open_and_preload_startup(&install.cooked)
            .expect("open ThumbPackageContext");
        let mut compositor = InventoryThumbCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut renderer = WeaponThumbRenderer::new(&device);
        let mut cache = InventoryThumbCache::default().with_item_bindings(compositor.item_bindings());
        cache.begin_frame(32);

        // 3. Render all 6 real 3D starter Gear thumbnails (2x SSAA 320x240 -> 160x120).
        let mut gear_keys: Vec<(ThumbKey, [f32; 3])> = Vec::with_capacity(6);
        for (item_id, title, kind, spec, rarity_color) in &starter_gear {
            let t0 = std::time::Instant::now();
            let key = ThumbKey::for_gear_3d(*item_id, *kind, spec, *rarity_color);
            let cached = cache
                .get_or_render_gear_3d(
                    &mut renderer,
                    &device,
                    &queue,
                    *item_id,
                    *kind,
                    spec,
                    *rarity_color,
                    &install.cooked,
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                )
                .expect("render 3D gear thumb");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            assert!(
                cached.is_3d,
                "gear item {title} ({kind:?}) must render real 3D BL2 mesh, not 2D fallback"
            );
            assert!(cached.bind_group.is_some());
            let px = readback_rgba_texture(
                &device,
                &queue,
                &cached.texture,
                GEAR_ICON_WIDTH,
                GEAR_ICON_HEIGHT,
            );
            let covered = px.chunks_exact(4).filter(|p| p[3] >= 128).count();
            assert!(
                covered > 1800,
                "3D gear thumb {title} ({kind:?}) too sparse: only {covered} covered px"
            );
            eprintln!(
                "  [3D GEAR OK] {title} ({kind:?}) -> {covered} covered px ({} ms)",
                ow_core::fmt::fmt_f(ms, 1)
            );
            gear_keys.push((key, *rarity_color));
        }

        // Verify fast O(log N) u64 item_id cache hit for 3D gear incurs 0 new renders.
        let hits_before = cache.hits();
        let renders_before = cache.renders_this_frame();
        assert!(
            cache
                .get_gear_by_id(
                    starter_gear[0].0,
                    starter_gear[0].2,
                    &starter_gear[0].3,
                    starter_gear[0].4,
                )
                .is_some()
        );
        assert_eq!(cache.hits(), hits_before + 1);
        assert_eq!(cache.renders_this_frame(), renders_before);

        // 4. Render all 6 real 3D Weapons alongside the 6 3D Gear items.
        let mut weapon_keys: Vec<(ThumbKey, [f32; 3])> = Vec::with_capacity(6);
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
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                )
                .expect("render 3D weapon thumb");
            assert!(cached.is_3d, "weapon {} should render 3D", slot.formatted_title());
            weapon_keys.push((key, slot.rarity_color));
        }

        // 5. Composite 4x3 contact sheet (1280x720):
        //    Row 0: 4 equipped 3D weapons
        //    Row 1: Anshin Shield, Pangolin Shield, Maliwan Grenade, Torgue Grenade
        //    Row 2: Chrono Binder Class Mod, Proficiency Relic, Backpack Sniper, Backpack Launcher
        let find_gear = |needle: &str| -> (ThumbKey, [f32; 3]) {
            let idx = starter_gear
                .iter()
                .position(|(_, title, _, _, _)| title.contains(needle))
                .unwrap_or_else(|| panic!("missing starter gear matching {needle}"));
            gear_keys[idx].clone()
        };
        let ordered_tiles: Vec<(ThumbKey, [f32; 3])> = vec![
            weapon_keys[0].clone(),
            weapon_keys[1].clone(),
            weapon_keys[2].clone(),
            weapon_keys[3].clone(),
            find_gear("Anshin"),
            find_gear("Pangolin"),
            find_gear("Lobbed"),
            find_gear("Longbow"),
            find_gear("Chrono Binder"),
            find_gear("Proficiency Relic"),
            weapon_keys[4].clone(),
            weapon_keys[5].clone(),
        ];

        let (sheet_w, sheet_h) = (1280u32, 720u32);
        let cols = 4usize;
        let rows = 3usize;
        let margin_x = 32.0f32;
        let margin_y = 28.0f32;
        let gap_x = 18.0f32;
        let gap_y = 20.0f32;
        let cell_w = ((sheet_w as f32) - margin_x * 2.0 - gap_x * (cols as f32 - 1.0)) / cols as f32;
        let cell_h = ((sheet_h as f32) - margin_y * 2.0 - gap_y * (rows as f32 - 1.0)) / rows as f32;

        let mut cell_rects: Vec<([f32; 4], [f32; 3])> = Vec::with_capacity(12);
        for (i, (_, col)) in ordered_tiles.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let x0 = margin_x + c as f32 * (cell_w + gap_x);
            let y0 = margin_y + r as f32 * (cell_h + gap_y);
            cell_rects.push(([x0, y0, x0 + cell_w, y0 + cell_h], *col));
        }

        let backdrop = build_contact_sheet_backdrop(sheet_w, sheet_h, &cell_rects, [0.0, 0.0, 0.0, 0.0]);
        let sheet_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("t1 3d gear contact sheet"),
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

        let draw_items: Vec<ThumbDrawItem<'_>> = ordered_tiles
            .iter()
            .enumerate()
            .map(|(i, (key, _))| {
                let entry = cache.entries.get(key).expect("cached thumb");
                let c = cell_rects[i].0;
                let inset = [c[0] + 14.0, c[1] + 8.0, c[2] - 8.0, c[3] - 8.0];
                ThumbDrawItem::from_cached(inset, entry)
            })
            .collect();

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("t1 gear sheet composite"),
        });
        compositor.encode(
            &device,
            &queue,
            &mut enc,
            &sheet_view,
            (sheet_w, sheet_h),
            &draw_items,
            &[],
        );
        queue.submit([enc.finish()]);

        let final_rgba = readback_rgba_texture(&device, &queue, &sheet_tex, sheet_w, sheet_h);
        let png_bytes =
            ow_assets::png::encode(sheet_w, sheet_h, &final_rgba).expect("encode gear sheet PNG");
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let sheet_path = std::env::var_os("OW_T1_GEAR_SHEET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                repo_root.join("local/p2/t1-3d-gear-and-vault-inspect/t1-gear-and-weapons-sheet.png")
            });
        if let Some(parent) = sheet_path.parent() {
            std::fs::create_dir_all(parent).expect("create sheet dir");
        }
        std::fs::write(&sheet_path, &png_bytes).expect("write gear contact sheet PNG");
        eprintln!(
            "Saved T1 3D Gear + Weapons contact sheet ({}x{}, {} bytes) to {}",
            sheet_w,
            sheet_h,
            png_bytes.len(),
            sheet_path.display()
        );

        // 6. Render 1280x720 3D Shield Inspect (Anshin Adaptive Shield over new procedural BL2 Vault Arch SDF)
        //    via InventoryThumbLayer::render_inspect_gear + warm orbit benchmark!
        let mut layer =
            InventoryThumbLayer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, Some(install.cooked.clone()))
                .with_package_context(ctx);
        assert!(layer.has_package_context());
        let _shared = layer.shared_skinned_pipelines();

        let inspect_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("t1 shield inspect output"),
            size: wgpu::Extent3d {
                width: 1280,
                height: 720,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let inspect_view = inspect_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let (shield_id, ref shield_title, shield_kind, ref shield_spec, shield_rarity) = starter_gear[0];
        let cold_t0 = std::time::Instant::now();
        {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("t1 shield inspect cold"),
            });
            layer
                .render_inspect_gear(
                    &device,
                    &queue,
                    &mut enc,
                    &inspect_view,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    (1280, 720),
                    shield_id,
                    shield_kind,
                    shield_spec,
                    shield_rarity,
                    InspectViewParams::new(10.0, -4.0, 0.90).with_center_offset_ndc([0.04, 0.0]),
                )
                .expect("render 3D shield inspect");
            queue.submit([enc.finish()]);
        }
        let cold_ms = cold_t0.elapsed().as_secs_f64() * 1000.0;

        let inspect_rgba = readback_rgba_texture(&device, &queue, &inspect_tex, 1280, 720);
        let inspect_png =
            ow_assets::png::encode(1280, 720, &inspect_rgba).expect("encode shield inspect PNG");
        let inspect_path = std::env::var_os("OW_T1_SHIELD_INSPECT_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                repo_root.join("local/p2/t1-3d-gear-and-vault-inspect/t1-shield-inspect-vault.png")
            });
        if let Some(parent) = inspect_path.parent() {
            std::fs::create_dir_all(parent).expect("create inspect dir");
        }
        std::fs::write(&inspect_path, &inspect_png).expect("write shield inspect PNG");
        eprintln!(
            "Saved T1 3D Shield Inspect + Vault Arch SDF (1280x720, {} bytes) to {}",
            inspect_png.len(),
            inspect_path.display()
        );

        // Warm 10-frame orbit benchmark (verifies cached SkinnedMesh reuse with zero rebuild).
        let orbit_t0 = std::time::Instant::now();
        for step in 0..10 {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("t1 shield inspect warm orbit"),
            });
            layer
                .render_inspect_gear(
                    &device,
                    &queue,
                    &mut enc,
                    &inspect_view,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    (1280, 720),
                    shield_id,
                    shield_kind,
                    shield_spec,
                    shield_rarity,
                    InspectViewParams::new(step as f32 * 22.0, -6.0 + step as f32 * 1.5, 1.12),
                )
                .expect("warm orbit gear inspect");
            queue.submit([enc.finish()]);
        }
        let orbit_avg_ms = (orbit_t0.elapsed().as_secs_f64() * 1000.0) / 10.0;
        eprintln!(
            "  [GEAR INSPECT PERF] {shield_title} cold load+render: {} ms | 10-frame warm orbit encode avg: {} ms/frame",
            ow_core::fmt::fmt_f(cold_ms, 1),
            ow_core::fmt::fmt_f(orbit_avg_ms, 3)
        );

        let errs = errors.lock().expect("errors");
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }

    #[test]
    fn project_stage_corner_delegates_to_full_menu3d_tilt_with_pitch_scale_and_alpha() {
        let base = Menu3dTilt::from_movie_pose(11.0, 520.0, 360.0);
        let animated = base.with_sway_and_transition(1.5, -0.9, 0.55);
        assert!(animated.x_rotation_deg.abs() > 0.1, "pitch sway must be active");
        assert!(animated.scale < 0.999, "mid-tween scale must be < 1.0");
        assert!(animated.alpha > 0.1 && animated.alpha < 0.99, "mid-tween alpha must be fractional");

        for (x, y) in [(120.0, 140.0), (520.0, 360.0), (960.0, 540.0)] {
            assert_eq!(
                project_stage_corner_to_clip(animated, x, y),
                animated.project_stage_to_clip(x, y),
                "project_stage_corner_to_clip must match Menu3dTilt::project_stage_to_clip bit-for-bit"
            );
        }
    }

    #[test]
    fn studio_inspect_lighting_is_balanced_and_lower_peak_than_thumbnail_lighting() {
        let cam_rot = Rotator::new(
            deg_to_ru(WEAPON_THUMB_CAM_PITCH_DEG),
            deg_to_ru(WEAPON_THUMB_CAM_YAW_DEG),
            0,
        );
        let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);
        let thumb = studio_weapon_lighting_for_basis(cam_fwd, cam_right, cam_up);
        let inspect = studio_inspect_lighting_for_basis(cam_fwd, cam_right, cam_up);

        assert!(inspect.exposure.is_finite() && inspect.exposure <= 1.05);
        assert!(inspect.sun.iter().all(|v| v.is_finite() && *v > 0.0));
        assert!(inspect.sky_upper.iter().all(|v| v.is_finite() && *v > 0.0));
        assert!(inspect.sky_lower.iter().all(|v| v.is_finite() && *v > 0.0));
        assert!(inspect.sun_direction.iter().all(|v| v.is_finite()));
        let dx = f64::from(inspect.sun_direction[0]);
        let dy = f64::from(inspect.sun_direction[1]);
        let dz = f64::from(inspect.sun_direction[2]);
        let dir_len = sqrt_f64(dx * dx + dy * dy + dz * dz);
        assert!((dir_len - 1.0).abs() < 1e-5, "inspect sun_direction must be unit length");

        // Warm key (R > B), cool ECHO sky rim (B > R), and strictly lower effective key peak than thumbnails
        // so glossy metallic weapons do not blow out to white at full-screen Inspect scale.
        assert!(inspect.sun[0] > inspect.sun[2], "warm studio key should have R > B");
        assert!(inspect.sky_upper[2] > inspect.sky_upper[0], "cool ECHO sky rim should have B > R");
        let inspect_peak = inspect.sun[0] * inspect.exposure;
        let thumb_peak = thumb.sun[0] * thumb.exposure;
        assert!(
            inspect_peak < thumb_peak,
            "inspect effective key ({inspect_peak}) must be lower than thumbnail effective key ({thumb_peak})"
        );
        assert!(
            inspect_peak <= 1.10,
            "inspect effective key ({inspect_peak}) must stay below blowout range"
        );
    }

    #[test]
    fn gear_thumb_margin_and_inspect_backdrop_calibration_hold() {
        assert!(
            GEAR_THUMB_GEOM_MARGIN_PX >= 11.0,
            "3D gear thumbnail margin ({GEAR_THUMB_GEOM_MARGIN_PX}) must give clear cell padding"
        );
        assert!(INSPECT_COMPOSITE_SHADER.contains("vec2<f32>(0.575, 0.490)"));
        assert!(INSPECT_COMPOSITE_SHADER.contains("vec3<f32>(0.325, 0.333, 0.365)"));
        assert!(INSPECT_COMPOSITE_SHADER.contains("vec3<f32>(0.205, 0.214, 0.242)"));
        assert!(INSPECT_COMPOSITE_SHADER.contains("vec3<f32>(0.095, 0.102, 0.125)"));
    }

    #[test]
    fn texture_mip_caps_preserve_hires_thumbnails_and_full_native_inspect() {
        assert!(
            WEAPON_THUMB_MAX_MIP_DIM >= 2048,
            "3D weapon/gear thumbnail mip cap ({WEAPON_THUMB_MAX_MIP_DIM}) must be >= 2048 for UHD BC1/BC3 Gestalt atlases"
        );
        assert!(
            WEAPON_INSPECT_MAX_MIP_DIM >= 8192,
            "3D Inspect mip cap ({WEAPON_INSPECT_MAX_MIP_DIM}) must be >= 8192 for full 8192x4096 Mancana Remaster atlases"
        );
        assert!(WEAPON_INSPECT_MAX_MIP_DIM >= WEAPON_THUMB_MAX_MIP_DIM);
    }

    #[test]
    fn weapon_thumb_poses_are_tailored_finite_and_safe_for_all_six_families() {
        let families = [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];
        let mut poses = Vec::new();
        for fam in families {
            let p = WeaponThumbPose::for_family(fam);
            assert!(p.cam_yaw_deg.is_finite() && (95.0..=115.0).contains(&p.cam_yaw_deg));
            assert!(p.cam_pitch_deg.is_finite() && (-14.0..=-2.0).contains(&p.cam_pitch_deg));
            assert!(p.nose_up_deg.is_finite() && (-2.0..=8.0).contains(&p.nose_up_deg));
            assert!(p.fill_x.is_finite() && (0.75..=0.96).contains(&p.fill_x));
            assert!(p.fill_y.is_finite() && (0.70..=0.92).contains(&p.fill_y));

            let light = p.studio_lighting();
            assert!(light.sun_direction.iter().all(|c| c.is_finite()));
            assert!(light.sun[0] > light.sun[2], "{fam:?} studio key must stay warm");
            assert!(light.sky_upper[2] > light.sky_upper[0], "{fam:?} studio sky rim must stay cool");
            poses.push(p);
        }

        // Pistols stay vertically compact relative to rifles/shotguns; Snipers stay widest & level.
        let pistol = WeaponThumbPose::for_family(WeaponFamily::Pistol);
        let smg = WeaponThumbPose::for_family(WeaponFamily::Smg);
        let ar = WeaponThumbPose::for_family(WeaponFamily::AssaultRifle);
        let sniper = WeaponThumbPose::for_family(WeaponFamily::SniperRifle);
        let launcher = WeaponThumbPose::for_family(WeaponFamily::Launcher);
        assert!(pistol.fill_y < smg.fill_y && smg.fill_y < ar.fill_y);
        assert!(pistol.nose_up_deg > smg.nose_up_deg && sniper.nose_up_deg.abs() < 1e-6);
        assert!(sniper.fill_x > ar.fill_x && sniper.cam_yaw_deg < pistol.cam_yaw_deg);
        assert!(launcher.cam_pitch_deg < ar.cam_pitch_deg);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Base + DLC + Mancana packages and GPU"]
    fn real_install_w2_uhd_bc_and_1to1_thumbs_visual_proof() {
        use std::time::Instant;

        use ow_assets::texture::GpuTexture;

        use crate::loadout::{WeaponRegistryScope, list_weapon_balances, roll_weapon_balance};

        let install = discover_test_bl2_install();
        let (device, queue, errors) = headless_gpu().expect("headless GPU adapter required");
        let bc_enabled = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let uhd_upks = ow_core::install::uhd_remaster_startup_upks(&install.cooked);
        let dlc_tfcs = ow_core::install::dlc_tfc_roots(&install.cooked);
        eprintln!(
            "[W2 PROOF] adapter_bc={bc_enabled} max_tex_2d={} uhd_upks={} dlc_tfc_roots={}",
            device.limits().max_texture_dimension_2d,
            uhd_upks.len(),
            dlc_tfcs.len(),
        );

        // Roll 1 base weapon from each of the 6 families via the fast Startup.upk path,
        // plus 1 installed DLC weapon via BaseAndDlc if DLC packages are present.
        let t_cat = Instant::now();
        let base_catalog = list_weapon_balances(&install.cooked, WeaponRegistryScope::BaseStartupOnly)
            .expect("list Base Startup weapon balances");
        eprintln!(
            "[W2 PROOF] base_catalog={} balances discovered in {} ms",
            base_catalog.len(),
            ow_core::fmt::fmt_f(t_cat.elapsed().as_secs_f64() * 1000.0, 1)
        );
        assert!(!base_catalog.is_empty(), "expected non-empty base weapon balance catalog");

        let families = [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];

        let mut selected: Vec<(String, LoadoutSlot)> = Vec::new();
        for (idx, fam) in families.iter().enumerate() {
            let entry = base_catalog
                .iter()
                .find(|e| e.family == *fam)
                .unwrap_or_else(|| panic!("no base balance found for {fam:?}"));
            let slot = roll_weapon_balance(
                &install.cooked,
                WeaponRegistryScope::BaseStartupOnly,
                &entry.balance_path,
                50,
                DEFAULT_LOADOUT_SEED + idx as u64 * 17,
            )
            .unwrap_or_else(|e| panic!("roll {} failed: {e}", entry.balance_path));
            selected.push((fam.label().to_string(), slot));
        }

        if !ow_core::install::dlc_content_roots(&install.cooked).is_empty() {
            let t_dlc = Instant::now();
            if let Ok(full_catalog) =
                list_weapon_balances(&install.cooked, WeaponRegistryScope::BaseAndDlc)
                && let Some(dlc_entry) = full_catalog.iter().find(|e| {
                    let p = e.source_package.to_string_lossy().to_ascii_lowercase();
                    p.contains("\\dlc\\") || p.contains("/dlc/")
                })
                && let Ok(dlc_slot) = roll_weapon_balance(
                    &install.cooked,
                    WeaponRegistryScope::BaseAndDlc,
                    &dlc_entry.balance_path,
                    50,
                    DEFAULT_LOADOUT_SEED + 777,
                )
            {
                eprintln!(
                    "[W2 PROOF] selected DLC weapon ({} ms): {} ({:?}) from {}",
                    ow_core::fmt::fmt_f(t_dlc.elapsed().as_secs_f64() * 1000.0, 1),
                    dlc_slot.formatted_title(),
                    dlc_slot.weapon_type,
                    dlc_entry.source_package.display()
                );
                selected.push((format!("DLC_{}", dlc_slot.weapon_type.label()), dlc_slot));
            }
        }

        let t_ctx = Instant::now();
        let mut ctx = ThumbPackageContext::open(&install.cooked).expect("ThumbPackageContext::open");
        let mut renderer = WeaponThumbRenderer::new(&device);
        eprintln!(
            "[W2 PROOF] ThumbPackageContext + WeaponThumbRenderer ready in {} ms",
            ow_core::fmt::fmt_f(t_ctx.elapsed().as_secs_f64() * 1000.0, 1)
        );

        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap();
        let out_dir = repo_root.join("local").join("w2_visual_proof");
        std::fs::create_dir_all(&out_dir).expect("create local/w2_visual_proof");

        let tex_info = |g: Option<&GpuTexture>| -> String {
            match g {
                Some(GpuTexture::Compressed(c)) => {
                    let (w, h) = c.mips.first().map(|m| (m.width, m.height)).unwrap_or((0, 0));
                    format!("{:?}({w}x{h},mips={})", c.format, c.mips.len())
                }
                Some(GpuTexture::Rgba(a)) => {
                    let (w, h) = a.mips.first().map(|m| (m.width, m.height)).unwrap_or((0, 0));
                    format!("Rgba({w}x{h},mips={})", a.mips.len())
                }
                _ => "None".to_string(),
            }
        };

        let mut thumbs: Vec<(String, Vec<u8>)> = Vec::new();
        let mut inspect_target: Option<LoadoutSlot> = None;
        let mut compressed_count = 0usize;

        for (i, (tag, slot)) in selected.iter().enumerate() {
            let t0 = Instant::now();
            let prev_cap = ctx
                .library
                .set_max_decode_mip_dim(Some(WEAPON_THUMB_MAX_MIP_DIM));
            let (visual, report) = assemble_weapon_slot_visual(
                i,
                slot,
                &mut ctx.defs,
                &mut ctx.space,
                &ctx.scene,
                &mut ctx.library,
                &mut renderer.base_cache,
            )
            .unwrap_or_else(|e| panic!("assemble {tag} ({}) failed: {e}", slot.formatted_title()));
            ctx.library.set_max_decode_mip_dim(prev_cap);

            let mat0 = visual.materials.first();
            if mat0.is_some_and(|m| matches!(m.gpu_diffuse, Some(GpuTexture::Compressed(_)))) {
                compressed_count += 1;
            }
            let tex = renderer
                .render_weapon_visual(&device, &queue, &visual)
                .unwrap_or_else(|e| panic!("render thumb {tag} failed: {e}"));
            let rgba = readback_rgba_texture(
                &device,
                &queue,
                &tex,
                WEAPON_THUMB_WIDTH,
                WEAPON_THUMB_HEIGHT,
            );
            let ms = t0.elapsed().as_secs_f64() * 1000.0;

            let opaque = rgba.chunks_exact(4).filter(|p| p[3] >= 200).count();
            let total = (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT) as usize;
            let fill_pct = (opaque as f64 / total as f64) * 100.0;
            let pose = WeaponThumbPose::for_family(slot.weapon_type);
            eprintln!(
                "  [THUMB {:02}] {:<18} '{}' | verts={} tris={} | pose=(yaw={},pitch={},nose={}) | diff={} nrm={} msk={} | opaque={opaque} ({}%) | {} ms",
                i,
                tag,
                slot.formatted_title(),
                report.vertices,
                report.triangles,
                pose.cam_yaw_deg,
                pose.cam_pitch_deg,
                pose.nose_up_deg,
                tex_info(mat0.and_then(|m| m.gpu_diffuse.as_ref())),
                tex_info(mat0.and_then(|m| m.gpu_normal.as_ref())),
                tex_info(mat0.and_then(|m| m.gpu_masks.as_ref())),
                ow_core::fmt::fmt_f(fill_pct, 1),
                ow_core::fmt::fmt_f(ms, 1),
            );
            assert!(
                opaque > 1200,
                "{tag} rendered nearly empty silhouette ({opaque} opaque px)"
            );

            let slug = tag.to_ascii_lowercase().replace(' ', "_");
            let single_png = out_dir.join(format!("w2_thumb_{i:02}_{slug}.png"));
            std::fs::write(
                &single_png,
                ow_assets::png::encode(WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT, &rgba)
                    .expect("encode thumb png"),
            )
            .expect("write thumb png");
            thumbs.push((tag.clone(), rgba));
            if inspect_target.is_none() && slot.weapon_type == WeaponFamily::AssaultRifle {
                inspect_target = Some(slot.clone());
            }
        }

        // Compose combined contact sheet PNG (2 columns, dark BL2 ECHO cell panels with subtle border).
        let cols = 2u32;
        let rows = (thumbs.len() as u32).div_ceil(cols);
        let pad = 16u32;
        let cell_w = WEAPON_THUMB_WIDTH + 24;
        let cell_h = WEAPON_THUMB_HEIGHT + 24;
        let sheet_w = cols * cell_w + (cols + 1) * pad;
        let sheet_h = rows * cell_h + (rows + 1) * pad;
        let mut sheet = vec![0u8; (sheet_w * sheet_h * 4) as usize];
        for px in sheet.chunks_exact_mut(4) {
            px.copy_from_slice(&[14, 22, 34, 255]);
        }
        for (idx, (_tag, rgba)) in thumbs.iter().enumerate() {
            let c = (idx as u32) % cols;
            let r = (idx as u32) / cols;
            let cx0 = pad + c * (cell_w + pad);
            let cy0 = pad + r * (cell_h + pad);
            // Draw dark steel BL2 cell box + 1px cyan border.
            for y in 0..cell_h {
                for x in 0..cell_w {
                    let is_border = x == 0 || y == 0 || x + 1 == cell_w || y + 1 == cell_h;
                    let off = (((cy0 + y) * sheet_w + (cx0 + x)) * 4) as usize;
                    if is_border {
                        sheet[off..off + 4].copy_from_slice(&[54, 108, 152, 255]);
                    } else {
                        sheet[off..off + 4].copy_from_slice(&[24, 38, 56, 255]);
                    }
                }
            }
            // Alpha-blend thumbnail centered inside the cell.
            let tx0 = cx0 + 12;
            let ty0 = cy0 + 12;
            for y in 0..WEAPON_THUMB_HEIGHT {
                for x in 0..WEAPON_THUMB_WIDTH {
                    let src_off = ((y * WEAPON_THUMB_WIDTH + x) * 4) as usize;
                    let a = f32::from(rgba[src_off + 3]) / 255.0;
                    if a <= 0.001 {
                        continue;
                    }
                    let dst_off = (((ty0 + y) * sheet_w + (tx0 + x)) * 4) as usize;
                    for ch in 0..3 {
                        let s = f32::from(rgba[src_off + ch]);
                        let d = f32::from(sheet[dst_off + ch]);
                        sheet[dst_off + ch] = (s * a + d * (1.0 - a)).clamp(0.0, 255.0) as u8;
                    }
                    sheet[dst_off + 3] = 255;
                }
            }
        }
        let sheet_path = out_dir.join("w2_weapon_thumbs_contact_sheet.png");
        std::fs::write(
            &sheet_path,
            ow_assets::png::encode(sheet_w, sheet_h, &sheet).expect("encode contact sheet"),
        )
        .expect("write contact sheet");
        eprintln!("[W2 PROOF] wrote contact sheet: {}", sheet_path.display());

        // Render 1 full-resolution UHD (up to 8192) 1280x720 Inspect PNG!
        let inspect_slot = inspect_target.unwrap_or_else(|| selected[0].1.clone());
        let t_insp = Instant::now();
        let prev_cap = ctx
            .library
            .set_max_decode_mip_dim(Some(WEAPON_INSPECT_MAX_MIP_DIM));
        let (insp_visual, _insp_rep) = assemble_weapon_slot_visual(
            0,
            &inspect_slot,
            &mut ctx.defs,
            &mut ctx.space,
            &ctx.scene,
            &mut ctx.library,
            &mut renderer.base_cache,
        )
        .expect("assemble UHD inspect weapon");
        ctx.library.set_max_decode_mip_dim(prev_cap);
        let insp_mat0 = insp_visual.materials.first();
        eprintln!(
            "[W2 PROOF] UHD Inspect '{}' textures (cap={WEAPON_INSPECT_MAX_MIP_DIM}): diff={} nrm={} msk={} pat={}",
            inspect_slot.formatted_title(),
            tex_info(insp_mat0.and_then(|m| m.gpu_diffuse.as_ref())),
            tex_info(insp_mat0.and_then(|m| m.gpu_normal.as_ref())),
            tex_info(insp_mat0.and_then(|m| m.gpu_masks.as_ref())),
            tex_info(insp_mat0.and_then(|m| m.gpu_pattern.as_ref())),
        );
        let (insp_w, insp_h) = (1280u32, 720u32);
        let (insp_tex, _framing) = renderer
            .render_inspect_weapon_visual(
                &device,
                &queue,
                THUMB_TEXTURE_FORMAT,
                9001,
                ThumbKey::for_weapon(9001, &inspect_slot),
                &insp_visual,
                (insp_w, insp_h),
                InspectViewParams::default(),
            )
            .expect("render UHD inspect weapon");
        let insp_rgba = readback_rgba_texture(&device, &queue, &insp_tex, insp_w, insp_h);
        let insp_path = out_dir.join("w2_uhd_inspect_1280x720.png");
        std::fs::write(
            &insp_path,
            ow_assets::png::encode(insp_w, insp_h, &insp_rgba).expect("encode inspect png"),
        )
        .expect("write inspect png");
        eprintln!(
            "[W2 PROOF] wrote UHD inspect ({} ms): {} | native_bc_weapons={compressed_count}/{}",
            ow_core::fmt::fmt_f(t_insp.elapsed().as_secs_f64() * 1000.0, 1),
            insp_path.display(),
            selected.len()
        );

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu errors during W2 visual proof: {errs:?}");
        assert!(
            compressed_count > 0,
            "expected native BC1/BC3 compressed weapon textures"
        );
    }

    fn synthetic_weapon_slot(
        title: &str,
        family: WeaponFamily,
        body_part: &str,
        barrel_part: &str,
        skin: &str,
        rarity: &str,
    ) -> LoadoutSlot {
        let stats = WeaponStats::new(42.0, 0.25, Some(1.2), Some(4500.0));
        let mut gestalt = GestaltParts::default();
        gestalt.gestalt_def_path = Some(format!("Synthetic.{family:?}_GestaltDef"));
        gestalt.gestalt_fragments = vec![body_part.to_string(), barrel_part.to_string()];
        gestalt.skin_material_path = Some(skin.to_string());
        LoadoutSlot::new(title, "SynthCorp", family, rarity, 12, stats, gestalt)
    }

    #[test]
    fn lru_thumb_cache_hits_skip_rerender_and_evict_lru_deterministically() {
        assert_eq!(DEFAULT_THUMB_CACHE_CAPACITY, 128);
        assert_eq!(ThumbLruCache::<u32, u32>::new(0).capacity(), 1);

        let run_scenario = || {
            let mut cache: ThumbLruCache<ItemVisualSignature, usize> = ThumbLruCache::new(3);
            let mut render_calls = 0usize;

            let sigs: Vec<ItemVisualSignature> = (0..4)
                .map(|idx| {
                    let slot = synthetic_weapon_slot(
                        &format!("Synth Gun {idx}"),
                        WeaponFamily::Pistol,
                        &format!("Body_{idx}"),
                        "Barrel_Standard",
                        "Mat_Synth_Blue",
                        "Rare",
                    );
                    ItemVisualSignature::for_weapon(&slot)
                })
                .collect();

            // Cold inserts 0, 1, 2 -> 3 renders, 0 evictions.
            for (idx, sig) in sigs.iter().take(3).enumerate() {
                let val = *cache
                    .get_or_insert_with(sig.clone(), || -> Result<usize, ()> {
                        render_calls += 1;
                        Ok(idx + 100)
                    })
                    .expect("insert cold");
                assert_eq!(val, idx + 100);
            }
            assert_eq!(render_calls, 3);
            assert_eq!(cache.len(), 3);
            assert_eq!(cache.misses(), 3);
            assert_eq!(cache.hits(), 0);
            assert_eq!(cache.evictions(), 0);

            // Reopening menu / scrolling back over item 0 -> cache hit, 0 renders, promotes item 0 to MRU.
            let cached_0 = *cache
                .get_or_insert_with(sigs[0].clone(), || -> Result<usize, ()> {
                    render_calls += 1;
                    Ok(999)
                })
                .expect("cache hit");
            assert_eq!(cached_0, 100);
            assert_eq!(render_calls, 3, "LRU cache hit must skip re-rendering");
            assert_eq!(cache.hits(), 1);

            // Inserting item 3 past capacity 3 MUST evict item 1 (the true LRU, since item 0 was touched).
            let val3 = *cache
                .get_or_insert_with(sigs[3].clone(), || -> Result<usize, ()> {
                    render_calls += 1;
                    Ok(103)
                })
                .expect("insert 4th");
            assert_eq!(val3, 103);
            assert_eq!(render_calls, 4);
            assert_eq!(cache.len(), 3);
            assert_eq!(cache.evictions(), 1);
            assert!(cache.contains(&sigs[0]), "recently touched item 0 must survive");
            assert!(!cache.contains(&sigs[1]), "least-recently-used item 1 must be evicted");
            assert!(cache.contains(&sigs[2]));
            assert!(cache.contains(&sigs[3]));

            // Verify oldest-to-newest LRU rank order is exact: [2, 0, 3].
            assert_eq!(
                cache.lru_keys_oldest_first(),
                vec![sigs[2].clone(), sigs[0].clone(), sigs[3].clone()]
            );

            // Overwriting an existing key updates value & LRU order without causing an eviction.
            assert!(cache.insert(sigs[2].clone(), 202).is_none());
            assert_eq!(cache.evictions(), 1);
            assert_eq!(
                cache.lru_keys_oldest_first(),
                vec![sigs[0].clone(), sigs[3].clone(), sigs[2].clone()]
            );

            (
                cache.hits(),
                cache.misses(),
                cache.evictions(),
                cache.lru_keys_oldest_first(),
            )
        };

        // Determinism check: two independent runs produce identical metrics and eviction order.
        let run_a = run_scenario();
        let run_b = run_scenario();
        assert_eq!(run_a, run_b);
    }

    #[test]
    fn item_visual_signature_deduplicates_across_item_ids_and_separates_part_templates() {
        let base_slot = synthetic_weapon_slot(
            "Synth Carbine",
            WeaponFamily::AssaultRifle,
            "Body_Alpha",
            "Barrel_Long",
            "Skin_Steel",
            "Rare",
        );
        let reskinned_slot = synthetic_weapon_slot(
            "Synth Carbine Gold",
            WeaponFamily::AssaultRifle,
            "Body_Alpha",
            "Barrel_Long",
            "Skin_Gold",
            "Legendary",
        );
        let diff_barrel_slot = synthetic_weapon_slot(
            "Synth Carbine Stub",
            WeaponFamily::AssaultRifle,
            "Body_Alpha",
            "Barrel_Short",
            "Skin_Steel",
            "Rare",
        );

        // Two distinct item IDs (e.g. Vendor stock vs Backpack after purchase) share visual signature & template.
        let key_vendor = ThumbKey::for_weapon(1001, &base_slot);
        let key_backpack = ThumbKey::for_weapon(2002, &base_slot);
        assert_ne!(key_vendor, key_backpack);
        assert_eq!(key_vendor.visual_signature(), key_backpack.visual_signature());
        assert_eq!(key_vendor.part_template_key(), key_backpack.part_template_key());
        assert_eq!(
            key_vendor.visual_signature().fingerprint(),
            key_backpack.visual_signature().fingerprint()
        );

        // Different skin/rarity -> different visual signature, SAME chassis/part template!
        let sig_base = ItemVisualSignature::for_weapon(&base_slot);
        let sig_reskin = ItemVisualSignature::for_weapon(&reskinned_slot);
        assert_ne!(sig_base, sig_reskin);
        assert_eq!(sig_base.part_template_key(), sig_reskin.part_template_key());

        // Different barrel geometry -> different visual signature AND different part template!
        let sig_diff = ItemVisualSignature::for_weapon(&diff_barrel_slot);
        assert_ne!(sig_base, sig_diff);
        assert_ne!(sig_base.part_template_key(), sig_diff.part_template_key());

        // Gear items follow the same rules.
        let mut gear_a = GearVisualSpec {
            gestalt_def_path: Some("Synthetic.ShieldDef".to_string()),
            gestalt_mesh_path: Some("Synthetic.ShieldMesh".to_string()),
            gestalt_fragments: vec!["Body_A".to_string(), "Battery_B".to_string()],
            skeletal_mesh_path: None,
            material_path: Some("Synthetic.Mat_Blue".to_string()),
        };
        let mut gear_b = gear_a.clone();
        gear_b.material_path = Some("Synthetic.Mat_Orange".to_string());
        let g_key_1 = ThumbKey::for_gear_3d(50, GearSlotKind::Shield, &gear_a, [0.2, 0.6, 1.0]);
        let g_key_2 = ThumbKey::for_gear_3d(99, GearSlotKind::Shield, &gear_a, [0.2, 0.6, 1.0]);
        let g_key_3 = ThumbKey::for_gear_3d(100, GearSlotKind::Shield, &gear_b, [1.0, 0.6, 0.1]);
        assert_eq!(g_key_1.visual_signature(), g_key_2.visual_signature());
        assert_ne!(g_key_1.visual_signature(), g_key_3.visual_signature());
        assert_eq!(g_key_1.part_template_key(), g_key_3.part_template_key());
        gear_a.gestalt_fragments.push("Cap_C".to_string());
        let g_key_4 = ThumbKey::for_gear_3d(101, GearSlotKind::Shield, &gear_a, [0.2, 0.6, 1.0]);
        assert_ne!(g_key_1.part_template_key(), g_key_4.part_template_key());
    }

    #[test]
    fn part_template_cache_reuses_cpu_vertex_index_buffers_and_evicts_lru_cleanly() {
        let mut templates = PartTemplateCache::new(2);
        assert_eq!(templates.capacity(), 2);

        let slot_skin_a = synthetic_weapon_slot(
            "Synth Pistol Blue",
            WeaponFamily::Pistol,
            "Body_P1",
            "Barrel_P1",
            "Skin_Blue",
            "Rare",
        );
        let slot_skin_b = synthetic_weapon_slot(
            "Synth Pistol Orange",
            WeaponFamily::Pistol,
            "Body_P1",
            "Barrel_P1",
            "Skin_Orange",
            "Legendary",
        );
        let slot_smg = synthetic_weapon_slot(
            "Synth SMG",
            WeaponFamily::Smg,
            "Body_S1",
            "Barrel_S1",
            "Skin_Green",
            "Uncommon",
        );
        let slot_sniper = synthetic_weapon_slot(
            "Synth Sniper",
            WeaponFamily::SniperRifle,
            "Body_SN1",
            "Barrel_SN1",
            "Skin_Purple",
            "Epic",
        );

        let key_pistol_a = PartTemplateKey::for_weapon(&slot_skin_a);
        let key_pistol_b = PartTemplateKey::for_weapon(&slot_skin_b);
        assert_eq!(key_pistol_a, key_pistol_b);

        let mut assemblies = 0usize;
        let tpl_a = templates
            .get_or_assemble_with(key_pistol_a.clone(), || {
                assemblies += 1;
                let visual = synthetic_weapon_visual(WeaponFamily::Pistol, 26.0, 6.0, 18.0);
                AssembledPartTemplate::from_weapon_visual(key_pistol_a.clone(), &visual)
            })
            .expect("assemble pistol template");
        assert_eq!(assemblies, 1);
        assert!(tpl_a.vertex_count() > 0 && tpl_a.index_count() > 0 && tpl_a.triangle_count() > 0);

        // Second gun with identical chassis/parts but different skin/rarity reuses the EXACT same Arc buffer!
        let tpl_b = templates
            .get_or_assemble_with(key_pistol_b.clone(), || {
                assemblies += 1;
                let visual = synthetic_weapon_visual(WeaponFamily::Pistol, 26.0, 6.0, 18.0);
                AssembledPartTemplate::from_weapon_visual(key_pistol_b.clone(), &visual)
            })
            .expect("reuse pistol template");
        assert_eq!(assemblies, 1, "identical chassis/parts must skip re-assembly");
        assert!(
            Arc::ptr_eq(&tpl_a, &tpl_b),
            "cached part template must share CPU vertex/index buffers via Arc"
        );
        assert_eq!(templates.hits(), 1);
        assert_eq!(templates.misses(), 1);

        // Precomputed framing works for default (256x112) and custom (128x56) sizes without re-skinning.
        let (f_def, _) = tpl_b
            .framing_for_size(WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
            .expect("default framing");
        let (f_small, _) = tpl_b.framing_for_size(128, 56).expect("custom framing");
        assert!(f_def.view_proj.is_finite() && f_small.view_proj.is_finite());

        // Insert SMG (fills capacity 2), touch Pistol (so SMG becomes LRU), insert Sniper -> SMG evicted!
        let key_smg = PartTemplateKey::for_weapon(&slot_smg);
        let key_sniper = PartTemplateKey::for_weapon(&slot_sniper);
        let _ = templates
            .get_or_assemble_with(key_smg.clone(), || {
                assemblies += 1;
                let visual = synthetic_weapon_visual(WeaponFamily::Smg, 46.0, 8.0, 22.0);
                AssembledPartTemplate::from_weapon_visual(key_smg.clone(), &visual)
            })
            .expect("assemble smg");
        assert!(templates.get(&key_pistol_a).is_some());
        let _ = templates
            .get_or_assemble_with(key_sniper.clone(), || {
                assemblies += 1;
                let visual = synthetic_weapon_visual(WeaponFamily::SniperRifle, 118.0, 9.0, 24.0);
                AssembledPartTemplate::from_weapon_visual(key_sniper.clone(), &visual)
            })
            .expect("assemble sniper");

        assert_eq!(assemblies, 3);
        assert_eq!(templates.len(), 2);
        assert_eq!(templates.evictions(), 1);
        assert!(templates.contains(&key_pistol_a));
        assert!(!templates.contains(&key_smg), "LRU smg template must be evicted");
        assert!(templates.contains(&key_sniper));
    }

    #[test]
    fn render_batch_budgeted_prioritizes_selected_and_completes_39_item_backpack_without_drops_or_duplicates() {
        // 8 equipped slots + 39 backpack items = 47 unique items, plus deliberate duplicate requests.
        const EQUIPPED_COUNT: usize = 8;
        const BACKPACK_COUNT: usize = 39;
        const TOTAL_ITEMS: usize = EQUIPPED_COUNT + BACKPACK_COUNT;
        const SELECTED_INDEX: usize = EQUIPPED_COUNT + 27; // deep backpack item #27

        let families = [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];
        let signatures: Vec<ItemVisualSignature> = (0..TOTAL_ITEMS)
            .map(|i| {
                let slot = synthetic_weapon_slot(
                    &format!("Backpack Synth #{i}"),
                    families[i % families.len()],
                    &format!("Body_{i}"),
                    &format!("Barrel_{}", i % 7),
                    &format!("Skin_{}", i % 5),
                    "Rare",
                );
                ItemVisualSignature::for_weapon(&slot)
            })
            .collect();

        let mut requests: Vec<ThumbnailBatchRequest<ItemVisualSignature>> = Vec::new();
        for (i, sig) in signatures.iter().enumerate() {
            let prio = if i == SELECTED_INDEX {
                ThumbnailPriority::Selected
            } else if i < EQUIPPED_COUNT {
                ThumbnailPriority::VisibleEquipped
            } else if i < EQUIPPED_COUNT + 12 {
                ThumbnailPriority::Visible
            } else {
                ThumbnailPriority::Prefetch
            };
            requests.push(ThumbnailBatchRequest::new(sig.clone(), prio, i));
        }
        // Inject lower-priority duplicates for the selected item and equipped slot #0 to prove deduplication
        // keeps the highest priority and never double-renders.
        requests.push(ThumbnailBatchRequest::visible(
            signatures[SELECTED_INDEX].clone(),
            999,
        ));
        requests.push(ThumbnailBatchRequest::prefetch(signatures[0].clone(), 998));
        requests.push(ThumbnailBatchRequest::prefetch(signatures[10].clone(), 997));

        let mut cache: ThumbLruCache<ItemVisualSignature, usize> =
            ThumbLruCache::default(); // default cap 128 >= 47
        let mut budget = ThumbnailRenderBudget::new(2);
        let mut render_order: Vec<ItemVisualSignature> = Vec::new();
        let mut render_counts: BTreeMap<ItemVisualSignature, usize> = BTreeMap::new();
        let mut ticks = 0usize;

        loop {
            budget.reset_frame();
            let report = render_batch_budgeted(&mut cache, &mut budget, &requests, |sig| -> Result<usize, ()> {
                render_order.push(sig.clone());
                let count = render_counts.entry(sig.clone()).or_insert(0);
                *count += 1;
                Ok(*count)
            });
            ticks += 1;

            assert_eq!(report.total_requests, TOTAL_ITEMS);
            assert_eq!(report.deduplicated, 3);
            assert_eq!(report.failed_this_frame, 0);
            assert!(
                report.rendered_this_frame <= budget.max_renders_per_frame(),
                "tick {ticks} exceeded per-frame render budget: {}",
                report.rendered_this_frame
            );
            if ticks == 1 {
                assert_eq!(report.rendered_this_frame, 2);
                assert_eq!(report.deferred_remaining, TOTAL_ITEMS - 2);
                assert_eq!(
                    render_order[0], signatures[SELECTED_INDEX],
                    "selected deep backpack item MUST render first on frame 1"
                );
                assert_eq!(
                    render_order[1], signatures[0],
                    "first equipped item must render second on frame 1"
                );
            }
            if report.is_complete() {
                break;
            }
            assert!(ticks <= TOTAL_ITEMS, "budgeted stream failed to terminate");
        }

        // Exact frame count: ceil(47 / 2) = 24 ticks, zero drops, zero duplicates!
        assert_eq!(ticks, TOTAL_ITEMS.div_ceil(2));
        assert_eq!(render_order.len(), TOTAL_ITEMS);
        assert_eq!(render_counts.len(), TOTAL_ITEMS);
        assert_eq!(cache.len(), TOTAL_ITEMS);
        assert_eq!(cache.evictions(), 0);
        for (i, sig) in signatures.iter().enumerate() {
            assert_eq!(
                render_counts.get(sig).copied(),
                Some(1),
                "item #{i} must be rendered exactly once (zero drops, zero duplicates)"
            );
            assert!(cache.contains(sig));
        }

        // Verify strict priority ordering: Selected -> VisibleEquipped (0..8) -> Visible (8..20) -> Prefetch (20..47).
        assert_eq!(render_order[0], signatures[SELECTED_INDEX]);
        for i in 0..EQUIPPED_COUNT {
            assert_eq!(render_order[1 + i], signatures[i]);
        }
        for i in 0..12 {
            assert_eq!(render_order[1 + EQUIPPED_COUNT + i], signatures[EQUIPPED_COUNT + i]);
        }

        // Reopening Inventory/Vendor: full 47-item batch finishes in 1 tick with 47 cache hits and 0 GPU renders!
        budget.reset_frame();
        let mut reopen_renders = 0usize;
        let reopen_report = render_batch_budgeted(&mut cache, &mut budget, &requests, |_| -> Result<usize, ()> {
            reopen_renders += 1;
            Ok(1)
        });
        assert!(reopen_report.is_complete());
        assert_eq!(reopen_report.cache_hits, TOTAL_ITEMS);
        assert_eq!(reopen_report.rendered_this_frame, 0);
        assert_eq!(reopen_report.deferred_remaining, 0);
        assert_eq!(reopen_renders, 0, "reopened menu must incur 0 re-renders");
    }

    #[test]
    fn thumbnail_render_budget_handles_zero_first_open_cap_and_cpu_fallback_cap() {
        let mut cache: ThumbLruCache<u32, u32> = ThumbLruCache::new(16);
        cache.insert(10, 100); // pre-warmed equipped weapon

        let reqs = vec![
            ThumbnailBatchRequest::visible_equipped(10, 0),
            ThumbnailBatchRequest::selected(20, 1),
            ThumbnailBatchRequest::visible(30, 2),
        ];

        // First-open frame with 0 render budget serves cached hits and defers all uncached items cleanly.
        let mut budget = ThumbnailRenderBudget::new(0).with_cpu_fallback_cap(2);
        let mut calls = 0usize;
        let rep = render_batch_budgeted(&mut cache, &mut budget, &reqs, |k| -> Result<u32, ()> {
            calls += 1;
            Ok(*k * 10)
        });
        assert_eq!(calls, 0);
        assert_eq!(rep.cache_hits, 1);
        assert_eq!(rep.rendered_this_frame, 0);
        assert_eq!(rep.deferred_remaining, 2);
        assert!(!rep.is_complete());

        // CPU fallback cap enforces max_cpu_fallbacks_per_frame and resets cleanly per frame.
        assert!(budget.try_consume_fallback());
        assert!(budget.try_consume_fallback());
        assert!(!budget.try_consume_fallback());
        assert_eq!(budget.cpu_fallbacks_used(), 2);
        budget.reset_frame();
        assert_eq!(budget.cpu_fallbacks_used(), 0);
        assert!(budget.can_rasterize_fallback());
    }

    #[test]
    #[ignore = "requires GPU adapter"]
    fn gpu_renderer_reuses_scratch_targets_staging_buffers_and_signature_dedup() {
        let Some((device, queue, errors)) = headless_gpu() else {
            return;
        };

        let mut renderer = WeaponThumbRenderer::new(&device);
        assert_eq!(renderer.scratch_target_allocations(), 2);
        assert_eq!(renderer.staging_buffer_allocations(), 0);

        let pistol = synthetic_weapon_visual(WeaponFamily::Pistol, 26.0, 6.0, 18.0);
        let rifle = synthetic_weapon_visual(WeaponFamily::AssaultRifle, 82.0, 9.0, 26.0);

        // 1. Default 256x112 RGBA render reuses pre-allocated weapon scratch target + allocates ONE staging buffer.
        let rgba1 = renderer
            .render_weapon_visual_rgba(&device, &queue, &pistol, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
            .expect("weapon rgba 1");
        assert_eq!(rgba1.len(), (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT * 4) as usize);
        assert_eq!(renderer.scratch_target_allocations(), 2);
        assert_eq!(renderer.staging_buffer_allocations(), 1);

        let rgba2 = renderer
            .render_weapon_visual_rgba(&device, &queue, &rifle, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
            .expect("weapon rgba 2");
        assert_eq!(rgba2.len(), (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT * 4) as usize);
        assert_eq!(
            renderer.scratch_target_allocations(),
            2,
            "second 256x112 render must allocate 0 new scratch targets"
        );
        assert_eq!(
            renderer.staging_buffer_allocations(),
            1,
            "second 256x112 render must reuse staging readback buffer"
        );

        // 2. Custom (128, 56) size allocates scratch + staging ONCE across multiple thumbnails.
        let _ = renderer
            .render_weapon_visual_rgba(&device, &queue, &pistol, 128, 56)
            .expect("custom 128x56 #1");
        let _ = renderer
            .render_weapon_visual_rgba(&device, &queue, &rifle, 128, 56)
            .expect("custom 128x56 #2");
        assert_eq!(renderer.scratch_target_allocations(), 3);
        assert_eq!(renderer.staging_buffer_allocations(), 2);

        // 3. Cached AssembledPartTemplate renders cleanly without re-skinning framing.
        let slot_a = synthetic_weapon_slot(
            "Synth GPU Rifle",
            WeaponFamily::AssaultRifle,
            "Body_GPU",
            "Barrel_GPU",
            "Skin_GPU",
            "Rare",
        );
        let tpl = renderer
            .part_template_cache_mut()
            .get_or_insert_weapon_visual(&slot_a, &rifle)
            .expect("cache template");
        let tex_from_tpl = renderer
            .render_from_part_template(&device, &queue, &tpl, &rifle.materials)
            .expect("render from template");
        let tpl_rgba = renderer
            .readback_texture_rgba(&device, &queue, &tex_from_tpl, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
            .expect("readback template thumb");
        assert!(
            tpl_rgba.chunks_exact(4).any(|p| p[3] >= 200),
            "template-rendered thumbnail must contain opaque weapon pixels"
        );
        assert_eq!(renderer.staging_buffer_allocations(), 2);

        // 4. Visual-signature deduplication across distinct item_ids skips GPU render on the second item_id!
        let mut cache = InventoryThumbCache::new(16);
        cache.begin_frame(4);
        let mut gpu_renders = 0usize;
        assert!(
            cache
                .get_or_render_weapon_with(&device, &queue, 10, &slot_a, |_| {
                    gpu_renders += 1;
                    renderer.render_from_part_template(&device, &queue, &tpl, &rifle.materials)
                })
                .is_some()
        );
        assert_eq!(gpu_renders, 1);
        assert_eq!(cache.signature_dedup_hits(), 0);

        // Same visual slot under a new item_id (e.g. bought from Vendor into Backpack) -> 0 GPU renders!
        assert!(
            cache
                .get_or_render_weapon_with(&device, &queue, 20, &slot_a, |_| {
                    gpu_renders += 1;
                    renderer.render_from_part_template(&device, &queue, &tpl, &rifle.materials)
                })
                .is_some()
        );
        assert_eq!(gpu_renders, 1, "identical visual signature must skip GPU re-render");
        assert_eq!(cache.signature_dedup_hits(), 1);
        assert!(cache.contains_weapon_by_id(20, &slot_a));

        let errs = errors.lock().expect("errors");
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
    }
}
