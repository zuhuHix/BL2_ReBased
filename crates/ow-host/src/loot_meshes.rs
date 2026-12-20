//! GPU-skinned 3D world loot container renderer (`LootContainerMeshLayer`) for cooked Borderlands 2
//! `PopulationOpportunityPoint` lootables (`Skel_BullymongPile`, `Skel_CardboardBox`,
//! `Skel_CashBox`, `Skel_DahlChest_Ammo`, `Skel_Dumpster`, `Skel_HyperionAmmoLocker`,
//! `Skel_HyperionChest`, `Skel_Hyperion_Misc2`, `Skel_HyperionMiscLocker`, `Skel_Mailbox`,
//! `Skel_StorageLocker`, `Skel_StrongBox`, `Skel_Toilet`, `Skel_TreasureChest`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Reuses [`crate::anim::gpu::SkinnedMesh`],
//! [`crate::anim::gpu::SkinnedSharedPipelines`], [`ow_assets::skeletal_lods::lod0_to_skeletal_mesh`],
//! [`ow_assets::story_cast::extract_material_diffuses_for_skeletal_mesh_from_packages`], and
//! [`ow_assets::anim_seq::load_anim_set`] with zero new dependencies. Distance culling, per-frame
//! instance cap, fallback tints, and opening animation selection are **UNVERIFIED** host heuristics.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ow_assets::anim_seq::load_anim_set;
use ow_assets::animation::BoundClip;
use ow_assets::gestalt_mesh::AssembledGestaltMesh;
use ow_assets::mesh::read_mesh;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{
    NativeSkeletalMesh, SkeletalSocket, bind_sequence_by_bone_name, lod0_to_skeletal_mesh,
};
use ow_assets::story_cast::{
    align_root_track_to_bind_convention, extract_material_diffuses_for_skeletal_mesh_from_packages,
    extract_material_normals_for_skeletal_mesh_from_packages,
};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::{DetMap, DetSet};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropValue};

use crate::anim::gpu::{
    DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH, MAX_BONES, SkinnedMaterialInput,
    SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines, bind_normals, socket_world_affine,
};
use crate::anim::math as anim_math;
use crate::anim::pose::{Local, Pose, Skeleton, Wrap};
use crate::anim::skin::{skin as cpu_skin, skin_matrices};
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::gear_visuals::{
    AMMO_PICKUP_DIFFUSE_TEXTURE, CASH_PICKUP_FALLBACK_MESH, CASH_PICKUP_MESH,
    ERIDIUM_PICKUP_DIFFUSE_TEXTURE, GearVisualSpec, HEALTH_VIAL_DIFFUSE_TEXTURE,
    native_skeletal_to_assembled, static_mesh_to_assembled,
};
use crate::interact::{LootContainerKind, LootContainerMeshHint, LootContainerTransformUpdate};
use crate::loadout::{LoadoutSlot, WeaponFamily};
use crate::loot::{LootBeamVisual, LootPickup3dKind, LootPickup3dVisual};
use crate::material::{
    SWITCH_DOME_GREEN_EMISSIVE, SWITCH_DOME_RED_EMISSIVE, cap_texture_asset_mips,
    decode_mic_static_parameters,
};
use crate::play::{GearSlotBuilder, WeaponSlotBuilder};
use crate::render::{DEPTH_FORMAT, FRONT_FACE, Lighting};
use crate::story_actors::{
    STORY_ACTOR_INK_STRENGTH, STORY_ACTOR_RIM_STRENGTH, STORY_ACTOR_SPECULAR_INTENSITY,
    STORY_ACTOR_SPECULAR_POWER, rgba_to_gpu_texture, story_actor_world_matrix,
};
use crate::viewmodel::WeaponVisualSlot;

/// Maximum loot containers drawn in one frame (bounds GPU memory and draw calls; **UNVERIFIED**).
pub const MAX_VISIBLE_LOOT_CONTAINERS: usize = 64;
/// Maximum distance from the camera eye (uu) at which loot container meshes render (**UNVERIFIED**).
pub const MAX_LOOT_CONTAINER_DRAW_DIST_UU: f32 = 6_500.0;
/// Maximum texture dimension uploaded for world loot containers so 1024x1024 textures such as
/// `BullymongPile_Dif`, weapon chests, and lockers stay crisp up close (**UNVERIFIED**).
pub const LOOT_CONTAINER_MIP_CAP: u32 = 512;
/// Comic ink contour strength for `Skel_BullymongPile` (`0.0` so internal polygon facet creases
/// never render wireframe black lines; `BullymongPile_Dif.R` carries the hand-drawn ink lines and
/// `postprocess.rs` supplies the full-screen silhouette outline; **UNVERIFIED** host stylized shading).
pub const BULLYMONG_PILE_INK_STRENGTH: f32 = 0.0;
/// Subtle arctic rim lighting strength for `Skel_BullymongPile` (**UNVERIFIED** host stylized shading).
pub const BULLYMONG_PILE_RIM_STRENGTH: f32 = 0.25;
/// Subtle frosty specular intensity for `Skel_BullymongPile` (**UNVERIFIED** host stylized shading).
pub const BULLYMONG_PILE_SPECULAR_INTENSITY: f32 = 0.22;

/// Maximum world loot pickups drawn in one frame (bounds GPU memory and draw calls; **UNVERIFIED**).
pub const MAX_VISIBLE_WORLD_PICKUPS: usize = 64;
/// Maximum distance from the camera eye (uu) at which 3D world pickup meshes render (**UNVERIFIED**).
pub const MAX_WORLD_PICKUP_DRAW_DIST_UU: f32 = 3_500.0;
/// Maximum texture dimension uploaded for 3D world pickup meshes (**UNVERIFIED**).
pub const WORLD_PICKUP_MIP_CAP: u32 = 256;

/// Opening-progress threshold at which a mechanical loot container's status indicator flips from
/// closed/lootable green (`< 0.05`) to opened red (`>= 0.05`; **UNVERIFIED** host calibration).
pub const LOOT_CONTAINER_LED_OPEN_THRESHOLD: f32 = 0.05;
/// HDR linear BL2 emerald-green emissive drive for closed/lootable mechanical container LEDs
/// (reuses [`SWITCH_DOME_GREEN_EMISSIVE`]; **UNVERIFIED** host calibration).
pub const LOOT_CONTAINER_LED_GREEN_EMISSIVE: [f32; 3] = SWITCH_DOME_GREEN_EMISSIVE;
/// HDR linear BL2 crimson-red emissive drive for opened mechanical container LEDs
/// (reuses [`SWITCH_DOME_RED_EMISSIVE`]; **UNVERIFIED** host calibration).
pub const LOOT_CONTAINER_LED_RED_EMISSIVE: [f32; 3] = SWITCH_DOME_RED_EMISSIVE;
/// Dark anodized gunmetal bezel colour framing bounds-fallback LED indicators (**UNVERIFIED**).
const LOOT_LED_BEZEL_COLOR: [f32; 3] = [0.045, 0.050, 0.058];
/// Dark matte mechanical interior cavity liner colour drawn inside opened chests/ammo crates so
/// looking into the tub never exposes underside gaps or floor bleed (**UNVERIFIED**).
const LOOT_CAVITY_BACKING_COLOR: [f32; 3] = [0.020, 0.022, 0.026];
/// Maximum distinct bone-tracked LED indicator quads emitted per mechanical container.
const MAX_LED_INDICATORS_PER_CONTAINER: usize = 2;
/// Normal outward standoff (uu) preventing LED indicator quads from z-fighting with container faces.
const LOOT_LED_SURFACE_OFFSET_UU: f32 = 0.40;
/// Lowest bind/animated Z dip (uu) treated as an unintended flat-bottom floor clip rather than an
/// intentional buried skirt/post (such as `BullymongPile`, `Mailbox`, or `HyperionSmallBox`;
/// **UNVERIFIED** host grounding heuristic).
const CONTAINER_GROUND_DIP_MIN_Z_UU: f32 = -1.5;
/// Small upward floor clearance (uu) applied to flat-bottomed containers resting at `z <= 0.05`
/// to prevent coplanar floor z-fighting (**UNVERIFIED** host grounding heuristic).
const CONTAINER_FLOOR_CLEARANCE_UU: f32 = 0.15;
/// Hard ceiling on per-container floor-clearance lift (uu; **UNVERIFIED**).
const CONTAINER_MAX_GROUND_LIFT_UU: f32 = 2.0;

/// Interactive status-LED colour state for a mechanical loot container (**UNVERIFIED** host
/// visual stand-in calibrated to BL2's closed-green / opened-red latch indicators).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LootContainerLedState {
    /// Container is closed / lootable (`open_progress < 0.05`).
    ClosedGreen,
    /// Container is opening or opened (`open_progress >= 0.05`).
    OpenedRed,
}

impl LootContainerLedState {
    /// Linear HDR RGB emissive glow for this status-LED state (**UNVERIFIED** calibration).
    pub const fn emissive_rgb(self) -> [f32; 3] {
        match self {
            Self::ClosedGreen => LOOT_CONTAINER_LED_GREEN_EMISSIVE,
            Self::OpenedRed => LOOT_CONTAINER_LED_RED_EMISSIVE,
        }
    }

    /// Returns `true` once the container has entered the opened/red state.
    pub const fn is_opened(self) -> bool {
        matches!(self, Self::OpenedRed)
    }
}

/// Sanitizes an opening progress value into `[0.0, 1.0]`, treating non-finite inputs as closed
/// (`0.0`).
pub fn sanitize_open_fraction(open_progress: f32) -> f32 {
    if open_progress.is_finite() {
        open_progress.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Evaluates the green/red status-LED state from container opening progress (`0.0..=1.0`).
pub fn loot_container_led_state(open_progress: f32) -> LootContainerLedState {
    if sanitize_open_fraction(open_progress) >= LOOT_CONTAINER_LED_OPEN_THRESHOLD {
        LootContainerLedState::OpenedRed
    } else {
        LootContainerLedState::ClosedGreen
    }
}

/// Returns `true` when `hint` represents an interactive mechanical loot container that carries a
/// green/red status indicator light in Borderlands 2 (excluding organic/trash/non-powered props
/// such as `BullymongPile`, `Toilet`, `CardboardBox`, and `Dumpster`; **UNVERIFIED**).
pub const fn loot_container_hint_supports_status_led(hint: LootContainerMeshHint) -> bool {
    match hint {
        LootContainerMeshHint::HyperionChest
        | LootContainerMeshHint::TreasureChest
        | LootContainerMeshHint::DahlAmmo
        | LootContainerMeshHint::HyperionAmmo
        | LootContainerMeshHint::HyperionMinibox
        | LootContainerMeshHint::HyperionSmallBox
        | LootContainerMeshHint::StorageLocker
        | LootContainerMeshHint::StrongBox
        | LootContainerMeshHint::CashBox
        | LootContainerMeshHint::Mailbox => true,
        LootContainerMeshHint::BullymongPile
        | LootContainerMeshHint::Toilet
        | LootContainerMeshHint::CardboardBox
        | LootContainerMeshHint::Dumpster => false,
    }
}

/// Returns `true` when a container identified by `(hint, kind)` should display a green/red
/// mechanical status LED (excludes all `TrashPile` / organic / non-powered containers;
/// **UNVERIFIED**).
pub const fn loot_container_supports_status_led(
    hint: LootContainerMeshHint,
    kind: LootContainerKind,
) -> bool {
    !matches!(kind, LootContainerKind::TrashPile) && loot_container_hint_supports_status_led(hint)
}

/// Classifies an arbitrary container mesh/actor name as mechanical (gets green/red status LED) vs
/// organic/non-powered (no LED: piles, skag/bullymong/ice/trash piles, toilets, cardboard,
/// dumpsters; **UNVERIFIED** host classifier).
pub fn loot_container_name_supports_status_led(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const NON_MECHANICAL: [&str; 12] = [
        "pile",
        "skag",
        "bullymong",
        "stalker",
        "ice",
        "bone",
        "trash",
        "scrap",
        "junk",
        "toilet",
        "cardboard",
        "dumpster",
    ];
    if NON_MECHANICAL.iter().any(|kw| lower.contains(kw)) {
        return false;
    }
    const MECHANICAL: [&str; 17] = [
        "chest",
        "ammo",
        "locker",
        "strongbox",
        "cashbox",
        "moneybox",
        "safe",
        "minibox",
        "smallbox",
        "hyperion_misc",
        "cooler",
        "fridge",
        "washing",
        "laundry",
        "mailbox",
        "dahlchest",
        "lockbox",
    ];
    MECHANICAL.iter().any(|kw| lower.contains(kw))
}

/// Returns `true` for hollow top-opening weapon chests, ammo crates, and lockboxes that benefit
/// from a dark matte interior cavity backing plate when opened so underside floor gaps never
/// bleed through (**UNVERIFIED** host polish).
pub const fn loot_container_supports_cavity_backing(hint: LootContainerMeshHint) -> bool {
    matches!(
        hint,
        LootContainerMeshHint::HyperionChest
            | LootContainerMeshHint::TreasureChest
            | LootContainerMeshHint::DahlAmmo
            | LootContainerMeshHint::HyperionAmmo
            | LootContainerMeshHint::HyperionMinibox
            | LootContainerMeshHint::CashBox
            | LootContainerMeshHint::StrongBox
    )
}

/// Axis-aligned local bind-pose bounding box (uu) for a loot container skeletal mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootLocalAabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl LootLocalAabb {
    pub fn center(&self) -> [f32; 3] {
        [
            0.5 * (self.min[0] + self.max[0]),
            0.5 * (self.min[1] + self.max[1]),
            0.5 * (self.min[2] + self.max[2]),
        ]
    }

    pub fn extents(&self) -> [f32; 3] {
        [
            (self.max[0] - self.min[0]).max(0.0),
            (self.max[1] - self.min[1]).max(0.0),
            (self.max[2] - self.min[2]).max(0.0),
        ]
    }

    pub fn is_finite(&self) -> bool {
        self.min.iter().all(|c| c.is_finite())
            && self.max.iter().all(|c| c.is_finite())
            && self.min[0] <= self.max[0]
            && self.min[1] <= self.max[1]
            && self.min[2] <= self.max[2]
    }

    pub fn contains_with_margin(&self, p: [f32; 3], margin: f32) -> bool {
        if !p.iter().all(|c| c.is_finite()) || !margin.is_finite() || margin < 0.0 {
            return false;
        }
        p[0] >= self.min[0] - margin
            && p[0] <= self.max[0] + margin
            && p[1] >= self.min[1] - margin
            && p[1] <= self.max[1] + margin
            && p[2] >= self.min[2] - margin
            && p[2] <= self.max[2] + margin
    }
}

/// Computes the finite bind-pose local AABB for `mesh`.
pub fn mesh_local_aabb(mesh: &SkeletalMesh) -> Option<LootLocalAabb> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for v in &mesh.vertices {
        if v.position.iter().all(|c| c.is_finite()) {
            any = true;
            for k in 0..3 {
                min[k] = min[k].min(v.position[k]);
                max[k] = max[k].max(v.position[k]);
            }
        }
    }
    if !any {
        return None;
    }
    let aabb = LootLocalAabb { min, max };
    aabb.is_finite().then_some(aabb)
}

/// Bone-tracked local placement for one mechanical loot container status-LED indicator quad
/// (derived from cooked `p_emissive` / `chan_EmissiveMask` triangles when available, else tightly
/// fitted to the container's local front-latch AABB face; **UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootLedIndicatorSpec {
    pub bone_idx: usize,
    pub local_center: [f32; 3],
    pub local_normal: [f32; 3],
    pub local_tangent_u: [f32; 3],
    pub local_tangent_v: [f32; 3],
    pub half_u: f32,
    pub half_v: f32,
    /// When `true`, renders a dark gunmetal bezel slightly behind the glowing lens (used for
    /// bounds-derived fallback LEDs where no cooked diffuse housing surrounds the indicator).
    pub draw_bezel: bool,
}

impl LootLedIndicatorSpec {
    /// Checks that the indicator frame, extents, and position are finite and tightly bounded to
    /// `aabb` (within the outward surface standoff margin).
    pub fn is_finite_and_bounded(&self, aabb: &LootLocalAabb) -> bool {
        let vec_ok = |v: [f32; 3]| {
            v.iter().all(|c| c.is_finite()) && {
                let len = sqrt_f64(
                    f64::from(v[0]) * f64::from(v[0])
                        + f64::from(v[1]) * f64::from(v[1])
                        + f64::from(v[2]) * f64::from(v[2]),
                );
                (len - 1.0).abs() < 1e-3
            }
        };
        self.local_center.iter().all(|c| c.is_finite())
            && vec_ok(self.local_normal)
            && vec_ok(self.local_tangent_u)
            && vec_ok(self.local_tangent_v)
            && self.half_u.is_finite()
            && self.half_u > 0.0
            && self.half_v.is_finite()
            && self.half_v > 0.0
            && aabb.contains_with_margin(self.local_center, 3.5)
    }
}

/// Dark matte interior cavity backing plate inset strictly inside the root tub of a weapon chest
/// or hollow crate, rendered once `open_fraction >= 0.05` to eliminate underside floor gaps and
/// sky/terrain bleed (**UNVERIFIED** host polish).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootCavityBackingSpec {
    pub bone_idx: usize,
    pub center: [f32; 3],
    pub half_x: f32,
    pub half_y: f32,
}

impl LootCavityBackingSpec {
    /// Checks that all four corners of the cavity plate are finite and lie strictly inside `aabb`.
    pub fn is_finite_and_inside(&self, aabb: &LootLocalAabb) -> bool {
        if !self.center.iter().all(|c| c.is_finite())
            || !(self.half_x.is_finite() && self.half_x > 0.0)
            || !(self.half_y.is_finite() && self.half_y > 0.0)
        {
            return false;
        }
        let x0 = self.center[0] - self.half_x;
        let x1 = self.center[0] + self.half_x;
        let y0 = self.center[1] - self.half_y;
        let y1 = self.center[1] + self.half_y;
        let z = self.center[2];
        x0 >= aabb.min[0]
            && x1 <= aabb.max[0]
            && y0 >= aabb.min[1]
            && y1 <= aabb.max[1]
            && z >= aabb.min[2]
            && z <= aabb.max[2]
    }
}

/// CPU-decoded loot container mesh + cooked normals + diffuse/normal/emissive slot textures +
/// cooked `SkeletalMeshSocket` table + optional opening animation clip.
#[derive(Debug, Clone)]
pub struct LoadedLootContainerTemplate {
    pub hint: LootContainerMeshHint,
    pub mesh: SkeletalMesh,
    /// Cooked smooth tangent-basis Z vertex normals parallel to `mesh.vertices` (falls back to
    /// [`bind_normals`] when empty or length-mismatched).
    pub normals: Vec<[f32; 3]>,
    pub material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    pub material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Cooked per-material-slot single-channel emissive mask RGBA buffers decoded from
    /// `MaterialInstanceConstant` `p_emissive` + `chan_EmissiveMask` when `sw_Emissive` is enabled
    /// (empty or `None` slots fall back cleanly to bounds-fitted LED indicators; **UNVERIFIED**).
    pub material_emissives: Vec<Option<(u32, u32, Vec<u8>)>>,
    /// Cooked `SkeletalMeshSocket` attachments decoded from the container `SkeletalMesh` export
    /// (`Ammo1`, `Gun1`, `Shield`, `Grenade`, etc.).
    pub sockets: Vec<SkeletalSocket>,
    pub open_clip: Option<(BoundClip, f32)>,
}

impl LoadedLootContainerTemplate {
    /// Exact cooked `Open` `AnimSequence` clip duration in seconds, falling back to
    /// [`LootContainerMeshHint::open_duration_s`] when no `Open` clip was decoded.
    pub fn open_duration_secs(&self) -> f32 {
        self.open_clip
            .as_ref()
            .map(|(_, d)| *d)
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or_else(|| self.hint.open_duration_s())
    }
}

/// Complete map-scoped table of decoded loot container skeletal templates.
pub type LoadedLootContainerTemplates = DetMap<LootContainerMeshHint, LoadedLootContainerTemplate>;

/// Background handle delivering [`LoadedLootContainerTemplates`] once decoded off the main thread.
pub struct LootContainerMeshLoadHandle {
    rx: mpsc::Receiver<LoadedLootContainerTemplates>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl LootContainerMeshLoadHandle {
    /// Spawns a background worker decoding all available lootable `SkeletalMesh` + `AnimSet` assets
    /// from `map_pkg_paths` inside `cooked_dir`.
    pub fn spawn(cooked_dir: PathBuf, map_pkg_paths: Vec<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("ow-loot-meshes".into())
            .spawn(move || {
                let loaded = load_loot_container_templates(&cooked_dir, &map_pkg_paths);
                let _ = tx.send(loaded);
            })
            .ok();
        Self { rx, join }
    }

    /// Non-blocking poll for completed template decode.
    pub fn try_take(&mut self) -> Option<LoadedLootContainerTemplates> {
        match self.rx.try_recv() {
            Ok(loaded) => {
                if let Some(j) = self.join.take() {
                    let _ = j.join();
                }
                Some(loaded)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(j) = self.join.take() {
                    let _ = j.join();
                }
                Some(DetMap::new())
            }
        }
    }

    /// Returns `true` while the background decode worker is still running.
    pub fn is_pending(&self) -> bool {
        self.join.is_some()
    }
}

impl Drop for LootContainerMeshLoadHandle {
    fn drop(&mut self) {
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Decodes all available [`LootContainerMeshHint`] `SkeletalMesh`es, material diffuse textures, and
/// opening `AnimSequence` clips from `map_pkg_paths`.
pub fn load_loot_container_templates(
    cooked_dir: &Path,
    map_pkg_paths: &[PathBuf],
) -> LoadedLootContainerTemplates {
    let mut pkgs: Vec<Arc<Package>> = Vec::with_capacity(map_pkg_paths.len());
    for p in map_pkg_paths {
        if p.is_file()
            && let Ok(pkg) = Package::load(p)
        {
            pkgs.push(pkg);
        }
    }
    if pkgs.is_empty() {
        return DetMap::new();
    }
    let pkg_refs: Vec<&Package> = pkgs.iter().map(Arc::as_ref).collect();
    load_loot_container_templates_from_packages(&pkg_refs, Some(cooked_dir))
}

/// Package-slice entry point for [`load_loot_container_templates`] (used by tests as well).
pub fn load_loot_container_templates_from_packages(
    pkgs: &[&Package],
    tfc_dir: Option<&Path>,
) -> LoadedLootContainerTemplates {
    let mut out = DetMap::new();
    for &hint in LootContainerMeshHint::ALL {
        let Some((pkg_idx, exp)) = find_skeletal_mesh_by_leaves(pkgs, hint.skeletal_mesh_leaves()) else {
            continue;
        };
        let Ok(native_mesh) = lod0_to_skeletal_mesh(pkgs[pkg_idx], exp) else {
            continue;
        };
        if native_mesh.mesh.bones.is_empty()
            || native_mesh.mesh.bones.len() > MAX_BONES
            || native_mesh.mesh.vertices.is_empty()
            || native_mesh.mesh.indices.is_empty()
        {
            continue;
        }
        let material_diffuses = extract_material_diffuses_for_skeletal_mesh_from_packages(
            pkgs,
            &native_mesh,
            &[],
            tfc_dir,
        );
        let material_normals = extract_material_normals_for_skeletal_mesh_from_packages(
            pkgs,
            &native_mesh,
            &[],
            tfc_dir,
        );
        let material_emissives = if loot_container_hint_supports_status_led(hint) {
            extract_material_emissives_for_skeletal_mesh_from_packages(pkgs, &native_mesh, tfc_dir)
        } else {
            vec![None; native_mesh.material_paths.len()]
        };
        let open_clip = find_open_clip(pkgs, &native_mesh.mesh, hint.anim_set_leaves());
        out.insert(
            hint,
            LoadedLootContainerTemplate {
                hint,
                mesh: native_mesh.mesh,
                normals: native_mesh.normals,
                material_diffuses,
                material_normals,
                material_emissives,
                sockets: native_mesh.sockets,
                open_clip,
            },
        );
    }
    out
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let entry = pkg.object(exp).ok()?;
    if entry.class == 0 {
        return None;
    }
    let cls = pkg.path_of(entry.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

fn find_skeletal_mesh_by_leaves(pkgs: &[&Package], leaves: &[&str]) -> Option<(usize, i32)> {
    for &leaf in leaves {
        for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if export_class_leaf(pkg, exp).as_deref() != Some("SkeletalMesh") {
                    continue;
                }
                if let Ok(path) = pkg.path_of(exp)
                    && path
                        .rsplit('.')
                        .next()
                        .is_some_and(|l| l.eq_ignore_ascii_case(leaf))
                {
                    return Some((pkg_idx, exp));
                }
            }
        }
    }
    None
}

fn find_open_clip(
    pkgs: &[&Package],
    mesh: &SkeletalMesh,
    anim_set_leaves: &[&str],
) -> Option<(BoundClip, f32)> {
    for &leaf in anim_set_leaves {
        for &pkg in pkgs {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if export_class_leaf(pkg, exp).as_deref() != Some("AnimSet") {
                    continue;
                }
                let Ok(path) = pkg.path_of(exp) else { continue };
                if !path
                    .rsplit('.')
                    .next()
                    .is_some_and(|l| l.eq_ignore_ascii_case(leaf))
                {
                    continue;
                }
                let Ok(anim_set) = load_anim_set(pkg, &path) else {
                    continue;
                };
                // Prefer a sequence whose name contains "open" (not "opened" single-frame pose),
                // else the sequence with the most frames (> 1).
                let best_idx = anim_set
                    .sequences
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, seq)| {
                        let lower = seq.name.to_ascii_lowercase();
                        let name_score: u32 = if lower.contains("open") && !lower.contains("opened") && seq.frame_count > 1 {
                            300
                        } else if lower.contains("open") {
                            200
                        } else if seq.frame_count > 1 {
                            100
                        } else {
                            10
                        };
                        (name_score, seq.frame_count)
                    })
                    .map(|(i, _)| i);
                let Some(seq_idx) = best_idx else { continue };
                let Some(mut bound) = bind_sequence_by_bone_name(&anim_set, seq_idx, mesh) else {
                    continue;
                };
                let _ = align_root_track_to_bind_convention(mesh, &mut bound);
                let seq = &anim_set.sequences[seq_idx];
                let dur = if seq.frame_rate.is_finite() && seq.frame_rate > 0.0 && seq.frame_count > 1 {
                    let d = (((seq.frame_count - 1) as f64) / f64::from(seq.frame_rate)) as f32;
                    if d.is_finite() && d > 0.0 { d } else { 0.0 }
                } else {
                    0.0
                };
                return Some((bound, dur));
            }
        }
    }
    None
}

struct MicParamArrayTyper;

impl ArrayTyper for MicParamArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(ElementType::Struct("TextureParameterValue".into()))
        } else if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(ElementType::Struct("ScalarParameterValue".into()))
        } else {
            None
        }
    }
}

/// Extracts per-material-slot single-channel emissive mask RGBA buffers (`[v, v, v, 255]`) from
/// cooked `MaterialInstanceConstant` `TextureParameterValues["p_emissive"]` +
/// `StaticComponentMaskParameter["chan_EmissiveMask"]` when `sw_Emissive` is enabled
/// (**UNVERIFIED** host material extraction).
fn extract_material_emissives_for_skeletal_mesh_from_packages(
    pkgs: &[&Package],
    native_mesh: &NativeSkeletalMesh,
    tfc_dir: Option<&Path>,
) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    let tfc_root = tfc_dir.unwrap_or_else(|| Path::new(""));
    let mut out = Vec::with_capacity(native_mesh.material_paths.len());
    for mat_path in &native_mesh.material_paths {
        let leaf = mat_path.rsplit('.').next().unwrap_or(mat_path);
        let mut emis_tex_path: Option<String> = None;
        let mut sw_emissive_disabled = false;
        let mut chan_mask: Option<[bool; 3]> = None;

        'pkg_search: for &pkg in pkgs {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                if export_class_leaf(pkg, exp).as_deref() != Some("MaterialInstanceConstant") {
                    continue;
                }
                let Ok(path) = pkg.path_of(exp) else { continue };
                let matched = path.eq_ignore_ascii_case(mat_path)
                    || path
                        .rsplit('.')
                        .next()
                        .is_some_and(|l| l.eq_ignore_ascii_case(leaf));
                if !matched {
                    continue;
                }
                let Ok(walked) = props::read_tagged(pkg, exp, 4, &MicParamArrayTyper) else {
                    continue;
                };
                for ent in &walked.entries {
                    if ent.name.eq_ignore_ascii_case("TextureParameterValues")
                        && let PropValue::Array(items) = &ent.value
                    {
                        for it in items {
                            if let PropValue::Struct { fields, .. } = it {
                                let mut param_name = String::new();
                                let mut obj_ref = 0i32;
                                for f in fields {
                                    if f.name.eq_ignore_ascii_case("ParameterName")
                                        && let PropValue::Name(n) = &f.value
                                    {
                                        param_name = n.clone();
                                    } else if f.name.eq_ignore_ascii_case("ParameterValue")
                                        && let PropValue::Object(r) = f.value
                                    {
                                        obj_ref = r;
                                    }
                                }
                                if param_name.eq_ignore_ascii_case("p_emissive") && obj_ref != 0 {
                                    emis_tex_path = pkg.path_of(obj_ref).ok();
                                }
                            }
                        }
                    }
                }
                if let Ok(obj) = pkg.object(exp) {
                    let tail_start = (obj.offset as usize).saturating_add(walked.end);
                    let end = (obj.offset as usize).saturating_add(obj.size as usize);
                    if tail_start < end
                        && end <= pkg.data.len()
                        && let Ok(sp) =
                            decode_mic_static_parameters(&pkg.data[tail_start..end], &pkg.names)
                    {
                        for (sw_name, val, _) in &sp.switches {
                            if sw_name.eq_ignore_ascii_case("sw_Emissive") && !*val {
                                sw_emissive_disabled = true;
                            }
                        }
                        for (mask_name, mask, _) in &sp.component_masks {
                            if mask_name.eq_ignore_ascii_case("chan_EmissiveMask")
                                && (mask.r || mask.g || mask.b)
                            {
                                chan_mask = Some([mask.r, mask.g, mask.b]);
                            }
                        }
                    }
                }
                break 'pkg_search;
            }
        }

        if sw_emissive_disabled {
            out.push(None);
            continue;
        }
        let Some(tex_path) = emis_tex_path else {
            out.push(None);
            continue;
        };
        let mask_rgb = chan_mask.unwrap_or([true, true, true]);
        let Some((t_pkg_idx, t_exp)) = find_texture2d_export_in_packages(pkgs, &tex_path) else {
            out.push(None);
            continue;
        };
        let Ok(tex) = read_texture(pkgs[t_pkg_idx], t_exp, 4, &NoArrayTypes, tfc_root) else {
            out.push(None);
            continue;
        };
        let Some(mip) = tex.mips.first() else {
            out.push(None);
            continue;
        };
        if mip.width == 0
            || mip.height == 0
            || mip.rgba.len() != (mip.width as usize) * (mip.height as usize) * 4
        {
            out.push(None);
            continue;
        }
        let mut mask_rgba = Vec::with_capacity(mip.rgba.len());
        let mut has_bright = false;
        for px in mip.rgba.chunks_exact(4) {
            let mut v = 0u8;
            if mask_rgb[0] {
                v = v.max(px[0]);
            }
            if mask_rgb[1] {
                v = v.max(px[1]);
            }
            if mask_rgb[2] {
                v = v.max(px[2]);
            }
            // Suppress low-level DXT compression noise outside the painted LED region.
            let clean = if v < 16 { 0 } else { v };
            if clean >= 48 {
                has_bright = true;
            }
            mask_rgba.extend_from_slice(&[clean, clean, clean, 255]);
        }
        if has_bright {
            out.push(Some((mip.width, mip.height, mask_rgba)));
        } else {
            out.push(None);
        }
    }
    out
}

fn dot_vec3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross_vec3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize_vec3(v: [f32; 3]) -> Option<[f32; 3]> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let len = sqrt_f64(
        f64::from(v[0]) * f64::from(v[0])
            + f64::from(v[1]) * f64::from(v[1])
            + f64::from(v[2]) * f64::from(v[2]),
    );
    if !(len.is_finite() && len > 1e-6) {
        return None;
    }
    Some([
        (f64::from(v[0]) / len) as f32,
        (f64::from(v[1]) / len) as f32,
        (f64::from(v[2]) / len) as f32,
    ])
}

/// Builds a right-handed orthonormal `(tangent_u, tangent_v)` pair perpendicular to unit `normal`.
fn orthonormal_tangent_basis(normal: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let ref_up = if normal[2].abs() < 0.90 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = normalize_vec3(cross_vec3(ref_up, normal)).unwrap_or([1.0, 0.0, 0.0]);
    let v = normalize_vec3(cross_vec3(normal, u)).unwrap_or([0.0, 0.0, 1.0]);
    (u, v)
}

/// Nominal local front-facing unit normal for a mechanical container's latch/door indicator
/// (observed across cooked BL2 `Skel_*` loot container meshes; **UNVERIFIED** fallback orientation).
fn default_front_axis_for_hint(hint: LootContainerMeshHint, extents: [f32; 3]) -> [f32; 3] {
    let nominal = match hint {
        LootContainerMeshHint::DahlAmmo
        | LootContainerMeshHint::HyperionAmmo
        | LootContainerMeshHint::HyperionMinibox
        | LootContainerMeshHint::HyperionSmallBox
        | LootContainerMeshHint::HyperionChest => [1.0, 0.0, 0.0],
        LootContainerMeshHint::TreasureChest
        | LootContainerMeshHint::StorageLocker
        | LootContainerMeshHint::StrongBox
        | LootContainerMeshHint::CashBox
        | LootContainerMeshHint::Mailbox => [0.0, 1.0, 0.0],
        _ => [1.0, 0.0, 0.0],
    };
    if nominal[0] > 0.5 && extents[0] < 1e-3 && extents[1] >= 1e-3 {
        [0.0, 1.0, 0.0]
    } else if nominal[1] > 0.5 && extents[1] < 1e-3 && extents[0] >= 1e-3 {
        [1.0, 0.0, 0.0]
    } else {
        nominal
    }
}

/// Derives up to [`MAX_LED_INDICATORS_PER_CONTAINER`] bone-tracked local status-LED placements for
/// `mesh`. Prefers exact 3D UV-projected clusters from cooked `material_emissives` when present,
/// falling back cleanly to a tightly bounded front-latch placement derived from container local
/// AABB & facing axis (**UNVERIFIED** host calibration).
pub fn derive_led_indicators(
    hint: LootContainerMeshHint,
    mesh: &SkeletalMesh,
    material_emissives: &[Option<(u32, u32, Vec<u8>)>],
) -> Vec<LootLedIndicatorSpec> {
    if !loot_container_hint_supports_status_led(hint) || mesh.bones.is_empty() {
        return Vec::new();
    }
    let Some(aabb) = mesh_local_aabb(mesh) else {
        return Vec::new();
    };
    let ext = aabb.extents();
    let min_dim = ext[0].min(ext[1]).min(ext[2]).max(4.0);

    // Stage 1: Project bright cooked `p_emissive` / `chan_EmissiveMask` pixels onto mesh triangles
    // in UV space to find the exact artist-authored LED bone(s), centroid(s), and outward normal(s).
    let mut hits_by_bone: DetMap<usize, Vec<([f32; 3], [f32; 3])>> = DetMap::new();
    for (slot_idx, opt) in material_emissives.iter().enumerate() {
        let Some((w, h, rgba)) = opt.as_ref() else {
            continue;
        };
        let (wu, hu) = (*w as usize, *h as usize);
        if wu == 0 || hu == 0 || rgba.len() != wu * hu * 4 {
            continue;
        }
        let mut bright_uvs: Vec<(f32, f32)> = Vec::new();
        for y in 0..hu {
            for x in 0..wu {
                let val = rgba[(y * wu + x) * 4];
                if val >= 64 {
                    let u = (x as f32 + 0.5) / (wu as f32);
                    let v = (y as f32 + 0.5) / (hu as f32);
                    bright_uvs.push((u, v));
                }
            }
        }
        if bright_uvs.is_empty() {
            continue;
        }
        let step = (bright_uvs.len() / 220).max(1);
        for sec in &mesh.sections {
            if sec.material != slot_idx {
                continue;
            }
            let start = sec.first_index;
            let end = start.saturating_add(sec.triangle_count.saturating_mul(3));
            let Some(sec_indices) = mesh.indices.get(start..end) else {
                continue;
            };
            for &(pu, pv) in bright_uvs.iter().step_by(step) {
                for tri in sec_indices.chunks_exact(3) {
                    let (Some(v0), Some(v1), Some(v2)) = (
                        mesh.vertices.get(tri[0] as usize),
                        mesh.vertices.get(tri[1] as usize),
                        mesh.vertices.get(tri[2] as usize),
                    ) else {
                        continue;
                    };
                    if !v0.uv[0].is_finite()
                        || !v0.uv[1].is_finite()
                        || !v1.uv[0].is_finite()
                        || !v1.uv[1].is_finite()
                        || !v2.uv[0].is_finite()
                        || !v2.uv[1].is_finite()
                    {
                        continue;
                    }
                    let a = [v0.uv[0].rem_euclid(1.0), v0.uv[1].rem_euclid(1.0)];
                    let b = [v1.uv[0].rem_euclid(1.0), v1.uv[1].rem_euclid(1.0)];
                    let c = [v2.uv[0].rem_euclid(1.0), v2.uv[1].rem_euclid(1.0)];
                    let d1 = (pu - b[0]) * (a[1] - b[1]) - (a[0] - b[0]) * (pv - b[1]);
                    let d2 = (pu - c[0]) * (b[1] - c[1]) - (b[0] - c[0]) * (pv - c[1]);
                    let d3 = (pu - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (pv - a[1]);
                    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
                    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
                    if has_neg && has_pos {
                        continue;
                    }
                    let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                    if !area.is_finite() || area.abs() <= 1e-8 {
                        continue;
                    }
                    let bu = ((b[0] - pu) * (c[1] - pv) - (c[0] - pu) * (b[1] - pv)) / area;
                    let bv = ((c[0] - pu) * (a[1] - pv) - (a[0] - pu) * (c[1] - pv)) / area;
                    let bw = 1.0 - bu - bv;
                    let p = [
                        bu * v0.position[0] + bv * v1.position[0] + bw * v2.position[0],
                        bu * v0.position[1] + bv * v1.position[1] + bw * v2.position[1],
                        bu * v0.position[2] + bv * v1.position[2] + bw * v2.position[2],
                    ];
                    if !p.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let e1 = [
                        v1.position[0] - v0.position[0],
                        v1.position[1] - v0.position[1],
                        v1.position[2] - v0.position[2],
                    ];
                    let e2 = [
                        v2.position[0] - v0.position[0],
                        v2.position[1] - v0.position[1],
                        v2.position[2] - v0.position[2],
                    ];
                    // UE3 triangle winding reverses the cross product for outward normals.
                    let raw_n = cross_vec3(e2, e1);
                    let Some(nrm) = normalize_vec3(raw_n) else {
                        continue;
                    };
                    if nrm[2] < -0.65 {
                        continue;
                    }
                    let dom_bone = v0
                        .influences
                        .iter()
                        .max_by(|ia, ib| ia.weight.total_cmp(&ib.weight))
                        .map(|inf| inf.bone)
                        .filter(|&bi| bi < mesh.bones.len())
                        .unwrap_or(0);
                    hits_by_bone.entry(dom_bone).or_default().push((p, nrm));
                }
            }
        }
    }

    if !hits_by_bone.is_empty() {
        let mut ranked_bones: Vec<(usize, Vec<([f32; 3], [f32; 3])>)> =
            hits_by_bone.into_iter().collect();
        ranked_bones.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));

        let top_hits = ranked_bones[0].1.len();
        let mut cooked_specs: Vec<LootLedIndicatorSpec> = Vec::new();
        for (bone_idx, hits) in ranked_bones {
            if cooked_specs.len() >= MAX_LED_INDICATORS_PER_CONTAINER {
                break;
            }
            if !cooked_specs.is_empty() && hits.len() * 4 < top_hits {
                continue;
            }
            let mut sum_n = [0.0f32; 3];
            for &(_, n) in &hits {
                sum_n[0] += n[0];
                sum_n[1] += n[1];
                sum_n[2] += n[2];
            }
            let avg_n = normalize_vec3(sum_n).unwrap_or_else(|| {
                let c = aabb.center();
                let p0 = hits[0].0;
                normalize_vec3([p0[0] - c[0], p0[1] - c[1], p0[2] - c[2]])
                    .unwrap_or_else(|| default_front_axis_for_hint(hint, ext))
            });
            let aligned: Vec<[f32; 3]> = hits
                .iter()
                .filter(|&&(_, n)| dot_vec3(n, avg_n) >= 0.30)
                .map(|&(p, _)| p)
                .collect();
            let pts: Vec<[f32; 3]> = if aligned.is_empty() {
                hits.iter().map(|&(p, _)| p).collect()
            } else {
                aligned
            };
            let inv_n = 1.0 / (pts.len() as f32);
            let mut centroid = [0.0f32; 3];
            for &p in &pts {
                centroid[0] += p[0] * inv_n;
                centroid[1] += p[1] * inv_n;
                centroid[2] += p[2] * inv_n;
            }
            let (tu, tv) = orthonormal_tangent_basis(avg_n);
            let (mut min_u, mut max_u) = (f32::INFINITY, f32::NEG_INFINITY);
            let (mut min_v, mut max_v) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut max_dn = 0.0f32;
            for &p in &pts {
                let d = [p[0] - centroid[0], p[1] - centroid[1], p[2] - centroid[2]];
                let pu = dot_vec3(d, tu);
                let pv = dot_vec3(d, tv);
                let pn = dot_vec3(d, avg_n);
                min_u = min_u.min(pu);
                max_u = max_u.max(pu);
                min_v = min_v.min(pv);
                max_v = max_v.max(pv);
                if pn.is_finite() {
                    max_dn = max_dn.max(pn);
                }
            }
            let outward_push = max_dn.clamp(0.0, 1.8) + LOOT_LED_SURFACE_OFFSET_UU;
            let local_center = [
                centroid[0] + avg_n[0] * outward_push,
                centroid[1] + avg_n[1] * outward_push,
                centroid[2] + avg_n[2] * outward_push,
            ];
            let span_u = (max_u - min_u).max(0.0);
            let span_v = (max_v - min_v).max(0.0);
            let min_hu = (min_dim * 0.030).clamp(0.75, 1.6);
            let max_hu = (min_dim * 0.14).clamp(2.0, 4.5);
            let min_hv = (min_dim * 0.020).clamp(0.50, 1.1);
            let max_hv = (min_dim * 0.08).clamp(1.3, 2.5);
            let half_u = (0.5 * span_u).clamp(min_hu, max_hu);
            let half_v = (0.5 * span_v).clamp(min_hv, max_hv);
            let spec = LootLedIndicatorSpec {
                bone_idx,
                local_center,
                local_normal: avg_n,
                local_tangent_u: tu,
                local_tangent_v: tv,
                half_u,
                half_v,
                draw_bezel: false,
            };
            if !spec.is_finite_and_bounded(&aabb) {
                continue;
            }
            let too_close = cooked_specs.iter().any(|prev| {
                let dx = prev.local_center[0] - spec.local_center[0];
                let dy = prev.local_center[1] - spec.local_center[1];
                let dz = prev.local_center[2] - spec.local_center[2];
                dx * dx + dy * dy + dz * dz < 36.0
            });
            if !too_close {
                cooked_specs.push(spec);
            }
        }
        if !cooked_specs.is_empty() {
            return cooked_specs;
        }
    }

    // Stage 2: Deterministic front-latch fallback tightly fitted to local AABB & facing axis.
    let front_axis = default_front_axis_for_hint(hint, ext);
    let (tu, tv) = orthonormal_tangent_basis(front_axis);
    let latch_z_frac = match hint {
        LootContainerMeshHint::StorageLocker | LootContainerMeshHint::StrongBox => 0.58,
        _ => 0.62,
    };
    let center = aabb.center();
    let latch_z = aabb.min[2] + ext[2] * latch_z_frac;
    let local_center = if front_axis[0] > 0.5 {
        [aabb.max[0] + LOOT_LED_SURFACE_OFFSET_UU, center[1], latch_z]
    } else {
        [center[0], aabb.max[1] + LOOT_LED_SURFACE_OFFSET_UU, latch_z]
    };
    let horiz_face = if front_axis[0] > 0.5 { ext[1] } else { ext[0] };
    let half_u = (horiz_face * 0.055)
        .clamp(0.6, 3.0)
        .min((horiz_face * 0.35).max(0.25));
    let half_v = (ext[2] * 0.040)
        .clamp(0.4, 1.5)
        .min((ext[2] * 0.25).max(0.20));
    let bone_idx = if matches!(
        hint,
        LootContainerMeshHint::StorageLocker | LootContainerMeshHint::StrongBox
    ) {
        mesh.bones
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, b)| b.name.to_ascii_lowercase().contains("door"))
            .map(|(i, _)| i)
            .unwrap_or(0)
    } else {
        0
    };
    let spec = LootLedIndicatorSpec {
        bone_idx,
        local_center,
        local_normal: front_axis,
        local_tangent_u: tu,
        local_tangent_v: tv,
        half_u,
        half_v,
        draw_bezel: true,
    };
    if spec.is_finite_and_bounded(&aabb) {
        vec![spec]
    } else {
        Vec::new()
    }
}

/// Derives a dark matte interior cavity backing plate inset inside the root/base tub of weapon
/// chests, ammo crates, and hollow lockboxes so opening never reveals underside floor gaps or
/// bright sky/terrain bleed (**UNVERIFIED** host polish).
pub fn derive_cavity_backing(
    hint: LootContainerMeshHint,
    mesh: &SkeletalMesh,
    skeleton: &Skeleton,
    sockets: &[SkeletalSocket],
) -> Option<LootCavityBackingSpec> {
    if !loot_container_supports_cavity_backing(hint) || mesh.bones.is_empty() {
        return None;
    }
    let aabb = mesh_local_aabb(mesh)?;
    let mut root_pts: Vec<[f32; 3]> = mesh
        .vertices
        .iter()
        .filter(|v| {
            v.position.iter().all(|c| c.is_finite())
                && v.influences.iter().any(|inf| inf.bone == 0 && inf.weight >= 0.5)
        })
        .map(|v| v.position)
        .collect();
    if root_pts.len() < 3 {
        root_pts = mesh
            .vertices
            .iter()
            .filter(|v| v.position.iter().all(|c| c.is_finite()))
            .map(|v| v.position)
            .collect();
    }
    if root_pts.len() < 3 {
        return None;
    }
    let (mut bmin, mut bmax) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for &p in &root_pts {
        for k in 0..3 {
            bmin[k] = bmin[k].min(p[k]);
            bmax[k] = bmax[k].max(p[k]);
        }
    }
    let span_x = bmax[0] - bmin[0];
    let span_y = bmax[1] - bmin[1];
    let span_z = bmax[2] - bmin[2];
    if !(span_x >= 4.0 && span_y >= 4.0 && span_z >= 4.0) {
        return None;
    }
    // Use lower-body vertices (`z <= bmin[2] + 0.65 * span_z`) for the horizontal inset so flared
    // upper rims never widen the interior backing outside tapered chest side walls.
    let low_cutoff = bmin[2] + span_z * 0.65;
    let (mut lmin_x, mut lmax_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut lmin_y, mut lmax_y) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut low_count = 0usize;
    for &p in &root_pts {
        if p[2] <= low_cutoff {
            lmin_x = lmin_x.min(p[0]);
            lmax_x = lmax_x.max(p[0]);
            lmin_y = lmin_y.min(p[1]);
            lmax_y = lmax_y.max(p[1]);
            low_count += 1;
        }
    }
    let (fx_min, fx_max, fy_min, fy_max) = if low_count >= 3 && (lmax_x - lmin_x) >= 3.0 && (lmax_y - lmin_y) >= 3.0 {
        (lmin_x, lmax_x, lmin_y, lmax_y)
    } else {
        (bmin[0], bmax[0], bmin[1], bmax[1])
    };
    let cx = 0.5 * (fx_min + fx_max);
    let cy = 0.5 * (fy_min + fy_max);
    // 18% inset on each side (`64%` span) avoids bevel/wall poke-through while sealing the tub floor.
    let half_x = ((fx_max - fx_min) * 0.32).max(1.0);
    let half_y = ((fy_max - fy_min) * 0.32).max(1.0);
    let floor_base = bmin[2].max(0.0);
    let mut z = floor_base + (span_z * 0.14).clamp(1.0, 5.5);

    // Keep the dark backing strictly beneath any bind-pose loot sockets so perched items never clip.
    let bind_pose = skeleton.bind_pose();
    let mut min_socket_z = f32::INFINITY;
    for sock in sockets {
        let rel = Placement::new(
            sock.relative_location,
            sock.relative_rotation,
            1.0,
            sock.relative_scale,
        );
        let identity = Affine {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0, 0.0, 0.0],
        };
        if let Some(local_sock) =
            socket_world_affine(skeleton, &bind_pose, &identity, &sock.bone_name, &rel)
        {
            let sz = local_sock.translation[2] as f32;
            if sz.is_finite() && sz > bmin[2] + 2.0 {
                min_socket_z = min_socket_z.min(sz);
            }
        }
    }
    if min_socket_z.is_finite() {
        z = z.min(min_socket_z - 2.0);
    }
    z = z.clamp(bmin[2] + 0.4, bmin[2] + span_z * 0.55);
    let spec = LootCavityBackingSpec {
        bone_idx: 0,
        center: [cx, cy, z],
        half_x,
        half_y,
    };
    spec.is_finite_and_inside(&aabb).then_some(spec)
}

fn axis_angle_quat(axis: [f64; 3], angle_rad: f64) -> Option<anim_math::Quat> {
    if !angle_rad.is_finite() || !axis.iter().all(|c| c.is_finite()) {
        return None;
    }
    let half = 0.5 * angle_rad;
    let s = sin_f64(half);
    let c = cos_f64(half);
    anim_math::normalize([axis[0] * s, axis[1] * s, axis[2] * s, c])
}

/// Evaluates a container's pose and model-space bone skin matrices at `open_fraction` in
/// `0.0..=1.0`.
///
/// Uses cooked `open_clip` bone animations faithfully whenever available (with finite-matrix
/// validation), and falls back cleanly to a bounded procedural hinge rotation on lid/door/flap/
/// shell bones when `open_clip` is absent so clip-less containers never stay frozen or emit NaNs
/// (**UNVERIFIED** fallback lid-hinge kinematics).
pub fn evaluate_container_pose(
    skeleton: &Skeleton,
    open_clip: Option<&(BoundClip, f32)>,
    hint: LootContainerMeshHint,
    open_fraction: f32,
    lid_pitch_rad: f32,
) -> (Pose, Vec<Affine>) {
    let frac = sanitize_open_fraction(open_fraction);
    if let Some((clip, dur)) = open_clip
        && dur.is_finite()
        && *dur >= 0.0
    {
        let t = f64::from(frac) * f64::from(*dur);
        if let Ok(pose) = skeleton.sample(clip, t, Wrap::Clamp) {
            let mats = skin_matrices(skeleton, &pose);
            if mats.iter().all(Affine::is_finite) {
                return (pose, mats);
            }
        }
    }

    let bind = skeleton.bind_pose();
    if open_clip.is_some() || frac <= 1e-4 || skeleton.bone_count() <= 1 {
        let mats = skin_matrices(skeleton, &bind);
        return (bind, mats);
    }

    let angle_rad = if lid_pitch_rad.is_finite() && lid_pitch_rad > 0.0 {
        f64::from(lid_pitch_rad.clamp(0.0, 2.35))
    } else {
        f64::from(frac) * 1.65
    };
    let mut locals: Vec<Local> = skeleton.bind.clone();
    let mut rotated_any = false;
    for (bone_idx, name) in skeleton.names.iter().enumerate().skip(1) {
        let lower = name.to_ascii_lowercase();
        let is_door = lower.contains("door");
        let is_lid_or_shell = lower.contains("lid")
            || lower.contains("top")
            || lower.contains("cover")
            || lower.contains("flap")
            || lower.contains("shell");
        if !is_door && !is_lid_or_shell {
            continue;
        }
        let (axis, sign) = if is_door {
            ([0.0, 0.0, 1.0], 1.0)
        } else {
            let x_facing = matches!(
                hint,
                LootContainerMeshHint::DahlAmmo
                    | LootContainerMeshHint::HyperionAmmo
                    | LootContainerMeshHint::HyperionMinibox
                    | LootContainerMeshHint::HyperionSmallBox
                    | LootContainerMeshHint::HyperionChest
            );
            let axis = if x_facing {
                // (-Y) x (+X) = +Z so a positive angle lifts a +X-facing lid upward.
                [0.0, -1.0, 0.0]
            } else {
                // (+X) x (+Y) = +Z so a positive angle lifts a +Y-facing lid upward.
                [1.0, 0.0, 0.0]
            };
            let is_left_split = lower.contains("left")
                || lower.starts_with("l_")
                || lower.ends_with("_l");
            let sign = if is_left_split { -1.0 } else { 1.0 };
            (axis, sign)
        };
        if let Some(delta_q) = axis_angle_quat(axis, sign * angle_rad)
            && let Some(next_q) = anim_math::normalize(anim_math::mul(locals[bone_idx].rotation, delta_q))
        {
            locals[bone_idx].rotation = next_q;
            rotated_any = true;
        }
    }
    if rotated_any
        && let Ok(pose) = skeleton.pose_from_locals(locals)
    {
        let mats = skin_matrices(skeleton, &pose);
        if mats.iter().all(Affine::is_finite) {
            return (pose, mats);
        }
    }
    let mats = skin_matrices(skeleton, &bind);
    (bind, mats)
}

/// Computes a small bounded upward floor-clearance lift (uu) for flat-bottomed loot containers
/// whose base or opening shells dip slightly below `z = 0` (`[-1.5, 0.05] uu`) to eliminate
/// underside clipping and floor z-fighting, while leaving containers with intentionally buried
/// posts/skirts (`min_z < -1.5 uu`, e.g. `BullymongPile`, `Mailbox`, `HyperionSmallBox`)
/// completely untouched (**UNVERIFIED** host grounding polish).
pub fn container_ground_lift_z_uu(
    mesh: &SkeletalMesh,
    skeleton: &Skeleton,
    open_clip: Option<&(BoundClip, f32)>,
    hint: LootContainerMeshHint,
) -> f32 {
    let mut min_z = f32::INFINITY;
    for sample_frac in [0.0_f32, 0.5_f32, 1.0_f32] {
        let (_, mats) = evaluate_container_pose(skeleton, open_clip, hint, sample_frac, 0.0);
        if let Ok(pts) = cpu_skin(mesh, &mats) {
            for p in pts {
                if p[2].is_finite() {
                    min_z = min_z.min(p[2]);
                }
            }
        }
    }
    if !min_z.is_finite() {
        for v in &mesh.vertices {
            if v.position[2].is_finite() {
                min_z = min_z.min(v.position[2]);
            }
        }
    }
    if !min_z.is_finite() || min_z < CONTAINER_GROUND_DIP_MIN_Z_UU || min_z > 0.05 {
        return 0.0;
    }
    ((-min_z).max(0.0) + CONTAINER_FLOOR_CLEARANCE_UU).clamp(0.0, CONTAINER_MAX_GROUND_LIFT_UU)
}

/// Transforms a bind-space point `local_p` through bone skin matrix `skin_mat` and actor
/// `world_mat`, returning `None` if any resulting coordinate is non-finite.
pub fn transform_local_point_with_skin(
    world_mat: &Mat4,
    skin_mat: &Mat4,
    local_p: [f32; 3],
) -> Option<[f32; 3]> {
    if !local_p.iter().all(|c| c.is_finite()) {
        return None;
    }
    let skinned = skin_mat.apply([local_p[0], local_p[1], local_p[2], 1.0]);
    let world = world_mat.apply([skinned[0], skinned[1], skinned[2], 1.0]);
    let out = [world[0], world[1], world[2]];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

/// Transforms a bind-space direction vector `local_d` through `skin_mat` and `world_mat` and
/// unit-normalizes it, returning `None` if degenerate or non-finite.
pub fn transform_local_dir_with_skin(
    world_mat: &Mat4,
    skin_mat: &Mat4,
    local_d: [f32; 3],
) -> Option<[f32; 3]> {
    if !local_d.iter().all(|c| c.is_finite()) {
        return None;
    }
    let skinned = skin_mat.apply([local_d[0], local_d[1], local_d[2], 0.0]);
    let world = world_mat.apply([skinned[0], skinned[1], skinned[2], 0.0]);
    normalize_vec3([world[0], world[1], world[2]])
}

fn fallback_color_for_hint(hint: LootContainerMeshHint) -> [f32; 3] {
    match hint {
        LootContainerMeshHint::BullymongPile => [0.56, 0.62, 0.66],
        LootContainerMeshHint::CardboardBox => [0.54, 0.42, 0.28],
        LootContainerMeshHint::CashBox | LootContainerMeshHint::StrongBox => [0.34, 0.36, 0.40],
        LootContainerMeshHint::DahlAmmo => [0.28, 0.36, 0.24],
        LootContainerMeshHint::HyperionAmmo
        | LootContainerMeshHint::HyperionMinibox
        | LootContainerMeshHint::HyperionSmallBox => [0.68, 0.52, 0.14],
        LootContainerMeshHint::HyperionChest | LootContainerMeshHint::TreasureChest => [0.62, 0.18, 0.14],
        LootContainerMeshHint::Dumpster => [0.22, 0.34, 0.32],
        LootContainerMeshHint::Mailbox => [0.26, 0.34, 0.48],
        LootContainerMeshHint::StorageLocker => [0.46, 0.44, 0.42],
        LootContainerMeshHint::Toilet => [0.72, 0.74, 0.76],
    }
}

fn container_world_affine(pos_uu: [f32; 3], yaw_rad: f32) -> Option<Affine> {
    if !pos_uu.iter().all(|c| c.is_finite()) || !yaw_rad.is_finite() {
        return None;
    }
    let y = f64::from(yaw_rad);
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let affine = Affine {
        rows: [
            [cy, sy, 0.0],
            [-sy, cy, 0.0],
            [0.0, 0.0, 1.0],
        ],
        translation: [
            f64::from(pos_uu[0]),
            f64::from(pos_uu[1]),
            f64::from(pos_uu[2]),
        ],
    };
    affine.is_finite().then_some(affine)
}

fn fallback_interior_shelf_pose(
    hint: LootContainerMeshHint,
    actor_pos_uu: [f32; 3],
    actor_yaw_rad: f32,
    socket_name: &str,
) -> Option<([f32; 3], f32, f32)> {
    if !actor_pos_uu.iter().all(|c| c.is_finite()) || !actor_yaw_rad.is_finite() {
        return None;
    }
    let (local_off, local_yaw_deg, local_pitch_deg) =
        hint.fallback_socket_local_pose(Some(socket_name), 0, 1);
    let y = f64::from(actor_yaw_rad);
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let lx = f64::from(local_off[0]);
    let ly = f64::from(local_off[1]);
    let lz = f64::from(local_off[2]);
    let pos = [
        (f64::from(actor_pos_uu[0]) + cy * lx - sy * ly) as f32,
        (f64::from(actor_pos_uu[1]) + sy * lx + cy * ly) as f32,
        (f64::from(actor_pos_uu[2]) + lz) as f32,
    ];
    let yaw_deg = (f64::from(actor_yaw_rad).to_degrees() + f64::from(local_yaw_deg))
        .rem_euclid(360.0) as f32;
    Some((pos, yaw_deg, local_pitch_deg))
}

fn affine_to_world_pose_deg(world: &Affine) -> Option<([f32; 3], f32, f32)> {
    if !world.is_finite() {
        return None;
    }
    let pos = [
        world.translation[0] as f32,
        world.translation[1] as f32,
        world.translation[2] as f32,
    ];
    if !pos.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fwd = world.rows[0];
    let horiz = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
    let yaw_deg = if horiz > 1e-9 || fwd[2].abs() > 1e-9 {
        atan2_f64(fwd[1], fwd[0]).to_degrees().rem_euclid(360.0) as f32
    } else {
        0.0
    };
    let pitch_deg = if horiz > 1e-9 || fwd[2].abs() > 1e-9 {
        atan2_f64(fwd[2], horiz).to_degrees().clamp(-90.0, 90.0) as f32
    } else {
        0.0
    };
    Some((pos, yaw_deg, pitch_deg))
}

fn eval_socket_pose_on_skeleton(
    hint: LootContainerMeshHint,
    skeleton: &Skeleton,
    sockets: &[SkeletalSocket],
    open_clip: Option<&(BoundClip, f32)>,
    actor_pos_uu: [f32; 3],
    actor_yaw_rad: f32,
    socket_name: &str,
    open_fraction: f32,
) -> Option<([f32; 3], f32, f32)> {
    let actor_affine = container_world_affine(actor_pos_uu, actor_yaw_rad)?;
    let sock = sockets
        .iter()
        .find(|s| s.socket_name.eq_ignore_ascii_case(socket_name))
        .or_else(|| sockets.first());
    let Some(sock) = sock else {
        return fallback_interior_shelf_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name);
    };
    let pose = if let Some((clip, dur)) = open_clip {
        let frac = if open_fraction.is_finite() {
            open_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let t = f64::from(frac) * f64::from(*dur);
        skeleton
            .sample(clip, t, Wrap::Clamp)
            .unwrap_or_else(|_| skeleton.bind_pose())
    } else {
        skeleton.bind_pose()
    };
    let relative = Placement::new(
        sock.relative_location,
        sock.relative_rotation,
        1.0,
        sock.relative_scale,
    );
    if let Some(world) = socket_world_affine(skeleton, &pose, &actor_affine, &sock.bone_name, &relative)
        && let Some(out) = affine_to_world_pose_deg(&world)
    {
        return Some(out);
    }
    fallback_interior_shelf_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name)
}

/// Pure CPU helper evaluating `actor_world * bone_open_pose * socket_local` for a cooked
/// `SkeletalMeshSocket` on `template`, returning `(world_pos_uu, yaw_deg, pitch_deg)`.
///
/// Falls back cleanly to the first available socket or an interior shelf pose if `socket_name` is
/// absent (**UNVERIFIED** host socket pose composition).
pub fn evaluate_template_socket_world_pose(
    template: &LoadedLootContainerTemplate,
    actor_pos_uu: [f32; 3],
    actor_yaw_rad: f32,
    socket_name: &str,
    open_fraction: f32,
) -> Option<([f32; 3], f32, f32)> {
    let Ok(skeleton) = Skeleton::new(&template.mesh) else {
        return fallback_interior_shelf_pose(
            template.hint,
            actor_pos_uu,
            actor_yaw_rad,
            socket_name,
        );
    };
    eval_socket_pose_on_skeleton(
        template.hint,
        &skeleton,
        &template.sockets,
        template.open_clip.as_ref(),
        actor_pos_uu,
        actor_yaw_rad,
        socket_name,
        open_fraction,
    )
}

#[derive(Debug, Clone)]
struct ContainerSocketEntry {
    skeleton: Skeleton,
    sockets: Vec<SkeletalSocket>,
    open_clip: Option<(BoundClip, f32)>,
}

/// Lightweight CPU-only cooked `SkeletalMeshSocket` + `Open` `AnimSequence` pose cache for
/// [`crate::play::PlayWorld`] and headless tests (zero GPU state and zero TFC/texture decoding).
///
/// Evaluates the exact bone-transformed world pose `(pos_uu, yaw_deg, pitch_deg)` for every
/// container socket (`Ammo3/4` on `Trey02`, `Ammo5/6` on `Trey01`, `health1/Health2` on `Trey03`,
/// `Ammo1/Gun1/Shield/Grenade` on `Skel_StorageLocker`, `Ammo1..6` on `Skel_DahlChest_Ammo`, etc.)
/// at any live `open_fraction` in `0.0..=1.0`, falling back cleanly to
/// [`LootContainerMeshHint::fallback_socket_local_pose`] when an archetype is unloaded
/// (**UNVERIFIED** host socket pose composition).
#[derive(Debug, Clone, Default)]
pub struct ContainerSocketPoseTable {
    entries: DetMap<LootContainerMeshHint, ContainerSocketEntry>,
}

impl ContainerSocketPoseTable {
    pub fn new() -> Self {
        Self {
            entries: DetMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn contains_hint(&self, hint: LootContainerMeshHint) -> bool {
        self.entries.contains_key(&hint)
    }

    /// Inserts or replaces the skeleton, sockets, and `Open` clip from `template` without cloning
    /// any texture buffers. Returns `true` if the template's skeleton was valid.
    pub fn insert_template(&mut self, template: &LoadedLootContainerTemplate) -> bool {
        let Ok(skeleton) = Skeleton::new(&template.mesh) else {
            return false;
        };
        self.entries.insert(
            template.hint,
            ContainerSocketEntry {
                skeleton,
                sockets: template.sockets.clone(),
                open_clip: template.open_clip.clone(),
            },
        );
        true
    }

    /// Builds a lightweight CPU pose table from already-decoded [`LoadedLootContainerTemplates`].
    pub fn from_templates(templates: &LoadedLootContainerTemplates) -> Self {
        let mut table = Self::new();
        for tmpl in templates.values() {
            let _ = table.insert_template(tmpl);
        }
        table
    }

    /// Returns the exact cooked `Open` animation duration in seconds for `hint`, falling back to
    /// [`LootContainerMeshHint::open_duration_s`] when unloaded or clip-less.
    pub fn open_duration_secs(&self, hint: LootContainerMeshHint) -> f32 {
        self.entries
            .get(&hint)
            .and_then(|e| e.open_clip.as_ref().map(|(_, d)| *d))
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or_else(|| hint.open_duration_s())
    }

    /// Returns the decoded `SkeletalSocket` slice for `hint`, if loaded.
    pub fn sockets(&self, hint: LootContainerMeshHint) -> &[SkeletalSocket] {
        self.entries
            .get(&hint)
            .map(|e| e.sockets.as_slice())
            .unwrap_or(&[])
    }

    /// Evaluates `actor_world * bone_open_pose(open_fraction) * socket_local` for `socket_name`,
    /// returning `(world_pos_uu, yaw_deg, pitch_deg)`.
    pub fn evaluate_socket_world_pose(
        &self,
        hint: LootContainerMeshHint,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32)> {
        if let Some(entry) = self.entries.get(&hint) {
            eval_socket_pose_on_skeleton(
                hint,
                &entry.skeleton,
                &entry.sockets,
                entry.open_clip.as_ref(),
                actor_pos_uu,
                actor_yaw_rad,
                socket_name,
                open_fraction,
            )
        } else {
            fallback_interior_shelf_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name)
        }
    }

    /// Evaluates the fully-open (`open_fraction = 1.0`) cooked world pose for `socket_name`.
    pub fn evaluate_open_end_pose(
        &self,
        hint: LootContainerMeshHint,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        socket_name: &str,
    ) -> Option<([f32; 3], f32, f32)> {
        self.evaluate_socket_world_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name, 1.0)
    }

    /// Evaluates `(linear_open_fraction, world_pos_uu, yaw_deg, pitch_deg)` for a live
    /// [`crate::interact::LootContainer`] at world timestamp `now_s`, plugging directly into
    /// [`crate::loot::LootWorldState::sync_perched_container_pickups`].
    pub fn evaluate_container_socket_world_pose(
        &self,
        container: &crate::interact::LootContainer,
        socket_name: &str,
        now_s: f64,
    ) -> Option<(f32, [f32; 3], f32, f32)> {
        let open_frac = container.linear_open_fraction_at(now_s);
        let (pos, yaw_deg, pitch_deg) = self.evaluate_socket_world_pose(
            container.mesh_hint,
            container.pos,
            container.yaw_rad,
            socket_name,
            open_frac,
        )?;
        Some((open_frac, pos, yaw_deg, pitch_deg))
    }
}

/// Decodes a CPU-only [`ContainerSocketPoseTable`] (skeletons, `SkeletalMeshSocket`s, and `Open`
/// `AnimSequence` clips, skipping all texture/TFC decoding) from an already-loaded package slice.
pub fn load_container_socket_poses_from_packages(pkgs: &[&Package]) -> ContainerSocketPoseTable {
    let mut table = ContainerSocketPoseTable::new();
    for &hint in LootContainerMeshHint::ALL {
        let Some((pkg_idx, exp)) = find_skeletal_mesh_by_leaves(pkgs, hint.skeletal_mesh_leaves()) else {
            continue;
        };
        let Ok(native_mesh) = lod0_to_skeletal_mesh(pkgs[pkg_idx], exp) else {
            continue;
        };
        if native_mesh.mesh.bones.is_empty() || native_mesh.mesh.bones.len() > MAX_BONES {
            continue;
        }
        let Ok(skeleton) = Skeleton::new(&native_mesh.mesh) else {
            continue;
        };
        let open_clip = find_open_clip(pkgs, &native_mesh.mesh, hint.anim_set_leaves());
        table.entries.insert(
            hint,
            ContainerSocketEntry {
                skeleton,
                sockets: native_mesh.sockets,
                open_clip,
            },
        );
    }
    table
}

/// Decodes a CPU-only [`ContainerSocketPoseTable`] from `map_pkg_paths` inside `cooked_dir`
/// (accepting both absolute paths and filenames relative to `cooked_dir`; missing files are
/// cleanly skipped).
pub fn load_container_socket_poses_for_cooked_dir(
    cooked_dir: &Path,
    map_pkg_paths: &[PathBuf],
) -> ContainerSocketPoseTable {
    let mut pkgs: Vec<Arc<Package>> = Vec::with_capacity(map_pkg_paths.len());
    for raw_path in map_pkg_paths {
        if raw_path.as_os_str().is_empty() {
            continue;
        }
        let resolved = if raw_path.is_absolute() {
            raw_path.clone()
        } else {
            let rel = raw_path.to_string_lossy();
            ow_core::install::resolve_or_join(cooked_dir, &rel)
                .unwrap_or_else(|_| cooked_dir.join(raw_path))
        };
        if resolved.is_file()
            && let Ok(pkg) = Package::load(&resolved)
        {
            pkgs.push(pkg);
        }
    }
    if pkgs.is_empty() {
        return ContainerSocketPoseTable::new();
    }
    let pkg_refs: Vec<&Package> = pkgs.iter().map(Arc::as_ref).collect();
    load_container_socket_poses_from_packages(&pkg_refs)
}

fn mat4_approx_eq(a: &Mat4, b: &Mat4, eps: f32) -> bool {
    for c in 0..4 {
        for r in 0..4 {
            let va = a.cols[c][r];
            let vb = b.cols[c][r];
            if !va.is_finite() || !vb.is_finite() || (va - vb).abs() > eps {
                return false;
            }
        }
    }
    true
}

fn cap_gpu_texture_mips(tex: GpuTexture, max_mip_dim: u32) -> GpuTexture {
    match tex {
        GpuTexture::Rgba(asset) => GpuTexture::Rgba(cap_texture_asset_mips(asset, max_mip_dim)),
        other => other,
    }
}

/// Normalizes a slice of [`SkinnedMaterialSpec`]s once on template ingestion so repeated
/// `build_slot` calls reuse pre-capped CPU [`GpuTexture`] mip chains with zero per-slot CPU
/// downscaling or mip generation (**UNVERIFIED** host cache).
fn prepare_cached_material_specs(
    materials: Vec<SkinnedMaterialSpec>,
    max_mip_dim: u32,
) -> Vec<SkinnedMaterialSpec> {
    materials
        .into_iter()
        .map(|mut spec| {
            spec.gpu_diffuse = spec
                .gpu_diffuse
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.base
                        .diffuse
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_normal = spec
                .gpu_normal
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.base
                        .normal
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_emissive = spec
                .gpu_emissive
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.base
                        .emissive
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_masks = spec
                .gpu_masks
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.masks
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_pattern = spec
                .gpu_pattern
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.pattern
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_decal = spec
                .gpu_decal
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.decal
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec.gpu_reflect = spec
                .gpu_reflect
                .take()
                .map(|t| cap_gpu_texture_mips(t, max_mip_dim))
                .or_else(|| {
                    spec.reflect
                        .take()
                        .map(|t| GpuTexture::Rgba(cap_texture_asset_mips(t, max_mip_dim)))
                });
            spec
        })
        .collect()
}

const LOOT_OVERLAY_VERTEX_BYTES: usize = 40;
const LOOT_OVERLAY_UNIFORM_BYTES: usize = 192;
/// Worst-case vertices per visible loot container: up to 2 LEDs (bezel + lens = 12 verts each) +
/// 1 dark interior cavity backing quad (6 verts) = 30 vertices.
const MAX_OVERLAY_VERTS_PER_CONTAINER: usize = MAX_LED_INDICATORS_PER_CONTAINER * 12 + 6;
/// Pre-allocated GPU overlay vertex capacity across all [`MAX_VISIBLE_LOOT_CONTAINERS`] containers
/// (allocated ONCE per target format so per-frame updates perform zero GPU allocations).
const MAX_LOOT_OVERLAY_VERTICES: usize = MAX_VISIBLE_LOOT_CONTAINERS * MAX_OVERLAY_VERTS_PER_CONTAINER;

const LOOT_OVERLAY_SHADER: &str = r#"
struct OverlayGlobals {
    view_proj: mat4x4<f32>,
    // xyz = sun dir, w = fog_start
    sun_dir: vec4<f32>,
    // xyz = sun linear rgb, w = fog_end
    sun: vec4<f32>,
    // xyz = sky upper rgb, w = fog_max_opacity
    sky_upper: vec4<f32>,
    // xyz = sky lower rgb, w = fog_height
    sky_lower: vec4<f32>,
    // x = exposure, y = fog_density, z = fog_height_falloff, w = fog_inscatter_strength
    params: vec4<f32>,
    // xyz = camera world eye (uu), w = 1.0
    camera_pos: vec4<f32>,
    // xyz = fog linear rgb, w = fog_extinction_distance
    fog_color: vec4<f32>,
    // x = is_slab (0/1), y/z/w = reserved
    fog_flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: OverlayGlobals;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color_mode: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color_mode: vec4<f32>,
) -> VsOut {
    var out: VsOut;
    out.clip = globals.view_proj * vec4<f32>(position, 1.0);
    out.world_pos = position;
    out.normal = normal;
    out.color_mode = color_mode;
    return out;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var rgb: vec3<f32>;
    if (in.color_mode.a >= 0.5) {
        // HDR unlit mechanical status LED (BL2 closed green / opened red; UNVERIFIED).
        rgb = max(in.color_mode.rgb, vec3<f32>(0.0));
    } else {
        // Lit dark matte bezel or opened-chest dark interior cavity liner.
        let n_len = length(in.normal);
        var n = select(vec3<f32>(0.0, 0.0, 1.0), in.normal / n_len, n_len > 1e-6);
        if (!front) {
            n = -n;
        }
        let sun_len = length(globals.sun_dir.xyz);
        var sun_term = vec3<f32>(0.0);
        if (sun_len > 1e-6) {
            let sun_u = globals.sun_dir.xyz / sun_len;
            sun_term = globals.sun.rgb * max(dot(n, sun_u), 0.0);
        }
        let up_t = 0.5 * n.z + 0.5;
        let down_t = 0.5 - 0.5 * n.z;
        let sky = (up_t * up_t) * globals.sky_upper.rgb + (down_t * down_t) * globals.sky_lower.rgb;
        rgb = max(in.color_mode.rgb, vec3<f32>(0.0)) * (sky + sun_term) * globals.params.x;
    }

    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let to_pt = in.world_pos - globals.camera_pos.xyz;
    let eye_dist = length(to_pt);
    if (fog_max > 0.0 && eye_dist > 140.0) {
        let fog_start = max(globals.sun_dir.w, 0.0);
        let d_eff = max(eye_dist - fog_start, 0.0);
        var factor = 0.0;
        let density = max(globals.params.y, 0.0);
        if (density > 0.0 && d_eff > 0.0) {
            let falloff = max(globals.params.z, 0.0);
            let h0 = globals.camera_pos.z - globals.sky_lower.w;
            let dz = to_pt.z;
            let c0 = clamp(h0 * falloff, -40.0, 40.0);
            let d_term = density * exp(-c0) * d_eff;
            let k = dz * falloff;
            var integral = d_term;
            if (abs(k) > 1e-4) {
                integral = d_term * ((1.0 - exp(-clamp(k, -40.0, 40.0))) / k);
            }
            factor = clamp(1.0 - exp(-max(integral, 0.0)), 0.0, fog_max);
        } else {
            let fog_end = max(globals.sun.w, fog_start + 1.0);
            factor = clamp((eye_dist - fog_start) / (fog_end - fog_start), 0.0, 1.0) * fog_max;
        }
        rgb = mix(rgb, globals.fog_color.rgb, factor);
    }
    return vec4<f32>(rgb, 1.0);
}
"#;

#[derive(Debug, Clone, Copy)]
struct LootOverlayVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color_mode: [f32; 4],
}

fn push_overlay_quad(
    out: &mut Vec<LootOverlayVertex>,
    center: [f32; 3],
    normal: [f32; 3],
    tu: [f32; 3],
    tv: [f32; 3],
    half_u: f32,
    half_v: f32,
    color_rgb: [f32; 3],
    is_emissive: bool,
) {
    if out.len() + 6 > MAX_LOOT_OVERLAY_VERTICES {
        return;
    }
    if !center.iter().all(|c| c.is_finite())
        || !normal.iter().all(|c| c.is_finite())
        || !tu.iter().all(|c| c.is_finite())
        || !tv.iter().all(|c| c.is_finite())
        || !(half_u.is_finite() && half_u > 0.0)
        || !(half_v.is_finite() && half_v > 0.0)
    {
        return;
    }
    let corner = |su: f32, sv: f32| -> [f32; 3] {
        [
            center[0] + tu[0] * (su * half_u) + tv[0] * (sv * half_v),
            center[1] + tu[1] * (su * half_u) + tv[1] * (sv * half_v),
            center[2] + tu[2] * (su * half_u) + tv[2] * (sv * half_v),
        ]
    };
    let p00 = corner(-1.0, -1.0);
    let p10 = corner(1.0, -1.0);
    let p11 = corner(1.0, 1.0);
    let p01 = corner(-1.0, 1.0);
    let color_mode = [
        color_rgb[0],
        color_rgb[1],
        color_rgb[2],
        if is_emissive { 1.0 } else { 0.0 },
    ];
    let v = |position: [f32; 3]| LootOverlayVertex {
        position,
        normal,
        color_mode,
    };
    out.extend_from_slice(&[v(p00), v(p10), v(p11), v(p00), v(p11), v(p01)]);
}

fn pack_overlay_vertices_into(verts: &[LootOverlayVertex], bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.reserve(verts.len() * LOOT_OVERLAY_VERTEX_BYTES);
    for v in verts {
        for f in v.position {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.normal {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.color_mode {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
}

fn pack_overlay_uniforms_into(
    view_proj: &Mat4,
    camera_eye_uu: [f32; 3],
    lighting: &Lighting,
    bytes: &mut Vec<u8>,
) {
    bytes.clear();
    bytes.reserve(LOOT_OVERLAY_UNIFORM_BYTES);
    for col in &view_proj.cols {
        for f in col {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    let fog = lighting.fog.sanitized();
    let floats: [f32; 32] = [
        lighting.sun_direction[0],
        lighting.sun_direction[1],
        lighting.sun_direction[2],
        fog.start,
        lighting.sun[0],
        lighting.sun[1],
        lighting.sun[2],
        fog.end,
        lighting.sky_upper[0],
        lighting.sky_upper[1],
        lighting.sky_upper[2],
        fog.max_opacity,
        lighting.sky_lower[0],
        lighting.sky_lower[1],
        lighting.sky_lower[2],
        fog.height,
        lighting.exposure,
        fog.density,
        fog.height_falloff,
        fog.inscatter_strength,
        camera_eye_uu[0],
        camera_eye_uu[1],
        camera_eye_uu[2],
        1.0,
        fog.color[0],
        fog.color[1],
        fog.color[2],
        fog.extinction_distance,
        if fog.is_slab { 1.0 } else { 0.0 },
        0.0,
        0.0,
        0.0,
    ];
    for f in floats {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    debug_assert_eq!(bytes.len(), LOOT_OVERLAY_UNIFORM_BYTES);
}

/// Zero-allocation per-frame GPU overlay renderer for loot container green/red status LEDs and
/// opened weapon-chest / ammo-crate dark interior cavity backing plates.
///
/// Allocates its pipeline, bind group, uniform buffer, and bounded dynamic vertex buffer ONCE per
/// `target_format`, then streams updates in place via `queue.write_buffer` (**UNVERIFIED**).
struct LootOverlayRenderer {
    target_format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    vertex_buf: wgpu::Buffer,
    vertex_count: u32,
}

impl LootOverlayRenderer {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loot container overlay shader"),
            source: wgpu::ShaderSource::Wgsl(LOOT_OVERLAY_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loot container overlay globals layout"),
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
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loot container overlay uniforms"),
            size: LOOT_OVERLAY_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertex_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loot container overlay vertices"),
            size: (MAX_LOOT_OVERLAY_VERTICES * LOOT_OVERLAY_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loot container overlay globals"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("loot container overlay pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loot container overlay pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: LOOT_OVERLAY_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32x4
                    ],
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
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            target_format,
            pipeline,
            bind_group,
            uniform_buf,
            vertex_buf,
            vertex_count: 0,
        }
    }

    fn upload(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        verts: &[LootOverlayVertex],
        vert_bytes: &mut Vec<u8>,
        uniform_bytes: &mut Vec<u8>,
    ) {
        let count = verts.len().min(MAX_LOOT_OVERLAY_VERTICES);
        self.vertex_count = count as u32;
        if count == 0 {
            return;
        }
        pack_overlay_uniforms_into(view_proj, camera_eye_uu, lighting, uniform_bytes);
        pack_overlay_vertices_into(&verts[..count], vert_bytes);
        queue.write_buffer(&self.uniform_buf, 0, uniform_bytes);
        queue.write_buffer(&self.vertex_buf, 0, vert_bytes);
    }

    fn draw_in(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

struct GpuLootTemplate {
    mesh: SkeletalMesh,
    skeleton: Skeleton,
    normals: Vec<[f32; 3]>,
    /// Pre-downscaled & mip-chained per-section material specs prepared ONCE when the template is
    /// ingested so [`Self::build_slot`] never re-runs CPU `rgba_to_gpu_texture` mip generation.
    prepared_materials: Vec<SkinnedMaterialSpec>,
    sockets: Vec<SkeletalSocket>,
    open_clip: Option<(BoundClip, f32)>,
    /// Bone-tracked status-LED indicator quad specs (empty for organic/non-mechanical containers).
    led_indicators: Vec<LootLedIndicatorSpec>,
    /// Dark matte interior cavity backing plate drawn when opened (weapon chests & hollow crates).
    cavity_backing: Option<LootCavityBackingSpec>,
    /// Bounded anti-z-fighting floor clearance lift (uu) for flat-bottomed containers.
    ground_lift_z_uu: f32,
}

impl GpuLootTemplate {
    fn from_loaded(loaded: LoadedLootContainerTemplate) -> Option<Self> {
        let skeleton = Skeleton::new(&loaded.mesh).ok()?;
        let normals = if loaded.normals.len() == loaded.mesh.vertices.len()
            && loaded
                .normals
                .iter()
                .all(|n| n.iter().all(|c| c.is_finite()))
        {
            loaded.normals
        } else {
            bind_normals(&loaded.mesh)
        };
        let supports_led = loot_container_hint_supports_status_led(loaded.hint);
        let led_indicators = if supports_led {
            derive_led_indicators(loaded.hint, &loaded.mesh, &loaded.material_emissives)
        } else {
            Vec::new()
        };
        let cavity_backing =
            derive_cavity_backing(loaded.hint, &loaded.mesh, &skeleton, &loaded.sockets);
        let ground_lift_z_uu = container_ground_lift_z_uu(
            &loaded.mesh,
            &skeleton,
            loaded.open_clip.as_ref(),
            loaded.hint,
        );
        let fallback = fallback_color_for_hint(loaded.hint);
        let (ink_strength, rim_strength, specular_intensity) =
            if loaded.hint == LootContainerMeshHint::BullymongPile {
                (
                    BULLYMONG_PILE_INK_STRENGTH,
                    BULLYMONG_PILE_RIM_STRENGTH,
                    BULLYMONG_PILE_SPECULAR_INTENSITY,
                )
            } else {
                (
                    STORY_ACTOR_INK_STRENGTH,
                    STORY_ACTOR_RIM_STRENGTH,
                    STORY_ACTOR_SPECULAR_INTENSITY,
                )
            };
        let max_section_mat = loaded
            .mesh
            .sections
            .iter()
            .map(|s| s.material.saturating_add(1))
            .max()
            .unwrap_or(0);
        let slot_count = max_section_mat.max(loaded.mesh.materials.len()).max(1);
        let mut prepared_materials = Vec::with_capacity(slot_count);
        for slot_idx in 0..slot_count {
            let dif_label = format!("loot_{:?}_{slot_idx}_dif", loaded.hint);
            let nrm_label = format!("loot_{:?}_{slot_idx}_nrm", loaded.hint);
            let emi_label = format!("loot_{:?}_{slot_idx}_emi", loaded.hint);
            let gpu_diffuse = loaded
                .material_diffuses
                .get(slot_idx)
                .and_then(|opt| opt.as_ref())
                .and_then(|(w, h, rgba)| {
                    rgba_to_gpu_texture(&dif_label, *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                });
            let gpu_normal = loaded
                .material_normals
                .get(slot_idx)
                .and_then(|opt| opt.as_ref())
                .and_then(|(w, h, rgba)| {
                    rgba_to_gpu_texture(&nrm_label, *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                });
            let gpu_emissive = if supports_led {
                loaded
                    .material_emissives
                    .get(slot_idx)
                    .and_then(|opt| opt.as_ref())
                    .and_then(|(w, h, rgba)| {
                        rgba_to_gpu_texture(&emi_label, *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                    })
            } else {
                None
            };
            let emissive_color = if gpu_emissive.is_some() {
                LOOT_CONTAINER_LED_GREEN_EMISSIVE
            } else {
                [0.0, 0.0, 0.0]
            };
            prepared_materials.push(SkinnedMaterialSpec {
                base: SkinnedMaterialInput {
                    color_fallback: fallback,
                    emissive_color,
                    alpha_clip: None,
                    ..SkinnedMaterialInput::default()
                },
                gpu_diffuse,
                gpu_normal,
                gpu_emissive,
                ink_strength,
                rim_strength,
                specular_intensity,
                specular_power: STORY_ACTOR_SPECULAR_POWER,
                ..SkinnedMaterialSpec::default()
            });
        }
        Some(Self {
            mesh: loaded.mesh,
            skeleton,
            normals,
            prepared_materials,
            sockets: loaded.sockets,
            open_clip: loaded.open_clip,
            led_indicators,
            cavity_backing,
            ground_lift_z_uu,
        })
    }

    fn build_slot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
    ) -> Result<SkinnedMesh, String> {
        SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            shared,
            &self.mesh,
            Some(&self.normals),
            &self.prepared_materials,
            Some(LOOT_CONTAINER_MIP_CAP),
        )
    }
}

/// Pool slot wrapping a container [`SkinnedMesh`] with dirty-state tracking so stationary
/// containers skip redundant GPU compute skinning dispatches and CPU `skeleton.sample` work
/// (**UNVERIFIED** host render cache).
struct ContainerPoolSlot {
    mesh: SkinnedMesh,
    skinned_once: bool,
    last_skinned_open_fraction: f32,
    last_skinned_lid_pitch_rad: f32,
    last_world_mat: Option<Mat4>,
    /// Cached bone skin palette from the most recent skin pass so stationary frames transform
    /// bone-tracked status LEDs and cavity backing with zero re-skinning and zero allocations.
    last_palette: Vec<Mat4>,
    owner_container_id: Option<u32>,
}

/// Pooled GPU renderer for all cooked 3D skeletal loot containers in the active map.
pub struct LootContainerMeshLayer {
    templates: DetMap<LootContainerMeshHint, GpuLootTemplate>,
    pools: DetMap<LootContainerMeshHint, Vec<ContainerPoolSlot>>,
    active_draws: Vec<(LootContainerMeshHint, usize)>,
    shared: Option<Arc<SkinnedSharedPipelines>>,
    overlay: Option<LootOverlayRenderer>,
    overlay_verts: Vec<LootOverlayVertex>,
    overlay_bytes: Vec<u8>,
    overlay_uniform_bytes: Vec<u8>,
    overlay_gpu_allocations: u64,
    /// Registered world placements keyed by container key (`object_path` or `id.to_string()`),
    /// backing [`Self::container_socket_world_pose`].
    container_poses: DetMap<String, (LootContainerMeshHint, [f32; 3], f32)>,
    last_skin_dispatches: usize,
    total_skin_dispatches: u64,
}

impl LootContainerMeshLayer {
    pub fn new() -> Self {
        Self {
            templates: DetMap::new(),
            pools: DetMap::new(),
            active_draws: Vec::new(),
            shared: None,
            overlay: None,
            overlay_verts: Vec::with_capacity(MAX_LOOT_OVERLAY_VERTICES),
            overlay_bytes: Vec::with_capacity(MAX_LOOT_OVERLAY_VERTICES * LOOT_OVERLAY_VERTEX_BYTES),
            overlay_uniform_bytes: Vec::with_capacity(LOOT_OVERLAY_UNIFORM_BYTES),
            overlay_gpu_allocations: 0,
            container_poses: DetMap::new(),
            last_skin_dispatches: 0,
            total_skin_dispatches: 0,
        }
    }

    /// Compute skinning dispatches recorded during the most recent [`Self::prepare`] call.
    pub fn last_skin_dispatches(&self) -> usize {
        self.last_skin_dispatches
    }

    /// Cumulative compute skinning dispatches recorded across all [`Self::prepare`] calls.
    pub fn total_skin_dispatches(&self) -> u64 {
        self.total_skin_dispatches
    }

    /// Cumulative GPU overlay pipeline/buffer allocations (should stay `1` for steady target format).
    pub fn overlay_gpu_allocations(&self) -> u64 {
        self.overlay_gpu_allocations
    }

    /// Number of overlay vertices uploaded for the most recent [`Self::prepare`] call.
    pub fn last_overlay_vertex_count(&self) -> u32 {
        self.overlay.as_ref().map_or(0, |o| o.vertex_count)
    }

    /// Returns the derived local LED indicator specs for container archetype `hint`, if loaded.
    pub fn template_led_indicators(&self, hint: LootContainerMeshHint) -> &[LootLedIndicatorSpec] {
        self.templates
            .get(&hint)
            .map(|t| t.led_indicators.as_slice())
            .unwrap_or(&[])
    }

    /// Returns the derived dark interior cavity backing spec for container archetype `hint`, if any.
    pub fn template_cavity_backing(
        &self,
        hint: LootContainerMeshHint,
    ) -> Option<LootCavityBackingSpec> {
        self.templates.get(&hint).and_then(|t| t.cavity_backing)
    }

    /// Returns the anti-z-fighting floor clearance lift (uu) computed for archetype `hint`.
    pub fn template_ground_lift_z_uu(&self, hint: LootContainerMeshHint) -> f32 {
        self.templates
            .get(&hint)
            .map_or(0.0, |t| t.ground_lift_z_uu)
    }

    /// Registers a container's archetype and world placement `(pos_uu, yaw_rad)` under
    /// `container_key` so [`Self::container_socket_world_pose`] can evaluate its cooked
    /// `SkeletalMeshSocket` poses at any `open_fraction`.
    pub fn register_container_pose(
        &mut self,
        container_key: impl Into<String>,
        hint: LootContainerMeshHint,
        pos_uu: [f32; 3],
        yaw_rad: f32,
    ) {
        if pos_uu.iter().all(|c| c.is_finite()) && yaw_rad.is_finite() {
            self.container_poses
                .insert(container_key.into(), (hint, pos_uu, yaw_rad));
        }
    }

    /// Evaluates `actor_world * bone_open_pose * socket_local` for an explicit container archetype
    /// and placement `(actor_pos_uu, actor_yaw_rad)`, returning `(world_pos_uu, yaw_deg, pitch_deg)`.
    ///
    /// Falls back cleanly to the first cooked socket or an interior shelf pose if `socket_name` or
    /// the skeletal template is not yet loaded (**UNVERIFIED**).
    pub fn socket_world_pose_for_placement(
        &self,
        hint: LootContainerMeshHint,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32)> {
        if let Some(tmpl) = self.templates.get(&hint) {
            eval_socket_pose_on_skeleton(
                hint,
                &tmpl.skeleton,
                &tmpl.sockets,
                tmpl.open_clip.as_ref(),
                actor_pos_uu,
                actor_yaw_rad,
                socket_name,
                open_fraction,
            )
        } else {
            fallback_interior_shelf_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name)
        }
    }

    /// Returns the exact cooked `Open` animation duration in seconds for `hint`, falling back to
    /// [`LootContainerMeshHint::open_duration_s`] when the template is not yet loaded.
    pub fn open_duration_secs(&self, hint: LootContainerMeshHint) -> f32 {
        self.templates
            .get(&hint)
            .and_then(|t| t.open_clip.as_ref().map(|(_, d)| *d))
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or_else(|| hint.open_duration_s())
    }

    /// Exports a lightweight CPU [`ContainerSocketPoseTable`] snapshot of all currently loaded
    /// container templates.
    pub fn socket_pose_table(&self) -> ContainerSocketPoseTable {
        let mut table = ContainerSocketPoseTable::new();
        for (&hint, tmpl) in &self.templates {
            table.entries.insert(
                hint,
                ContainerSocketEntry {
                    skeleton: tmpl.skeleton.clone(),
                    sockets: tmpl.sockets.clone(),
                    open_clip: tmpl.open_clip.clone(),
                },
            );
        }
        table
    }

    /// Evaluates `actor_world * bone_open_pose * socket_local` for registered container
    /// `container_key` (registered via [`Self::register_container_pose`] or automatically by
    /// `id.to_string()` during [`Self::prepare`]), returning `(world_pos_uu, yaw_deg, pitch_deg)`.
    ///
    /// Falls back cleanly to an interior shelf pose if `socket_name` is absent on the mesh
    /// (**UNVERIFIED**).
    pub fn container_socket_world_pose(
        &self,
        container_key: &str,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32)> {
        let &(hint, pos_uu, yaw_rad) = self.container_poses.get(container_key)?;
        self.socket_world_pose_for_placement(hint, pos_uu, yaw_rad, socket_name, open_fraction)
    }

    /// Returns the cooked `SkeletalSocket` slice loaded for container archetype `hint`, if any.
    pub fn template_sockets(&self, hint: LootContainerMeshHint) -> &[SkeletalSocket] {
        self.templates
            .get(&hint)
            .map(|t| t.sockets.as_slice())
            .unwrap_or(&[])
    }

    /// Ingests decoded loot container templates produced by [`LootContainerMeshLoadHandle`].
    pub fn ingest_loaded(&mut self, loaded: LoadedLootContainerTemplates) {
        for (hint, tmpl) in loaded {
            if let Some(gpu_tmpl) = GpuLootTemplate::from_loaded(tmpl) {
                self.pools.remove(&hint);
                self.templates.insert(hint, gpu_tmpl);
            }
        }
    }

    pub fn loaded_template_count(&self) -> usize {
        self.templates.len()
    }

    pub fn has_ready_draws(&self) -> bool {
        !self.active_draws.is_empty()
    }

    /// Updates poses & transforms for the nearest visible loot containers around `camera_eye_uu`.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        containers: &[LootContainerTransformUpdate],
    ) {
        self.active_draws.clear();
        self.last_skin_dispatches = 0;
        self.overlay_verts.clear();
        if let Some(ov) = &mut self.overlay {
            ov.vertex_count = 0;
        }
        if self.templates.is_empty() || containers.is_empty() {
            return;
        }
        if !camera_eye_uu.iter().all(|c| c.is_finite()) {
            return;
        }

        let need_new = self
            .shared
            .as_ref()
            .is_none_or(|s| s.target_format() != target_format);
        let shared = match (shared_pipelines, need_new) {
            (Some(s), _) if s.target_format() == target_format => {
                if self.shared.as_ref().is_some_and(|old| !Arc::ptr_eq(old, &s)) {
                    self.pools.clear();
                }
                self.shared = Some(Arc::clone(&s));
                s
            }
            (_, false) => Arc::clone(self.shared.as_ref().expect("shared checked above")),
            _ => {
                let s = Arc::new(SkinnedSharedPipelines::new(device, target_format));
                self.pools.clear();
                self.shared = Some(Arc::clone(&s));
                s
            }
        };

        let need_overlay = self
            .overlay
            .as_ref()
            .is_none_or(|ov| ov.target_format != target_format);
        if need_overlay {
            self.overlay = Some(LootOverlayRenderer::new(device, target_format));
            self.overlay_gpu_allocations = self.overlay_gpu_allocations.saturating_add(1);
        }

        // Keep registered container poses fresh for `container_socket_world_pose` queries.
        for c in containers {
            if c.pos.iter().all(|v| v.is_finite()) && c.yaw_rad.is_finite() {
                self.container_poses
                    .insert(c.id.to_string(), (c.mesh_hint, c.pos, c.yaw_rad));
            }
        }

        // Rank valid containers by squared distance from camera, capped to `MAX_VISIBLE_LOOT_CONTAINERS`.
        let max_d2 = f64::from(MAX_LOOT_CONTAINER_DRAW_DIST_UU)
            * f64::from(MAX_LOOT_CONTAINER_DRAW_DIST_UU);
        let mut ranked: Vec<(f64, usize)> = Vec::new();
        for (idx, c) in containers.iter().enumerate() {
            if !c.pos.iter().all(|v| v.is_finite()) || !c.yaw_rad.is_finite() {
                continue;
            }
            if !self.templates.contains_key(&c.mesh_hint) {
                continue;
            }
            let dx = f64::from(c.pos[0]) - f64::from(camera_eye_uu[0]);
            let dy = f64::from(c.pos[1]) - f64::from(camera_eye_uu[1]);
            let dz = f64::from(c.pos[2]) - f64::from(camera_eye_uu[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() && d2 <= max_d2 {
                ranked.push((d2, idx));
            }
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        ranked.truncate(MAX_VISIBLE_LOOT_CONTAINERS);

        // Group visible containers by archetype so each container stickily reuses its own pool
        // slot across camera movement (avoiding spurious re-skins when distance order swaps).
        let mut by_hint: DetMap<LootContainerMeshHint, Vec<usize>> = DetMap::new();
        for (_, c_idx) in ranked {
            by_hint
                .entry(containers[c_idx].mesh_hint)
                .or_default()
                .push(c_idx);
        }

        for (hint, indices) in by_hint {
            let Some(tmpl) = self.templates.get(&hint) else {
                continue;
            };
            let pool = self.pools.entry(hint).or_default();
            let mut claimed = vec![false; pool.len()];
            let mut assignments: Vec<Option<usize>> = vec![None; indices.len()];

            // Pass 1: preserve existing slot ownership for visible containers.
            for (pos, &c_idx) in indices.iter().enumerate() {
                let cid = containers[c_idx].id;
                if let Some(slot_idx) = pool
                    .iter()
                    .enumerate()
                    .position(|(si, s)| !claimed[si] && s.owner_container_id == Some(cid))
                {
                    claimed[slot_idx] = true;
                    assignments[pos] = Some(slot_idx);
                }
            }

            // Pass 2: reuse any unclaimed slot or allocate a fresh slot on demand.
            for (pos, &c_idx) in indices.iter().enumerate() {
                let c = &containers[c_idx];
                // Apply bounded anti-z-fighting floor lift for flat-bottomed containers (`0.0` for
                // intentionally buried skirts/posts such as BullymongPile / Mailbox).
                let Some(world_mat) =
                    story_actor_world_matrix(c.pos, c.yaw_rad, 1.0, -tmpl.ground_lift_z_uu)
                else {
                    continue;
                };
                let slot_idx = if let Some(si) = assignments[pos] {
                    si
                } else if let Some(free_si) = claimed.iter().position(|&used| !used) {
                    claimed[free_si] = true;
                    free_si
                } else {
                    match tmpl.build_slot(device, queue, Arc::clone(&shared)) {
                        Ok(mesh) => {
                            let new_idx = pool.len();
                            pool.push(ContainerPoolSlot {
                                mesh,
                                skinned_once: false,
                                last_skinned_open_fraction: f32::NAN,
                                last_skinned_lid_pitch_rad: f32::NAN,
                                last_world_mat: None,
                                last_palette: vec![Mat4::IDENTITY; tmpl.skeleton.bone_count()],
                                owner_container_id: None,
                            });
                            claimed.push(true);
                            new_idx
                        }
                        Err(_) => continue,
                    }
                };

                let open_fraction = sanitize_open_fraction(c.lid_open_fraction);
                let lid_pitch = if c.lid_pitch_rad.is_finite() {
                    c.lid_pitch_rad.clamp(0.0, 2.35)
                } else {
                    0.0
                };

                let Some(slot) = pool.get_mut(slot_idx) else {
                    continue;
                };
                let pitch_unchanged = tmpl.open_clip.is_some()
                    || (lid_pitch - slot.last_skinned_lid_pitch_rad).abs() < 1e-4;
                let open_unchanged = slot.skinned_once
                    && (open_fraction - slot.last_skinned_open_fraction).abs() < 1e-4
                    && pitch_unchanged;
                let world_unchanged = slot
                    .last_world_mat
                    .is_some_and(|prev| mat4_approx_eq(&prev, &world_mat, 1e-5));
                if !open_unchanged || !world_unchanged {
                    let (_, affines) = evaluate_container_pose(
                        &tmpl.skeleton,
                        tmpl.open_clip.as_ref(),
                        hint,
                        open_fraction,
                        lid_pitch,
                    );
                    slot.last_palette.clear();
                    slot.last_palette
                        .extend(affines.iter().map(ToEngine::to_engine));
                    if slot
                        .mesh
                        .skin(queue, encoder, &slot.last_palette, &world_mat)
                        .is_err()
                    {
                        continue;
                    }
                    slot.skinned_once = true;
                    slot.last_skinned_open_fraction = open_fraction;
                    slot.last_skinned_lid_pitch_rad = lid_pitch;
                    slot.last_world_mat = Some(world_mat);
                    self.last_skin_dispatches += 1;
                    self.total_skin_dispatches = self.total_skin_dispatches.saturating_add(1);
                }

                // Drive green/red mechanical status indicators (zero per-frame GPU allocations):
                // closed mechanical containers illuminate cooked green `p_emissive` (`scale = 1.0`)
                // plus green bone-tracked LED lens; opening/opened containers extinguish cooked green
                // (`scale = 0.0`) and switch the LED lens cleanly to BL2 red. Organic/trash piles
                // keep emissive disabled and emit zero LED geometry.
                let supports_led = loot_container_supports_status_led(c.mesh_hint, c.kind);
                let led_state = loot_container_led_state(open_fraction);
                slot.mesh.set_emissive_scale(if supports_led && !led_state.is_opened() {
                    1.0
                } else {
                    0.0
                });

                if supports_led {
                    let led_rgb = led_state.emissive_rgb();
                    for led in &tmpl.led_indicators {
                        let skin_mat = slot
                            .last_palette
                            .get(led.bone_idx)
                            .copied()
                            .unwrap_or(Mat4::IDENTITY);
                        let (Some(center), Some(normal), Some(tu), Some(tv)) = (
                            transform_local_point_with_skin(&world_mat, &skin_mat, led.local_center),
                            transform_local_dir_with_skin(&world_mat, &skin_mat, led.local_normal),
                            transform_local_dir_with_skin(&world_mat, &skin_mat, led.local_tangent_u),
                            transform_local_dir_with_skin(&world_mat, &skin_mat, led.local_tangent_v),
                        ) else {
                            continue;
                        };
                        if led.draw_bezel {
                            let bezel_center = [
                                center[0] - normal[0] * 0.14,
                                center[1] - normal[1] * 0.14,
                                center[2] - normal[2] * 0.14,
                            ];
                            push_overlay_quad(
                                &mut self.overlay_verts,
                                bezel_center,
                                normal,
                                tu,
                                tv,
                                led.half_u * 1.38,
                                led.half_v * 1.45,
                                LOOT_LED_BEZEL_COLOR,
                                false,
                            );
                        }
                        push_overlay_quad(
                            &mut self.overlay_verts,
                            center,
                            normal,
                            tu,
                            tv,
                            led.half_u,
                            led.half_v,
                            led_rgb,
                            true,
                        );
                    }
                }

                // Seal opened weapon-chest & hollow-crate cavities with a dark matte interior
                // backing liner so looking into an opened chest never exposes underside gaps.
                if led_state.is_opened()
                    && let Some(cavity) = tmpl.cavity_backing
                {
                    let skin_mat = slot
                        .last_palette
                        .get(cavity.bone_idx)
                        .copied()
                        .unwrap_or(Mat4::IDENTITY);
                    if let (Some(center), Some(normal), Some(tu), Some(tv)) = (
                        transform_local_point_with_skin(&world_mat, &skin_mat, cavity.center),
                        transform_local_dir_with_skin(&world_mat, &skin_mat, [0.0, 0.0, 1.0]),
                        transform_local_dir_with_skin(&world_mat, &skin_mat, [1.0, 0.0, 0.0]),
                        transform_local_dir_with_skin(&world_mat, &skin_mat, [0.0, 1.0, 0.0]),
                    ) {
                        push_overlay_quad(
                            &mut self.overlay_verts,
                            center,
                            normal,
                            tu,
                            tv,
                            cavity.half_x,
                            cavity.half_y,
                            LOOT_CAVITY_BACKING_COLOR,
                            false,
                        );
                    }
                }

                slot.owner_container_id = Some(c.id);
                slot.mesh.set_view(queue, view_projection, lighting);
                self.active_draws.push((hint, slot_idx));
            }
        }

        if let Some(overlay) = &mut self.overlay {
            overlay.upload(
                queue,
                view_projection,
                camera_eye_uu,
                lighting,
                &self.overlay_verts,
                &mut self.overlay_bytes,
                &mut self.overlay_uniform_bytes,
            );
        }
    }

    /// Issues draw calls for all prepared loot containers (plus their zero-allocation status LEDs
    /// and opened-chest interior cavity backing plates) in the active opaque render pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for &(hint, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(&hint).and_then(|p| p.get(slot_idx)) {
                slot.mesh.draw_in(pass);
            }
        }
        if let Some(overlay) = &self.overlay {
            overlay.draw_in(pass);
        }
    }
}

impl Default for LootContainerMeshLayer {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3D World Pickup Mesh Renderer (`WorldPickupMeshLayer`)
// ---------------------------------------------------------------------------------------------------------------

/// Computes the engine-space world placement matrix for a 3D world loot pickup at `position_uu`,
/// oriented by `(yaw_deg, pitch_deg)` and uniformly scaled by `scale` (**UNVERIFIED**).
///
/// Matches the UE3 `+X` forward / `+Y` right / `+Z` up convention of [`crate::frame::Affine`].
/// Returns `None` if any input is non-finite or `scale <= 0.0`.
pub fn world_pickup_matrix(
    position_uu: [f32; 3],
    yaw_deg: f32,
    pitch_deg: f32,
    scale: f32,
) -> Option<Mat4> {
    if !position_uu.iter().all(|c| c.is_finite())
        || !yaw_deg.is_finite()
        || !pitch_deg.is_finite()
        || !(scale.is_finite() && scale > 0.0)
    {
        return None;
    }
    let yaw = f64::from(yaw_deg).to_radians();
    let pitch = f64::from(pitch_deg).to_radians();
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let (sp, cp) = (sin_f64(pitch), cos_f64(pitch));
    let s = f64::from(scale);
    let affine = Affine {
        rows: [
            [cp * cy * s, cp * sy * s, sp * s],
            [-sy * s, cy * s, 0.0],
            [-sp * cy * s, -sp * sy * s, cp * s],
        ],
        translation: [
            f64::from(position_uu[0]),
            f64::from(position_uu[1]),
            f64::from(position_uu[2]),
        ],
    };
    if !affine.is_finite() {
        return None;
    }
    let mat = affine.to_engine();
    mat.is_finite().then_some(mat)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum WorldPickupMeshKey {
    StaticOrGear(GearVisualSpec),
    Weapon(String),
    FallbackBox([u8; 3]),
}

fn weapon_pickup_cache_signature(slot: &LoadoutSlot) -> String {
    let mut sig = format!(
        "{:?}|{}|{}|{}",
        slot.weapon_type,
        slot.display_name,
        slot.rarity_name,
        slot.gestalt_def_path.as_deref().unwrap_or("")
    );
    if let Some(skin) = slot.skin_material_path.as_deref() {
        sig.push('|');
        sig.push_str(skin);
    }
    for frag in &slot.gestalt_fragments {
        sig.push(',');
        sig.push_str(frag);
    }
    sig
}

fn quantize_rgb_u8(rgb: [f32; 3]) -> [u8; 3] {
    let q = |c: f32| -> u8 {
        if c.is_finite() {
            (c.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            160
        }
    };
    [q(rgb[0]), q(rgb[1]), q(rgb[2])]
}

fn fallback_rgb_for_pickup(kind: &LootPickup3dKind) -> [f32; 3] {
    match kind {
        LootPickup3dKind::Weapon { slot } => {
            if slot.rarity_color.iter().all(|c| c.is_finite() && *c >= 0.0) {
                slot.rarity_color
            } else {
                [0.65, 0.68, 0.72]
            }
        }
        LootPickup3dKind::Gear { rarity_color, .. }
        | LootPickup3dKind::StaticPickup { rarity_color, .. } => {
            if rarity_color.iter().all(|c| c.is_finite() && *c >= 0.0) {
                *rarity_color
            } else {
                [0.85, 0.75, 0.25]
            }
        }
    }
}

/// Computes the upward Z lift (uu) needed so a 3D pickup mesh rests with its lowest vertex flush
/// on `z = 0` (`(-min_z).max(0.0)`) rather than dipping beneath a container tray or floor surface.
///
/// Audited `Startup.upk` static pickup meshes such as `ShotgunPickup` (`min_z = -2.54 uu`),
/// `RocketLauncherPickup` (`min_z = -2.16 uu`), and `HealthVial` (`min_z = -2.08 uu`) carry
/// origins slightly above their bottom face (**UNVERIFIED** host grounding heuristic).
pub fn mesh_ground_lift_z_uu(mesh: &SkeletalMesh) -> f32 {
    let mut min_z = f32::INFINITY;
    for v in &mesh.vertices {
        if v.position[2].is_finite() {
            min_z = min_z.min(v.position[2]);
        }
    }
    if min_z.is_finite() && min_z < 0.0 {
        -min_z
    } else {
        0.0
    }
}

/// Vertical clearance (uu) added above a 3D world pickup's exact transformed mesh top
/// (`world_aabb.max[2]`) when anchoring its additive beam base halo, core spire, and outer aura
/// so beams rise cleanly from above the weapon/prop silhouette rather than piercing the mesh
/// (**UNVERIFIED** host visual calibration).
pub const PICKUP_BEAM_TOP_CLEARANCE_UU: f32 = 1.0;

/// Transforms a local-space [`LootLocalAabb`] through `world_mat`, returning the tight finite
/// world-space axis-aligned bounding box of all 8 transformed corners.
pub fn transformed_aabb_world(aabb: &LootLocalAabb, world_mat: &Mat4) -> Option<LootLocalAabb> {
    if !aabb.is_finite() || !world_mat.is_finite() {
        return None;
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for mask in 0..8u8 {
        let cx = if mask & 1 == 0 { aabb.min[0] } else { aabb.max[0] };
        let cy = if mask & 2 == 0 { aabb.min[1] } else { aabb.max[1] };
        let cz = if mask & 4 == 0 { aabb.min[2] } else { aabb.max[2] };
        let p = world_mat.apply([cx, cy, cz, 1.0]);
        if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
            return None;
        }
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    let out = LootLocalAabb { min, max };
    out.is_finite().then_some(out)
}

/// Computes the world-space base anchor `(x, y, z)` for a pickup's additive loot beam FX, keeping
/// `(x, y)` coaxial with `beam_pos` and ensuring `z` always clears both `beam_pos[2]` and the
/// pickup mesh's exact transformed world-space top (`world_aabb.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU`).
pub fn compute_pickup_beam_anchor(
    pickup_pos: [f32; 3],
    beam_pos: [f32; 3],
    world_aabb: Option<&LootLocalAabb>,
) -> [f32; 3] {
    let mesh_top_z = world_aabb
        .filter(|b| b.is_finite())
        .map_or(pickup_pos[2], |b| b.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU);
    let base_z = if beam_pos[2].is_finite() {
        beam_pos[2].max(mesh_top_z)
    } else {
        mesh_top_z
    };
    [beam_pos[0], beam_pos[1], base_z]
}

/// Category-specific additive loot beam visual profile (base halo pool, outer aura / white-hot
/// core spire, and optional top diamond sparkle) matching real Borderlands 2 pickup tiers
/// (**UNVERIFIED** host visual calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootBeamFxProfile {
    pub base_pool_radius_uu: f32,
    pub spire_half_width_uu: f32,
    pub base_pool_alpha: f32,
    pub spire_alpha: f32,
    pub emit_top_sparkle: bool,
    pub sparkle_height_frac: f32,
    pub sparkle_radius_uu: f32,
}

/// Classifies the additive beam halo/aura/sparkle style for a 3D world pickup (`Weapon`/`Gear`,
/// `Eridium`, `Health`, `Cash`, `Ammo`/`Grenade`; **UNVERIFIED** host calibration).
pub fn classify_pickup_beam_fx_profile(
    kind: &LootPickup3dKind,
    beam: &LootBeamVisual,
) -> LootBeamFxProfile {
    let label = beam.rarity_label.trim().to_ascii_lowercase();
    if matches!(kind, LootPickup3dKind::Weapon { .. } | LootPickup3dKind::Gear { .. }) {
        return LootBeamFxProfile {
            base_pool_radius_uu: (beam.radius * 3.8).clamp(7.5, 13.5),
            spire_half_width_uu: (beam.radius * 1.65).clamp(2.8, 6.2),
            base_pool_alpha: 0.72,
            spire_alpha: 0.56,
            emit_top_sparkle: true,
            sparkle_height_frac: 0.78,
            sparkle_radius_uu: (beam.radius * 2.0).clamp(4.0, 7.2),
        };
    }
    match label.as_str() {
        "eridium" => LootBeamFxProfile {
            base_pool_radius_uu: (beam.radius * 3.5).clamp(7.5, 11.0),
            spire_half_width_uu: (beam.radius * 1.55).clamp(3.2, 5.2),
            base_pool_alpha: 0.70,
            spire_alpha: 0.54,
            emit_top_sparkle: true,
            sparkle_height_frac: 0.76,
            sparkle_radius_uu: (beam.radius * 1.85).clamp(4.0, 6.0),
        },
        "health" => LootBeamFxProfile {
            base_pool_radius_uu: 6.8,
            spire_half_width_uu: 3.0,
            base_pool_alpha: 0.64,
            spire_alpha: 0.48,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
        },
        "cash" => LootBeamFxProfile {
            base_pool_radius_uu: 6.2,
            spire_half_width_uu: 2.7,
            base_pool_alpha: 0.58,
            spire_alpha: 0.44,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
        },
        "ammo" | "grenade" => LootBeamFxProfile {
            base_pool_radius_uu: 5.4,
            spire_half_width_uu: 2.4,
            base_pool_alpha: 0.46,
            spire_alpha: 0.36,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
        },
        _ => LootBeamFxProfile {
            base_pool_radius_uu: (beam.radius * 3.4).clamp(6.0, 12.0),
            spire_half_width_uu: (beam.radius * 1.5).clamp(2.5, 5.6),
            base_pool_alpha: 0.62,
            spire_alpha: 0.48,
            emit_top_sparkle: beam.height >= 85.0,
            sparkle_height_frac: 0.78,
            sparkle_radius_uu: (beam.radius * 1.8).clamp(3.5, 6.2),
        },
    }
}

#[derive(Debug, Clone)]
struct WorldPickupTemplate {
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    materials: Vec<SkinnedMaterialSpec>,
    bind_palette: Vec<Mat4>,
    ground_lift_z_uu: f32,
    local_aabb: LootLocalAabb,
}

impl WorldPickupTemplate {
    fn from_assembled_and_materials(
        assembled: AssembledGestaltMesh,
        materials: Vec<SkinnedMaterialSpec>,
        bind_palette: Option<Vec<Mat4>>,
    ) -> Option<Self> {
        let mesh = assembled.mesh;
        if mesh.bones.is_empty()
            || mesh.bones.len() > MAX_BONES
            || mesh.vertices.is_empty()
            || mesh.indices.is_empty()
        {
            return None;
        }
        let ground_lift_z_uu = mesh_ground_lift_z_uu(&mesh);
        let local_aabb = mesh_local_aabb(&mesh).unwrap_or(LootLocalAabb {
            min: [-8.0, -5.0, 0.0],
            max: [8.0, 5.0, 10.0],
        });
        let normals = if assembled.normals.len() == mesh.vertices.len()
            && assembled
                .normals
                .iter()
                .all(|n| n.iter().all(|c| c.is_finite()))
        {
            assembled.normals
        } else {
            bind_normals(&mesh)
        };
        let raw_materials = if materials.is_empty() {
            vec![SkinnedMaterialSpec::flat([0.62, 0.64, 0.68])]
        } else {
            materials
        };
        let materials = prepare_cached_material_specs(raw_materials, WORLD_PICKUP_MIP_CAP);
        let bind_palette = match bind_palette {
            Some(p) if p.len() == mesh.bones.len() => p,
            _ => vec![Mat4::IDENTITY; mesh.bones.len()],
        };
        Some(Self {
            mesh,
            normals,
            materials,
            bind_palette,
            ground_lift_z_uu,
            local_aabb,
        })
    }

    fn from_visual_slot(slot: WeaponVisualSlot) -> Option<Self> {
        Self::from_assembled_and_materials(slot.assembled, slot.materials, Some(slot.bind_palette))
    }

    /// Crisp 3D fallback pickup box (`16 x 10 x 10 uu`, Z-grounded at `0..10 uu`) used when a
    /// cooked package or slot builder is unavailable (zero panics in headless/synthetic runs;
    /// **UNVERIFIED** stand-in geometry).
    fn fallback_box(color_rgb: [f32; 3]) -> Self {
        let (hx, hy, hz) = (8.0_f32, 5.0_f32, 10.0_f32);
        let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
            // +Z top
            (
                [0.0, 0.0, 1.0],
                [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]],
            ),
            // -Z bottom
            (
                [0.0, 0.0, -1.0],
                [[-hx, hy, 0.0], [hx, hy, 0.0], [hx, -hy, 0.0], [-hx, -hy, 0.0]],
            ),
            // +X front
            (
                [1.0, 0.0, 0.0],
                [[hx, -hy, 0.0], [hx, hy, 0.0], [hx, hy, hz], [hx, -hy, hz]],
            ),
            // -X back
            (
                [-1.0, 0.0, 0.0],
                [[-hx, hy, 0.0], [-hx, -hy, 0.0], [-hx, -hy, hz], [-hx, hy, hz]],
            ),
            // +Y right
            (
                [0.0, 1.0, 0.0],
                [[hx, hy, 0.0], [-hx, hy, 0.0], [-hx, hy, hz], [hx, hy, hz]],
            ),
            // -Y left
            (
                [0.0, -1.0, 0.0],
                [[-hx, -hy, 0.0], [hx, -hy, 0.0], [hx, -hy, hz], [-hx, -hy, hz]],
            ),
        ];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut vertices = Vec::with_capacity(24);
        let mut normals = Vec::with_capacity(24);
        let mut indices = Vec::with_capacity(36);
        for (normal, corners) in faces {
            let base = vertices.len() as u32;
            for (ci, pos) in corners.into_iter().enumerate() {
                vertices.push(SkinVertex::new(
                    pos,
                    uvs[ci],
                    vertices.len(),
                    vec![Influence::new(0, 1.0)],
                ));
                normals.push(normal);
            }
            // UE3 triangle winding (reversed cross = outward normal).
            indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        }
        let mesh = SkeletalMesh::new(
            vec![Bone::new(
                "PickupRoot",
                None,
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
            )],
            vertices,
            indices,
            vec![SkinSection::new(0, 0, 12)],
            vec!["WorldPickupFallback".to_string()],
        );
        let safe_col = [
            if color_rgb[0].is_finite() { color_rgb[0].clamp(0.05, 1.5) } else { 0.8 },
            if color_rgb[1].is_finite() { color_rgb[1].clamp(0.05, 1.5) } else { 0.7 },
            if color_rgb[2].is_finite() { color_rgb[2].clamp(0.05, 1.5) } else { 0.25 },
        ];
        let mat = SkinnedMaterialSpec {
            base: SkinnedMaterialInput {
                color_fallback: safe_col,
                alpha_clip: None,
                ..SkinnedMaterialInput::default()
            },
            ink_strength: DEFAULT_WEAPON_INK_STRENGTH,
            rim_strength: DEFAULT_WEAPON_RIM_STRENGTH,
            specular_intensity: 0.42,
            specular_power: 32.0,
            ..SkinnedMaterialSpec::default()
        };
        Self {
            mesh,
            normals,
            materials: vec![mat],
            bind_palette: vec![Mat4::IDENTITY],
            ground_lift_z_uu: 0.0,
            local_aabb: LootLocalAabb {
                min: [-hx, -hy, 0.0],
                max: [hx, hy, hz],
            },
        }
    }

    fn build_slot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
    ) -> Result<SkinnedMesh, String> {
        SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            shared,
            &self.mesh,
            Some(&self.normals),
            &self.materials,
            Some(WORLD_PICKUP_MIP_CAP),
        )
    }
}

/// Returns the 11 canonical `Startup.upk` static pickup [`GearVisualSpec`] entries (`CashPickup`,
/// 6 ammo box types, `GrenadePickup`, `HealthVial`, `EridiumBar`, `EridiumContainer`) pre-decoded
/// by [`load_static_pickup_catalog_from_packages`] (**UNVERIFIED**).
pub fn static_pickup_catalog_specs() -> Vec<GearVisualSpec> {
    vec![
        GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::Smg, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::AssaultRifle, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::Shotgun, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::SniperRifle, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::Launcher, false),
        GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true),
        GearVisualSpec::health_vial(),
        GearVisualSpec::cash_pickup(),
        GearVisualSpec::eridium_bar(),
        GearVisualSpec::eridium_container(),
    ]
}

/// CPU-only pre-decoded catalog of static 3D world pickup meshes (`CashPickup`, 6 `AmmoPickup`s,
/// `GrenadePickup`, `HealthVial`, `EridiumBar`, `EridiumContainer`) produced off the render thread
/// via [`load_static_pickup_catalog_from_packages`] and ingested into [`WorldPickupMeshLayer`] via
/// [`WorldPickupMeshLayer::ingest_prewarmed_catalog`] with **ZERO** `DefStore::open` stalls on the
/// render thread (**UNVERIFIED**).
#[derive(Debug, Clone, Default)]
pub struct PrewarmedStaticPickupCatalog {
    entries: DetMap<GearVisualSpec, WorldPickupTemplate>,
}

impl PrewarmedStaticPickupCatalog {
    pub fn new() -> Self {
        Self {
            entries: DetMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, spec: &GearVisualSpec) -> bool {
        self.entries.contains_key(spec)
    }

    /// Inserts a pre-decoded [`WeaponVisualSlot`] into this catalog under `spec`. Returns `true`
    /// if the mesh was valid and stored.
    pub fn insert_slot(&mut self, spec: GearVisualSpec, slot: WeaponVisualSlot) -> bool {
        let Some(tmpl) = WorldPickupTemplate::from_visual_slot(slot) else {
            return false;
        };
        self.entries.insert(spec, tmpl);
        true
    }

    /// Inserts a pre-decoded [`AssembledGestaltMesh`] + per-section material specs directly into
    /// this catalog under `spec`. Returns `true` if the mesh was valid and stored.
    pub fn insert_assembled(
        &mut self,
        spec: GearVisualSpec,
        assembled: AssembledGestaltMesh,
        materials: Vec<SkinnedMaterialSpec>,
    ) -> bool {
        let Some(tmpl) = WorldPickupTemplate::from_assembled_and_materials(assembled, materials, None)
        else {
            return false;
        };
        self.entries.insert(spec, tmpl);
        true
    }
}

/// Background worker handle pre-decoding [`PrewarmedStaticPickupCatalog`] off the main thread
/// directly from already-open `Arc<Package>` handles (e.g. `Startup.upk`) with zero `DefStore::open`
/// calls.
pub struct StaticPickupCatalogLoadHandle {
    rx: mpsc::Receiver<PrewarmedStaticPickupCatalog>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl StaticPickupCatalogLoadHandle {
    /// Spawns a background thread decoding all 11 static world pickup meshes & mip-capped textures
    /// directly from `pkgs` (with optional `tfc_dir` for external TFC streaming mips).
    pub fn spawn_from_packages(pkgs: Vec<Arc<Package>>, tfc_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("ow-static-pickups".into())
            .spawn(move || {
                let pkg_refs: Vec<&Package> = pkgs.iter().map(Arc::as_ref).collect();
                let catalog =
                    load_static_pickup_catalog_from_packages(&pkg_refs, tfc_dir.as_deref());
                let _ = tx.send(catalog);
            })
            .ok();
        Self { rx, join }
    }

    /// Non-blocking poll for the completed [`PrewarmedStaticPickupCatalog`].
    pub fn try_take(&mut self) -> Option<PrewarmedStaticPickupCatalog> {
        match self.rx.try_recv() {
            Ok(catalog) => {
                if let Some(j) = self.join.take() {
                    let _ = j.join();
                }
                Some(catalog)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(j) = self.join.take() {
                    let _ = j.join();
                }
                Some(PrewarmedStaticPickupCatalog::new())
            }
        }
    }

    /// Returns `true` while the background catalog decode thread is still running.
    pub fn is_pending(&self) -> bool {
        self.join.is_some()
    }
}

impl Drop for StaticPickupCatalogLoadHandle {
    fn drop(&mut self) {
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn find_pickup_mesh_export(pkgs: &[&Package], path: &str) -> Option<(usize, i32, bool)> {
    let short = path.trim();
    let short = short.rsplit_once(':').map_or(short, |(_, tail)| tail.trim());
    if short.is_empty() {
        return None;
    }
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<(usize, i32, bool)> = None;
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(cls_leaf) = export_class_leaf(pkg, exp) else {
                continue;
            };
            let is_static = match cls_leaf.as_str() {
                "StaticMesh" | "WiringMesh" => true,
                "SkeletalMesh" => false,
                _ => continue,
            };
            let Ok(exp_path) = pkg.path_of(exp) else {
                continue;
            };
            if exp_path.eq_ignore_ascii_case(short) {
                return Some((pkg_idx, exp, is_static));
            }
            let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
            if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
                leaf_fallback = Some((pkg_idx, exp, is_static));
            }
        }
    }
    leaf_fallback
}

fn find_texture2d_export_in_packages(pkgs: &[&Package], path: &str) -> Option<(usize, i32)> {
    let short = path.trim();
    let short = short.rsplit_once(':').map_or(short, |(_, tail)| tail.trim());
    if short.is_empty() {
        return None;
    }
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<(usize, i32)> = None;
    for (pkg_idx, &pkg) in pkgs.iter().enumerate() {
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(pkg, exp).as_deref() != Some("Texture2D") {
                continue;
            }
            let Ok(exp_path) = pkg.path_of(exp) else {
                continue;
            };
            if exp_path.eq_ignore_ascii_case(short) {
                return Some((pkg_idx, exp));
            }
            let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
            if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
                leaf_fallback = Some((pkg_idx, exp));
            }
        }
    }
    leaf_fallback
}

fn fallback_diffuse_path_for_static_spec(spec: &GearVisualSpec) -> Option<&'static str> {
    let mesh = spec.skeletal_mesh_path.as_deref()?.to_ascii_lowercase();
    if mesh.contains("ammopickup") || mesh.contains("grenadepickup") {
        Some(AMMO_PICKUP_DIFFUSE_TEXTURE)
    } else if mesh.contains("healthvial") {
        Some(HEALTH_VIAL_DIFFUSE_TEXTURE)
    } else if mesh.contains("eridium") {
        Some(ERIDIUM_PICKUP_DIFFUSE_TEXTURE)
    } else {
        None
    }
}

fn fallback_tint_for_static_spec(spec: &GearVisualSpec) -> [f32; 3] {
    let mesh = spec
        .skeletal_mesh_path
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    if mesh.contains("cash") || mesh.contains("money") {
        [0.32, 0.62, 0.28]
    } else if mesh.contains("healthvial") {
        [0.85, 0.18, 0.20]
    } else if mesh.contains("eridium") {
        [0.58, 0.22, 0.88]
    } else if mesh.contains("grenade") {
        [0.36, 0.50, 0.26]
    } else {
        [0.64, 0.56, 0.34]
    }
}

/// Pre-decodes all 11 static world pickup meshes (`CashPickup`, 6 `AmmoPickup`s, `GrenadePickup`,
/// `HealthVial`, `EridiumBar`, `EridiumContainer`) directly from already-open `pkgs` (such as
/// `Startup.upk`) with **ZERO** `DefStore::open` calls and per-material texture deduplication
/// (**UNVERIFIED** host prewarm path).
pub fn load_static_pickup_catalog_from_packages(
    pkgs: &[&Package],
    tfc_dir: Option<&Path>,
) -> PrewarmedStaticPickupCatalog {
    let mut catalog = PrewarmedStaticPickupCatalog::new();
    if pkgs.is_empty() {
        return catalog;
    }

    // Deduplicate decoded + mip-capped `(diffuse, normal)` textures by material/texture key across
    // all 11 static pickups so shared atlases (`AmmoPickups_Dif`, `Eridium_Pickups`) decode ONCE.
    let mut mat_tex_cache: DetMap<String, (Option<GpuTexture>, Option<GpuTexture>)> = DetMap::new();
    let tfc_root = tfc_dir.unwrap_or_else(|| Path::new(""));

    for spec in static_pickup_catalog_specs() {
        let Some(mesh_path) = spec.skeletal_mesh_path.as_deref() else {
            continue;
        };
        let found = find_pickup_mesh_export(pkgs, mesh_path).or_else(|| {
            mesh_path
                .eq_ignore_ascii_case(CASH_PICKUP_MESH)
                .then(|| find_pickup_mesh_export(pkgs, CASH_PICKUP_FALLBACK_MESH))
                .flatten()
        });
        let Some((pkg_idx, exp, is_static)) = found else {
            continue;
        };
        let assembled = if is_static {
            let Ok(asset) = read_mesh(pkgs[pkg_idx], exp, 4, &NoArrayTypes) else {
                continue;
            };
            let Ok(a) = static_mesh_to_assembled(&asset) else {
                continue;
            };
            a
        } else {
            let Ok(native) = lod0_to_skeletal_mesh(pkgs[pkg_idx], exp) else {
                continue;
            };
            let Ok(a) = native_skeletal_to_assembled(&native) else {
                continue;
            };
            a
        };

        let max_section_mat = assembled
            .mesh
            .sections
            .iter()
            .map(|s| s.material.saturating_add(1))
            .max()
            .unwrap_or(0);
        let slot_count = max_section_mat.max(assembled.material_paths.len()).max(1);
        let fallback_col = fallback_tint_for_static_spec(&spec);

        let mut resolved_mat_keys: Vec<String> = Vec::with_capacity(slot_count);
        for slot_idx in 0..slot_count {
            let key = if slot_idx == 0 {
                spec.material_path
                    .as_deref()
                    .or_else(|| assembled.material_paths.first().map(String::as_str))
                    .unwrap_or("None")
            } else {
                assembled
                    .material_paths
                    .get(slot_idx)
                    .map(String::as_str)
                    .unwrap_or("None")
            };
            resolved_mat_keys.push(key.to_ascii_lowercase());
        }

        let needs_extract = resolved_mat_keys
            .iter()
            .any(|k| !mat_tex_cache.contains_key(k));
        if needs_extract {
            let native_for_mats = NativeSkeletalMesh::new(
                assembled.mesh.clone(),
                assembled.normals.clone(),
                assembled.material_paths.clone(),
                Vec::new(),
                [0.0; 3],
                [0.0; 3],
            );
            let overrides: Vec<&str> = spec.material_path.as_deref().into_iter().collect();
            let diffuses = extract_material_diffuses_for_skeletal_mesh_from_packages(
                pkgs,
                &native_for_mats,
                &overrides,
                tfc_dir,
            );
            let normals = extract_material_normals_for_skeletal_mesh_from_packages(
                pkgs,
                &native_for_mats,
                &overrides,
                tfc_dir,
            );
            for (slot_idx, cache_key) in resolved_mat_keys.iter().enumerate() {
                if mat_tex_cache.contains_key(cache_key) {
                    continue;
                }
                let mut gpu_diffuse = diffuses
                    .get(slot_idx)
                    .and_then(|opt| opt.as_ref())
                    .and_then(|(w, h, rgba)| {
                        rgba_to_gpu_texture(
                            &format!("static_pickup_{cache_key}_dif"),
                            *w,
                            *h,
                            rgba,
                            WORLD_PICKUP_MIP_CAP,
                        )
                    });
                if gpu_diffuse.is_none()
                    && slot_idx == 0
                    && let Some(tex_path) = fallback_diffuse_path_for_static_spec(&spec)
                    && let Some((t_pkg_idx, t_exp)) =
                        find_texture2d_export_in_packages(pkgs, tex_path)
                    && let Ok(tex) =
                        read_texture(pkgs[t_pkg_idx], t_exp, 4, &NoArrayTypes, tfc_root)
                {
                    gpu_diffuse = Some(GpuTexture::Rgba(cap_texture_asset_mips(
                        tex,
                        WORLD_PICKUP_MIP_CAP,
                    )));
                }
                let gpu_normal = normals
                    .get(slot_idx)
                    .and_then(|opt| opt.as_ref())
                    .and_then(|(w, h, rgba)| {
                        rgba_to_gpu_texture(
                            &format!("static_pickup_{cache_key}_nrm"),
                            *w,
                            *h,
                            rgba,
                            WORLD_PICKUP_MIP_CAP,
                        )
                    });
                mat_tex_cache.insert(cache_key.clone(), (gpu_diffuse, gpu_normal));
            }
        }

        let mut materials = Vec::with_capacity(slot_count);
        for cache_key in &resolved_mat_keys {
            let (gpu_diffuse, gpu_normal) = mat_tex_cache
                .get(cache_key)
                .cloned()
                .unwrap_or((None, None));
            materials.push(SkinnedMaterialSpec {
                base: SkinnedMaterialInput {
                    color_fallback: fallback_col,
                    alpha_clip: None,
                    ..SkinnedMaterialInput::default()
                },
                gpu_diffuse,
                gpu_normal,
                ink_strength: DEFAULT_WEAPON_INK_STRENGTH,
                rim_strength: DEFAULT_WEAPON_RIM_STRENGTH,
                specular_intensity: 0.42,
                specular_power: 32.0,
                ..SkinnedMaterialSpec::default()
            });
        }

        let _ = catalog.insert_assembled(spec, assembled, materials);
    }

    catalog
}

/// Non-blocking decode request queued off the render thread when [`WorldPickupMeshLayer`] encounters
/// an uncached dynamically rolled weapon or gear pickup (**UNVERIFIED**).
#[derive(Debug, Clone)]
pub enum PickupDecodeRequest {
    Gear {
        spec: GearVisualSpec,
        rarity_color: [f32; 3],
    },
    Weapon {
        signature: String,
        slot: Box<LoadoutSlot>,
    },
}

/// Pure CPU (`Send + Sync`) response delivered back to [`WorldPickupMeshLayer`] via non-blocking
/// `try_recv` after a background worker decodes a [`PickupDecodeRequest`].
#[derive(Debug, Clone)]
pub struct PickupDecodeResponse {
    key: WorldPickupMeshKey,
    template: Option<WorldPickupTemplate>,
}

impl PickupDecodeResponse {
    /// Builds a response for a decoded gear/static pickup [`WeaponVisualSlot`].
    pub fn from_gear_slot(spec: GearVisualSpec, slot: Option<WeaponVisualSlot>) -> Self {
        Self {
            key: WorldPickupMeshKey::StaticOrGear(spec),
            template: slot.and_then(WorldPickupTemplate::from_visual_slot),
        }
    }

    /// Builds a response for a decoded dynamically rolled weapon [`WeaponVisualSlot`].
    pub fn from_weapon_slot(
        signature: impl Into<String>,
        slot: Option<WeaponVisualSlot>,
    ) -> Self {
        Self {
            key: WorldPickupMeshKey::Weapon(signature.into()),
            template: slot.and_then(WorldPickupTemplate::from_visual_slot),
        }
    }

    /// Builds a response matching `req` from an optional decoded [`WeaponVisualSlot`].
    pub fn from_request(req: &PickupDecodeRequest, slot: Option<WeaponVisualSlot>) -> Self {
        match req {
            PickupDecodeRequest::Gear { spec, .. } => Self::from_gear_slot(spec.clone(), slot),
            PickupDecodeRequest::Weapon { signature, .. } => {
                Self::from_weapon_slot(signature.clone(), slot)
            }
        }
    }

    /// Builds a response matching `req` directly from an optional `(AssembledGestaltMesh, Vec<SkinnedMaterialSpec>)`.
    pub fn from_request_assembled(
        req: &PickupDecodeRequest,
        assembled: Option<(AssembledGestaltMesh, Vec<SkinnedMaterialSpec>)>,
    ) -> Self {
        let key = match req {
            PickupDecodeRequest::Gear { spec, .. } => WorldPickupMeshKey::StaticOrGear(spec.clone()),
            PickupDecodeRequest::Weapon { signature, .. } => {
                WorldPickupMeshKey::Weapon(signature.clone())
            }
        };
        let template = assembled.and_then(|(a, mats)| {
            WorldPickupTemplate::from_assembled_and_materials(a, mats, None)
        });
        Self { key, template }
    }
}

/// Pool slot wrapping a rigid 3D pickup [`SkinnedMesh`] with skin-once dirty tracking so stationary
/// pickups dispatch compute skinning ONLY ONCE when created/placed and 0 times on subsequent frames
/// (**UNVERIFIED** host render cache).
struct PickupPoolSlot {
    mesh: SkinnedMesh,
    skinned_once: bool,
    last_world_mat: Option<Mat4>,
    owner_pickup_id: Option<u64>,
}

const LOOT_BEAM_FX_VERTEX_BYTES: usize = 44;
const LOOT_BEAM_FX_UNIFORM_BYTES: usize = 64;
/// Worst-case additive beam FX vertices per visible world pickup: base halo pool (6 verts) +
/// tapered core/outer-aura spire (6 verts) + optional top diamond sparkle (6 verts) = 18 vertices.
const MAX_BEAM_FX_VERTS_PER_PICKUP: usize = 18;
/// Pre-allocated GPU vertex capacity across all [`MAX_VISIBLE_WORLD_PICKUPS`] pickups (allocated
/// ONCE per target format so per-frame updates perform zero GPU allocations).
const MAX_LOOT_BEAM_FX_VERTICES: usize = MAX_VISIBLE_WORLD_PICKUPS * MAX_BEAM_FX_VERTS_PER_PICKUP;

const LOOT_BEAM_FX_SHADER: &str = r#"
struct BeamFxGlobals {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> globals: BeamFxGlobals;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: vec4<f32>,
    // x = mode (0 = base halo pool / lens flare, 1 = tapered core + outer aura spire, 2 = top diamond sparkle)
    // y = deterministic phase offset
    @location(2) style: vec2<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color_alpha: vec4<f32>,
    @location(3) style: vec2<f32>,
) -> VsOut {
    var out: VsOut;
    out.clip = globals.view_proj * vec4<f32>(position, 1.0);
    out.uv = uv;
    out.color_alpha = color_alpha;
    out.style = style;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let mode = in.style.x;
    let phase = in.style.y;
    let uv = in.uv;
    let r = length(uv);
    let base_rgb = max(in.color_alpha.rgb, vec3<f32>(0.0));
    var rgb = base_rgb;
    var mask = 0.0;

    if (mode < 0.5) {
        // Soft glowing base halo pool + crisp BL2 lens-flare glint cleanly above pickup silhouette
        // (mirrors cooked `Part_ItemLocatorStick` Emitter 3 `Mat_LensFlare`; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let outer_cut = 1.0 - smoothstep(0.32, 1.0, r);
        let pool = exp(-r * r * 5.0) * 0.50;
        let core = exp(-r * r * 26.0) * 0.88;
        let cross_h = exp(-abs(uv.y) * 15.0) * exp(-abs(uv.x) * 3.0) * 0.36;
        let cross_v = exp(-abs(uv.x) * 15.0) * exp(-abs(uv.y) * 3.4) * 0.22;
        mask = clamp((pool + core + cross_h + cross_v) * outer_cut, 0.0, 1.0);
        rgb = mix(base_rgb * 1.15, vec3<f32>(1.0, 0.99, 0.96) * 1.65, clamp(core * 0.72, 0.0, 1.0));
    } else if (mode < 1.5) {
        // Crisp narrow bright white-hot core + rarity-colored tapered vertical spire + soft outer aura
        // (mirrors cooked `Part_ItemLocatorStick` `ItemStick` `Mat_ItemStick`; UNVERIFIED).
        let t_h = clamp((uv.y + 1.0) * 0.5, 0.0, 1.0);
        let width_scale = mix(1.0, 0.12, t_h);
        let x_n = uv.x / max(width_scale, 0.12);
        let core = exp(-x_n * x_n * 54.0);
        let inner = exp(-x_n * x_n * 14.0) * 0.52;
        let aura = exp(-x_n * x_n * 3.4) * 0.24;
        let base_bloom = 1.0 + exp(-t_h * 7.5) * 0.45;
        let bottom_fade = smoothstep(0.0, 0.05, t_h);
        let top_fade = pow(max(clamp(1.0 - t_h, 0.0, 1.0), 1e-6), 1.65);
        let side_fade = 1.0 - smoothstep(0.75, 1.0, abs(uv.x));
        let shimmer = 0.93 + 0.07 * sin(t_h * 16.0 - phase * 3.5);
        mask = clamp((core + inner + aura) * base_bloom * bottom_fade * top_fade * side_fade * shimmer, 0.0, 1.0);
        rgb = mix(base_rgb * 1.18, vec3<f32>(1.0, 0.99, 0.96) * 1.60, clamp(core * 0.62, 0.0, 1.0));
    } else {
        // Subtle 4-point top diamond sparkle near tapering spire tip (`Material_StickFlareFade`; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let d_star = pow(max(abs(uv.x), 1e-6), 0.72) + pow(max(abs(uv.y), 1e-6), 0.72);
        let star = exp(-d_star * 5.2);
        let center = exp(-r * r * 20.0) * 0.75;
        let outer_cut = 1.0 - smoothstep(0.50, 1.0, r);
        mask = clamp((star + center) * outer_cut, 0.0, 1.0);
        rgb = mix(base_rgb * 1.25, vec3<f32>(1.0, 0.99, 0.96) * 1.75, clamp(center * 0.80, 0.0, 1.0));
    }

    let alpha = clamp(mask * in.color_alpha.a, 0.0, 1.0);
    if (alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(rgb, alpha);
}
"#;

#[derive(Debug, Clone, Copy)]
struct LootBeamFxVertex {
    position: [f32; 3],
    uv: [f32; 2],
    color_alpha: [f32; 4],
    style: [f32; 2],
}

fn push_beam_fx_quad(
    out: &mut Vec<LootBeamFxVertex>,
    corners: [([f32; 3], [f32; 2]); 4],
    color_alpha: [f32; 4],
    style: [f32; 2],
) {
    if out.len() + 6 > MAX_LOOT_BEAM_FX_VERTICES {
        return;
    }
    if !color_alpha.iter().all(|c| c.is_finite())
        || !style.iter().all(|c| c.is_finite())
        || corners
            .iter()
            .any(|(p, uv)| !p.iter().all(|c| c.is_finite()) || !uv.iter().all(|c| c.is_finite()))
    {
        return;
    }
    let v = |(position, uv): ([f32; 3], [f32; 2])| LootBeamFxVertex {
        position,
        uv,
        color_alpha,
        style,
    };
    out.extend_from_slice(&[
        v(corners[0]),
        v(corners[1]),
        v(corners[2]),
        v(corners[0]),
        v(corners[2]),
        v(corners[3]),
    ]);
}

fn camera_facing_billboard_basis(camera_eye_uu: [f32; 3], center: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let to_cam = normalize_vec3([
        camera_eye_uu[0] - center[0],
        camera_eye_uu[1] - center[1],
        camera_eye_uu[2] - center[2],
    ])
    .unwrap_or([1.0, 0.0, 0.0]);
    let right = normalize_vec3(cross_vec3([0.0, 0.0, 1.0], to_cam)).unwrap_or([0.0, 1.0, 0.0]);
    let up = normalize_vec3(cross_vec3(to_cam, right)).unwrap_or([0.0, 0.0, 1.0]);
    (right, up)
}

fn emit_pickup_beam_fx_vertices(
    out: &mut Vec<LootBeamFxVertex>,
    pickup_id: u64,
    pickup_pos: [f32; 3],
    kind: &LootPickup3dKind,
    beam: &LootBeamVisual,
    world_aabb: Option<&LootLocalAabb>,
    camera_eye_uu: [f32; 3],
) {
    if !beam.is_valid() || !camera_eye_uu.iter().all(|c| c.is_finite()) {
        return;
    }
    let anchor = compute_pickup_beam_anchor(pickup_pos, beam.position, world_aabb);
    if !anchor.iter().all(|c| c.is_finite()) {
        return;
    }
    let profile = classify_pickup_beam_fx_profile(kind, beam);
    let phase = ((pickup_id % 64) as f32) * 0.37;
    let rgb = [
        beam.color_rgb[0].max(0.0),
        beam.color_rgb[1].max(0.0),
        beam.color_rgb[2].max(0.0),
    ];

    // 1. Soft glowing base halo pool right above the pickup silhouette (Mat_LensFlare).
    let (pool_right, pool_up) = camera_facing_billboard_basis(camera_eye_uu, anchor);
    let pr = profile.base_pool_radius_uu;
    let pool_corner = |sx: f32, sy: f32| -> [f32; 3] {
        [
            anchor[0] + pool_right[0] * (sx * pr) + pool_up[0] * (sy * pr),
            anchor[1] + pool_right[1] * (sx * pr) + pool_up[1] * (sy * pr),
            anchor[2] + pool_right[2] * (sx * pr) + pool_up[2] * (sy * pr),
        ]
    };
    push_beam_fx_quad(
        out,
        [
            (pool_corner(-1.0, -1.0), [-1.0, -1.0]),
            (pool_corner(1.0, -1.0), [1.0, -1.0]),
            (pool_corner(1.0, 1.0), [1.0, 1.0]),
            (pool_corner(-1.0, 1.0), [-1.0, 1.0]),
        ],
        [rgb[0], rgb[1], rgb[2], profile.base_pool_alpha],
        [0.0, phase],
    );

    // 2. Vertical Z-locked tapered outer aura + crisp white-hot inner core (`EPAL_ROTATE_Z`).
    let horiz_to_cam = normalize_vec3([
        camera_eye_uu[0] - anchor[0],
        camera_eye_uu[1] - anchor[1],
        0.0,
    ])
    .unwrap_or([1.0, 0.0, 0.0]);
    let side = [-horiz_to_cam[1], horiz_to_cam[0], 0.0];
    let hw = profile.spire_half_width_uu;
    let top = [anchor[0], anchor[1], anchor[2] + beam.height];
    let b0 = [
        anchor[0] - side[0] * hw,
        anchor[1] - side[1] * hw,
        anchor[2],
    ];
    let b1 = [
        anchor[0] + side[0] * hw,
        anchor[1] + side[1] * hw,
        anchor[2],
    ];
    let t1 = [top[0] + side[0] * hw, top[1] + side[1] * hw, top[2]];
    let t0 = [top[0] - side[0] * hw, top[1] - side[1] * hw, top[2]];
    push_beam_fx_quad(
        out,
        [
            (b0, [-1.0, -1.0]),
            (b1, [1.0, -1.0]),
            (t1, [1.0, 1.0]),
            (t0, [-1.0, 1.0]),
        ],
        [rgb[0], rgb[1], rgb[2], profile.spire_alpha],
        [1.0, phase],
    );

    // 3. Subtle 4-point top diamond sparkle for high-value Weapon / Gear / Eridium spires.
    if profile.emit_top_sparkle && profile.sparkle_radius_uu > 0.0 {
        let sp_center = [
            anchor[0],
            anchor[1],
            anchor[2] + beam.height * profile.sparkle_height_frac,
        ];
        let (sp_right, sp_up) = camera_facing_billboard_basis(camera_eye_uu, sp_center);
        let sr = profile.sparkle_radius_uu;
        let sp_corner = |sx: f32, sy: f32| -> [f32; 3] {
            [
                sp_center[0] + sp_right[0] * (sx * sr) + sp_up[0] * (sy * sr),
                sp_center[1] + sp_right[1] * (sx * sr) + sp_up[1] * (sy * sr),
                sp_center[2] + sp_right[2] * (sx * sr) + sp_up[2] * (sy * sr),
            ]
        };
        push_beam_fx_quad(
            out,
            [
                (sp_corner(-1.0, -1.0), [-1.0, -1.0]),
                (sp_corner(1.0, -1.0), [1.0, -1.0]),
                (sp_corner(1.0, 1.0), [1.0, 1.0]),
                (sp_corner(-1.0, 1.0), [-1.0, 1.0]),
            ],
            [rgb[0], rgb[1], rgb[2], 0.62],
            [2.0, phase],
        );
    }
}

fn pack_beam_fx_vertices_into(verts: &[LootBeamFxVertex], bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.reserve(verts.len() * LOOT_BEAM_FX_VERTEX_BYTES);
    for v in verts {
        for f in v.position {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.uv {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.color_alpha {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.style {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
}

fn pack_beam_fx_uniforms_into(view_proj: &Mat4, bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.reserve(LOOT_BEAM_FX_UNIFORM_BYTES);
    for col in &view_proj.cols {
        for f in col {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    debug_assert_eq!(bytes.len(), LOOT_BEAM_FX_UNIFORM_BYTES);
}

/// Zero-allocation per-frame additive GPU renderer for Borderlands 2 pickup loot beam base halo
/// pools, tapered rarity outer auras / white-hot inner cores, and top diamond sparkles.
///
/// Allocates its pipeline, bind group, uniform buffer, and bounded dynamic vertex buffer ONCE per
/// `target_format`, streaming updates in place via `queue.write_buffer` (**UNVERIFIED**).
struct LootBeamFxRenderer {
    target_format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    vertex_buf: wgpu::Buffer,
    vertex_count: u32,
}

impl LootBeamFxRenderer {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loot pickup beam fx shader"),
            source: wgpu::ShaderSource::Wgsl(LOOT_BEAM_FX_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loot pickup beam fx globals layout"),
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
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loot pickup beam fx uniforms"),
            size: LOOT_BEAM_FX_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertex_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loot pickup beam fx vertices"),
            size: (MAX_LOOT_BEAM_FX_VERTICES * LOOT_BEAM_FX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loot pickup beam fx globals"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("loot pickup beam fx pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loot pickup beam fx pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: LOOT_BEAM_FX_VERTEX_BYTES as u64,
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
                front_face: FRONT_FACE,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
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
                    format: target_format,
                    blend: Some(additive_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            target_format,
            pipeline,
            bind_group,
            uniform_buf,
            vertex_buf,
            vertex_count: 0,
        }
    }

    fn upload(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        verts: &[LootBeamFxVertex],
        vert_bytes: &mut Vec<u8>,
        uniform_bytes: &mut Vec<u8>,
    ) {
        let count = verts.len().min(MAX_LOOT_BEAM_FX_VERTICES);
        self.vertex_count = count as u32;
        if count == 0 {
            return;
        }
        pack_beam_fx_uniforms_into(view_proj, uniform_bytes);
        pack_beam_fx_vertices_into(&verts[..count], vert_bytes);
        queue.write_buffer(&self.uniform_buf, 0, uniform_bytes);
        queue.write_buffer(&self.vertex_buf, 0, vert_bytes);
    }

    fn draw_in(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

/// Pooled 3D GPU mesh renderer for world-space loot pickups (`CashPickup`, `AmmoPickup`,
/// `HealthVial`, `EridiumBar`, `EridiumContainer`, shields, grenade mods, class mods, relics, and
/// rolled weapons) rendered alongside [`LootContainerMeshLayer`] in `PlayDrawer` (**UNVERIFIED**).
///
/// Supports prewarmed static pickup catalogs ([`Self::ingest_prewarmed_catalog`]), an optional
/// non-blocking background decode worker ([`Self::attach_async_decoder`] / [`Self::attach_async_channel`]),
/// and a zero-allocation additive Borderlands 2 loot beam FX layer (glowing base halo pool, crisp
/// white-hot core + rarity-colored tapered outer aura, and top diamond sparkle anchored cleanly
/// above each pickup's exact transformed 3D mesh top silhouette).
pub struct WorldPickupMeshLayer {
    templates: DetMap<WorldPickupMeshKey, WorldPickupTemplate>,
    failed_keys: DetSet<WorldPickupMeshKey>,
    pending_async_keys: DetSet<WorldPickupMeshKey>,
    pools: DetMap<WorldPickupMeshKey, Vec<PickupPoolSlot>>,
    active_draws: Vec<(WorldPickupMeshKey, usize)>,
    shared: Option<Arc<SkinnedSharedPipelines>>,
    beam_fx: Option<LootBeamFxRenderer>,
    beam_fx_verts: Vec<LootBeamFxVertex>,
    beam_fx_bytes: Vec<u8>,
    beam_fx_uniform_bytes: Vec<u8>,
    beam_fx_gpu_allocations: u64,
    gear_base_cache: DetMap<String, NativeSkeletalMesh>,
    async_req_tx: Option<mpsc::Sender<PickupDecodeRequest>>,
    async_res_rx: Option<mpsc::Receiver<PickupDecodeResponse>>,
    async_worker: Option<std::thread::JoinHandle<()>>,
    last_skin_dispatches: usize,
    total_skin_dispatches: u64,
}

impl WorldPickupMeshLayer {
    pub fn new() -> Self {
        Self {
            templates: DetMap::new(),
            failed_keys: DetSet::new(),
            pending_async_keys: DetSet::new(),
            pools: DetMap::new(),
            active_draws: Vec::new(),
            shared: None,
            beam_fx: None,
            beam_fx_verts: Vec::with_capacity(MAX_LOOT_BEAM_FX_VERTICES),
            beam_fx_bytes: Vec::with_capacity(MAX_LOOT_BEAM_FX_VERTICES * LOOT_BEAM_FX_VERTEX_BYTES),
            beam_fx_uniform_bytes: Vec::with_capacity(LOOT_BEAM_FX_UNIFORM_BYTES),
            beam_fx_gpu_allocations: 0,
            gear_base_cache: DetMap::new(),
            async_req_tx: None,
            async_res_rx: None,
            async_worker: None,
            last_skin_dispatches: 0,
            total_skin_dispatches: 0,
        }
    }

    pub fn cached_template_count(&self) -> usize {
        self.templates.len()
    }

    pub fn has_ready_draws(&self) -> bool {
        !self.active_draws.is_empty()
    }

    /// Cumulative GPU allocations for the additive loot beam FX pipeline/buffers (stays `1` for
    /// a steady target format; zero per-frame allocations).
    pub fn beam_fx_gpu_allocations(&self) -> u64 {
        self.beam_fx_gpu_allocations
    }

    /// Number of additive loot beam FX vertices uploaded during the most recent `prepare` call.
    pub fn last_beam_fx_vertex_count(&self) -> u32 {
        self.beam_fx.as_ref().map_or(0, |b| b.vertex_count)
    }

    /// Compute skinning dispatches recorded during the most recent `prepare` / `prepare_nonblocking` call.
    pub fn last_skin_dispatches(&self) -> usize {
        self.last_skin_dispatches
    }

    /// Cumulative compute skinning dispatches recorded across all `prepare` / `prepare_nonblocking` calls.
    pub fn total_skin_dispatches(&self) -> u64 {
        self.total_skin_dispatches
    }

    /// Returns `true` if a non-blocking background decode channel or worker is attached.
    pub fn has_async_decoder(&self) -> bool {
        self.async_req_tx.is_some() && self.async_res_rx.is_some()
    }

    /// Number of dynamic pickup mesh decode requests currently queued in the background channel.
    pub fn pending_async_count(&self) -> usize {
        self.pending_async_keys.len()
    }

    /// Ingests a pre-decoded [`PrewarmedStaticPickupCatalog`] into the template cache so all static
    /// pickups resolve immediately on the render thread with zero `DefStore::open` or builder calls.
    /// Returns the number of templates ingested.
    pub fn ingest_prewarmed_catalog(&mut self, catalog: PrewarmedStaticPickupCatalog) -> usize {
        let mut count = 0usize;
        for (spec, tmpl) in catalog.entries {
            let key = WorldPickupMeshKey::StaticOrGear(spec);
            self.failed_keys.remove(&key);
            self.pending_async_keys.remove(&key);
            self.pools.remove(&key);
            self.templates.insert(key, tmpl);
            count += 1;
        }
        count
    }

    /// Spawns a persistent background decode worker thread driven by `decoder`. While attached,
    /// cache misses enqueue [`PickupDecodeRequest`]s off the render thread and render a tinted
    /// `FallbackBox` (`0.0 ms`) until [`Self::drain_async_results`] receives the decoded template.
    pub fn attach_async_decoder<F>(&mut self, mut decoder: F)
    where
        F: FnMut(PickupDecodeRequest) -> Option<WeaponVisualSlot> + Send + 'static,
    {
        self.detach_async_decoder();
        let (req_tx, req_rx) = mpsc::channel::<PickupDecodeRequest>();
        let (res_tx, res_rx) = mpsc::channel::<PickupDecodeResponse>();
        let worker = std::thread::Builder::new()
            .name("ow-world-pickup-decode".into())
            .spawn(move || {
                while let Ok(req) = req_rx.recv() {
                    let built = decoder(req.clone());
                    let resp = PickupDecodeResponse::from_request(&req, built);
                    if res_tx.send(resp).is_err() {
                        break;
                    }
                }
            })
            .ok();
        if let Some(handle) = worker {
            self.async_req_tx = Some(req_tx);
            self.async_res_rx = Some(res_rx);
            self.async_worker = Some(handle);
        }
    }

    /// Attaches an externally managed non-blocking decode channel pair `(req_tx, res_rx)`.
    pub fn attach_async_channel(
        &mut self,
        req_tx: mpsc::Sender<PickupDecodeRequest>,
        res_rx: mpsc::Receiver<PickupDecodeResponse>,
    ) {
        self.detach_async_decoder();
        self.async_req_tx = Some(req_tx);
        self.async_res_rx = Some(res_rx);
    }

    /// Detaches any attached background decode worker/channel, cleanly joining an owned worker thread.
    pub fn detach_async_decoder(&mut self) {
        self.async_req_tx = None;
        self.async_res_rx = None;
        self.pending_async_keys.clear();
        if let Some(j) = self.async_worker.take() {
            let _ = j.join();
        }
    }

    /// Non-blocking poll draining completed [`PickupDecodeResponse`]s from the attached async
    /// channel into the template cache. Returns the number of newly cached templates.
    pub fn drain_async_results(&mut self) -> usize {
        let mut ingested = 0usize;
        let mut disconnected = false;
        if let Some(rx) = self.async_res_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(resp) => {
                        self.pending_async_keys.remove(&resp.key);
                        if let Some(tmpl) = resp.template {
                            self.failed_keys.remove(&resp.key);
                            self.pools.remove(&resp.key);
                            self.templates.insert(resp.key, tmpl);
                            ingested += 1;
                        } else {
                            self.failed_keys.insert(resp.key);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.async_req_tx = None;
            self.async_res_rx = None;
            self.pending_async_keys.clear();
            if let Some(j) = self.async_worker.take() {
                let _ = j.join();
            }
        }
        ingested
    }

    pub fn clear_cache(&mut self) {
        self.templates.clear();
        self.failed_keys.clear();
        self.pending_async_keys.clear();
        self.pools.clear();
        self.active_draws.clear();
        self.gear_base_cache.clear();
    }

    fn resolve_or_cache_key(
        &mut self,
        pickup: &LootPickup3dVisual,
        gear_builder: &mut Option<&mut GearSlotBuilder>,
        weapon_builder: &mut Option<&mut WeaponSlotBuilder>,
        prewarmed_startup: Option<&Package>,
        nonblocking_only: bool,
    ) -> WorldPickupMeshKey {
        let primary_key = match &pickup.kind {
            LootPickup3dKind::StaticPickup { spec, .. } | LootPickup3dKind::Gear { spec, .. } => {
                WorldPickupMeshKey::StaticOrGear(spec.clone())
            }
            LootPickup3dKind::Weapon { slot } => {
                WorldPickupMeshKey::Weapon(weapon_pickup_cache_signature(slot))
            }
        };

        if self.templates.contains_key(&primary_key) {
            return primary_key;
        }

        // When an async worker/channel is attached (or caller requested strict non-blocking mode),
        // NEVER invoke synchronous `.upk` / `DefStore::open` builders on the render thread: enqueue
        // the decode off-thread and render the tinted FallbackBox (`0.0 ms`) until `try_recv` lands.
        if self.has_async_decoder() || nonblocking_only {
            if !self.failed_keys.contains(&primary_key)
                && !self.pending_async_keys.contains(&primary_key)
                && let Some(tx) = self.async_req_tx.as_ref()
            {
                let req = match &pickup.kind {
                    LootPickup3dKind::StaticPickup { spec, rarity_color }
                    | LootPickup3dKind::Gear {
                        spec, rarity_color, ..
                    } => PickupDecodeRequest::Gear {
                        spec: spec.clone(),
                        rarity_color: *rarity_color,
                    },
                    LootPickup3dKind::Weapon { slot } => PickupDecodeRequest::Weapon {
                        signature: weapon_pickup_cache_signature(slot),
                        slot: slot.clone(),
                    },
                };
                if tx.send(req).is_ok() {
                    self.pending_async_keys.insert(primary_key);
                }
            }
            let rgb = fallback_rgb_for_pickup(&pickup.kind);
            let fb_key = WorldPickupMeshKey::FallbackBox(quantize_rgb_u8(rgb));
            self.templates
                .entry(fb_key.clone())
                .or_insert_with(|| WorldPickupTemplate::fallback_box(rgb));
            return fb_key;
        }

        if !self.failed_keys.contains(&primary_key) {
            let built: Option<WeaponVisualSlot> = match &pickup.kind {
                LootPickup3dKind::StaticPickup { spec, rarity_color }
                | LootPickup3dKind::Gear { spec, rarity_color, .. } => {
                    if let Some(builder) = gear_builder.as_deref_mut() {
                        builder(
                            spec,
                            *rarity_color,
                            Some(WORLD_PICKUP_MIP_CAP),
                            prewarmed_startup,
                            &mut self.gear_base_cache,
                        )
                        .ok()
                    } else {
                        None
                    }
                }
                LootPickup3dKind::Weapon { slot } => {
                    if let Some(builder) = weapon_builder.as_deref_mut() {
                        builder(0, slot).ok()
                    } else {
                        None
                    }
                }
            };
            if let Some(visual_slot) = built
                && let Some(tmpl) = WorldPickupTemplate::from_visual_slot(visual_slot)
            {
                self.templates.insert(primary_key.clone(), tmpl);
                return primary_key;
            }
            // Only memoize permanent failures when a builder was actually supplied; when builders
            // arrive later (e.g. after async startup warm-up), allow loading the real cooked mesh.
            let had_builder = match &pickup.kind {
                LootPickup3dKind::Weapon { .. } => weapon_builder.is_some(),
                LootPickup3dKind::Gear { .. } | LootPickup3dKind::StaticPickup { .. } => {
                    gear_builder.is_some()
                }
            };
            if had_builder {
                self.failed_keys.insert(primary_key);
            }
        }

        let rgb = fallback_rgb_for_pickup(&pickup.kind);
        let fb_key = WorldPickupMeshKey::FallbackBox(quantize_rgb_u8(rgb));
        self.templates
            .entry(fb_key.clone())
            .or_insert_with(|| WorldPickupTemplate::fallback_box(rgb));
        fb_key
    }

    /// Strict non-blocking variant of [`Self::prepare`] that never calls synchronous `.upk` /
    /// `DefStore::open` builders on the render thread: drains any completed background decodes,
    /// renders prewarmed/cached 3D meshes immediately, and queues misses to the attached async
    /// channel while drawing a tinted `FallbackBox` (`0.0 ms`).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_nonblocking(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        pickups: &[LootPickup3dVisual],
    ) {
        self.prepare_inner(
            device,
            queue,
            encoder,
            target_format,
            shared_pipelines,
            view_projection,
            camera_eye_uu,
            lighting,
            pickups,
            None,
            None,
            None,
            true,
        );
    }

    /// Updates world transforms and lazily caches/uploads GPU meshes for the nearest visible 3D
    /// world loot pickups around `camera_eye_uu`. When a background decoder is attached via
    /// [`Self::attach_async_decoder`] or [`Self::attach_async_channel`], cache misses never block
    /// the render thread and instead enqueue off-thread decodes while rendering a tinted fallback box.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        pickups: &[LootPickup3dVisual],
        gear_builder: Option<&mut GearSlotBuilder>,
        weapon_builder: Option<&mut WeaponSlotBuilder>,
        prewarmed_startup: Option<&Package>,
    ) {
        self.prepare_inner(
            device,
            queue,
            encoder,
            target_format,
            shared_pipelines,
            view_projection,
            camera_eye_uu,
            lighting,
            pickups,
            gear_builder,
            weapon_builder,
            prewarmed_startup,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        pickups: &[LootPickup3dVisual],
        mut gear_builder: Option<&mut GearSlotBuilder>,
        mut weapon_builder: Option<&mut WeaponSlotBuilder>,
        prewarmed_startup: Option<&Package>,
        nonblocking_only: bool,
    ) {
        self.active_draws.clear();
        self.last_skin_dispatches = 0;
        self.beam_fx_verts.clear();
        if let Some(bfx) = &mut self.beam_fx {
            bfx.vertex_count = 0;
        }
        let _ = self.drain_async_results();
        if pickups.is_empty() || !camera_eye_uu.iter().all(|c| c.is_finite()) {
            return;
        }

        let need_beam_fx = self
            .beam_fx
            .as_ref()
            .is_none_or(|bfx| bfx.target_format != target_format);
        if need_beam_fx {
            self.beam_fx = Some(LootBeamFxRenderer::new(device, target_format));
            self.beam_fx_gpu_allocations = self.beam_fx_gpu_allocations.saturating_add(1);
        }

        let need_new = self
            .shared
            .as_ref()
            .is_none_or(|s| s.target_format() != target_format);
        let shared = match (shared_pipelines, need_new) {
            (Some(s), _) if s.target_format() == target_format => {
                if self.shared.as_ref().is_some_and(|old| !Arc::ptr_eq(old, &s)) {
                    self.pools.clear();
                }
                self.shared = Some(Arc::clone(&s));
                s
            }
            (_, false) => Arc::clone(self.shared.as_ref().expect("shared checked above")),
            _ => {
                let s = Arc::new(SkinnedSharedPipelines::new(device, target_format));
                self.pools.clear();
                self.shared = Some(Arc::clone(&s));
                s
            }
        };

        let max_d2 = f64::from(MAX_WORLD_PICKUP_DRAW_DIST_UU)
            * f64::from(MAX_WORLD_PICKUP_DRAW_DIST_UU);
        let mut ranked: Vec<(f64, usize)> = Vec::new();
        for (idx, p) in pickups.iter().enumerate() {
            if !p.position.iter().all(|v| v.is_finite())
                || !p.yaw_deg.is_finite()
                || !p.pitch_deg.is_finite()
                || !(p.scale.is_finite() && p.scale > 0.0)
            {
                continue;
            }
            let dx = f64::from(p.position[0]) - f64::from(camera_eye_uu[0]);
            let dy = f64::from(p.position[1]) - f64::from(camera_eye_uu[1]);
            let dz = f64::from(p.position[2]) - f64::from(camera_eye_uu[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() && d2 <= max_d2 {
                ranked.push((d2, idx));
            }
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        ranked.truncate(MAX_VISIBLE_WORLD_PICKUPS);

        // Resolve template keys and group visible pickups by key for sticky slot ownership so
        // rigid stationary pickups dispatch compute skinning ONLY ONCE when created/placed.
        let mut by_key: DetMap<WorldPickupMeshKey, Vec<(usize, Mat4)>> = DetMap::new();
        for (_, p_idx) in ranked {
            let p = &pickups[p_idx];
            let key = self.resolve_or_cache_key(
                p,
                &mut gear_builder,
                &mut weapon_builder,
                prewarmed_startup,
                nonblocking_only,
            );
            let Some(tmpl) = self.templates.get(&key) else {
                continue;
            };
            let mut render_pos = p.position;
            // Lift flat pickups whose cooked origin sits above their bottom face (`min_z < 0`) so
            // they sit flush ON TOP of open container trays and floor surfaces without clipping.
            if p.pitch_deg.abs() < 15.0 && tmpl.ground_lift_z_uu > 0.0 {
                render_pos[2] += tmpl.ground_lift_z_uu * p.scale;
            }
            let Some(world_mat) = world_pickup_matrix(render_pos, p.yaw_deg, p.pitch_deg, p.scale)
            else {
                continue;
            };
            if let Some(beam) = p.beam.as_ref() {
                let world_aabb = transformed_aabb_world(&tmpl.local_aabb, &world_mat);
                emit_pickup_beam_fx_vertices(
                    &mut self.beam_fx_verts,
                    p.id,
                    render_pos,
                    &p.kind,
                    beam,
                    world_aabb.as_ref(),
                    camera_eye_uu,
                );
            }
            by_key.entry(key).or_default().push((p_idx, world_mat));
        }

        if let Some(bfx) = &mut self.beam_fx {
            bfx.upload(
                queue,
                view_projection,
                &self.beam_fx_verts,
                &mut self.beam_fx_bytes,
                &mut self.beam_fx_uniform_bytes,
            );
        }

        for (key, items) in by_key {
            let Some(tmpl) = self.templates.get(&key) else {
                continue;
            };
            let pool = self.pools.entry(key.clone()).or_default();
            let mut claimed = vec![false; pool.len()];
            let mut assignments: Vec<Option<usize>> = vec![None; items.len()];

            // Pass 1: preserve existing slot ownership per pickup id.
            for (pos, &(p_idx, _)) in items.iter().enumerate() {
                let pid = pickups[p_idx].id;
                if let Some(slot_idx) = pool
                    .iter()
                    .enumerate()
                    .position(|(si, s)| !claimed[si] && s.owner_pickup_id == Some(pid))
                {
                    claimed[slot_idx] = true;
                    assignments[pos] = Some(slot_idx);
                }
            }

            // Pass 2: reuse unclaimed slots or allocate fresh slots on demand, skipping compute
            // skinning whenever `skinned_once` is already true and the world transform is unchanged.
            for (pos, &(p_idx, world_mat)) in items.iter().enumerate() {
                let pid = pickups[p_idx].id;
                let slot_idx = if let Some(si) = assignments[pos] {
                    si
                } else if let Some(free_si) = claimed.iter().position(|&used| !used) {
                    claimed[free_si] = true;
                    free_si
                } else {
                    match tmpl.build_slot(device, queue, Arc::clone(&shared)) {
                        Ok(mesh) => {
                            let new_idx = pool.len();
                            pool.push(PickupPoolSlot {
                                mesh,
                                skinned_once: false,
                                last_world_mat: None,
                                owner_pickup_id: None,
                            });
                            claimed.push(true);
                            new_idx
                        }
                        Err(_) => continue,
                    }
                };
                let Some(slot) = pool.get_mut(slot_idx) else {
                    continue;
                };
                let world_unchanged = slot
                    .last_world_mat
                    .is_some_and(|prev| mat4_approx_eq(&prev, &world_mat, 1e-5));
                if !slot.skinned_once || !world_unchanged {
                    if slot
                        .mesh
                        .skin(queue, encoder, &tmpl.bind_palette, &world_mat)
                        .is_err()
                    {
                        continue;
                    }
                    slot.skinned_once = true;
                    slot.last_world_mat = Some(world_mat);
                    self.last_skin_dispatches += 1;
                    self.total_skin_dispatches = self.total_skin_dispatches.saturating_add(1);
                }
                slot.owner_pickup_id = Some(pid);
                slot.mesh.set_view(queue, view_projection, lighting);
                self.active_draws.push((key.clone(), slot_idx));
            }
        }
    }

    /// Issues draw calls for all prepared 3D world pickups and their additive loot beam halo/core/
    /// aura/sparkle FX in the active world pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (key, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(key).and_then(|p| p.get(*slot_idx)) {
                slot.mesh.draw_in(pass);
            }
        }
        if let Some(bfx) = &self.beam_fx {
            bfx.draw_in(pass);
        }
    }
}

impl Drop for WorldPickupMeshLayer {
    fn drop(&mut self) {
        self.detach_async_decoder();
    }
}

impl Default for WorldPickupMeshLayer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::LootContainerKind;

    #[test]
    fn loot_container_mesh_hint_covers_glacial_archetypes_and_fallbacks() {
        assert_eq!(
            LootContainerMeshHint::from_hints(
                &["GD_Population_Treasure.Lootables.BullymongPile".into()],
                LootContainerKind::TrashPile,
            ),
            LootContainerMeshHint::BullymongPile
        );
        assert_eq!(
            LootContainerMeshHint::from_hints(
                &["GD_Population_Treasure.TreasureChests.EpicChest_RedSnow1stChest".into()],
                LootContainerKind::RedWeaponChest,
            ),
            LootContainerMeshHint::HyperionChest
        );
        assert_eq!(
            LootContainerMeshHint::from_hints(
                &["GD_Population_Treasure.Lootables.HyperionAmmo_AlwaysHealth".into()],
                LootContainerKind::AmmoCrate,
            ),
            LootContainerMeshHint::HyperionAmmo
        );
        for &hint in LootContainerMeshHint::ALL {
            assert!(!hint.skeletal_mesh_leaves().is_empty());
            assert!(!hint.anim_set_leaves().is_empty());
        }
        assert_eq!(LOOT_CONTAINER_MIP_CAP, 512);
        assert!(
            BULLYMONG_PILE_INK_STRENGTH.abs() < 1e-6,
            "Skel_BullymongPile must disable per-mesh crease ink (ink_strength = 0.0)"
        );
    }

    #[test]
    fn gpu_loot_template_preserves_cooked_normals_and_falls_back_cleanly() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let mesh = SkeletalMesh::new(
            vec![Bone::new(
                "SynthRoot",
                None,
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
            )],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 10.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        let cooked_normals = vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        let tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::BullymongPile,
            mesh: mesh.clone(),
            normals: cooked_normals.clone(),
            material_diffuses: vec![None],
            material_normals: vec![None],
            material_emissives: vec![None],
            sockets: Vec::new(),
            open_clip: None,
        };
        let gpu = GpuLootTemplate::from_loaded(tmpl).expect("valid template");
        assert_eq!(gpu.normals, cooked_normals);

        // Missing or non-finite cooked normals fall back cleanly to `bind_normals`.
        let fallback_tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::BullymongPile,
            mesh,
            normals: Vec::new(),
            material_diffuses: vec![None],
            material_normals: vec![None],
            material_emissives: vec![None],
            sockets: Vec::new(),
            open_clip: None,
        };
        let gpu_fb = GpuLootTemplate::from_loaded(fallback_tmpl).expect("fallback template");
        assert_eq!(gpu_fb.normals.len(), 3);
        assert!(gpu_fb.normals.iter().all(|n| n.iter().all(|c| c.is_finite())));
    }

    #[test]
    fn container_socket_world_pose_transforms_bone_rotation_and_socket_local_offset() {
        use ow_core::units::Rotator;

        let s45 = std::f32::consts::FRAC_1_SQRT_2;
        // Bone 0 "Root" at identity; Bone 1 "Locker" at [0, 0, 50] rotated +90 deg around +Z.
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new(
                    "Root",
                    None,
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    "Locker",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, s45, s45], [0.0, 0.0, 50.0]),
                ),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 10.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".to_string()],
        );
        // Socket "Ammo1" on bone "Locker" at local [10, 0, 5].
        let sockets = vec![SkeletalSocket::new(
            "Ammo1",
            "Locker",
            [10.0, 0.0, 5.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        )];
        // Open clip: frame 0 = +90 deg Z (bind), frame 1 = 180 deg Z.
        let open_clip = BoundClip::new(
            "Open",
            1.0,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new([0.0, 0.0, s45, s45], [0.0, 0.0, 50.0]),
                    BoneTransform::new([0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 50.0]),
                ]),
            ],
        );

        let tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::StorageLocker,
            mesh,
            normals: Vec::new(),
            material_diffuses: vec![None],
            material_normals: vec![None],
            material_emissives: vec![None],
            sockets,
            open_clip: Some((open_clip, 1.0)),
        };

        let mut loaded = LoadedLootContainerTemplates::new();
        loaded.insert(LootContainerMeshHint::StorageLocker, tmpl.clone());
        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        assert_eq!(layer.template_sockets(LootContainerMeshHint::StorageLocker).len(), 1);

        // Place container at [100, 200, 30] rotated +90 deg around +Z.
        let actor_pos = [100.0, 200.0, 30.0];
        let actor_yaw = std::f32::consts::FRAC_PI_2;
        layer.register_container_pose("locker_1", LootContainerMeshHint::StorageLocker, actor_pos, actor_yaw);

        // At open_fraction = 0.0:
        //   bone_local [10, 0, 5] -> rotated +90 Z by bone = [0, 10, 5] + [0, 0, 50] = [0, 10, 55]
        //   -> rotated +90 Z by actor = [-10, 0, 55] + [100, 200, 30] = [90, 200, 85], yaw = 180 deg.
        let (pos0, yaw0, pitch0) = layer
            .container_socket_world_pose("locker_1", "ammo1", 0.0)
            .expect("closed socket world pose");
        assert!((pos0[0] - 90.0).abs() < 1e-3, "expected x=90, got {:?}", pos0);
        assert!((pos0[1] - 200.0).abs() < 1e-3, "expected y=200, got {:?}", pos0);
        assert!((pos0[2] - 85.0).abs() < 1e-3, "expected z=85, got {:?}", pos0);
        assert!((yaw0 - 180.0).abs() < 1e-2, "expected yaw=180, got {yaw0}");
        assert!(pitch0.abs() < 1e-2, "expected pitch=0, got {pitch0}");

        // Pure CPU helper matches LootContainerMeshLayer bit-for-bit.
        assert_eq!(
            evaluate_template_socket_world_pose(&tmpl, actor_pos, actor_yaw, "Ammo1", 0.0),
            Some((pos0, yaw0, pitch0))
        );

        // At open_fraction = 1.0 (bone rotated 180 deg Z):
        //   bone_local [10, 0, 5] -> rotated 180 Z = [-10, 0, 5] + [0, 0, 50] = [-10, 0, 55]
        //   -> rotated +90 Z by actor = [0, -10, 55] + [100, 200, 30] = [100, 190, 85], yaw = 270 deg.
        let (pos1, yaw1, pitch1) = layer
            .container_socket_world_pose("locker_1", "Ammo1", 1.0)
            .expect("open socket world pose");
        assert!((pos1[0] - 100.0).abs() < 1e-3, "expected x=100, got {:?}", pos1);
        assert!((pos1[1] - 190.0).abs() < 1e-3, "expected y=190, got {:?}", pos1);
        assert!((pos1[2] - 85.0).abs() < 1e-3, "expected z=85, got {:?}", pos1);
        assert!((yaw1 - 270.0).abs() < 1e-2, "expected yaw=270, got {yaw1}");
        assert!(pitch1.abs() < 1e-2, "expected pitch=0, got {pitch1}");

        // Unknown container key returns None; known container with unloaded template falls back
        // cleanly to an interior shelf pose without panicking.
        assert!(layer.container_socket_world_pose("missing_key", "Ammo1", 1.0).is_none());
        layer.register_container_pose("safe_1", LootContainerMeshHint::StrongBox, [10.0, 20.0, 30.0], 0.0);
        let (fb_pos, fb_yaw, fb_pitch) = layer
            .container_socket_world_pose("safe_1", "Ammo1", 1.0)
            .expect("fallback interior shelf pose");
        assert_eq!(fb_pos[0], 10.0);
        assert_eq!(fb_pos[1], 20.0);
        assert!(fb_pos[2] > 30.0);
        assert!(fb_yaw.is_finite() && fb_pitch == 0.0);
    }

    #[test]
    fn world_pickup_mesh_layer_transform_and_fallback_box_are_valid() {
        let layer = WorldPickupMeshLayer::new();
        assert_eq!(layer.cached_template_count(), 0);
        assert!(!layer.has_ready_draws());

        // Yaw = 90 deg, pitch = 0, scale = 2.0 at [10, 20, 30]: local [1, 0, 0] maps to [10, 22, 30].
        let mat = world_pickup_matrix([10.0, 20.0, 30.0], 90.0, 0.0, 2.0).expect("valid pickup mat");
        let p = mat.apply([1.0, 0.0, 0.0, 1.0]);
        assert!((p[0] - 10.0).abs() < 1e-4);
        assert!((p[1] - 22.0).abs() < 1e-4);
        assert!((p[2] - 30.0).abs() < 1e-4);

        // Non-finite or non-positive scale cleanly yields None.
        assert!(world_pickup_matrix([f32::NAN, 0.0, 0.0], 0.0, 0.0, 1.0).is_none());
        assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, 0.0).is_none());
        assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, -1.0).is_none());

        // Fallback pickup box builds valid unit-normal skeletal mesh with zero panics.
        let fb = WorldPickupTemplate::fallback_box([0.98, 0.84, 0.22]);
        assert_eq!(fb.mesh.vertices.len(), 24);
        assert_eq!(fb.mesh.indices.len(), 36);
        assert_eq!(fb.normals.len(), 24);
        assert_eq!(fb.bind_palette.len(), 1);
        assert!(fb.normals.iter().all(|n| n.iter().all(|c| c.is_finite())));
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_loads_glacial_loot_container_skeletal_meshes_and_open_clips() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let pkgs: Vec<PathBuf> = ["Glacial_P.upk", "Glacial_Dynamic.upk"]
            .into_iter()
            .filter_map(|f| ow_core::install::resolve(&cooked, f).ok().flatten())
            .collect();
        let loaded = load_loot_container_templates(&cooked, &pkgs);
        eprintln!("Loaded {} Glacial loot container skeletal templates:", loaded.len());
        for (hint, tmpl) in &loaded {
            let clip_info = tmpl
                .open_clip
                .as_ref()
                .map(|(c, d)| format!("{} ({}s)", c.name, ow_core::fmt::fmt_f(f64::from(*d), 2)))
                .unwrap_or_else(|| "bind-pose".into());
            let tex_ok = tmpl.material_diffuses.iter().filter(|t| t.is_some()).count();
            let nrm_ok = tmpl.material_normals.iter().filter(|t| t.is_some()).count();
            eprintln!(
                "  {hint:?}: {} verts, {} bones, {tex_ok}/{} diffuses, {nrm_ok}/{} normals, clip={clip_info}",
                tmpl.mesh.vertices.len(),
                tmpl.mesh.bones.len(),
                tmpl.material_diffuses.len(),
                tmpl.material_normals.len(),
            );
        }
        assert!(loaded.len() >= 12, "expected >= 12 Glacial lootable skeletal meshes, got {}", loaded.len());

        let pile = loaded
            .get(&LootContainerMeshHint::BullymongPile)
            .expect("BullymongPile template");
        let tris: usize = pile.mesh.sections.iter().map(|s| s.triangle_count).sum();
        let (mut u_min, mut u_max) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut v_min, mut v_max) = (f32::INFINITY, f32::NEG_INFINITY);
        for v in &pile.mesh.vertices {
            assert!(v.uv[0].is_finite() && v.uv[1].is_finite(), "non-finite UV on Skel_BullymongPile");
            u_min = u_min.min(v.uv[0]);
            u_max = u_max.max(v.uv[0]);
            v_min = v_min.min(v.uv[1]);
            v_max = v_max.max(v.uv[1]);
        }
        eprintln!(
            "BullymongPile LOD0: verts={}, tris={}, bones={}, slots={}, materials={:?}, UV0=u[{}..{}] v[{}..{}], cooked_normals={}",
            pile.mesh.vertices.len(),
            tris,
            pile.mesh.bones.len(),
            pile.mesh.materials.len(),
            pile.mesh.materials,
            ow_core::fmt::fmt_f(f64::from(u_min), 4),
            ow_core::fmt::fmt_f(f64::from(u_max), 4),
            ow_core::fmt::fmt_f(f64::from(v_min), 4),
            ow_core::fmt::fmt_f(f64::from(v_max), 4),
            pile.normals.len(),
        );
        assert_eq!(pile.mesh.vertices.len(), 1709);
        assert_eq!(tris, 2622);
        assert_eq!(pile.normals.len(), pile.mesh.vertices.len());
        assert!(u_max - u_min > 0.9 && v_max - v_min > 0.9, "Skel_BullymongPile must carry valid full-range UVs");
        assert!(!pile.material_diffuses.is_empty());
        assert!(
            pile.material_diffuses.iter().all(|t| t.is_some()),
            "every material slot on Skel_BullymongPile must have a decoded diffuse (zero missing-texture fallback slots)"
        );
        assert!(
            pile.material_normals.iter().all(|t| t.is_some()),
            "every material slot on Skel_BullymongPile must have a decoded normal map"
        );

        for (slot_idx, opt) in pile.material_diffuses.iter().enumerate() {
            let (w, h, rgba) = opt.as_ref().expect("slot diffuse");
            assert!(
                *w >= 512 && *h >= 512,
                "BullymongPile diffuse slot[{slot_idx}] must be >= 512x512, got {w}x{h}"
            );
            let n_px = f64::from(*w) * f64::from(*h);
            let (mut sr, mut sg, mut sb) = (0.0f64, 0.0f64, 0.0f64);
            let (mut green_px, mut magenta_px) = (0usize, 0usize);
            for px in rgba.chunks_exact(4) {
                sr += f64::from(px[0]);
                sg += f64::from(px[1]);
                sb += f64::from(px[2]);
                if px[1] > px[0].saturating_add(40) && px[1] > px[2].saturating_add(40) {
                    green_px += 1;
                }
                if px[0] > px[1].saturating_add(80) && px[2] > px[1].saturating_add(80) {
                    magenta_px += 1;
                }
            }
            let (mr, mg, mb) = (sr / n_px, sg / n_px, sb / n_px);
            let (mut vr, mut vg, mut vb) = (0.0f64, 0.0f64, 0.0f64);
            for px in rgba.chunks_exact(4) {
                let dr = f64::from(px[0]) - mr;
                let dg = f64::from(px[1]) - mg;
                let db = f64::from(px[2]) - mb;
                vr += dr * dr;
                vg += dg * dg;
                vb += db * db;
            }
            let std_r = ow_core::num::sqrt_f64(vr / n_px);
            let std_g = ow_core::num::sqrt_f64(vg / n_px);
            let std_b = ow_core::num::sqrt_f64(vb / n_px);
            let gpu_tex = rgba_to_gpu_texture("BullymongPileCheck", *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                .expect("gpu diffuse mip chain");
            let gpu_rgba = gpu_tex.to_rgba().expect("rgba");
            let (gw, gh) = (gpu_rgba.mips[0].width, gpu_rgba.mips[0].height);
            eprintln!(
                "  BullymongPile diffuse slot[{slot_idx}]: decoded={w}x{h} gpu_mip0={gw}x{gh} mean=({},{},{}) std=({},{},{}) green_px={green_px} magenta_px={magenta_px}",
                ow_core::fmt::fmt_f(mr, 1),
                ow_core::fmt::fmt_f(mg, 1),
                ow_core::fmt::fmt_f(mb, 1),
                ow_core::fmt::fmt_f(std_r, 1),
                ow_core::fmt::fmt_f(std_g, 1),
                ow_core::fmt::fmt_f(std_b, 1),
            );
            assert_eq!((gw, gh), (512, 512), "GPU mip0 must upload at 512x512");
            assert!(
                std_r > 15.0 && std_g > 15.0 && std_b > 15.0,
                "BullymongPile diffuse must have real non-uniform RGB surface detail (std=({},{},{}))",
                ow_core::fmt::fmt_f(std_r, 1),
                ow_core::fmt::fmt_f(std_g, 1),
                ow_core::fmt::fmt_f(std_b, 1),
            );
            assert!(
                mb - mr < 45.0,
                "BullymongPile diffuse must NOT be raw saturated blue mask (mean=({},{},{}))",
                ow_core::fmt::fmt_f(mr, 1),
                ow_core::fmt::fmt_f(mg, 1),
                ow_core::fmt::fmt_f(mb, 1),
            );
            assert_eq!(green_px, 0, "BullymongPile diffuse must have ZERO green sliver pixels");
            assert_eq!(magenta_px, 0, "BullymongPile diffuse must have ZERO magenta fallback pixels");
        }
        for (slot_idx, opt) in pile.material_normals.iter().enumerate() {
            let (w, h, _) = opt.as_ref().expect("slot normal");
            eprintln!("  BullymongPile normal slot[{slot_idx}]: decoded={w}x{h}");
            assert!(*w >= 512 && *h >= 512);
        }

        assert!(loaded.contains_key(&LootContainerMeshHint::HyperionChest));
        assert!(loaded.contains_key(&LootContainerMeshHint::HyperionAmmo));
        assert!(loaded.contains_key(&LootContainerMeshHint::CardboardBox));
    }

    #[test]
    fn w6_5_container_socket_pose_table_tracks_tray_bones_and_ground_lift() {
        use crate::interact::{LootContainerPlacement, LootContainerRegistry};
        use crate::loadout::WeaponFamily;
        use crate::loot::{
            LootPickupKind, LootWorldState, PERCHED_CONTAINER_REVEAL_FRACTION, StaticPickupFlavor,
        };
        use ow_core::units::Rotator;

        // Synthetic 3-tray skeletal container (`Root`, `Trey01`, `Trey02`, `Trey03`) whose trays
        // rise and unfold over a 1.6333s `Open` clip (synthetic fixture per AGENTS.md rule 9).
        let s45 = std::f32::consts::FRAC_1_SQRT_2;
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new("Trey01", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 20.0])),
                Bone::new("Trey02", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 14.0])),
                Bone::new("Trey03", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 10.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, -2.5], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 10.0, 12.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthTrayMat".to_string()],
        );
        // `mesh_ground_lift_z_uu` lifts meshes with negative `min_z` cleanly back to z >= 0.
        assert!((mesh_ground_lift_z_uu(&mesh) - 2.5).abs() < 1e-5);
        assert_eq!(mesh_ground_lift_z_uu(&WorldPickupTemplate::fallback_box([1.0, 1.0, 1.0]).mesh), 0.0);

        let sockets = vec![
            SkeletalSocket::new("Ammo3", "Trey02", [12.0, -10.0, 0.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("Ammo4", "Trey02", [12.0, 12.0, 0.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("Ammo5", "Trey01", [-12.0, -10.0, 0.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("Ammo6", "Trey01", [-12.0, 12.0, 0.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("health1", "Trey03", [-10.0, 0.0, 0.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("Health2", "Trey03", [10.0, 0.0, 0.0], Rotator::default(), [1.0; 3]),
        ];
        // Frame 0 (closed) -> Frame 1 (open): trays unfold to left (-60 Y), right (+65 Y), center (+58 Z).
        let open_clip = BoundClip::new(
            "Open",
            1.0 / 1.6333,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 20.0]),
                    BoneTransform::new([0.0, 0.0, -s45, s45], [0.0, -60.0, 60.0]),
                ]),
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 14.0]),
                    BoneTransform::new([0.0, 0.0, s45, s45], [0.0, 65.0, 60.0]),
                ]),
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 10.0]),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 56.0]),
                ]),
            ],
        );

        let tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::HyperionAmmo,
            mesh,
            normals: Vec::new(),
            material_diffuses: vec![None],
            material_normals: vec![None],
            material_emissives: vec![None],
            sockets,
            open_clip: Some((open_clip, 1.6333)),
        };
        assert!((tmpl.open_duration_secs() - 1.6333).abs() < 1e-4);

        let mut loaded = LoadedLootContainerTemplates::new();
        loaded.insert(LootContainerMeshHint::HyperionAmmo, tmpl);
        let table = ContainerSocketPoseTable::from_templates(&loaded);
        assert_eq!(table.len(), 1);
        assert!(table.contains_hint(LootContainerMeshHint::HyperionAmmo));
        assert!((table.open_duration_secs(LootContainerMeshHint::HyperionAmmo) - 1.6333).abs() < 1e-4);

        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        assert!((layer.open_duration_secs(LootContainerMeshHint::HyperionAmmo) - 1.6333).abs() < 1e-4);
        assert_eq!(layer.socket_pose_table().len(), 1);

        // Open a HyperionAmmo container at t = 10.0 and attach all 6 drops to their tray sockets.
        let actor_pos = [200.0_f32, 300.0, 40.0];
        let mut reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.HyperionAmmo_AlwaysHealth_1".into(),
            kind: LootContainerKind::AmmoCrate,
            pos: actor_pos,
            yaw_rad: 0.0,
        }]);
        let drops = reg.open_container_at(1, 5, 99, 10.0).expect("open");
        assert_eq!(drops.len(), 6);
        let mut loot_world = LootWorldState::empty();
        for d in &drops {
            let sock = d.attachment_socket.expect("socket");
            let (p0, y0, pt0) = table
                .evaluate_socket_world_pose(LootContainerMeshHint::HyperionAmmo, actor_pos, 0.0, sock, 0.0)
                .expect("closed pose");
            loot_world.spawn_perched_container_pickup(
                p0,
                y0,
                pt0,
                LootPickupKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount: 18,
                },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                1,
                sock,
                0.0,
            );
        }

        // At t = 10.0 (open_fraction = 0.0): beams hidden, items inside closed trays (z < 65).
        assert!(loot_world.loot_beams().is_empty());
        let z0_ammo3 = loot_world.pickups()[0].position[2];

        // At t = 10.40 (~24.5% open, < 0.45): items have risen, beams still hidden.
        let synced_early = loot_world.sync_perched_container_pickups(|cid, sock| {
            let c = reg.get(cid)?;
            table.evaluate_container_socket_world_pose(c, sock, 10.40)
        });
        assert_eq!(synced_early, 6);
        assert!(loot_world.loot_beams().is_empty());
        assert!(loot_world.pickups()[0].position[2] > z0_ammo3 + 5.0);

        // At t = 10.82 (~50.2% open, >= PERCHED_CONTAINER_REVEAL_FRACTION): beams reveal!
        assert!(reg.linear_open_fraction_at(1, 10.82) >= PERCHED_CONTAINER_REVEAL_FRACTION);
        let synced_mid = loot_world.sync_perched_container_pickups(|cid, sock| {
            let c = reg.get(cid)?;
            table.evaluate_container_socket_world_pose(c, sock, 10.82)
        });
        assert_eq!(synced_mid, 6);
        assert_eq!(loot_world.loot_beams().len(), 6);

        // At t = 12.0 (100% open): all 6 items rest cleanly on unfolded Trey01/02/03 above Z+55
        // and pairwise distance >= 15 uu, matching evaluate_open_end_pose bit-for-bit.
        let _ = reg.step_at(12.0);
        let synced_done = loot_world.sync_perched_container_pickups(|cid, sock| {
            let c = reg.get(cid)?;
            table.evaluate_container_socket_world_pose(c, sock, 12.0)
        });
        assert_eq!(synced_done, 6);
        let final_positions: Vec<[f32; 3]> = loot_world.pickups().iter().map(|p| p.position).collect();
        for (p, d) in loot_world.pickups().iter().zip(&drops) {
            let sock = d.attachment_socket.unwrap();
            let (end_pos, _, _) = table
                .evaluate_open_end_pose(LootContainerMeshHint::HyperionAmmo, actor_pos, 0.0, sock)
                .expect("open end pose");
            assert_eq!(p.position, end_pos);
            assert!(p.position[2] >= actor_pos[2] + 55.0);
        }
        let mut min_dist = f64::INFINITY;
        for i in 0..final_positions.len() {
            for j in (i + 1)..final_positions.len() {
                let dx = f64::from(final_positions[i][0] - final_positions[j][0]);
                let dy = f64::from(final_positions[i][1] - final_positions[j][1]);
                let dz = f64::from(final_positions[i][2] - final_positions[j][2]);
                min_dist = min_dist.min(sqrt_f64(dx * dx + dy * dy + dz * dz));
            }
        }
        assert!(min_dist >= 15.0, "expected >= 15 uu pairwise tray spread, got {min_dist:?}");

        // Missing directory/files load an empty table cleanly without panicking.
        let empty_tbl = load_container_socket_poses_for_cooked_dir(
            Path::new("nonexistent_w6_5_dir"),
            &[PathBuf::from("Missing.upk"), PathBuf::new()],
        );
        assert!(empty_tbl.is_empty());
    }

    fn headless_gpu_for_loot_tests() -> Option<(
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    )> {
        use crate::executor::block_on;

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
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    fn synthetic_pickup_assembled() -> AssembledGestaltMesh {
        let fb = WorldPickupTemplate::fallback_box([0.9, 0.8, 0.2]);
        let native = NativeSkeletalMesh::new(
            fb.mesh,
            fb.normals,
            vec!["SynthPickupMat".to_string()],
            Vec::new(),
            [0.0, 0.0, 5.0],
            [8.0, 5.0, 5.0],
        );
        native_skeletal_to_assembled(&native).expect("synthetic assembled pickup")
    }

    #[test]
    fn w7_5_container_layer_skips_skinning_when_stationary_and_reskins_on_open_animation() {
        let Some((device, queue, errors)) = headless_gpu_for_loot_tests() else {
            return;
        };

        let s45 = std::f32::consts::FRAC_1_SQRT_2;
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new(
                    "Lid",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 20.0]),
                ),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([12.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 12.0, 20.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthContainerMat".to_string()],
        );
        let open_clip = BoundClip::new(
            "Open",
            1.0,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 20.0]),
                    BoneTransform::new([0.0, s45, 0.0, s45], [0.0, 0.0, 20.0]),
                ]),
            ],
        );
        // Synthetic 16x16 diffuse & normal textures verify pre-cached mip preparation on ingest.
        let synth_rgba = vec![180u8; 16 * 16 * 4];
        let tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::HyperionAmmo,
            mesh,
            normals: Vec::new(),
            material_diffuses: vec![Some((16, 16, synth_rgba.clone()))],
            material_normals: vec![Some((16, 16, synth_rgba))],
            material_emissives: vec![None],
            sockets: Vec::new(),
            open_clip: Some((open_clip, 1.0)),
        };

        let mut loaded = LoadedLootContainerTemplates::new();
        loaded.insert(LootContainerMeshHint::HyperionAmmo, tmpl);
        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);

        // Verify template pre-prepared GPU texture mip chains ONCE on ingest.
        let gpu_tmpl = layer
            .templates
            .get(&LootContainerMeshHint::HyperionAmmo)
            .expect("ingested container template");
        assert_eq!(gpu_tmpl.prepared_materials.len(), 1);
        assert!(gpu_tmpl.prepared_materials[0].gpu_diffuse.is_some());
        assert!(gpu_tmpl.prepared_materials[0].gpu_normal.is_some());

        let fmt = wgpu::TextureFormat::Rgba16Float;
        let vp = Mat4::IDENTITY;
        let lighting = Lighting::viewer();

        let make_update = |id: u32, pos: [f32; 3], open_frac: f32| LootContainerTransformUpdate {
            id,
            kind: LootContainerKind::AmmoCrate,
            mesh_hint: LootContainerMeshHint::HyperionAmmo,
            pos,
            yaw_rad: 0.0,
            lid_open_fraction: open_frac,
            lid_pitch_rad: open_frac * 1.2,
            glow_intensity: 0.0,
        };

        let run_frame = |layer: &mut LootContainerMeshLayer,
                         eye: [f32; 3],
                         updates: &[LootContainerTransformUpdate]| {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare(&device, &queue, &mut enc, fmt, None, &vp, eye, &lighting, updates);
            queue.submit([enc.finish()]);
        };

        // Frame 1: 2 newly created closed containers -> 2 initial compute skin dispatches.
        let closed_pair = [
            make_update(10, [100.0, 0.0, 0.0], 0.0),
            make_update(20, [300.0, 0.0, 0.0], 0.0),
        ];
        run_frame(&mut layer, [0.0, 0.0, 0.0], &closed_pair);
        assert!(layer.has_ready_draws());
        assert_eq!(layer.last_skin_dispatches(), 2);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Frame 2: unchanged open_fraction (0.0) -> 0 compute skin dispatches!
        run_frame(&mut layer, [0.0, 0.0, 0.0], &closed_pair);
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Frame 3: camera moves to [400, 0, 0] reversing distance ranking -> sticky slot ownership
        // keeps 0 compute skin dispatches!
        run_frame(&mut layer, [400.0, 0.0, 0.0], &closed_pair);
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Frame 4: container 10 animates 0.0 -> 0.5 while container 20 stays closed -> 1 dispatch!
        let mid_open = [
            make_update(10, [100.0, 0.0, 0.0], 0.5),
            make_update(20, [300.0, 0.0, 0.0], 0.0),
        ];
        run_frame(&mut layer, [400.0, 0.0, 0.0], &mid_open);
        assert_eq!(layer.last_skin_dispatches(), 1);
        assert_eq!(layer.total_skin_dispatches(), 3);

        // Frame 5: container 10 animates 0.5 -> 1.0 -> 1 dispatch!
        let full_open = [
            make_update(10, [100.0, 0.0, 0.0], 1.0),
            make_update(20, [300.0, 0.0, 0.0], 0.0),
        ];
        run_frame(&mut layer, [400.0, 0.0, 0.0], &full_open);
        assert_eq!(layer.last_skin_dispatches(), 1);
        assert_eq!(layer.total_skin_dispatches(), 4);

        // Frame 6: both settled (1.0 and 0.0) -> 0 compute skin dispatches!
        run_frame(&mut layer, [400.0, 0.0, 0.0], &full_open);
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.total_skin_dispatches(), 4);

        // Frame 7: container 20 moves -> re-skins container 20 (1 dispatch).
        let moved_20 = [
            make_update(10, [100.0, 0.0, 0.0], 1.0),
            make_update(20, [320.0, 15.0, 0.0], 0.0),
        ];
        run_frame(&mut layer, [400.0, 0.0, 0.0], &moved_20);
        assert_eq!(layer.last_skin_dispatches(), 1);
        assert_eq!(layer.total_skin_dispatches(), 5);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w7_5_world_pickup_prewarmed_catalog_zero_builder_calls_async_channel_and_skin_once() {
        use crate::loadout::{GestaltParts, WeaponFamily};
        use crate::weapon::WeaponStats;
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Catalog covers all 11 static pickups and handles empty package slice cleanly.
        assert_eq!(static_pickup_catalog_specs().len(), 11);
        assert!(load_static_pickup_catalog_from_packages(&[], None).is_empty());

        let Some((device, queue, errors)) = headless_gpu_for_loot_tests() else {
            return;
        };

        let cash_spec = GearVisualSpec::cash_pickup();
        let health_spec = GearVisualSpec::health_vial();
        let mut catalog = PrewarmedStaticPickupCatalog::new();
        assert!(catalog.insert_assembled(
            cash_spec.clone(),
            synthetic_pickup_assembled(),
            vec![SkinnedMaterialSpec::flat([0.32, 0.62, 0.28])],
        ));
        assert!(catalog.insert_assembled(
            health_spec.clone(),
            synthetic_pickup_assembled(),
            vec![SkinnedMaterialSpec::flat([0.85, 0.18, 0.20])],
        ));
        assert_eq!(catalog.len(), 2);
        assert!(catalog.contains(&cash_spec));
        assert!(catalog.contains(&health_spec));

        let mut layer = WorldPickupMeshLayer::new();
        let ingested = layer.ingest_prewarmed_catalog(catalog);
        assert_eq!(ingested, 2);
        assert_eq!(layer.cached_template_count(), 2);

        let gear_builder_calls = Arc::new(AtomicUsize::new(0));
        let gear_counter = Arc::clone(&gear_builder_calls);
        let mut gear_builder: GearSlotBuilder = Box::new(move |_, _, _, _, _| {
            gear_counter.fetch_add(1, Ordering::SeqCst);
            Err("prewarmed static pickups must never call synchronous gear_builder".into())
        });

        let fmt = wgpu::TextureFormat::Rgba16Float;
        let vp = Mat4::IDENTITY;
        let lighting = Lighting::viewer();

        let pickups = [
            LootPickup3dVisual {
                id: 1,
                position: [120.0, 0.0, 10.0],
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                scale: 1.0,
                kind: LootPickup3dKind::StaticPickup {
                    spec: cash_spec.clone(),
                    rarity_color: [0.95, 0.85, 0.2],
                },
                beam: None,
            },
            LootPickup3dVisual {
                id: 2,
                position: [260.0, 0.0, 10.0],
                yaw_deg: 45.0,
                pitch_deg: 0.0,
                scale: 1.0,
                kind: LootPickup3dKind::StaticPickup {
                    spec: health_spec.clone(),
                    rarity_color: [0.9, 0.2, 0.2],
                },
                beam: None,
            },
        ];

        // Frame 1: prewarmed static pickups populate with ZERO builder calls & skin once per slot.
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &pickups,
                Some(&mut gear_builder),
                None,
                None,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(gear_builder_calls.load(Ordering::SeqCst), 0);
        assert!(layer.has_ready_draws());
        assert_eq!(layer.last_skin_dispatches(), 2);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Frame 2 (steady): ZERO compute skinning dispatches!
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &pickups,
                Some(&mut gear_builder),
                None,
                None,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Frame 3 (camera moves reversing distance rank): sticky ownership -> ZERO dispatches!
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare_nonblocking(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [400.0, 0.0, 0.0],
                &lighting,
                &pickups,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.total_skin_dispatches(), 2);

        // Attach a non-blocking async channel for dynamically rolled weapon pickups:
        // render thread MUST NEVER call weapon_builder synchronously!
        let (req_tx, req_rx) = mpsc::channel();
        let (res_tx, res_rx) = mpsc::channel();
        layer.attach_async_channel(req_tx, res_rx);
        assert!(layer.has_async_decoder());

        let weapon_builder_calls = Arc::new(AtomicUsize::new(0));
        let weapon_counter = Arc::clone(&weapon_builder_calls);
        let mut weapon_builder: WeaponSlotBuilder = Box::new(move |_, _| {
            weapon_counter.fetch_add(1, Ordering::SeqCst);
            Err("async channel active: must never block render thread".into())
        });

        let synth_weapon = LoadoutSlot::new(
            "Synth Uncommon Pistol",
            "Synth",
            WeaponFamily::Pistol,
            "Uncommon",
            1,
            WeaponStats::new(12.0, 0.2, Some(1.0), Some(1500.0)),
            GestaltParts::default(),
        );
        let weapon_pickup = [LootPickup3dVisual {
            id: 99,
            position: [150.0, 20.0, 10.0],
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            scale: 1.0,
            kind: LootPickup3dKind::Weapon {
                slot: Box::new(synth_weapon),
            },
            beam: None,
        }];

        // Frame 4: uncached weapon queues async decode and draws tinted FallbackBox immediately.
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &weapon_pickup,
                Some(&mut gear_builder),
                Some(&mut weapon_builder),
                None,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(weapon_builder_calls.load(Ordering::SeqCst), 0);
        assert_eq!(gear_builder_calls.load(Ordering::SeqCst), 0);
        assert_eq!(layer.pending_async_count(), 1);
        assert!(layer.has_ready_draws());
        assert_eq!(layer.last_skin_dispatches(), 1);

        // Frame 5 (still decoding): request is deduplicated and fallback slot is NOT re-skinned.
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare_nonblocking(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &weapon_pickup,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(layer.pending_async_count(), 1);
        assert_eq!(layer.last_skin_dispatches(), 0);

        let queued_req = req_rx.try_recv().expect("queued weapon decode request");
        assert!(
            req_rx.try_recv().is_err(),
            "pending request must be deduplicated across frames"
        );
        res_tx
            .send(PickupDecodeResponse::from_request_assembled(
                &queued_req,
                Some((
                    synthetic_pickup_assembled(),
                    vec![SkinnedMaterialSpec::flat([0.25, 0.85, 0.30])],
                )),
            ))
            .unwrap();

        // Frame 6: non-blocking try_recv delivers decoded weapon template -> skins once for real mesh.
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare_nonblocking(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &weapon_pickup,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(layer.pending_async_count(), 0);
        assert_eq!(layer.last_skin_dispatches(), 1);

        // Frame 7: steady state with real weapon mesh -> ZERO compute skinning dispatches!
        {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare_nonblocking(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 0.0],
                &lighting,
                &weapon_pickup,
            );
            queue.submit([enc.finish()]);
        }
        assert_eq!(layer.last_skin_dispatches(), 0);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_audit_container_sockets_open_durations_and_pickup_bounds() {
        use crate::gear_visuals::assemble_gear_visual_with_cache;
        use crate::loadout::WeaponFamily;
        use crate::material::MaterialLibrary;
        use crate::scene::Scene;
        use ow_defs::DefStore;
        use ow_object::heap::ObjectSpace;

        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let pkgs: Vec<PathBuf> = ["Glacial_P.upk", "Glacial_Dynamic.upk", "Startup.upk"]
            .into_iter()
            .filter_map(|f| ow_core::install::resolve(&cooked, f).ok().flatten())
            .collect();
        let loaded = load_loot_container_templates(&cooked, &pkgs);
        let socket_table = load_container_socket_poses_for_cooked_dir(&cooked, &pkgs);
        assert_eq!(socket_table.len(), loaded.len());
        assert!(socket_table.open_duration_secs(LootContainerMeshHint::HyperionAmmo) > 1.5);
        for (hint, tmpl) in &loaded {
            assert!(
                (tmpl.open_duration_secs() - hint.open_duration_s()).abs() < 0.02,
                "{hint:?}: template dur {:?} vs hint dur {:?}",
                tmpl.open_duration_secs(),
                hint.open_duration_s()
            );
        }

        // Verify all 11 Startup.upk world pickup static meshes decode non-empty with diffuse maps.
        let startup_path = ow_core::install::resolve(&cooked, "Startup.upk")
            .ok()
            .flatten()
            .expect("Startup.upk");
        let startup_pkg = Package::load(&startup_path).expect("load Startup.upk");
        let mut defs = DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("WorldPickupAudit", ow_assets::scene::SceneAssets::new(cooked.clone()));
        let mut library = MaterialLibrary::default();
        let mut base_cache = DetMap::new();
        let specs: [(&str, GearVisualSpec); 11] = [
            ("PistolAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, false)),
            ("SmgAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::Smg, false)),
            ("ArAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::AssaultRifle, false)),
            ("ShotgunAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::Shotgun, false)),
            ("SniperAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::SniperRifle, false)),
            ("LauncherAmmo", GearVisualSpec::ammo_pickup(WeaponFamily::Launcher, false)),
            ("GrenadePickup", GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true)),
            ("HealthVial", GearVisualSpec::health_vial()),
            ("CashPickup", GearVisualSpec::cash_pickup()),
            ("EridiumBar", GearVisualSpec::eridium_bar()),
            ("EridiumContainer", GearVisualSpec::eridium_container()),
        ];
        for (label, spec) in &specs {
            let slot = assemble_gear_visual_with_cache(
                &cooked,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                spec,
                [1.0, 1.0, 1.0],
                Some(WORLD_PICKUP_MIP_CAP),
                Some(&startup_pkg),
                &mut base_cache,
            )
            .unwrap_or_else(|e| panic!("failed to decode {label}: {e}"));
            assert!(!slot.assembled.mesh.vertices.is_empty(), "{label} empty vertices");
            assert!(!slot.assembled.mesh.indices.is_empty(), "{label} empty indices");
            assert!(
                slot.materials.iter().any(|m| m.gpu_diffuse.is_some()),
                "{label} missing diffuse texture"
            );
            let lift = mesh_ground_lift_z_uu(&slot.assembled.mesh);
            assert!(lift.is_finite() && lift >= 0.0 && lift < 10.0, "{label} unexpected lift {lift:?}");
        }
    }

    /// Synthetic 2-bone mechanical chest (`Root` base tub + `Lid` hinged top) for WC-4 unit tests
    /// (synthetic fixture only per AGENTS.md rule 9).
    fn synthetic_two_bone_chest_mesh(
        half_x: f32,
        half_y: f32,
        min_z: f32,
        base_h: f32,
        lid_h: f32,
        child_bone_name: &str,
    ) -> SkeletalMesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let push_quad = |verts: &mut Vec<SkinVertex>,
                         idxs: &mut Vec<u32>,
                         corners: [[f32; 3]; 4],
                         uvs: [[f32; 2]; 4],
                         bone: usize| {
            let base = verts.len() as u32;
            for (ci, pos) in corners.into_iter().enumerate() {
                verts.push(SkinVertex::new(
                    pos,
                    uvs[ci],
                    verts.len(),
                    vec![Influence::new(bone, 1.0)],
                ));
            }
            // UE3 triangle winding (reversed cross product = outward normal).
            idxs.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        };
        let base_uv = [[0.0, 0.0], [0.4, 0.0], [0.4, 0.4], [0.0, 0.4]];
        let front_led_uv = [[0.6, 0.6], [0.9, 0.6], [0.9, 0.9], [0.6, 0.9]];
        // Base tub: bottom (-Z), front (+X), back (-X), right (+Y), left (-Y) on bone 0.
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [-half_x, half_y, min_z],
                [half_x, half_y, min_z],
                [half_x, -half_y, min_z],
                [-half_x, -half_y, min_z],
            ],
            base_uv,
            0,
        );
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [half_x, -half_y, min_z],
                [half_x, half_y, min_z],
                [half_x, half_y, base_h],
                [half_x, -half_y, base_h],
            ],
            base_uv,
            0,
        );
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [-half_x, half_y, min_z],
                [-half_x, -half_y, min_z],
                [-half_x, -half_y, base_h],
                [-half_x, half_y, base_h],
            ],
            base_uv,
            0,
        );
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [half_x, half_y, min_z],
                [-half_x, half_y, min_z],
                [-half_x, half_y, base_h],
                [half_x, half_y, base_h],
            ],
            base_uv,
            0,
        );
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [-half_x, -half_y, min_z],
                [half_x, -half_y, min_z],
                [half_x, -half_y, base_h],
                [-half_x, -half_y, base_h],
            ],
            base_uv,
            0,
        );
        // Hinged lid / door panel on bone 1 with dedicated front-latch UV region `[0.6..0.9]^2`.
        let top_z = base_h + lid_h;
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [half_x, -half_y * 0.5, base_h],
                [half_x, half_y * 0.5, base_h],
                [half_x, half_y * 0.5, top_z],
                [half_x, -half_y * 0.5, top_z],
            ],
            front_led_uv,
            1,
        );
        push_quad(
            &mut vertices,
            &mut indices,
            [
                [-half_x, -half_y, top_z],
                [half_x, -half_y, top_z],
                [half_x, half_y, top_z],
                [-half_x, half_y, top_z],
            ],
            base_uv,
            1,
        );
        let tri_count = indices.len() / 3;
        SkeletalMesh::new(
            vec![
                Bone::new(
                    "Root",
                    None,
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    child_bone_name,
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-half_x, 0.0, base_h]),
                ),
            ],
            vertices,
            indices,
            vec![SkinSection::new(0, 0, tri_count)],
            vec!["SynthContainerMat".to_string()],
        )
    }

    #[test]
    fn wc4_status_led_classification_mechanical_vs_organic_and_trash_piles() {
        // Mechanical containers receive green/red status LEDs.
        let mechanical_cases = [
            (LootContainerMeshHint::HyperionChest, LootContainerKind::RedWeaponChest),
            (LootContainerMeshHint::TreasureChest, LootContainerKind::WhiteWeaponChest),
            (LootContainerMeshHint::TreasureChest, LootContainerKind::GoldenChest),
            (LootContainerMeshHint::DahlAmmo, LootContainerKind::AmmoCrate),
            (LootContainerMeshHint::HyperionAmmo, LootContainerKind::AmmoCrate),
            (LootContainerMeshHint::HyperionMinibox, LootContainerKind::MoneyBox),
            (LootContainerMeshHint::HyperionSmallBox, LootContainerKind::Locker),
            (LootContainerMeshHint::StorageLocker, LootContainerKind::Locker),
            (LootContainerMeshHint::StrongBox, LootContainerKind::MoneyBox),
            (LootContainerMeshHint::CashBox, LootContainerKind::MoneyBox),
            (LootContainerMeshHint::Mailbox, LootContainerKind::CardboardBox),
        ];
        for (hint, kind) in mechanical_cases {
            assert!(
                loot_container_supports_status_led(hint, kind),
                "expected mechanical ({hint:?}, {kind:?}) to support status LED"
            );
        }

        // Organic / trash / non-powered containers NEVER receive mechanical status LEDs.
        let non_mechanical_cases = [
            (LootContainerMeshHint::BullymongPile, LootContainerKind::TrashPile),
            (LootContainerMeshHint::Toilet, LootContainerKind::TrashPile),
            (LootContainerMeshHint::CardboardBox, LootContainerKind::CardboardBox),
            (LootContainerMeshHint::Dumpster, LootContainerKind::TrashPile),
            // Any TrashPile kind is excluded even if paired with another hint.
            (LootContainerMeshHint::DahlAmmo, LootContainerKind::TrashPile),
            (LootContainerMeshHint::StorageLocker, LootContainerKind::TrashPile),
        ];
        for (hint, kind) in non_mechanical_cases {
            assert!(
                !loot_container_supports_status_led(hint, kind),
                "expected organic/non-mechanical ({hint:?}, {kind:?}) to suppress status LED"
            );
        }

        // Name-based classification separates mechanical containers from organic piles & toilets.
        for name in [
            "Skel_DahlChest_Ammo",
            "Skel_HyperionChest",
            "Skel_TreasureChest",
            "Skel_StorageLocker",
            "Skel_StrongBox",
            "Skel_CashBox",
            "WashingMachine_Loot",
        ] {
            assert!(
                loot_container_name_supports_status_led(name),
                "expected {name:?} to classify as mechanical"
            );
        }
        for name in [
            "Skel_BullymongPile",
            "SkagPile_01",
            "IcePile_Glacial",
            "TrashPile_Small",
            "BonePile_03",
            "Skel_Toilet",
            "Skel_CardboardBox",
            "Skel_Dumpster",
        ] {
            assert!(
                !loot_container_name_supports_status_led(name),
                "expected {name:?} to classify as non-mechanical"
            );
        }
    }

    #[test]
    fn wc4_status_led_green_to_red_transition_and_bounded_placement() {
        // Closed (< 0.05 or non-finite) -> bright BL2 green; opened (>= 0.05) -> distinct red.
        for closed in [0.0_f32, 0.01, 0.049, -0.5, f32::NAN, f32::NEG_INFINITY] {
            let st = loot_container_led_state(closed);
            assert_eq!(st, LootContainerLedState::ClosedGreen, "progress={closed:?}");
            assert!(!st.is_opened());
            let rgb = st.emissive_rgb();
            assert!(rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(rgb[1] > rgb[0] * 10.0 && rgb[1] > rgb[2] * 10.0, "expected green, got {rgb:?}");
        }
        for opened in [0.05_f32, 0.051, 0.5, 1.0, 2.5, f32::INFINITY] {
            let st = loot_container_led_state(opened);
            let expected = if opened.is_finite() {
                LootContainerLedState::OpenedRed
            } else {
                LootContainerLedState::ClosedGreen
            };
            assert_eq!(st, expected, "progress={opened:?}");
            if expected == LootContainerLedState::OpenedRed {
                let rgb = st.emissive_rgb();
                assert!(rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
                assert!(rgb[0] > rgb[1] * 10.0 && rgb[0] > rgb[2] * 10.0, "expected red, got {rgb:?}");
            }
        }

        // Bounds-fallback LED placement for mechanical containers is finite and bounded to AABB.
        let chest_mesh = synthetic_two_bone_chest_mesh(40.0, 25.0, 0.0, 28.0, 12.0, "Lid");
        let aabb = mesh_local_aabb(&chest_mesh).expect("chest aabb");
        let chest_leds = derive_led_indicators(LootContainerMeshHint::TreasureChest, &chest_mesh, &[]);
        assert_eq!(chest_leds.len(), 1);
        assert!(chest_leds[0].draw_bezel);
        assert!(chest_leds[0].is_finite_and_bounded(&aabb));
        assert!(chest_leds[0].local_normal[1] > 0.9, "TreasureChest faces +Y");

        let ammo_leds = derive_led_indicators(LootContainerMeshHint::DahlAmmo, &chest_mesh, &[]);
        assert_eq!(ammo_leds.len(), 1);
        assert!(ammo_leds[0].is_finite_and_bounded(&aabb));
        assert!(ammo_leds[0].local_normal[0] > 0.9, "DahlAmmo faces +X");

        // Organic / excluded hints produce zero LED indicators.
        for excluded in [
            LootContainerMeshHint::BullymongPile,
            LootContainerMeshHint::Toilet,
            LootContainerMeshHint::CardboardBox,
            LootContainerMeshHint::Dumpster,
        ] {
            assert!(
                derive_led_indicators(excluded, &chest_mesh, &[]).is_empty(),
                "excluded hint {excluded:?} must derive zero LEDs"
            );
        }

        // Cooked emissive mask UV projection locates the exact child door/lid bone (`bone_idx == 1`)
        // and tracks cleanly across `open_progress` in `[0.0, 1.0]` with finite transforms.
        let (w, h) = (16u32, 16u32);
        let mut emis_rgba = vec![0u8; (w * h * 4) as usize];
        for y in 10..14 {
            for x in 10..14 {
                let off = ((y * w + x) * 4) as usize;
                emis_rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let door_mesh = synthetic_two_bone_chest_mesh(30.0, 24.0, 0.0, 24.0, 16.0, "Locker_Door");
        let door_aabb = mesh_local_aabb(&door_mesh).expect("door aabb");
        let door_leds = derive_led_indicators(
            LootContainerMeshHint::StorageLocker,
            &door_mesh,
            &[Some((w, h, emis_rgba))],
        );
        assert_eq!(door_leds.len(), 1);
        assert_eq!(door_leds[0].bone_idx, 1, "cooked emissive quad lives on Locker_Door bone");
        assert!(!door_leds[0].draw_bezel, "cooked emissive uses painted texture bezel");
        assert!(door_leds[0].is_finite_and_bounded(&door_aabb));

        let skel = Skeleton::new(&door_mesh).expect("skel");
        let world_mat = story_actor_world_matrix([120.0, -45.0, 10.0], 0.6, 1.0, 0.0).expect("world");
        let mut prev_pos: Option<[f32; 3]> = None;
        for frac in [0.0_f32, 0.04, 0.05, 0.25, 0.5, 0.75, 1.0] {
            let (_, mats) = evaluate_container_pose(
                &skel,
                None,
                LootContainerMeshHint::StorageLocker,
                frac,
                frac * 1.5,
            );
            let skin_mat = mats[door_leds[0].bone_idx].to_engine();
            let wp = transform_local_point_with_skin(&world_mat, &skin_mat, door_leds[0].local_center)
                .expect("finite world LED point");
            let wn = transform_local_dir_with_skin(&world_mat, &skin_mat, door_leds[0].local_normal)
                .expect("finite world LED normal");
            assert!(wp.iter().all(|c| c.is_finite()));
            assert!(wn.iter().all(|c| c.is_finite()));
            if frac >= 0.5 {
                let p0 = prev_pos.expect("closed pos");
                let moved = (wp[0] - p0[0]).abs() + (wp[1] - p0[1]).abs() + (wp[2] - p0[2]).abs();
                assert!(moved > 1.0, "door-mounted LED should move as Locker_Door swings open");
            }
            if frac == 0.0 {
                prev_pos = Some(wp);
            }
        }
    }

    #[test]
    fn wc4_chest_cavity_backing_ground_lift_and_non_nan_lid_transforms() {
        use ow_core::units::Rotator;

        // Flat-bottomed weapon chest dipping `-0.35 uu` below `z = 0` with a tray socket at `z = 18`.
        let chest_mesh = synthetic_two_bone_chest_mesh(60.0, 32.0, -0.35, 30.0, 14.0, "Chest_Lid");
        let skel = Skeleton::new(&chest_mesh).expect("skel");
        let aabb = mesh_local_aabb(&chest_mesh).expect("aabb");
        let sockets = vec![SkeletalSocket::new(
            "Gun1",
            "Root",
            [0.0, 0.0, 18.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        )];

        // Cavity backing sits strictly inside the chest tub and below the tray socket.
        let cavity = derive_cavity_backing(
            LootContainerMeshHint::HyperionChest,
            &chest_mesh,
            &skel,
            &sockets,
        )
        .expect("weapon chest cavity backing");
        assert!(cavity.is_finite_and_inside(&aabb));
        assert!(cavity.center[2] > aabb.min[2] && cavity.center[2] < 18.0);
        assert!(cavity.half_x > 10.0 && cavity.half_x < 50.0);
        assert!(cavity.half_y > 6.0 && cavity.half_y < 28.0);

        // Non-hollow / organic archetypes do not emit a cavity backing plate.
        for no_cavity in [
            LootContainerMeshHint::BullymongPile,
            LootContainerMeshHint::Toilet,
            LootContainerMeshHint::CardboardBox,
            LootContainerMeshHint::StorageLocker,
        ] {
            assert!(
                derive_cavity_backing(no_cavity, &chest_mesh, &skel, &sockets).is_none(),
                "expected no cavity backing for {no_cavity:?}"
            );
        }

        // Grounding lift: small floor dip `-0.35` lifts by `0.35 + 0.15 = 0.50 uu`; flush `0.0`
        // lifts by `0.15 uu`; deep buried skirt `-24.0` stays at `0.0`; elevated `4.0` stays `0.0`.
        let dip_lift = container_ground_lift_z_uu(
            &chest_mesh,
            &skel,
            None,
            LootContainerMeshHint::HyperionChest,
        );
        assert!((dip_lift - 0.50).abs() < 1e-4, "expected 0.50 uu lift, got {dip_lift:?}");

        let flush_mesh = synthetic_two_bone_chest_mesh(40.0, 24.0, 0.0, 26.0, 10.0, "Lid");
        let flush_skel = Skeleton::new(&flush_mesh).expect("flush skel");
        let flush_lift = container_ground_lift_z_uu(
            &flush_mesh,
            &flush_skel,
            None,
            LootContainerMeshHint::DahlAmmo,
        );
        assert!(
            (flush_lift - CONTAINER_FLOOR_CLEARANCE_UU).abs() < 1e-4,
            "expected floor clearance lift, got {flush_lift:?}"
        );

        let skirt_mesh = synthetic_two_bone_chest_mesh(40.0, 40.0, -24.0, 20.0, 10.0, "Top");
        let skirt_skel = Skeleton::new(&skirt_mesh).expect("skirt skel");
        assert_eq!(
            container_ground_lift_z_uu(&skirt_mesh, &skirt_skel, None, LootContainerMeshHint::BullymongPile),
            0.0,
            "buried skirt must never be lifted"
        );

        let elevated_mesh = synthetic_two_bone_chest_mesh(40.0, 24.0, 4.0, 26.0, 10.0, "Lid");
        let elevated_skel = Skeleton::new(&elevated_mesh).expect("elevated skel");
        assert_eq!(
            container_ground_lift_z_uu(&elevated_mesh, &elevated_skel, None, LootContainerMeshHint::DahlAmmo),
            0.0
        );

        // Non-NaN lid & cavity transforms across `open_progress` in `[0.0, 1.0]` plus invalid inputs
        // (both with a cooked `BoundClip` and with clip-less procedural lid-hinge fallback).
        let s45 = std::f32::consts::FRAC_1_SQRT_2;
        let open_clip = BoundClip::new(
            "Open",
            1.0,
            2,
            vec![
                None,
                Some(vec![
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-60.0, 0.0, 30.0]),
                    BoneTransform::new([0.0, -s45, 0.0, s45], [-60.0, 0.0, 30.0]),
                ]),
            ],
        );
        let world_mat = story_actor_world_matrix([50.0, -20.0, 0.0], 0.4, 1.0, -dip_lift).expect("world");
        for clip_opt in [Some((open_clip, 1.0_f32)), None] {
            let mut lid_max_z_closed = 0.0_f32;
            let mut lid_max_z_open = 0.0_f32;
            for frac in [0.0_f32, 0.04, 0.05, 0.25, 0.5, 0.75, 1.0, f32::NAN, -1.0, 2.0] {
                let (_, mats) = evaluate_container_pose(
                    &skel,
                    clip_opt.as_ref(),
                    LootContainerMeshHint::HyperionChest,
                    frac,
                    frac * 1.5,
                );
                assert_eq!(mats.len(), 2);
                assert!(mats.iter().all(Affine::is_finite), "non-finite bone matrix at {frac:?}");
                let skinned_pts = cpu_skin(&chest_mesh, &mats).expect("cpu skin");
                assert!(
                    skinned_pts.iter().all(|p| p.iter().all(|c| c.is_finite())),
                    "non-finite skinned vertex at {frac:?}"
                );
                let cav_center = transform_local_point_with_skin(
                    &world_mat,
                    &mats[cavity.bone_idx].to_engine(),
                    cavity.center,
                )
                .expect("finite cavity center");
                assert!(cav_center.iter().all(|c| c.is_finite()));
                let max_z = skinned_pts.iter().map(|p| p[2]).fold(f32::NEG_INFINITY, f32::max);
                if frac == 0.0 {
                    lid_max_z_closed = max_z;
                } else if frac == 1.0 {
                    lid_max_z_open = max_z;
                }
            }
            assert!(
                lid_max_z_open > lid_max_z_closed + 5.0,
                "lid geometry must swing UPWARD when opening (closed={lid_max_z_closed:?}, open={lid_max_z_open:?})"
            );
        }
    }

    #[test]
    fn wc4_gpu_status_leds_cavity_backing_and_zero_per_frame_allocations() {
        let Some((device, queue, errors)) = headless_gpu_for_loot_tests() else {
            return;
        };

        let chest_mesh = synthetic_two_bone_chest_mesh(50.0, 30.0, -0.2, 28.0, 12.0, "Lid");
        let ammo_mesh = synthetic_two_bone_chest_mesh(28.0, 42.0, 0.0, 22.0, 8.0, "Ammo_Lid");
        let pile_mesh = synthetic_two_bone_chest_mesh(35.0, 35.0, -18.0, 16.0, 6.0, "Pile_Top");

        // Synthetic 16x16 emissive mask on DahlAmmo so both cooked-mask and bounds-fallback paths run.
        let mut emis_rgba = vec![0u8; 16 * 16 * 4];
        for y in 10..14 {
            for x in 10..14 {
                let off = ((y * 16 + x) * 4) as usize;
                emis_rgba[off..off + 4].copy_from_slice(&[240, 240, 240, 255]);
            }
        }

        let mut loaded = LoadedLootContainerTemplates::new();
        loaded.insert(
            LootContainerMeshHint::HyperionChest,
            LoadedLootContainerTemplate {
                hint: LootContainerMeshHint::HyperionChest,
                mesh: chest_mesh,
                normals: Vec::new(),
                material_diffuses: vec![None],
                material_normals: vec![None],
                material_emissives: vec![None],
                sockets: Vec::new(),
                open_clip: None,
            },
        );
        loaded.insert(
            LootContainerMeshHint::DahlAmmo,
            LoadedLootContainerTemplate {
                hint: LootContainerMeshHint::DahlAmmo,
                mesh: ammo_mesh,
                normals: Vec::new(),
                material_diffuses: vec![None],
                material_normals: vec![None],
                material_emissives: vec![Some((16, 16, emis_rgba))],
                sockets: Vec::new(),
                open_clip: None,
            },
        );
        loaded.insert(
            LootContainerMeshHint::BullymongPile,
            LoadedLootContainerTemplate {
                hint: LootContainerMeshHint::BullymongPile,
                mesh: pile_mesh,
                normals: Vec::new(),
                material_diffuses: vec![None],
                material_normals: vec![None],
                material_emissives: vec![None],
                sockets: Vec::new(),
                open_clip: None,
            },
        );

        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        assert_eq!(layer.template_led_indicators(LootContainerMeshHint::HyperionChest).len(), 1);
        assert!(layer.template_cavity_backing(LootContainerMeshHint::HyperionChest).is_some());
        assert_eq!(layer.template_led_indicators(LootContainerMeshHint::DahlAmmo).len(), 1);
        assert!(layer.template_cavity_backing(LootContainerMeshHint::DahlAmmo).is_some());
        assert!(layer.template_led_indicators(LootContainerMeshHint::BullymongPile).is_empty());
        assert!(layer.template_cavity_backing(LootContainerMeshHint::BullymongPile).is_none());
        assert_eq!(layer.template_ground_lift_z_uu(LootContainerMeshHint::BullymongPile), 0.0);
        assert!(layer.template_ground_lift_z_uu(LootContainerMeshHint::HyperionChest) > 0.2);

        let fmt = wgpu::TextureFormat::Rgba16Float;
        let vp = Mat4::IDENTITY;
        let lighting = Lighting::viewer();

        // Headless color + reverse-Z depth targets so `layer.draw(pass)` executes the real overlay pipeline.
        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wc4 test color"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wc4 test depth"),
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

        let run_and_draw = |layer: &mut LootContainerMeshLayer, updates: &[LootContainerTransformUpdate]| {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare(&device, &queue, &mut enc, fmt, None, &vp, [0.0, 0.0, 0.0], &lighting, updates);
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("wc4 loot overlay pass"),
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
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                layer.draw(&mut pass);
            }
            queue.submit([enc.finish()]);
        };

        // Frame 1: Organic BullymongPile alone -> 0 LEDs, 0 cavity backing -> 0 overlay vertices.
        let pile_only = [LootContainerTransformUpdate {
            id: 1,
            kind: LootContainerKind::TrashPile,
            mesh_hint: LootContainerMeshHint::BullymongPile,
            pos: [100.0, 0.0, 0.0],
            yaw_rad: 0.0,
            lid_open_fraction: 0.0,
            lid_pitch_rad: 0.0,
            glow_intensity: 0.0,
        }];
        run_and_draw(&mut layer, &pile_only);
        assert_eq!(layer.overlay_gpu_allocations(), 1);
        assert_eq!(layer.last_overlay_vertex_count(), 0);

        // Frame 2: Closed HyperionChest (12 verts: bezel+lens) + closed DahlAmmo (6 verts: lens) + BullymongPile (0) = 18 verts.
        let closed_mix = [
            LootContainerTransformUpdate {
                id: 10,
                kind: LootContainerKind::RedWeaponChest,
                mesh_hint: LootContainerMeshHint::HyperionChest,
                pos: [150.0, 0.0, 0.0],
                yaw_rad: 0.0,
                lid_open_fraction: 0.0,
                lid_pitch_rad: 0.0,
                glow_intensity: 0.2,
            },
            LootContainerTransformUpdate {
                id: 20,
                kind: LootContainerKind::AmmoCrate,
                mesh_hint: LootContainerMeshHint::DahlAmmo,
                pos: [250.0, 40.0, 0.0],
                yaw_rad: 0.5,
                lid_open_fraction: 0.02,
                lid_pitch_rad: 0.03,
                glow_intensity: 0.0,
            },
            pile_only[0],
        ];
        run_and_draw(&mut layer, &closed_mix);
        assert_eq!(layer.overlay_gpu_allocations(), 1, "zero per-frame GPU overlay reallocations");
        assert_eq!(layer.last_overlay_vertex_count(), 18);

        // Frame 3: Both mechanical containers cross open threshold (`>= 0.05`) -> LEDs flip to red
        // AND both emit dark interior cavity backing (+6 verts each -> 30 verts), with zero reallocs!
        let opened_mix = [
            LootContainerTransformUpdate {
                lid_open_fraction: 1.0,
                lid_pitch_rad: 1.5,
                ..closed_mix[0]
            },
            LootContainerTransformUpdate {
                lid_open_fraction: 0.6,
                lid_pitch_rad: 0.9,
                ..closed_mix[1]
            },
            LootContainerTransformUpdate {
                lid_open_fraction: 1.0,
                lid_pitch_rad: 0.5,
                ..closed_mix[2]
            },
        ];
        run_and_draw(&mut layer, &opened_mix);
        assert_eq!(layer.overlay_gpu_allocations(), 1, "still exactly one GPU allocation");
        assert_eq!(layer.last_overlay_vertex_count(), 30);

        // Frame 4: Stationary settled frame -> 0 skin dispatches, same 30 overlay verts, 1 allocation!
        run_and_draw(&mut layer, &opened_mix);
        assert_eq!(layer.last_skin_dispatches(), 0);
        assert_eq!(layer.overlay_gpu_allocations(), 1);
        assert_eq!(layer.last_overlay_vertex_count(), 30);

        // Frame 5: Empty container slice clears overlay vertex count cleanly.
        run_and_draw(&mut layer, &[]);
        assert_eq!(layer.last_overlay_vertex_count(), 0);
        assert_eq!(layer.overlay_gpu_allocations(), 1);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn p5_08_transformed_aabb_and_pickup_beam_anchor_clear_side_resting_chest_weapons_and_consumables() {
        use crate::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
        use crate::loot::{
            LOOT_BEAM_COLOR_AMMO, LOOT_BEAM_COLOR_CASH, LOOT_BEAM_COLOR_ERIDIUM,
            LOOT_BEAM_COLOR_HEALTH, LOOT_BEAM_COLOR_LEGENDARY, LootBeamVisual,
        };
        use crate::weapon::WeaponStats;

        // Synthetic rifle local AABB: receiver width X=[-4, +5], barrel Y=[-24, +32], grip/rail Z=[-12, +14].
        let rifle_local = LootLocalAabb {
            min: [-4.0, -24.0, -12.0],
            max: [5.0, 32.0, 14.0],
        };
        // Side-resting on HyperionChest Gun2 socket (`pitch = +90 deg`, `yaw = 270 deg`):
        // local +X maps to world +Z, so the rifle's top receiver sits at `tray_z + 5.0 uu`.
        let tray_pos = [120.0_f32, -40.0, 82.0];
        let mat_side = world_pickup_matrix(tray_pos, 270.0, 90.0, 1.0).expect("side weapon mat");
        let aabb_side = transformed_aabb_world(&rifle_local, &mat_side).expect("side world aabb");
        assert!((aabb_side.min[2] - (tray_pos[2] - 4.0)).abs() < 1e-3);
        assert!((aabb_side.max[2] - (tray_pos[2] + 5.0)).abs() < 1e-3);

        // Even if a caller passed an un-offset beam_pos at `tray_pos`, `compute_pickup_beam_anchor`
        // lifts the beam FX base cleanly above `aabb_side.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU`!
        let anchor_from_raw = compute_pickup_beam_anchor(tray_pos, tray_pos, Some(&aabb_side));
        assert_eq!(anchor_from_raw[0], tray_pos[0]);
        assert_eq!(anchor_from_raw[1], tray_pos[1]);
        assert!(
            anchor_from_raw[2] >= aabb_side.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU - 1e-4,
            "beam anchor must clear top of side-resting rifle: anchor={anchor_from_raw:?}, aabb={aabb_side:?}"
        );

        // When beam_pos already carries a higher Z offset (e.g. `tray_pos.z + 10.5`), anchor keeps it.
        let lifted_beam_pos = [tray_pos[0], tray_pos[1], tray_pos[2] + 10.5];
        let anchor_from_lifted =
            compute_pickup_beam_anchor(tray_pos, lifted_beam_pos, Some(&aabb_side));
        assert!((anchor_from_lifted[2] - (tray_pos[2] + 10.5)).abs() < 1e-4);

        // Upright weapon (`pitch = 0 deg`) lifted by `ground_lift_z_uu = 12.0`: top sits at `z + 26.0`.
        let upright_pos = [tray_pos[0], tray_pos[1], tray_pos[2] + 12.0];
        let mat_up = world_pickup_matrix(upright_pos, 0.0, 0.0, 1.0).expect("upright mat");
        let aabb_up = transformed_aabb_world(&rifle_local, &mat_up).expect("upright aabb");
        assert!((aabb_up.max[2] - (tray_pos[2] + 26.0)).abs() < 1e-3);
        let anchor_up = compute_pickup_beam_anchor(
            upright_pos,
            [tray_pos[0], tray_pos[1], tray_pos[2] + 18.0],
            Some(&aabb_up),
        );
        assert!(
            anchor_up[2] >= aabb_up.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU - 1e-4,
            "upright rifle anchor must clear tall optic/rail top: {anchor_up:?} vs {aabb_up:?}"
        );

        // Verify distinct BL2 category profiles: Weapons & Eridium emit top diamond sparkle;
        // Cash, Ammo, and Health emit distinct restrained pools/auras without floating top stars.
        let weapon_kind = LootPickup3dKind::Weapon {
            slot: Box::new(LoadoutSlot::new(
                "Synth Orange Rifle",
                "SynthDahl",
                WeaponFamily::AssaultRifle,
                "Legendary",
                5,
                WeaponStats::new(30.0, 0.15, Some(1.0), Some(4000.0)),
                GestaltParts::default(),
            )),
        };
        let leg_beam = LootBeamVisual {
            position: lifted_beam_pos,
            color_rgb: LOOT_BEAM_COLOR_LEGENDARY,
            height: 168.0,
            radius: 3.5,
            rarity_label: "Legendary".into(),
        };
        let wep_prof = classify_pickup_beam_fx_profile(&weapon_kind, &leg_beam);
        assert!(wep_prof.emit_top_sparkle);
        assert!(wep_prof.base_pool_radius_uu >= 10.0);

        let static_kind = |col: [f32; 3]| LootPickup3dKind::StaticPickup {
            spec: GearVisualSpec::cash_pickup(),
            rarity_color: col,
        };
        let erid_prof = classify_pickup_beam_fx_profile(
            &static_kind(LOOT_BEAM_COLOR_ERIDIUM),
            &LootBeamVisual {
                position: tray_pos,
                color_rgb: LOOT_BEAM_COLOR_ERIDIUM,
                height: 96.0,
                radius: 2.55,
                rarity_label: "Eridium".into(),
            },
        );
        let cash_prof = classify_pickup_beam_fx_profile(
            &static_kind(LOOT_BEAM_COLOR_CASH),
            &LootBeamVisual {
                position: tray_pos,
                color_rgb: LOOT_BEAM_COLOR_CASH,
                height: 58.0,
                radius: 1.85,
                rarity_label: "Cash".into(),
            },
        );
        let ammo_prof = classify_pickup_beam_fx_profile(
            &static_kind(LOOT_BEAM_COLOR_AMMO),
            &LootBeamVisual {
                position: tray_pos,
                color_rgb: LOOT_BEAM_COLOR_AMMO,
                height: 46.0,
                radius: 1.65,
                rarity_label: "Ammo".into(),
            },
        );
        let health_prof = classify_pickup_beam_fx_profile(
            &static_kind(LOOT_BEAM_COLOR_HEALTH),
            &LootBeamVisual {
                position: tray_pos,
                color_rgb: LOOT_BEAM_COLOR_HEALTH,
                height: 68.0,
                radius: 2.0,
                rarity_label: "Health".into(),
            },
        );
        assert!(erid_prof.emit_top_sparkle);
        assert!(!cash_prof.emit_top_sparkle);
        assert!(!ammo_prof.emit_top_sparkle);
        assert!(!health_prof.emit_top_sparkle);
        assert!(wep_prof.spire_half_width_uu > health_prof.spire_half_width_uu);
        assert!(health_prof.spire_half_width_uu > cash_prof.spire_half_width_uu);
        assert!(cash_prof.spire_half_width_uu > ammo_prof.spire_half_width_uu);
    }

    #[test]
    fn p5_08_gpu_pickup_beam_fx_draws_base_halo_core_aura_sparkle_with_zero_per_frame_allocations() {
        use crate::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
        use crate::loot::{
            LOOT_BEAM_COLOR_CASH, LOOT_BEAM_COLOR_LEGENDARY, LootBeamVisual,
        };
        use crate::weapon::WeaponStats;

        let Some((device, queue, errors)) = headless_gpu_for_loot_tests() else {
            return;
        };

        let mut layer = WorldPickupMeshLayer::new();
        let fmt = wgpu::TextureFormat::Rgba16Float;
        let vp = Mat4::IDENTITY;
        let lighting = Lighting::viewer();

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p5-08 beam fx color"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p5-08 beam fx depth"),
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

        let run_and_draw = |layer: &mut WorldPickupMeshLayer, pickups: &[LootPickup3dVisual]| {
            let mut enc = device.create_command_encoder(&Default::default());
            layer.prepare_nonblocking(
                &device,
                &queue,
                &mut enc,
                fmt,
                None,
                &vp,
                [0.0, 0.0, 40.0],
                &lighting,
                pickups,
            );
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("p5-08 pickup + beam fx pass"),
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
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                layer.draw(&mut pass);
            }
            queue.submit([enc.finish()]);
        };

        let synth_rifle = LoadoutSlot::new(
            "Synth Chest Rifle",
            "SynthDahl",
            WeaponFamily::AssaultRifle,
            "Legendary",
            5,
            WeaponStats::new(35.0, 0.14, Some(1.0), Some(4500.0)),
            GestaltParts::default(),
        );

        // Frame 1: Closed-chest weapon (`beam: None`) emits 0 beam FX vertices (never pokes through lid).
        let closed_pickups = [LootPickup3dVisual {
            id: 101,
            position: [120.0, 0.0, 30.0],
            yaw_deg: 270.0,
            pitch_deg: 90.0,
            scale: 1.0,
            kind: LootPickup3dKind::Weapon {
                slot: Box::new(synth_rifle.clone()),
            },
            beam: None,
        }];
        run_and_draw(&mut layer, &closed_pickups);
        assert_eq!(layer.beam_fx_gpu_allocations(), 1);
        assert_eq!(layer.last_beam_fx_vertex_count(), 0);

        // Frame 2: Opened Legendary weapon (base pool + spire + top sparkle = 18 verts) +
        // Cash stack (base pool + spire = 12 verts) -> 30 verts total, still 1 GPU allocation!
        let open_pickups = [
            LootPickup3dVisual {
                beam: Some(LootBeamVisual {
                    position: [120.0, 0.0, 40.5],
                    color_rgb: LOOT_BEAM_COLOR_LEGENDARY,
                    height: 168.0,
                    radius: 3.5,
                    rarity_label: "Legendary".into(),
                }),
                ..closed_pickups[0].clone()
            },
            LootPickup3dVisual {
                id: 102,
                position: [150.0, 15.0, 20.0],
                yaw_deg: 45.0,
                pitch_deg: 0.0,
                scale: 0.85,
                kind: LootPickup3dKind::StaticPickup {
                    spec: GearVisualSpec::cash_pickup(),
                    rarity_color: LOOT_BEAM_COLOR_CASH,
                },
                beam: Some(LootBeamVisual {
                    position: [150.0, 15.0, 24.5],
                    color_rgb: LOOT_BEAM_COLOR_CASH,
                    height: 58.0,
                    radius: 1.85,
                    rarity_label: "Cash".into(),
                }),
            },
        ];
        run_and_draw(&mut layer, &open_pickups);
        assert_eq!(layer.beam_fx_gpu_allocations(), 1, "zero per-frame GPU beam FX reallocations");
        assert_eq!(layer.last_beam_fx_vertex_count(), 30);

        // Frame 3: Empty pickup list clears beam FX vertices with zero reallocations.
        run_and_draw(&mut layer, &[]);
        assert_eq!(layer.last_beam_fx_vertex_count(), 0);
        assert_eq!(layer.beam_fx_gpu_allocations(), 1);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}
